//! Orders from local programs, such as scripts, launchers or a personal
//! assistant, on the node's control socket: everything a desktop does with
//! this machine's coding agents over the mesh, from listing and starting
//! sessions to answering their questions and reading what they said. Only
//! the node's user can open that socket, so an order carries no other
//! credential.
//!
//! One JSON object per line in, one JSON object back: `{"ok": ...}` or
//! `{"error": "..."}`. Sessions open and take orders through the same code
//! as the app's (`session_stream`), so a local order cannot do more than the
//! app could.

use super::{Agents, session_stream::open_session, session_stream::send_session};
use crate::process::spawn_env;
use beep_proto::node::agent::{CheckoutPlan, Effort, EntryKind, Request, SessionInfo, Status};
use beep_proto::{AccountName, AgentAccount, ModelId, SessionId, watched};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

/// What a local program asks for.
#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Order {
    /// This machine's sessions.
    List,
    /// The coding agents this machine can start (`claude`, `codex`...).
    Harnesses,
    /// The models `harness` offers, with their thinking levels.
    Models { harness: String },
    /// The named accounts of each agent, apart from its default one.
    Accounts,
    /// How much of each agent account's plan limits is used, read fresh
    /// when the last read is older than a few minutes.
    Plans,
    /// Sessions of `harness` started outside Beep, newest first.
    External {
        #[serde(default = "claude")]
        harness: String,
        #[serde(default)]
        limit: Option<u32>,
    },
    /// A new session on `prompt`, in `cwd` (default home).
    Start {
        harness: String,
        prompt: String,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<Effort>,
        #[serde(default)]
        title: Option<String>,
        /// A named account from Agent accounts; the default one when absent.
        #[serde(default)]
        account: Option<String>,
        /// A branch or worktree to make in `cwd`'s checkout first.
        #[serde(default)]
        checkout: Option<CheckoutPlan>,
        /// A session of this machine the new one carries on, likely on
        /// another harness: it reads that transcript before answering.
        #[serde(default)]
        continues: Option<String>,
        /// Answers once the first turn ends or the agent asks something,
        /// waiting at most this many seconds.
        #[serde(default)]
        wait: Option<u64>,
    },
    /// Takes over `session`, one of `harness`'s sessions started outside
    /// Beep (by the agent's own id, as `external` lists it), or goes on with
    /// one of this machine's that ended.
    Resume {
        harness: String,
        session: String,
        #[serde(default)]
        prompt: Option<String>,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        wait: Option<u64>,
    },
    /// `text` to a session, which reopens it when it ended. With `steer`, it
    /// reaches the running turn once its current tool call ends.
    Send {
        session: String,
        text: String,
        #[serde(default)]
        steer: bool,
        #[serde(default)]
        wait: Option<u64>,
    },
    /// Answers the session's open question: `reply` is one of its options,
    /// by id, number or name; anything else declines it and goes to the
    /// agent as the next prompt.
    Answer {
        session: String,
        question: u32,
        reply: String,
    },
    /// Stops the running turn; with `all`, also what the session started.
    Cancel {
        session: String,
        #[serde(default)]
        all: bool,
    },
    /// Switches the session's model or thinking level from its next turn.
    Configure {
        session: String,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<Effort>,
    },
    /// Switches the session to `mode`, one of the modes `status` lists.
    Mode { session: String, mode: String },
    /// One session's state and last message.
    Status { session: String },
    /// The last `last` entries of a session's transcript, also of one
    /// started outside Beep.
    Messages {
        session: String,
        #[serde(default)]
        last: Option<u32>,
        #[serde(default)]
        thoughts: bool,
    },
    /// Answers once the session is not working: its turn ended, it asks
    /// something or it ended, waiting at most `timeout` seconds.
    Wait {
        session: String,
        #[serde(default)]
        timeout: Option<u64>,
    },
    /// Ends a session.
    Stop { session: String },
}

fn claude() -> String {
    "claude".to_owned()
}

/// The longest last message an answer carries; the transcript holds the rest.
const LAST_MESSAGE: usize = 2_000;
/// Plan reads younger than this, in seconds, are answered as they are.
const PLANS_FRESH: u64 = 180;
/// How long `plans` waits for a fresh read.
const PLANS_WAIT: Duration = Duration::from_secs(30);
/// The longest any order waits for a session to settle.
const MAX_WAIT: u64 = 3_600;
/// Transcript entries `messages` reads by default.
const MESSAGES: u32 = 20;
/// External sessions `external` lists by default.
const EXTERNAL: u32 = 20;

impl Agents {
    /// Carries out `order` and says how it went.
    pub(crate) async fn control(&self, order: Order) -> Value {
        match self.carry_out(order).await {
            Ok(value) => json!({ "ok": value }),
            Err(error) => json!({ "error": error }),
        }
    }

    async fn carry_out(&self, order: Order) -> Result<Value, String> {
        match order {
            Order::List => {
                let sessions = self.listings.listed_with_places(false).await;
                Ok(Value::Array(sessions.iter().map(view).collect()))
            }
            Order::Harnesses => Ok(json!(
                self.catalog
                    .kinds()
                    .iter()
                    .map(|kind| kind.name.clone())
                    .collect::<Vec<_>>()
            )),
            Order::Models { harness } => {
                let models = self
                    .catalog
                    .models(&harness)
                    .await
                    .ok_or_else(|| format!("this machine has no agent {harness}"))?;
                serde_json::to_value(models).map_err(|e| e.to_string())
            }
            Order::Accounts => Ok(json!({
                "claude": names(spawn_env::accounts_of(AgentAccount::Claude)),
                "codex": names(spawn_env::accounts_of(AgentAccount::Codex)),
            })),
            Order::Plans => Ok(self.plans().await),
            Order::External { harness, limit } => {
                let sessions = self
                    .listings
                    .external_of(&harness, limit.unwrap_or(EXTERNAL), None)
                    .await
                    .map_err(|e| format!("{e:#}"))?;
                serde_json::to_value(sessions).map_err(|e| e.to_string())
            }
            Order::Start {
                harness,
                prompt,
                cwd,
                model,
                effort,
                title,
                account,
                checkout,
                continues,
                wait,
            } => {
                if prompt.trim().is_empty() {
                    return Err("the prompt is empty".to_owned());
                }
                let kind = self.catalog.kind_or_refusal(&harness)?;
                let account = account
                    .map(|name| name.parse::<AccountName>().map_err(|e| format!("{e}")))
                    .transpose()?;
                let start = Request::Start {
                    cwd,
                    prompt,
                    model,
                    effort,
                    checkout,
                    images: Vec::new(),
                    assistant: false,
                    fast: None,
                    continues: continues.map(Into::<SessionId>::into),
                };
                let session = open_session(self, &kind, start, account, title).await?;
                // The agent names the session once it is up; until then the
                // id is empty and nothing could follow it.
                let info = session.named_info().await?;

                self.answer_after(&info, 0, wait).await
            }
            Order::Resume {
                harness,
                session,
                prompt,
                model,
                wait,
            } => {
                let kind = self.catalog.kind_or_refusal(&harness)?;
                let resume = Request::Resume {
                    session: session.into(),
                    prompt,
                    model: model.map(ModelId::new),
                };
                let session = open_session(self, &kind, resume, None, None).await?;
                let info = session.named_info().await?;

                self.answer_after(&info, info.turns, wait).await
            }
            Order::Send {
                session,
                text,
                steer,
                wait,
            } => {
                let id = Into::<SessionId>::into(session);
                let agent = self.agent_of(&id)?;
                let turns = self.sessions.get(&id).map_or(0, |s| s.info().turns);
                let request = if steer {
                    Request::Steer {
                        text,
                        images: Vec::new(),
                    }
                } else {
                    Request::Prompt { text }
                };
                let info = send_session(self, &agent, &id, request).await?;

                self.answer_after(&info, turns, wait).await
            }
            Order::Answer {
                session,
                question,
                reply,
            } => {
                self.order(session, Request::Answer { question, reply })
                    .await
            }
            Order::Cancel { session, all } => {
                let request = if all {
                    Request::StopAll {}
                } else {
                    Request::Cancel {}
                };
                self.order(session, request).await
            }
            Order::Configure {
                session,
                model,
                effort,
            } => {
                if model.is_none() && effort.is_none() {
                    return Err("name a model or a thinking level".to_owned());
                }
                let request = Request::Configure {
                    model: model.map(ModelId::new),
                    effort,
                    fast: None,
                };
                self.order(session, request).await
            }
            Order::Mode { session, mode } => self.order(session, Request::SetMode { mode }).await,
            Order::Status { session } => {
                let id = Into::<SessionId>::into(session);
                self.sessions
                    .get(&id)
                    .map(|session| view(&session.info()))
                    .ok_or_else(|| format!("there is no session {id} on this machine"))
            }
            Order::Messages {
                session,
                last,
                thoughts,
            } => {
                let id = Into::<SessionId>::into(session);
                let (entries, earlier) = self
                    .transcripts
                    .read_transcript(&id, last.unwrap_or(MESSAGES), None)
                    .await
                    .map_err(|e| format!("{e:#}"))?
                    .ok_or_else(|| format!("there is no session {id} on this machine"))?;
                let entries = entries
                    .iter()
                    .filter(|entry| thoughts || entry.kind != EntryKind::Thought)
                    .map(|entry| {
                        json!({
                            "kind": AsRef::<str>::as_ref(&entry.kind),
                            "text": entry.text,
                            "tool": entry.tool,
                            "sent_at": entry.sent_at,
                        })
                    })
                    .collect::<Vec<_>>();
                Ok(json!({ "earlier": earlier, "entries": entries }))
            }
            Order::Wait { session, timeout } => {
                let id = Into::<SessionId>::into(session);
                let info = self
                    .sessions
                    .get(&id)
                    .map(|session| session.info())
                    .ok_or_else(|| format!("there is no session {id} on this machine"))?;

                self.answer_after(&info, 0, Some(timeout.unwrap_or(MAX_WAIT)))
                    .await
            }
            Order::Stop { session } => self.order(session, Request::Close {}).await,
        }
    }

    /// Hands `request` to the session `session`, the way the app's stream does.
    async fn order(&self, session: String, request: Request) -> Result<Value, String> {
        let id = Into::<SessionId>::into(session);
        let agent = self.agent_of(&id)?;
        let info = send_session(self, &agent, &id, request).await?;

        Ok(view(&info))
    }

    /// `info`'s session as it is, or with `wait`, once it settles after more
    /// than `turns` turns: it is not working, or it asks something, or it
    /// ended. Past `wait` seconds it answers as the session is then, with
    /// `"timed_out": true`.
    async fn answer_after(
        &self,
        info: &SessionInfo,
        turns: u32,
        wait: Option<u64>,
    ) -> Result<Value, String> {
        let Some(wait) = wait else {
            return Ok(view(info));
        };
        let session = self
            .sessions
            .get(&info.id)
            .ok_or_else(|| format!("session {} is no longer on this machine", info.id))?;
        let mut live = session.live.clone();
        let settled = |info: &SessionInfo| {
            info.question.is_some()
                || matches!(info.state.status, Status::Ended | Status::Asking)
                || (info.turns > turns
                    && !matches!(info.state.status, Status::Starting | Status::Working))
        };
        let waited = tokio::time::timeout(
            Duration::from_secs(wait.min(MAX_WAIT)),
            watched::wait_for(&mut live, |live| settled(&live.info)),
        )
        .await;
        let now = watched::read_and_update(&mut live, |live| live.info.clone());
        let mut answer = view(&now);
        if waited.is_err() {
            answer["timed_out"] = json!(true);
        }

        Ok(answer)
    }

    /// Each agent account's plan, read again first when it is stale.
    async fn plans(&self) -> Value {
        let mut plans = self.usage.hub.plans();
        let now = crate::logs::unix_now();
        let stale = watched::read_and_update(&mut plans, |current| {
            current.is_empty()
                || current
                    .values()
                    .any(|plan| now.saturating_sub(plan.at) > PLANS_FRESH)
        });
        if stale {
            self.usage.read_plans_soon();
            // A read ends within its own timeout; this waits for it, not longer.
            let _ = tokio::time::timeout(PLANS_WAIT, plans.changed()).await;
        }
        let current = watched::read(&plans, Clone::clone);

        Value::Array(
            current
                .into_values()
                .map(|plan| {
                    json!({
                        "agent": plan.agent.to_string(),
                        "account": plan.account.map(|account| account.to_string()),
                        "plan": plan.plan,
                        "at": plan.at,
                        "windows": plan.windows,
                        "credits": plan.credits,
                    })
                })
                .collect(),
        )
    }

    fn agent_of(&self, id: &SessionId) -> Result<String, String> {
        self.sessions
            .get(id)
            .map(|session| session.agent.clone())
            .ok_or_else(|| format!("there is no session {id} on this machine"))
    }
}

fn names(accounts: Vec<AccountName>) -> Vec<String> {
    accounts.iter().map(ToString::to_string).collect()
}

/// What a local program needs of a session, by name.
fn view(info: &SessionInfo) -> Value {
    let mut last: String = info.last_message.chars().take(LAST_MESSAGE).collect();
    if last.len() < info.last_message.len() {
        last.push('…');
    }

    json!({
        "id": info.id.to_string(),
        "agent": info.agent,
        "cwd": info.cwd,
        "title": info.title,
        "status": info.state.status.to_string(),
        "doing": info.state.summary,
        "error": info.state.error,
        "question": info.question.as_ref().map(|question| json!(question)),
        "last_message": last,
        "turns": info.turns,
        "files_touched": info.state.files_touched,
        "cost_usd": info.cost_usd,
        "last_activity": info.last_activity,
        "model": info.model,
        "mode": info.mode,
        "modes": info.modes,
        "account": info.account,
        "continues": info.continues,
    })
}

#[cfg(test)]
#[path = "../tests/agents_control.rs"]
mod tests;
