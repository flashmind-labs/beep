//! Direct Beep tools for live voice sessions: fast reads and simple actions against
//! the desktop's live mesh state (machines, projects, sessions, transcripts, PRs/issues).

use beep_app::App;
use beep_app::{
    agents::{kept_transcripts::SessionKey, outbox, overlay::overlaid_rows, steering::Steer},
    error::Result,
    fleet::{
        Fleet, agents as direct, asked::READ_LIMIT, projects::desk, session_lists::SessionRow,
        session_mirror::SessionMirror,
    },
};
use beep_fleet::Session as ProjectSession;
use beep_node::tags::own_words;
use beep_proto::{
    AgentEntry, AgentEntryKind, AgentNoticeKey, AgentSteer, GetAgentSession, ImportedProject,
    ProjectGroup,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};
use tauri::{Manager, Window};

const MAX_LIST_ROWS: usize = 30;
const DEFAULT_TRANSCRIPT_LAST: u32 = 10;
const MAX_TRANSCRIPT_LAST: u32 = 30;
const MAX_OUTPUT_CHARS: usize = 3500;
const MAX_ENTRY_CHARS: usize = 400;
const MAX_SNIPPET_CHARS: usize = 160;

/// Runs one direct Beep voice tool and returns compact plain text for the voice model.
#[tauri::command]
pub async fn voice_tool_run(window: Window, name: String, arguments: Value) -> Result<String> {
    let app = window.state::<App>();
    let app = app.inner();
    let fleet = app.state::<Arc<Fleet>>();
    let projects = app.state::<Arc<beep_fleet::Session>>();
    let out = match name.as_str() {
        "list_machines" => list_machines(app, fleet.inner()).await?,
        "list_projects" => list_projects(projects.inner(), &arguments).await?,
        "list_sessions" => list_sessions(app, fleet.inner(), projects.inner(), &arguments).await?,
        "read_session" => read_session(app, fleet.inner(), &arguments).await?,
        "list_project_threads" => list_project_threads(projects.inner(), &arguments).await?,
        "send_to_session" => send_to_session(app, &window, fleet.inner(), &arguments).await?,
        "answer_session" => answer_session(app, &window, fleet.inner(), &arguments).await?,
        _ => format!("Unknown tool {name}."),
    };

    Ok(cap_chars(&out, MAX_OUTPUT_CHARS))
}

async fn current_sessions(app: &App, fleet: &Arc<Fleet>) -> Vec<SessionRow> {
    let rows = app
        .state::<Arc<SessionMirror>>()
        .rows_of_launch(fleet)
        .await;
    overlaid_rows(app, fleet, &rows)
}

async fn list_machines(app: &App, fleet: &Arc<Fleet>) -> Result<String> {
    let mesh = fleet.mesh();
    let machines: Vec<_> = fleet
        .status()
        .machines()
        .into_iter()
        .filter(|machine| {
            !machine
                .id
                .parse()
                .ok()
                .is_some_and(|id| mesh.as_ref().is_some_and(|mesh| mesh.is_observer(id)))
        })
        .collect();
    if machines.is_empty() {
        return Ok("No machines paired.".to_owned());
    }

    let sessions = current_sessions(app, fleet).await;
    let mut counts: HashMap<&str, (usize, usize)> = HashMap::new();
    for row in &sessions {
        let entry = counts.entry(row.machine_id.as_str()).or_default();
        entry.0 += 1;
        if is_active_status(row.status) {
            entry.1 += 1;
        }
    }

    let mut lines = Vec::with_capacity(machines.len());
    for machine in &machines {
        let state = if machine.online { "online" } else { "offline" };
        let os = machine
            .env
            .as_ref()
            .map(|env| env.os.as_str())
            .unwrap_or("unknown");
        let (total, active) = counts.get(machine.id.as_str()).copied().unwrap_or_default();
        let active_note = if active > 0 {
            format!(", {active} active")
        } else {
            String::new()
        };
        lines.push(format!(
            "- {} ({state}, {os}): {total} sessions{active_note}",
            machine.name
        ));
    }

    Ok(lines.join("\n"))
}

struct ProjectEntry {
    name: String,
    display_name: Option<String>,
    group: Option<String>,
    machines: Vec<String>,
}

async fn project_catalog(
    projects: &Arc<ProjectSession>,
) -> Result<(Vec<ImportedProject>, Vec<ProjectGroup>, Vec<ProjectEntry>)> {
    let d = desk(projects).await?;
    let imported = d.imported().await;
    let groups = d.groups();

    let mut by_name: BTreeMap<String, ProjectEntry> = BTreeMap::new();
    for row in &imported {
        let group = group_for_folder(&row.folder, &groups).map(str::to_owned);
        let entry = by_name
            .entry(row.project.clone())
            .or_insert_with(|| ProjectEntry {
                name: row.project.clone(),
                display_name: row.display_name.clone(),
                group: group.clone(),
                machines: Vec::new(),
            });
        if entry.display_name.is_none() {
            entry.display_name = row.display_name.clone();
        }
        if entry.group.is_none() {
            entry.group = group;
        }
        if !entry.machines.contains(&row.machine_name) {
            entry.machines.push(row.machine_name.clone());
        }
    }

    Ok((imported, groups, by_name.into_values().collect()))
}

async fn list_projects(projects: &Arc<ProjectSession>, args: &Value) -> Result<String> {
    let query = str_arg(args, "query").map(str::to_lowercase);
    let machine = str_arg(args, "machine").map(str::to_lowercase);
    let (_, groups, entries) = project_catalog(projects).await?;

    let filtered: Vec<&ProjectEntry> = entries
        .iter()
        .filter(|entry| {
            if let Some(m) = &machine
                && !entry
                    .machines
                    .iter()
                    .any(|name| name.to_lowercase().contains(m))
            {
                return false;
            }
            if let Some(q) = &query {
                let matches = entry.name.to_lowercase().contains(q)
                    || entry
                        .display_name
                        .as_deref()
                        .is_some_and(|d| d.to_lowercase().contains(q))
                    || entry
                        .group
                        .as_deref()
                        .is_some_and(|g| g.to_lowercase().contains(q));
                if !matches {
                    return false;
                }
            }
            true
        })
        .collect();

    if filtered.is_empty() {
        return Ok("No matching projects.".to_owned());
    }

    let mut lines = Vec::new();
    if query.is_none() && !groups.is_empty() {
        let names: Vec<&str> = groups.iter().map(|g| g.name.as_str()).collect();
        lines.push(format!("Groups: {}", names.join(", ")));
    }
    lines.push(format!("{} projects:", filtered.len()));
    for entry in filtered.iter().take(MAX_LIST_ROWS) {
        let label = match &entry.display_name {
            Some(display) if display != &entry.name => format!("{display} ({})", entry.name),
            _ => entry.name.clone(),
        };
        let group = entry
            .group
            .as_deref()
            .map(|g| format!(" [group: {g}]"))
            .unwrap_or_default();
        lines.push(format!("- {label}{group} on {}", entry.machines.join(", ")));
    }
    if filtered.len() > MAX_LIST_ROWS {
        lines.push(format!("...and {} more.", filtered.len() - MAX_LIST_ROWS));
    }

    Ok(lines.join("\n"))
}

async fn list_sessions(
    app: &App,
    fleet: &Arc<Fleet>,
    projects: &Arc<ProjectSession>,
    args: &Value,
) -> Result<String> {
    let project_filter = str_arg(args, "project").map(str::to_lowercase);
    let machine_filter = str_arg(args, "machine").map(str::to_lowercase);
    let query_filter = str_arg(args, "query").map(str::to_lowercase);
    let active_only = args
        .get("active_only")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let (imported, groups, _) = project_catalog(projects)
        .await
        .unwrap_or_else(|_| (Vec::new(), Vec::new(), Vec::new()));
    let mut sessions = current_sessions(app, fleet).await;
    sessions.sort_by_key(|a| std::cmp::Reverse(a.last_activity));

    let mut matched = Vec::new();
    for row in &sessions {
        if active_only && !is_active_status(row.status) && row.question.is_none() {
            continue;
        }
        if let Some(m) = &machine_filter
            && !row.machine_name.to_lowercase().contains(m)
            && !row.machine_id.to_lowercase().contains(m)
        {
            continue;
        }

        let proj = project_for_session(row, &imported);
        let group = proj
            .map(|p| group_for_folder(&p.folder, &groups))
            .unwrap_or_else(|| group_for_folder(&row.cwd, &groups));

        if let Some(pf) = &project_filter {
            let hit = proj.is_some_and(|p| {
                p.project.to_lowercase().contains(pf)
                    || p.display_name
                        .as_deref()
                        .is_some_and(|d| d.to_lowercase().contains(pf))
            }) || group.is_some_and(|g| g.to_lowercase().contains(pf))
                || row.cwd.to_lowercase().contains(pf);
            if !hit {
                continue;
            }
        }

        if let Some(qf) = &query_filter {
            let hit = row
                .title
                .as_deref()
                .is_some_and(|t| t.to_lowercase().contains(qf))
                || row.id.as_ref().to_lowercase().contains(qf)
                || row
                    .doing
                    .as_deref()
                    .is_some_and(|d| d.to_lowercase().contains(qf))
                || row.cwd.to_lowercase().contains(qf)
                || proj.is_some_and(|p| p.project.to_lowercase().contains(qf));
            if !hit {
                continue;
            }
        }

        matched.push((row, proj, group));
    }

    if matched.is_empty() {
        return Ok("No matching sessions.".to_owned());
    }

    let mut lines = vec![format!("{} sessions:", matched.len())];
    for (row, proj, group) in matched.iter().take(MAX_LIST_ROWS) {
        let title = row.title.as_deref().unwrap_or("(untitled)");
        let where_tag = match (proj, group) {
            (Some(p), Some(g)) => format!(", project {} ({g})", p.project),
            (Some(p), None) => format!(", project {}", p.project),
            (None, Some(g)) => format!(", group {g}"),
            (None, None) => String::new(),
        };
        let thread_tag = if row.parent.is_some() { ", thread" } else { "" };
        let detail = if let Some(q) = &row.question {
            format!(" | asking: {}", cap_chars(&q.text, MAX_SNIPPET_CHARS))
        } else if let Some(doing) = &row.doing {
            format!(" | doing: {}", cap_chars(doing, MAX_SNIPPET_CHARS))
        } else if let Some(html) = &row.reply_html {
            let snippet = strip_html(html);
            if snippet.is_empty() {
                String::new()
            } else {
                format!(" | last: {}", cap_chars(&snippet, MAX_SNIPPET_CHARS))
            }
        } else {
            String::new()
        };

        lines.push(format!(
            "- [{}] \"{}\" ({}, {}, {}{}{}{})",
            row.id, title, row.status, row.agent, row.machine_name, where_tag, thread_tag, detail
        ));
    }
    if matched.len() > MAX_LIST_ROWS {
        lines.push(format!("...and {} more.", matched.len() - MAX_LIST_ROWS));
    }

    Ok(lines.join("\n"))
}

async fn read_session(app: &App, fleet: &Arc<Fleet>, args: &Value) -> Result<String> {
    let Some(target) = str_arg(args, "session") else {
        return Ok("Give a session id or title to read.".to_owned());
    };
    let machine_filter = str_arg(args, "machine");
    let last = args
        .get("last")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .map(|n| n.clamp(1, MAX_TRANSCRIPT_LAST))
        .unwrap_or(DEFAULT_TRANSCRIPT_LAST);

    let sessions = current_sessions(app, fleet).await;
    let row = match resolve_session(&sessions, target, machine_filter) {
        Ok(row) => row,
        Err(message) => return Ok(message),
    };

    let machine = fleet.machine(&row.machine_id)?;
    let request = GetAgentSession {
        machine_id: row.machine_id.clone(),
        agent: row.agent.clone(),
        session: row.id.clone(),
        last,
        before: None,
    };
    let view = fleet
        .asked(
            machine,
            &row.id,
            "reading session transcript",
            READ_LIMIT,
            direct::session(fleet, machine, &request, None),
        )
        .await?;

    let title = view
        .session
        .title
        .as_deref()
        .or(row.title.as_deref())
        .unwrap_or("(untitled)");
    let mut lines = vec![format!(
        "Session \"{}\" [{}] on {} ({}, status: {})",
        title, row.id, row.machine_name, row.agent, row.status
    )];
    if let Some(error) = &view.error {
        lines.push(format!("Error: {}", cap_chars(error, MAX_ENTRY_CHARS)));
    }
    if let Some(question) = &view.session.question {
        lines.push(format!(
            "Open question: {}",
            cap_chars(&question.text, MAX_ENTRY_CHARS)
        ));
    }
    for entry in &view.entries {
        if let Some(line) = format_entry(entry) {
            lines.push(line);
        }
    }

    Ok(lines.join("\n"))
}

async fn list_project_threads(projects: &Arc<ProjectSession>, args: &Value) -> Result<String> {
    let Some(query) = str_arg(args, "project") else {
        return Ok("Give a project name.".to_owned());
    };
    let kind = str_arg(args, "kind").unwrap_or("all").to_lowercase();
    let (_, _, entries) = project_catalog(projects).await?;

    let project_name = match resolve_project(&entries, query) {
        Ok(name) => name,
        Err(message) => return Ok(message),
    };

    let read = projects.lists(&project_name, false).await?;
    let mut lines = vec![format!("Project {project_name}:")];

    if kind != "issues" {
        if let Some(err) = &read.lists.prs_error {
            lines.push(format!("Pull requests unavailable: {err}"));
        } else {
            lines.push(format!("Open PRs ({}):", read.lists.pull_requests.len()));
            for pr in read.lists.pull_requests.iter().take(15) {
                let draft = if pr.draft { " [draft]" } else { "" };
                lines.push(format!(
                    "- #{} {}{} by {}",
                    pr.number, pr.title, draft, pr.author
                ));
            }
        }
    }

    if kind != "prs" {
        if let Some(err) = &read.lists.issues_error {
            lines.push(format!("Issues unavailable: {err}"));
        } else {
            lines.push(format!("Open issues ({}):", read.lists.issues.len()));
            for issue in read.lists.issues.iter().take(15) {
                let labels = if issue.labels.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", issue.labels.join(", "))
                };
                lines.push(format!(
                    "- #{} {}{} by {}",
                    issue.number, issue.title, labels, issue.author
                ));
            }
        }
    }

    Ok(lines.join("\n"))
}

async fn send_to_session(
    app: &App,
    window: &Window,
    fleet: &Arc<Fleet>,
    args: &Value,
) -> Result<String> {
    let Some(target) = str_arg(args, "session") else {
        return Ok("Give a session id or title.".to_owned());
    };
    let Some(message) = str_arg(args, "message") else {
        return Ok("Give a message to send.".to_owned());
    };
    let machine_filter = str_arg(args, "machine");

    let sessions = current_sessions(app, fleet).await;
    let row = match resolve_session(&sessions, target, machine_filter) {
        Ok(row) => row,
        Err(msg) => return Ok(msg),
    };
    if row.external {
        return Ok(format!(
            "Session \"{}\" is read-only.",
            row.title.as_deref().unwrap_or(row.id.as_ref())
        ));
    }

    let key = SessionKey {
        machine_id: row.machine_id.clone(),
        agent: row.agent.clone(),
        session: row.id.clone(),
    };
    let key = outbox::resolved(app, &key);
    fleet.machine(&key.machine_id)?;

    let steer = if is_active_status(row.status) {
        Steer::InTurn {
            text: message.to_owned(),
            images: Vec::new(),
        }
    } else {
        Steer::Prompt {
            text: message.to_owned(),
            images: Vec::new(),
        }
    };
    AgentSteer::try_from(steer.clone())?;
    let _ = outbox::send(
        app,
        window.label(),
        key,
        steer,
        None,
        outbox::Attach {
            root: row.cwd.clone(),
            files: Vec::new(),
            mentions: Vec::new(),
            reading: None,
        },
        None,
    );

    Ok(format!(
        "Sent to \"{}\" on {}.",
        row.title.as_deref().unwrap_or(row.id.as_ref()),
        row.machine_name
    ))
}

async fn answer_session(
    app: &App,
    window: &Window,
    fleet: &Arc<Fleet>,
    args: &Value,
) -> Result<String> {
    let Some(target) = str_arg(args, "session") else {
        return Ok("Give a session id or title.".to_owned());
    };
    let Some(answer) = str_arg(args, "answer") else {
        return Ok("Give an answer to send.".to_owned());
    };
    let machine_filter = str_arg(args, "machine");

    let sessions = current_sessions(app, fleet).await;
    let row = match resolve_session(&sessions, target, machine_filter) {
        Ok(row) => row,
        Err(msg) => return Ok(msg),
    };
    let Some(question) = &row.question else {
        return Ok(format!(
            "Session \"{}\" has no open question.",
            row.title.as_deref().unwrap_or(row.id.as_ref())
        ));
    };

    let notice_key = AgentNoticeKey {
        machine_id: row.machine_id.clone(),
        agent: row.agent.clone(),
        session: row.id.clone(),
        question: Some(question.id),
        machine_name: row.machine_name.clone(),
    };
    outbox::answer(app, fleet, window.label(), &notice_key, answer.to_owned()).await?;

    Ok(format!(
        "Answered \"{}\" on {}.",
        row.title.as_deref().unwrap_or(row.id.as_ref()),
        row.machine_name
    ))
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn is_active_status(status: &str) -> bool {
    matches!(status, "working" | "running" | "starting" | "asking")
}

fn project_for_session<'a>(
    row: &SessionRow,
    imported: &'a [ImportedProject],
) -> Option<&'a ImportedProject> {
    let mut best: Option<&ImportedProject> = None;
    for project in imported {
        if project.machine_id != row.machine_id {
            continue;
        }
        if path_under(&row.cwd, &project.folder)
            && best.is_none_or(|prev| project.folder.len() > prev.folder.len())
        {
            best = Some(project);
        }
    }
    best
}

fn path_under(cwd: &str, folder: &str) -> bool {
    let base = folder.trim_end_matches(['/', '\\']);
    cwd == folder
        || cwd == base
        || cwd
            .strip_prefix(base)
            .is_some_and(|rest| rest.starts_with('/') || rest.starts_with('\\'))
}

pub(crate) fn group_path(path: &str) -> Option<String> {
    let normalized = path.trim().replace('\\', "/");
    let rest = if normalized == "~" {
        ""
    } else if let Some(after) = normalized.strip_prefix("~/") {
        after
    } else {
        let unrooted = if normalized.len() >= 2 && normalized.as_bytes()[1] == b':' {
            &normalized[2..]
        } else {
            &normalized
        };
        let after_root = unrooted
            .strip_prefix("/home/")
            .or_else(|| unrooted.strip_prefix("/Users/"))?;
        let (_, tail) = after_root.split_once('/')?;
        tail
    };
    let trimmed = rest.trim_end_matches('/');
    let stripped = trimmed
        .strip_prefix("Projects/")
        .or_else(|| trimmed.strip_prefix("projects/"))
        .unwrap_or(trimmed);
    if stripped.is_empty() {
        None
    } else {
        Some(stripped.to_owned())
    }
}

fn group_for_folder<'a>(folder: &str, groups: &'a [ProjectGroup]) -> Option<&'a str> {
    let rel = group_path(folder)?.to_lowercase();
    let mut best: Option<(&str, usize)> = None;
    for group in groups {
        for path in &group.paths {
            let prefix = path.trim_end_matches('/').to_lowercase();
            let hit = rel == prefix
                || rel
                    .strip_prefix(&prefix)
                    .is_some_and(|rest| rest.starts_with('/'));
            if hit && best.is_none_or(|(_, len)| prefix.len() > len) {
                best = Some((group.name.as_str(), prefix.len()));
            }
        }
    }
    best.map(|(name, _)| name)
}

fn resolve_project(entries: &[ProjectEntry], query: &str) -> std::result::Result<String, String> {
    let needle = query.to_lowercase();
    if let Some(exact) = entries.iter().find(|entry| {
        entry.name.eq_ignore_ascii_case(query)
            || entry
                .display_name
                .as_deref()
                .is_some_and(|d| d.eq_ignore_ascii_case(query))
    }) {
        return Ok(exact.name.clone());
    }

    let matches: Vec<&ProjectEntry> = entries
        .iter()
        .filter(|entry| {
            entry.name.to_lowercase().contains(&needle)
                || entry
                    .display_name
                    .as_deref()
                    .is_some_and(|d| d.to_lowercase().contains(&needle))
        })
        .collect();

    match matches.as_slice() {
        [] => Err(format!("No project matching \"{query}\".")),
        [only] => Ok(only.name.clone()),
        many => {
            let names: Vec<&str> = many.iter().take(5).map(|e| e.name.as_str()).collect();
            Err(format!(
                "Multiple projects match \"{query}\": {}. Name the exact one.",
                names.join(", ")
            ))
        }
    }
}

pub(crate) fn resolve_session<'a>(
    sessions: &'a [SessionRow],
    target: &str,
    machine_filter: Option<&str>,
) -> std::result::Result<&'a SessionRow, String> {
    let machine = machine_filter.map(str::to_lowercase);
    let pool: Vec<&SessionRow> = sessions
        .iter()
        .filter(|row| {
            machine.as_ref().is_none_or(|m| {
                row.machine_name.to_lowercase().contains(m)
                    || row.machine_id.to_lowercase().contains(m)
            })
        })
        .collect();

    let trimmed = target.trim();
    let (id_part, _) = trimmed.split_once('@').unwrap_or((trimmed, ""));
    if let Some(exact) = pool
        .iter()
        .find(|row| row.id.as_ref() == trimmed || row.id.as_ref() == id_part)
    {
        return Ok(exact);
    }

    let needle = trimmed.to_lowercase();
    let matches: Vec<&SessionRow> = pool
        .into_iter()
        .filter(|row| {
            row.title
                .as_deref()
                .is_some_and(|t| t.to_lowercase().contains(&needle))
                || row.id.as_ref().to_lowercase().contains(&needle)
        })
        .collect();

    match matches.as_slice() {
        [] => Err(format!("No open session matching \"{trimmed}\".")),
        [only] => Ok(only),
        many => {
            let names: Vec<String> = many
                .iter()
                .take(5)
                .map(|row| {
                    format!(
                        "\"{}\" [{}] on {}",
                        row.title.as_deref().unwrap_or("(untitled)"),
                        row.id,
                        row.machine_name
                    )
                })
                .collect();
            Err(format!(
                "Multiple sessions match \"{trimmed}\": {}. Pass the session id.",
                names.join("; ")
            ))
        }
    }
}

fn format_entry(entry: &AgentEntry) -> Option<String> {
    match entry.kind {
        AgentEntryKind::User {} => {
            let text = own_words(&entry.text);
            let clean = collapse_space(&text);
            if clean.is_empty() {
                None
            } else {
                Some(format!("User: {}", cap_chars(&clean, MAX_ENTRY_CHARS)))
            }
        }
        AgentEntryKind::Agent {} => {
            let clean = collapse_space(&entry.text);
            if clean.is_empty() {
                None
            } else {
                Some(format!("Agent: {}", cap_chars(&clean, MAX_ENTRY_CHARS)))
            }
        }
        AgentEntryKind::Tool {} => {
            let first = entry.text.lines().next().unwrap_or("").trim();
            if first.is_empty() {
                None
            } else {
                Some(format!("Tool: {}", cap_chars(first, MAX_SNIPPET_CHARS)))
            }
        }
        AgentEntryKind::Question {} => {
            let clean = collapse_space(&entry.text);
            if clean.is_empty() {
                None
            } else {
                Some(format!("Question: {}", cap_chars(&clean, MAX_ENTRY_CHARS)))
            }
        }
        AgentEntryKind::Thought { .. } | AgentEntryKind::Folded {} | AgentEntryKind::Other {} => {
            None
        }
    }
}

pub(crate) fn strip_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    collapse_space(
        &out.replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#39;", "'"),
    )
}

fn collapse_space(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn cap_chars(text: &str, max: usize) -> String {
    let mut chars = text.chars();
    let kept: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        format!("{kept}...")
    } else {
        kept
    }
}
