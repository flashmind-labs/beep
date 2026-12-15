//! `routine`: an agent schedules prompts for its own chat, lists them and
//! cancels them. They run on the caller's own node (`agents::routines`).

use super::Node;
use crate::agents::reply::{fail, json_of, ok, parse};
use crate::agents::routines::{MAX_PROMPT, Routine, Schedule, Target};
use beep_proto::node::tools::{Reply, Request};
use beep_proto::{ModelId, RoutineId, watched};
use chrono::Local;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Action {
    Create,
    List,
    Cancel,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RoutineArgs {
    action: Action,
    prompt: Option<String>,
    every: Option<String>,
    cron: Option<String>,
    at: Option<String>,
    #[serde(default)]
    once: bool,
    subagent: Option<bool>,
    harness: Option<String>,
    model: Option<String>,
    id: Option<String>,
}

/// Answers `routine` for the session that called it.
pub(super) async fn call(node: &Node, request: &Request) -> Reply {
    run(node, request).unwrap_or_else(fail)
}

fn trimmed(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn run(node: &Node, request: &Request) -> Result<Reply, String> {
    let args: RoutineArgs = parse(&request.args)?;
    let agents = &node.agents;
    let (caller, _) = agents
        .family
        .caller(&request.session)
        .ok_or("This session is not one this node runs.")?;

    if caller.reviewer {
        return Err("A reviewer has no routines.".to_owned());
    }
    if args.action == Action::Create && caller.info().parent.is_some() {
        return Err("A subagent has no routines of its own.".to_owned());
    }
    // Routines are kept by the agent's own id, which survives a restart.
    if watched::read(&caller.live, |live| live.agent_session.is_none()) {
        return Err("The agent has not named its session yet; try again shortly.".to_owned());
    }
    let session = caller.link_name();

    match args.action {
        Action::Create => {
            let prompt = args.prompt.as_deref().map(str::trim).unwrap_or_default();

            if prompt.is_empty() || prompt.chars().count() > MAX_PROMPT {
                return Err(format!("Give a prompt of 1 to {MAX_PROMPT} characters."));
            }
            let subagent = args.subagent.unwrap_or(true);
            let harness = trimmed(args.harness.as_deref());
            let model = trimmed(args.model.as_deref());

            if !subagent && (harness.is_some() || model.is_some()) {
                return Err("harness and model apply only to subagent routines.".to_owned());
            }
            if let Some(harness) = &harness {
                agents.catalog.kind_or_refusal(harness)?;
            }
            if let Some(model) = &model
                && !beep_proto::node::agent::valid_model(model)
            {
                return Err(format!("{model:?} is not a model name."));
            }
            let target = if subagent {
                Target::Subagent {
                    harness: harness.filter(|harness| harness != &caller.agent),
                    model: model.map(ModelId::new),
                }
            } else {
                Target::InChat
            };
            let now = Local::now();
            let schedule = Schedule::parse(
                args.every.as_deref(),
                args.cron.as_deref(),
                args.at.as_deref(),
                args.once,
                now,
            )?;
            agents.routines.create(Routine::new(
                session.clone(),
                caller.agent.clone(),
                caller.info().cwd,
                prompt.to_owned(),
                schedule,
                target,
                now,
            ))?;
        }
        Action::Cancel => {
            let id = RoutineId::new(args.id.as_deref().unwrap_or_default().trim());

            if !agents.routines.cancel(&session, &id) {
                return Err(format!("You have no routine {id}."));
            }

            return Ok(ok("Cancelled."));
        }
        Action::List => {}
    }

    let routines: Vec<_> = agents
        .routines
        .of(&session)
        .iter()
        .map(|routine| {
            let mut row = json!({
                "id": routine.id,
                "schedule": routine.schedule.to_string(),
                "prompt": routine.prompt,
                "subagent": routine.subagent,
                "next": routine.due_at,
                "next_local": routine.next_local(),
            });
            if let Some(harness) = &routine.harness {
                row["harness"] = json!(harness);
            }
            if let Some(model) = &routine.model {
                row["model"] = json!(model);
            }
            row
        })
        .collect();

    Ok(json_of(&json!({ "routines": routines })))
}

#[cfg(test)]
#[path = "../tests/tools_routine.rs"]
mod tests;
