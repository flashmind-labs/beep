//! Desktop-backed project management (`Tool::Projects`) and user settings (`beep_settings`)
//! for a paired companion.

use crate::error::{CompanionError, Result};
use crate::types::{CloneProjectArgs, CreateProjectArgs, slug_name};
use anyhow::Context;
use beep_mesh::{DeviceKind, Mesh, PeerClient};
use beep_proto::{
    SessionId,
    node::tools::{self, Approved, Reply as ToolReply, Request as ToolRequest, Tool},
    settings::Settings,
};
use iroh::EndpointId;
use serde_json::{Map, Value, json};
use std::time::Duration;
use tokio::time::timeout;

const DESKTOP_WAIT: Duration = Duration::from_secs(5);
const PROJECT_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const SETTINGS_TIMEOUT: Duration = Duration::from_secs(30);
const NO_DESKTOP: &str =
    "No Beep desktop is online. Open Beep on a desktop to manage projects or write settings.";

/// How a desktop refuses a project action it does not let companions run, which is how one from
/// before the action answers it.
const ACTION_REFUSED: &str = "Companions do not have mesh-admin";

#[derive(Clone)]
struct DesktopPeer {
    id: EndpointId,
    name: String,
}

fn online_desktops(mesh: &Mesh) -> Vec<DesktopPeer> {
    let mut desktops: Vec<DesktopPeer> = mesh
        .devices()
        .into_iter()
        .filter(|status| {
            status.device.kind == DeviceKind::Desktop
                && status.online
                && !mesh.is_observer(status.device.id)
        })
        .map(|status| DesktopPeer {
            id: status.device.id,
            name: status.device.name,
        })
        .collect();
    desktops.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
    desktops
}

async fn wait_online_desktops(mesh: &Mesh) -> Result<Vec<DesktopPeer>> {
    let current = online_desktops(mesh);
    if !current.is_empty() {
        return Ok(current);
    }

    let mut updates = mesh.updates();
    let waited = timeout(DESKTOP_WAIT, async {
        loop {
            let found = online_desktops(mesh);
            if !found.is_empty() {
                return Some(found);
            }
            if updates.changed().await.is_err() {
                return None;
            }
        }
    })
    .await
    .ok()
    .flatten();

    waited.ok_or_else(|| CompanionError::NodeRefused(NO_DESKTOP.to_owned()))
}

fn matches_desktop(peer: &DesktopPeer, wanted: &str) -> bool {
    let trimmed = wanted.trim();
    if peer.name.eq_ignore_ascii_case(trimmed) || peer.id.to_string() == trimmed {
        return true;
    }
    let slug = slug_name(trimmed);
    !slug.is_empty() && slug_name(&peer.name) == slug
}

async fn call_desktop_projects(mesh: &Mesh, payload: Value) -> Result<Value> {
    let desktops = wait_online_desktops(mesh).await?;
    let desktop = &desktops[0];
    let client = PeerClient::over(mesh.clone(), desktop.id);
    let request = ToolRequest {
        session: SessionId::from("companion"),
        tool: Tool::Projects,
        args: payload.to_string(),
        approved: Approved::No,
    };
    let reply: ToolReply = client
        .call_within(PROJECT_TIMEOUT, tools::PROTOCOL, &request)
        .await?;

    match reply {
        ToolReply::Done {
            text,
            failed: false,
        } => serde_json::from_str(&text)
            .with_context(|| format!("invalid JSON returned by desktop {}", desktop.name))
            .map_err(CompanionError::Other),
        ToolReply::Done { text, .. } if text.starts_with(ACTION_REFUSED) => {
            Err(CompanionError::NodeRefused(format!(
                "Beep on {} is too old for this. Update it, then call again.",
                desktop.name
            )))
        }
        ToolReply::Done { text, failed: true } => Err(CompanionError::NodeRefused(text)),
        other => Err(CompanionError::Other(anyhow::anyhow!(
            "unexpected desktop project reply: {other:?}"
        ))),
    }
}

pub(crate) async fn projects_hosts(mesh: &Mesh) -> Result<Value> {
    call_desktop_projects(mesh, json!({ "action": "hosts" })).await
}

/// Refuses a call that names no machine: Beep Desktop would pick one unseen.
fn named_machines(machines: &[String]) -> Result<()> {
    if machines.iter().all(|machine| machine.trim().is_empty()) {
        return Err(CompanionError::InvalidArgument(
            "give at least one of the machines list_machines shows".into(),
        ));
    }

    Ok(())
}

pub(crate) async fn projects_create(mesh: &Mesh, args: CreateProjectArgs) -> Result<Value> {
    if args.name.trim().is_empty() {
        return Err(CompanionError::InvalidArgument(
            "project name must not be empty".into(),
        ));
    }
    named_machines(&args.machines)?;
    let mut payload = json!({
        "action": "create",
        "name": args.name.trim(),
        "machines": args.machines,
    });
    if let Some(folder) = args.folder.filter(|f| !f.trim().is_empty()) {
        payload["folder"] = json!(folder);
    }
    if let Some(repo) = args.repository {
        if repo.host.trim().is_empty() || repo.owner.trim().is_empty() {
            return Err(CompanionError::InvalidArgument(
                "repository host and owner must not be empty".into(),
            ));
        }
        let mut repo_json = json!({
            "host": repo.host.trim(),
            "owner": repo.owner.trim(),
        });
        if let Some(private) = repo.private {
            repo_json["private"] = json!(private);
        }
        payload["repository"] = repo_json;
    }
    call_desktop_projects(mesh, payload).await
}

pub(crate) async fn projects_clone(mesh: &Mesh, args: CloneProjectArgs) -> Result<Value> {
    if args.url.trim().is_empty() {
        return Err(CompanionError::InvalidArgument(
            "repository url must not be empty".into(),
        ));
    }
    named_machines(&args.machines)?;
    let mut payload = json!({
        "action": "clone",
        "url": args.url.trim(),
        "machines": args.machines,
    });
    if let Some(name) = args.name.filter(|n| !n.trim().is_empty()) {
        payload["name"] = json!(name);
    }
    if let Some(folder) = args.folder.filter(|f| !f.trim().is_empty()) {
        payload["folder"] = json!(folder);
    }
    call_desktop_projects(mesh, payload).await
}

pub(crate) async fn projects_found(mesh: &Mesh, machines: Vec<String>) -> Result<Value> {
    call_desktop_projects(
        mesh,
        json!({
            "action": "found",
            "machines": machines,
        }),
    )
    .await
}

pub(crate) async fn projects_import(
    mesh: &Mesh,
    projects: Vec<String>,
    machines: Vec<String>,
) -> Result<Value> {
    let cleaned: Vec<String> = projects
        .into_iter()
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty())
        .collect();
    if cleaned.is_empty() {
        return Err(CompanionError::InvalidArgument(
            "give at least one project name to import".into(),
        ));
    }
    named_machines(&machines)?;
    call_desktop_projects(
        mesh,
        json!({
            "action": "import",
            "projects": cleaned,
            "machines": machines,
        }),
    )
    .await
}

pub(crate) async fn projects_remove(mesh: &Mesh, project: &str) -> Result<Value> {
    let project = project.trim();
    if project.is_empty() {
        return Err(CompanionError::InvalidArgument(
            "project name must not be empty".into(),
        ));
    }
    call_desktop_projects(mesh, json!({ "action": "remove", "project": project })).await
}

fn general_prefix(prefix: &str) -> String {
    let Some(rest) = prefix.strip_prefix("harness.") else {
        return prefix.to_owned();
    };
    match rest.split_once('.') {
        Some((_, field)) => format!("harness.<agent>.{field}"),
        None => "harness.".to_owned(),
    }
}

pub(crate) fn settings_get(mesh: &Mesh, key: Option<&str>) -> Result<Value> {
    let settings = beep_mesh::values::settings(mesh);
    let prefix = key.map(str::trim).unwrap_or_default();
    let mut shown = settings.get();

    if let Some(map) = shown.as_object_mut() {
        map.retain(|name, _| name.starts_with(prefix));
    }

    let general = general_prefix(prefix);
    let keys: Map<String, Value> = Settings::keys()
        .into_iter()
        .filter(|(name, _)| name.starts_with(prefix) || name.starts_with(&general))
        .map(|(name, values)| (name, Value::from(values)))
        .collect();

    if keys.is_empty() && shown.as_object().is_some_and(Map::is_empty) {
        return Err(CompanionError::InvalidArgument(format!(
            "No setting starts with {prefix:?}."
        )));
    }

    Ok(json!({
        "settings": shown,
        "keys": keys,
        "note": "theme, theme.system, layout.project and layout.pane belong to each desktop: set them, not read. \
                 Environment values are write-only.",
    }))
}

pub(crate) async fn settings_set(
    mesh: &Mesh,
    key: &str,
    value: Value,
    desktop: Option<&str>,
) -> Result<String> {
    let key = key.trim();
    if key.is_empty() {
        return Err(CompanionError::InvalidArgument(
            "setting key must not be empty".into(),
        ));
    }

    let current = beep_mesh::values::settings(mesh);
    let mut next = current.clone();
    next.set(key, value.clone())
        .map_err(CompanionError::InvalidArgument)?;

    let mut payload = json!({
        "key": key,
        "value": value,
    });
    if let Some(before) = current.get().get(key) {
        payload["before"] = before.clone();
    }

    let desktops = wait_online_desktops(mesh).await?;
    let targets: Vec<DesktopPeer> = match desktop.map(str::trim).filter(|d| !d.is_empty()) {
        Some(wanted) => {
            let found = desktops
                .into_iter()
                .find(|peer| matches_desktop(peer, wanted))
                .ok_or_else(|| CompanionError::MachineNotFound(wanted.to_owned()))?;
            vec![found]
        }
        None if Settings::is_local(key) => vec![desktops[0].clone()],
        None => desktops,
    };

    let request = ToolRequest {
        session: SessionId::from("companion"),
        tool: Tool::BeepSettings,
        args: payload.to_string(),
        approved: Approved::Once,
    };

    let mut errors = Vec::new();
    for peer in targets {
        let client = PeerClient::over(mesh.clone(), peer.id);
        match client
            .call_within::<_, ToolReply>(SETTINGS_TIMEOUT, tools::PROTOCOL, &request)
            .await
        {
            Ok(ToolReply::Done {
                text,
                failed: false,
            }) => return Ok(text),
            Ok(ToolReply::Done { text, failed: true }) => {
                return Err(CompanionError::NodeRefused(text));
            }
            Ok(other) => errors.push(format!("{}: unexpected reply {other:?}", peer.name)),
            Err(err) => errors.push(format!("{}: {err:#}", peer.name)),
        }
    }

    Err(CompanionError::NodeRefused(format!(
        "Could not reach a desktop to write the setting: {}",
        errors.join("; ")
    )))
}
