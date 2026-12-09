//! The API keys a node's coding agents are signed in with, offered to a desktop so every
//! machine has them. pi and OpenCode keep them in an `auth.json`; only literal keys are
//! offered, never a `!command`, a `${ENV}` template or an OAuth sign-in. A key is never logged,
//! only the provider's name.

use crate::{
    events::paths::Paths,
    logs::{
        found::{opencode, pi},
        spend::billing::read,
    },
    membership::credentials,
    peer_stream::{forward, online_desktops},
    tools::ProjectTools,
};
use beep_mesh::{Key, Mesh};
use beep_proto::{
    ApiKey, SecretText, SessionId,
    node::tools::{FoundKey, ImportKeysArgs, Reply, Request, Tool},
};
use iroh::EndpointId;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::{sync::Notify, task::spawn_blocking};

/// Keys that are left to the user to paste under Settings > Credentials. Either one changes
/// how a coding agent signs in: Claude Code run in any Beep terminal would bill the API
/// instead of the subscription, which is the silent sign-in change OAuth entries are kept out
/// of for.
const NOT_IMPORTED: [ApiKey; 2] = [ApiKey::Anthropic, ApiKey::OpenAi];

/// A provider's id in pi's and OpenCode's `auth.json`, and its key here. Kimi Code is left out:
/// pi reads `KIMI_API_KEY` where Beep sets `KIMI_CODE_API_KEY`.
const PROVIDERS: &[(&str, ApiKey)] = &[
    ("openrouter", ApiKey::OpenRouter),
    ("anthropic", ApiKey::Anthropic),
    ("openai", ApiKey::OpenAi),
    ("google", ApiKey::Gemini),
    ("mistral", ApiKey::Mistral),
    ("zai", ApiKey::Zai),
    ("moonshotai", ApiKey::Moonshot),
];

/// One entry of an `auth.json`.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Entry {
    #[serde(rename = "type")]
    kind: String,
    key: String,
}

/// Offers the keys the mesh lacks to a desktop now, and whenever the mesh or an `auth.json`
/// changes, until the mesh stops. `project_tools` is set on a desktop's own node, which asks
/// its desktop directly; any other node asks the first desktop online.
pub(crate) async fn follow(mesh: Mesh, project_tools: Option<Arc<dyn ProjectTools>>) {
    let changed = Arc::new(Notify::new());
    let files = auth_files().into_iter().map(|(path, _)| path).collect();
    let _watch = match Paths::new("auth-keys", {
        let changed = changed.clone();
        move |_| changed.notify_one()
    }) {
        Ok(watch) => match watch.replace(files).await {
            Ok(()) => Some(watch),
            Err(e) => {
                log::debug!("sign-in files are not watched: {e:#}");
                None
            }
        },
        Err(e) => {
            log::debug!("sign-in files are not watched: {e:#}");
            None
        }
    };
    let mut updates = mesh.updates();
    // What was offered and kept, so a mesh change does not send it again.
    let mut offered: HashSet<String> = HashSet::new();
    // How the mesh stood when an offer failed: it is tried again when that changes.
    let mut failed: Option<Standing> = None;

    loop {
        let standing = standing(&mesh);

        if failed.as_ref() != Some(&standing) {
            failed = match offer(&mesh, project_tools.as_ref(), &mut offered).await {
                Offered::Failed => Some(standing),
                Offered::Done => None,
            };
        }

        tokio::select! {
            changed = updates.changed() => if changed.is_err() {
                return;
            },
            () = changed.notified() => failed = None,
        }
    }
}

/// What an offer depends on in the mesh: the desktops online and the credential records.
#[derive(PartialEq, Eq)]
struct Standing {
    desktops: Vec<EndpointId>,
    records: Vec<Key>,
}

fn standing(mesh: &Mesh) -> Standing {
    let records = mesh
        .scan("credential/")
        .into_iter()
        .chain(mesh.scan("credential-skip/"))
        .map(|(key, _)| key)
        .collect();

    Standing {
        desktops: online_desktops(mesh).into_iter().map(|d| d.id).collect(),
        records,
    }
}

enum Offered {
    Done,
    /// No desktop took the keys.
    Failed,
}

async fn offer(
    mesh: &Mesh,
    project_tools: Option<&Arc<dyn ProjectTools>>,
    offered: &mut HashSet<String>,
) -> Offered {
    let Ok(found) = spawn_blocking(found).await else {
        return Offered::Done;
    };
    let keys = unsaved(mesh, found, offered);

    if keys.is_empty() {
        return Offered::Done;
    }

    let fingerprints: Vec<String> = keys.iter().map(|key| key.secret.fingerprint()).collect();
    let providers: Vec<String> = keys.iter().map(|key| key.provider.to_string()).collect();
    let Ok(args) = serde_json::to_string(&ImportKeysArgs { keys }) else {
        return Offered::Done;
    };
    let reply = match project_tools {
        Some(projects) => projects.import_keys(args).await,
        None => {
            let request = Request {
                session: SessionId::default(),
                tool: Tool::ImportKeys,
                args,
                approved: Default::default(),
            };
            forward(mesh, &request).await
        }
    };

    match reply {
        Reply::Done {
            text,
            failed: false,
        } => {
            log::info!("offered the {} keys: {text}", providers.join(", "));
            offered.extend(fingerprints);

            Offered::Done
        }
        Reply::Done { text, .. } => {
            log::info!(
                "the {} keys wait for a desktop: {text}",
                providers.join(", ")
            );

            Offered::Failed
        }
        _ => Offered::Failed,
    }
}

/// The keys in `found` the mesh has none of for their provider, that were not removed and that
/// were not offered before, one per provider.
fn unsaved(mesh: &Mesh, found: Vec<FoundKey>, offered: &HashSet<String>) -> Vec<FoundKey> {
    let held = credentials(mesh).env;
    let mut providers = HashSet::new();

    found
        .into_iter()
        .filter(|key| !held.iter().any(|var| var.name == key.provider.env_var()))
        .filter(|key| {
            let fingerprint = key.secret.fingerprint();

            !offered.contains(&fingerprint) && mesh.get(&Key::CredentialSkip(fingerprint)).is_none()
        })
        .filter(|key| providers.insert(key.provider))
        .collect()
}

/// pi's and OpenCode's `auth.json`, by agent.
fn auth_files() -> Vec<(PathBuf, &'static str)> {
    let pi = pi::agent_dir().map(|dir| (dir.join("auth.json"), "pi"));
    let opencode = opencode::configured().map(|root| (opencode::auth_file_in(&root), "opencode"));

    pi.into_iter().chain(opencode).collect()
}

/// The keys of both agents, pi's first.
fn found() -> Vec<FoundKey> {
    auth_files()
        .iter()
        .flat_map(|(path, agent)| keys_in(path, agent))
        .collect()
}

/// The literal API keys in the `auth.json` at `path`, held by `agent`.
fn keys_in(path: &Path, agent: &str) -> Vec<FoundKey> {
    read::<BTreeMap<String, Entry>>(path)
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, entry)| matches!(entry.kind.as_str(), "api_key" | "api"))
        .filter(|(_, entry)| literal(&entry.key))
        .filter_map(|(id, entry)| {
            let provider = PROVIDERS
                .iter()
                .find(|(name, _)| *name == id)
                .map(|(_, provider)| *provider)
                .filter(|provider| !NOT_IMPORTED.contains(provider))?;

            Some(FoundKey {
                provider,
                secret: SecretText::new(entry.key.trim()),
                agent: agent.to_owned(),
            })
        })
        .collect()
}

/// Whether `key` is the key itself and one the desktop takes: pi also reads `!command`,
/// `${NAME}` and `$NAME` as references.
fn literal(key: &str) -> bool {
    !key.trim().starts_with('!') && !key.contains('$') && SecretText::new(key).token().is_some()
}

#[cfg(test)]
#[path = "../tests/upkeep_shared_keys.rs"]
mod tests;
