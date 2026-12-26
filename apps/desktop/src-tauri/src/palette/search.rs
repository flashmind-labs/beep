//! Search of what was said and titled in sessions across machines. Each node
//! indexes its own sessions; online machines answer remotely via `Search`
//! (returning lightweight headers and snippets only), desktops also search
//! local copies for offline or unanswered machines, and saved mesh titles
//! (`agent-title/*`) are matched and applied across all hits.

use super::{
    lists::PaletteCache,
    projects::{Entry, Found, session_entry},
};
use crate::{
    error::Result,
    fleet::{Fleet, agents as direct},
    palette_store::{PaletteStore, indexed_session},
};
use beep_fleet::session_titles::SavedTitle;
use beep_mesh::machine::sessions::{Reading, Sessions};
use beep_proto::{
    ImportedProject, MachineSession, SessionId,
    node::agent::{SearchHit, SessionsReply, SessionsRequest, folded_at},
};
use futures::{StreamExt, stream, stream::FuturesUnordered};
use iroh::EndpointId;
use regex::Regex;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, LazyLock},
    time::{Duration, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager};

/// The most sessions one search shows.
const MOST_HITS: usize = 64;
/// The most saved mesh title hits resolved per query.
const MOST_TITLE_HITS: usize = 32;

/// Keyed by `(machine_id, agent, session_id)` for fast title override lookup.
type TitleMap = HashMap<(String, String, SessionId), String>;

#[tauri::command]
pub async fn center_find_prompts(
    app: AppHandle,
    query: String,
    project: Option<String>,
) -> Result<Vec<Entry>> {
    let cache = app.state::<PaletteCache>();
    let mut sessions = cache.sessions(&app);
    let fleet = app.state::<Arc<Fleet>>();
    let mesh = fleet.mesh();
    let machines: HashMap<_, _> = match &mesh {
        Some(mesh) => mesh
            .code_hosts()
            .into_iter()
            .map(|host| (host.device.id.to_string(), host.device.name))
            .collect(),
        None => cache.machine_names(&app),
    };
    let projects = app
        .state::<beep_app::App>()
        .state::<PaletteStore>()
        .projects();
    let folders = project
        .as_deref()
        .map(|name| project_folders(mesh.as_ref(), &projects, name))
        .unwrap_or_default();

    let (mut hits, answered) = on_machines(&fleet, &query, &folders).await;

    #[cfg(desktop)]
    {
        let fallback = super::copies::find_in(&app, &query, folders.clone(), answered).await?;
        hits.extend(fallback);
    }
    #[cfg(not(desktop))]
    let _ = answered;

    let saved_titles = mesh
        .as_ref()
        .map(beep_fleet::session_titles::list)
        .unwrap_or_default();
    let title_map: TitleMap = saved_titles
        .iter()
        .map(|saved| {
            (
                (
                    saved.machine_id.clone(),
                    saved.agent.clone(),
                    saved.session.clone(),
                ),
                saved.title.clone(),
            )
        })
        .collect();

    let extra = resolve_title_hits(
        &app,
        &fleet,
        &query,
        &saved_titles,
        &folders,
        &sessions,
        &hits,
    )
    .await;
    for session in extra {
        let activity = session
            .last_activity
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        hits.push(Found {
            machine: session.machine_id.clone(),
            hit: SearchHit {
                session: session.id.clone(),
                activity,
                texts: Vec::new(),
                metadata: None,
            },
        });
        sessions.push(session);
    }

    Ok(entries(
        hits,
        &sessions,
        &projects,
        &machines,
        &title_map,
        &query,
        project.as_deref(),
    ))
}

/// Recorded project folders grouped by machine, so nodes filter before the hit
/// cap. Empty when `project` is an unimported folder or not recorded.
fn project_folders(
    mesh: Option<&beep_mesh::Mesh>,
    projects: &[ImportedProject],
    project: &str,
) -> HashMap<EndpointId, Vec<String>> {
    let mut by_machine: HashMap<EndpointId, Vec<String>> = HashMap::new();

    if let Some(mesh) = mesh {
        for (machine, folder) in beep_fleet::places(mesh, project) {
            let list = by_machine.entry(machine).or_default();
            if !list.contains(&folder) {
                list.push(folder);
            }
        }
    }

    for entry in projects.iter().filter(|p| p.project == project) {
        if let Ok(machine) = entry.machine_id.parse::<EndpointId>() {
            let list = by_machine.entry(machine).or_default();
            if !list.contains(&entry.folder) {
                list.push(entry.folder.clone());
            }
        }
    }

    by_machine
}

/// Asks each online machine at once via `SessionsRequest::Search`; returns
/// the hits and the set of machines that answered cleanly.
async fn on_machines(
    fleet: &Arc<Fleet>,
    query: &str,
    folders: &HashMap<EndpointId, Vec<String>>,
) -> (Vec<Found>, HashSet<EndpointId>) {
    if query.trim().chars().count() < 2 {
        return (Vec::new(), HashSet::new());
    }

    const WAIT: Duration = Duration::from_millis(1500);
    let mut asks: FuturesUnordered<_> = fleet
        .online()
        .into_iter()
        .filter(|machine| folders.is_empty() || folders.contains_key(machine))
        .map(|machine| {
            let request = SessionsRequest::Search {
                query: query.to_owned(),
                sessions: Vec::new(),
                folders: folders.get(&machine).cloned().unwrap_or_default(),
            };
            async move {
                let reply = tokio::time::timeout(WAIT, async {
                    let client = fleet.client(machine).await?;
                    Ok::<_, anyhow::Error>(client.sessions(request, Reading::Once, WAIT).await?)
                })
                .await;
                (machine, reply)
            }
        })
        .collect();
    let mut found = Vec::new();
    let mut answered = HashSet::new();

    while let Some((machine, reply)) = asks.next().await {
        match reply {
            Ok(Ok(SessionsReply::SearchHits { hits })) => {
                answered.insert(machine);
                found.extend(hits.into_iter().map(|hit| Found {
                    machine: machine.to_string(),
                    hit,
                }));
            }
            Ok(Ok(other)) => log::debug!("{machine} did not search: {other:?}"),
            Ok(Err(e)) => log::debug!("{machine} did not search: {e:#}"),
            Err(_) => log::debug!("{machine} did not search in time"),
        }
    }

    (found, answered)
}

/// Whether `title` contains every whitespace-separated query word (case-insensitive).
fn title_matches(title: &str, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.chars().count() < 2 {
        return false;
    }
    let lower = title.to_lowercase();
    query.split_whitespace().all(|word| lower.contains(word))
}

/// Resolves mesh saved titles matching `query` that were not already returned
/// by the node/copy index search, so custom renames and task titles like
/// `Review #N` are always searchable across machines.
async fn resolve_title_hits(
    app: &AppHandle,
    fleet: &Arc<Fleet>,
    query: &str,
    saved_titles: &[SavedTitle],
    folders: &HashMap<EndpointId, Vec<String>>,
    sessions: &[MachineSession],
    already_found: &[Found],
) -> Vec<MachineSession> {
    let existing: HashSet<(&str, &str)> = already_found
        .iter()
        .flat_map(|found| {
            let mut keys = vec![(found.machine.as_str(), found.hit.session.as_ref())];
            if let Some(managed) = found
                .hit
                .metadata
                .as_ref()
                .and_then(|meta| meta.managed.as_ref())
            {
                keys.push((found.machine.as_str(), managed.as_ref()));
            }
            keys
        })
        .collect();
    let online: HashSet<EndpointId> = fleet.online().into_iter().collect();

    let candidates: Vec<(EndpointId, SavedTitle)> = saved_titles
        .iter()
        .filter(|saved| title_matches(&saved.title, query))
        .filter(|saved| !existing.contains(&(saved.machine_id.as_str(), saved.session.as_ref())))
        .filter_map(|saved| {
            let ep = saved.machine_id.parse::<EndpointId>().ok()?;
            if !folders.is_empty() && !folders.contains_key(&ep) {
                return None;
            }
            Some((ep, saved.clone()))
        })
        .take(MOST_TITLE_HITS)
        .collect();

    if candidates.is_empty() {
        return Vec::new();
    }

    let mut resolved = Vec::new();
    let mut remote = Vec::new();

    for (ep, saved) in candidates {
        if let Some(live) = sessions
            .iter()
            .find(|s| s.machine_id == saved.machine_id && s.id == saved.session)
        {
            resolved.push(live.clone());
            continue;
        }
        remote.push((ep, saved));
    }

    let fetched: Vec<MachineSession> = stream::iter(remote)
        .map(|(ep, saved)| {
            let app = app.clone();
            let fleet = fleet.clone();
            let is_online = online.contains(&ep);
            async move {
                #[cfg(desktop)]
                if let Some((peer, found_id, activity_ms, meta)) =
                    crate::palette_store::copies::find_session(
                        &app.state::<beep_app::App>(),
                        &saved.session,
                        Some(ep),
                        Some(ep),
                    )
                    .await
                    && let Some(session) = indexed_session(
                        peer.to_string(),
                        fleet.host_of(peer).name,
                        &found_id,
                        activity_ms,
                        &meta,
                    )
                {
                    return Some(session);
                }
                #[cfg(not(desktop))]
                let _ = app;

                if is_online {
                    return direct::find_session(&fleet, ep, &saved.session).await;
                }
                None
            }
        })
        .buffer_unordered(4)
        .filter_map(|res| async move { res })
        .collect()
        .await;

    resolved.extend(fetched);
    resolved
}

/// The hits of current mesh machines, newest activity first. Live metadata
/// takes precedence when the app already has it, and saved mesh titles
/// override harness titles.
fn entries(
    found: Vec<Found>,
    sessions: &[MachineSession],
    projects: &[ImportedProject],
    machines: &HashMap<String, String>,
    titles: &TitleMap,
    query: &str,
    project: Option<&str>,
) -> Vec<Entry> {
    let listed: HashMap<(&str, &str), &MachineSession> = sessions
        .iter()
        .map(|session| ((session.machine_id.as_str(), session.id.as_ref()), session))
        .collect();
    let mut shown: Vec<(MachineSession, &Found)> = found
        .iter()
        .filter_map(|found| {
            let machine_name = machines.get(&found.machine)?;
            let hit = &found.hit;
            let id = hit
                .metadata
                .as_ref()
                .and_then(|meta| meta.managed.as_ref())
                .unwrap_or(&hit.session);
            let mut session = match listed.get(&(found.machine.as_str(), id.as_ref())) {
                Some(session) => (*session).clone(),
                None => indexed_session(
                    found.machine.clone(),
                    machine_name.to_owned(),
                    &hit.session,
                    hit.activity,
                    hit.metadata.as_ref()?,
                )?,
            };
            if let Some(title) = titles.get(&(
                session.machine_id.clone(),
                session.agent.clone(),
                session.id.clone(),
            )) {
                session.title = Some(title.clone());
            }
            Some((session, found))
        })
        .collect();
    // The listed activity is the newest; an index's may be older. Prefer hits
    // with a snippet when the same session arrived from both text and title.
    shown.sort_by(|(a_session, a_found), (b_session, b_found)| {
        b_session
            .last_activity
            .cmp(&a_session.last_activity)
            .then_with(|| {
                b_found
                    .hit
                    .texts
                    .is_empty()
                    .cmp(&a_found.hit.texts.is_empty())
            })
    });

    let mut seen = HashSet::new();
    shown
        .into_iter()
        .filter_map(|(session, found)| {
            if !seen.insert((session.machine_id.clone(), session.id.clone())) {
                return None;
            }

            let mut entry = session_entry(&session, projects);
            if project.is_some_and(|wanted| entry.project.as_deref() != Some(wanted)) {
                return None;
            }

            entry.snippet = snippet(&found.hit.texts, query);
            Some(entry)
        })
        .take(MOST_HITS)
        .collect()
}

/// One line from the first text that holds a query word, without the files
/// it mentions.
fn snippet(texts: &[String], query: &str) -> Option<String> {
    let terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();

    texts
        .iter()
        .find_map(|text| excerpt(&MENTION.replace_all(text, " "), &terms))
}

/// A file mention as `@path` or `@"path with spaces"` writes it.
static MENTION: LazyLock<Regex> = LazyLock::new(|| {
    // A constant pattern, checked by the tests.
    Regex::new(r#"@"[^"]*"|@\S*[/\\]\S*"#).expect("valid mention pattern")
});

/// A short plain-text excerpt from just before the earliest query word, with
/// Unicode offsets measured in characters so case folding cannot split a
/// UTF-8 character.
fn excerpt(text: &str, terms: &[String]) -> Option<String> {
    let (at, term) = terms
        .iter()
        .filter_map(|term| folded_at(text, term).map(|at| (at, term)))
        .min()?;

    let chars: Vec<char> = text.chars().collect();
    let start = at.saturating_sub(24);
    let end = (at + term.chars().count() + 120).min(chars.len());
    let excerpt: String = chars[start.min(chars.len())..end].iter().collect();

    Some(format!(
        "{}{}{}",
        if start > 0 { "…" } else { "" },
        excerpt.split_whitespace().collect::<Vec<_>>().join(" "),
        if end < chars.len() { "…" } else { "" }
    ))
}

#[cfg(test)]
#[path = "../tests/palette_search.rs"]
mod tests;
