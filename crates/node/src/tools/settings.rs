//! `beep_settings`: an agent reads the user's settings, and sets one once the user approves.
//! Nodes read the settings from their replica of the mesh. Only a desktop writes the mesh, so a
//! set is asked of the user here, then sent to a desktop as `Tool::BeepSettings` with the
//! approval in the request. A key a desktop keeps for itself (theme, layout) goes to the desktop
//! the user picks in the question.

use super::{Node, ProjectTools, server::ASK_LIMIT};
use crate::{
    agents::{
        Answered, Asking, AskingKind,
        reply::{fail, json_of, ok, parse},
    },
    peer_stream::{CallFailed, Desktop, from_desktop, online_desktops, over_the_mesh, too_old},
};
use beep_mesh::Mesh;
use beep_proto::{
    SessionId,
    node::{
        agent::{AnswerOption, OptionKind},
        tools::{Approved, Reply, Request, Tool},
    },
    settings::Settings,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::time::timeout;

const NO_DESKTOP: &str = "No Beep desktop is online. A phone can approve, but only a desktop \
    writes settings. Open Beep on a desktop and ask again.";
/// The longest value shown in the question.
const SHOWN: usize = 400;
const APPLY: &str = "apply";
const DECLINE: &str = "decline";

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Get,
    Set,
}

#[derive(Deserialize)]
struct Args {
    action: Action,
    key: Option<String>,
}

/// The reply for a call from a session on this node.
pub(super) async fn call(node: &Node, request: &Request) -> Reply {
    run(node, request).await.unwrap_or_else(fail)
}

async fn run(node: &Node, request: &Request) -> Result<Reply, String> {
    let args: Args = parse(&request.args)?;
    let mesh = node
        .mesh
        .get()
        .ok_or("This machine is not in a mesh, so it has no settings to read or change.")?;
    let settings = beep_mesh::values::settings(&mesh);

    match args.action {
        Action::Get => get(&settings, args.key.as_deref()),
        Action::Set => {
            // A missing value is a mistake; `null` is Beep's default.
            let value = parse::<Value>(&request.args)?
                .get("value")
                .cloned()
                .ok_or("Give a `value`, or null for Beep's default.")?;
            let key = args.key.ok_or("Give the `key` to set.")?;

            set(node, &mesh, &request.session, &settings, key, value).await
        }
    }
}

/// The settings whose key starts with `key`, or all of them, with what each key takes.
fn get(settings: &Settings, key: Option<&str>) -> Result<Reply, String> {
    let prefix = key.unwrap_or_default();
    let mut shown = settings.get();

    if let Some(map) = shown.as_object_mut() {
        map.retain(|name, _| name.starts_with(prefix));
    }

    // `keys` names an agent `<agent>`, and `harness.claude.` means that.
    let general = general(prefix);
    let keys: serde_json::Map<String, Value> = Settings::keys()
        .into_iter()
        .filter(|(name, _)| name.starts_with(prefix) || name.starts_with(&general))
        .map(|(name, values)| (name, Value::from(values)))
        .collect();

    // The desktop's own keys have a description and no value.
    if keys.is_empty() && shown.as_object().is_some_and(|map| map.is_empty()) {
        return Err(format!("No setting starts with {prefix:?}."));
    }

    Ok(json_of(&json!({
        "settings": shown,
        "keys": keys,
        "note": "theme, theme.system, layout.project and layout.pane belong to each desktop: set them, not read. \
                 Environment values are write-only.",
    })))
}

/// What a desktop is sent. `before` is the value the user was shown, `null` included: the desktop
/// refuses the change if the setting differs by then. A key with no value to show (a desktop's
/// own, an environment variable) has none.
fn args_for(settings: &Settings, key: &str, value: Value) -> Value {
    let mut args = json!({ "key": key, "value": value });

    if let Some(before) = settings.get().get(key) {
        args["before"] = before.clone();
    }

    args
}

/// `prefix` with the agent of a `harness.<agent>.` prefix written as `keys` writes it.
fn general(prefix: &str) -> String {
    let Some(rest) = prefix.strip_prefix("harness.") else {
        return prefix.to_owned();
    };

    match rest.split_once('.') {
        Some((_, field)) => format!("harness.<agent>.{field}"),
        // A part of an agent's name: every harness key could follow.
        None => "harness.".to_owned(),
    }
}

async fn set(
    node: &Node,
    mesh: &Mesh,
    session: &SessionId,
    settings: &Settings,
    key: String,
    value: Value,
) -> Result<Reply, String> {
    // Refuse what no desktop would accept before the user is asked.
    let mut next = settings.clone();
    next.set(&key, value.clone())?;

    let desktops = desktops(node, mesh);

    if desktops.is_empty() {
        return Err(NO_DESKTOP.to_owned());
    }

    let local = Settings::is_local(&key);
    let question = Asking {
        text: format!(
            "Change a Beep setting?\n{}",
            describe(&key, settings, &next, &value)
        ),
        detail: None,
        options: options(&desktops, local),
        kind: AskingKind::Approval,
    };
    let answered = timeout(ASK_LIMIT, node.agents.sessions.ask(session, question))
        .await
        .map_err(|_| "The user did not answer within an hour.".to_owned())?
        .map_err(|e| format!("No answer: {e:#}"))?;
    let picked = match answered {
        Answered::Picked(option) if option.kind == OptionKind::AllowOnce => option.id,
        Answered::Picked(_) => return Ok(ok("The user declined. Nothing changed.")),
        Answered::Said(text) => {
            return Ok(ok(format!("Not applied. The user answered: {text}")));
        }
    };
    let args = args_for(settings, &key, value);
    let sent = Request {
        session: session.clone(),
        tool: Tool::BeepSettings,
        args: args.to_string(),
        approved: Approved::Once,
    };
    // The user may have taken a while: ask who is online now.
    let desktops = self::desktops(node, mesh);
    let order: Vec<&Desktop> = if local {
        let chosen = desktops
            .iter()
            .find(|desktop| desktop.id.to_string() == picked);

        vec![chosen.ok_or("The desktop you picked went offline. Nothing changed.")?]
    } else {
        desktops.iter().collect()
    };

    if order.is_empty() {
        return Err(NO_DESKTOP.to_owned());
    }

    Ok(deliver(node, mesh, &order, &sent).await)
}

/// The desktops that can write: those online, and this one when the node serves a desktop.
fn desktops(node: &Node, mesh: &Mesh) -> Vec<Desktop> {
    let mut desktops = online_desktops(mesh);
    let me = mesh.me();

    if node.project_tools.is_some() && !desktops.iter().any(|desktop| desktop.id == me) {
        desktops.push(Desktop {
            id: me,
            name: "this desktop".to_owned(),
        });
    }

    // This desktop answers without a hop, so it goes first.
    desktops.sort_by_key(|desktop| desktop.id != me);

    desktops
}

fn options(desktops: &[Desktop], local: bool) -> Vec<AnswerOption> {
    let apply = |id: String, name: String| AnswerOption {
        id,
        name,
        kind: OptionKind::AllowOnce,
    };
    let mut options: Vec<AnswerOption> = match local {
        true => desktops
            .iter()
            .map(|desktop| apply(desktop.id.to_string(), format!("Apply on {}", desktop.name)))
            .collect(),
        false => vec![apply(APPLY.to_owned(), "Apply".to_owned())],
    };
    options.push(AnswerOption {
        id: DECLINE.to_owned(),
        name: "Don't".to_owned(),
        kind: OptionKind::RejectOnce,
    });

    options
}

/// What the question says changes. An environment value is never shown.
fn describe(key: &str, before: &Settings, after: &Settings, value: &Value) -> String {
    if let Some((_, field)) = beep_proto::settings::harness_key(key)
        && let Some(name) = field.strip_prefix("env.")
    {
        return match value {
            Value::Null => format!("Remove {name} from {key}."),
            _ => format!("Set {name} in {key} to a new value (hidden)."),
        };
    }

    if Settings::is_local(key) {
        return format!("{key}: set to {}", shown(value));
    }

    let (before, after) = (before.get(), after.get());

    format!("{key}: {} -> {}", shown(&before[key]), shown(&after[key]))
}

fn shown(value: &Value) -> String {
    let text = value.to_string();

    match text.char_indices().nth(SHOWN) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text,
    }
}

/// Sends `request` to the first desktop in `order` that is reached. A desktop that cannot be
/// reached, or is too old to know the tool, has run nothing, so the next one is tried.
async fn deliver(node: &Node, mesh: &Mesh, order: &[&Desktop], request: &Request) -> Reply {
    let mut unreached = Vec::new();

    for desktop in order {
        let replied = match &node.project_tools {
            Some(hook) if desktop.id == mesh.me() => Ok(hook.settings(request.args.clone()).await),
            _ => over_the_mesh(mesh, desktop.id, request).await,
        };

        match replied {
            Err(CallFailed::Unsent(e)) => unreached.push(format!("{}: {e:#}", desktop.name)),
            // It ran nothing, so another desktop may take it.
            Ok(reply) if too_old(&reply) => {
                let said = from_desktop(&desktop.name, Ok(reply));
                unreached.push(match said {
                    Reply::Done { text, .. } => text,
                    other => format!("{}: {other:?}", desktop.name),
                });
            }
            other => return from_desktop(&desktop.name, other),
        }
    }

    fail(format!(
        "Could not reach a desktop to write the setting. {}",
        unreached.join("; ")
    ))
}

/// This machine's own answer to a node's request, which only a desktop has. It refuses a node
/// that skipped the ask. A paired node is trusted as the user's machine, as `Tool::Projects` is:
/// the desktop takes its word that the user approved.
pub(crate) async fn answer(projects: Option<&Arc<dyn ProjectTools>>, request: &Request) -> Reply {
    if request.approved == Approved::No {
        return fail("A setting changes only after the user approves it.");
    }

    match projects {
        Some(projects) => projects.settings(request.args.clone()).await,
        None => fail("This machine does not write settings, only the Beep desktop does."),
    }
}

#[cfg(test)]
#[path = "../tests/tools_settings.rs"]
mod tests;
