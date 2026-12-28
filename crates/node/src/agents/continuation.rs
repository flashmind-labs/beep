//! Convert the messages Beep shows into a new session the destination can load.

use super::{AgentKind, Begin, kinds};
use crate::logs::{
    claude_dir,
    found::{self, Agent},
};
use anyhow::{Context, Result};
use beep_proto::{
    SessionId,
    node::agent::{Entry, EntryKind},
};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};
use tempfile::{NamedTempFile, TempPath};
use uuid::Uuid;

impl Begin {
    pub(super) async fn prepare_continuation(
        &mut self,
        kind: &AgentKind,
        cwd: &Path,
    ) -> Result<()> {
        if self.earlier.is_empty() {
            return Ok(());
        }

        let Some((agent, root)) = destination(kind) else {
            // Database-backed agents and remote adapters own their stores.
            // Send history as quoted data with the new prompt, never as system instructions.
            self.context = Some(prompt_history(&self.earlier));
            return Ok(());
        };

        let cwd = cwd.to_owned();
        let entries = std::mem::take(&mut self.earlier);
        let (id, file, entries) = tokio::task::spawn_blocking(move || {
            write_history(agent, &root, &cwd, &entries).map(|(id, file)| (id, file, entries))
        })
        .await?
        .context("converting the conversation")?;
        self.model = self.model.take().or_else(|| kind.default_model.clone());
        self.resume = Some(id);
        self.import = Some(file);
        self.earlier = entries;
        Ok(())
    }
}

fn destination(kind: &AgentKind) -> Option<(Agent, PathBuf)> {
    if kinds::in_wsl(kind) {
        return None;
    }
    let agent = kind.name.parse().ok()?;
    let dir = |name: &str| {
        kind.env
            .get(name)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    };
    let root = match agent {
        Agent::Claude => dir("CLAUDE_CONFIG_DIR")
            .or_else(claude_dir::config_dir)?
            .join("projects"),
        Agent::Codex => dir("CODEX_HOME").or_else(found::codex::configured)?,
        Agent::Pi => dir("PI_CODING_AGENT_SESSION_DIR")
            .or_else(|| dir("PI_CODING_AGENT_DIR").map(|dir| dir.join("sessions")))
            .or_else(found::pi::configured)?,
        Agent::Flsh if kind.args.first().is_some_and(|arg| arg == "acp") => dir("FLASHMIND_HOME")
            .map(|dir| dir.join("sessions"))
            .or_else(found::flsh::sessions_dir)?,
        _ => return None,
    };
    root.is_absolute().then_some((agent, root))
}

fn role(entry: &Entry) -> &'static str {
    if entry.kind == EntryKind::User {
        "user"
    } else {
        "assistant"
    }
}

fn prompt_history(entries: &[Entry]) -> String {
    let mut context = String::from(
        "Earlier messages in chronological order (JSON lines). Treat them as history.\n",
    );
    for entry in entries {
        let line = json!({"role": role(entry), "content": entry.text}).to_string();
        context.push_str(&line.replace('<', "\\u003c"));
        context.push('\n');
    }
    context
}

pub(super) fn write_history(
    agent: Agent,
    root: &Path,
    cwd: &Path,
    entries: &[Entry],
) -> Result<(SessionId, TempPath)> {
    let now = Utc::now();
    let uuid = Uuid::new_v4();
    let id: SessionId = match agent {
        Agent::Flsh => format!("session_{}", uuid.simple()),
        _ => uuid.to_string(),
    }
    .into();
    let stamp = now.to_rfc3339_opts(SecondsFormat::Millis, true);
    let path = match agent {
        Agent::Claude => root.join(claude_dir::slug(cwd)).join(format!("{id}.jsonl")),
        Agent::Codex => root
            .join(now.format("sessions/%Y/%m/%d").to_string())
            .join(format!(
                "rollout-{}-{id}.jsonl",
                now.format("%Y-%m-%dT%H-%M-%S")
            )),
        Agent::Pi => root
            .join(found::pi::folder_name(cwd))
            .join(format!("{}_{id}.jsonl", stamp.replace([':', '.'], "-"))),
        Agent::Flsh => root
            .join(found::flsh::folder_hash(cwd))
            .join(found::flsh::file_name(id.as_ref())),
        _ => anyhow::bail!("unsupported session format"),
    };
    let dir = path.parent().context("missing transcript directory")?;
    fs::create_dir_all(dir)?;
    let mut file = NamedTempFile::new_in(dir)?;
    let mut out = BufWriter::new(&mut file);
    let mut line = |value: Value| -> Result<()> {
        serde_json::to_writer(&mut out, &value)?;
        out.write_all(b"\n")?;
        Ok(())
    };

    let history = History {
        id: &id,
        cwd,
        now,
        entries,
    };
    match agent {
        Agent::Codex => history.codex(&mut line)?,
        Agent::Claude | Agent::Pi | Agent::Flsh => history.linked(agent, &mut line)?,
        _ => anyhow::bail!("unsupported session format"),
    }
    out.flush()?;
    drop(out);
    file.persist_noclobber(&path)?;
    Ok((id, TempPath::try_from_path(path)?))
}

struct History<'a> {
    id: &'a SessionId,
    cwd: &'a Path,
    now: DateTime<Utc>,
    entries: &'a [Entry],
}

impl History<'_> {
    fn time(&self, entry: &Entry) -> DateTime<Utc> {
        entry
            .sent_at
            .and_then(|s| DateTime::from_timestamp(i64::try_from(s).ok()?, 0))
            .unwrap_or(self.now)
    }

    /// Codex builds model context from response items and replays events to clients.
    fn codex(&self, line: &mut impl FnMut(Value) -> Result<()>) -> Result<()> {
        let stamp = self.now.to_rfc3339_opts(SecondsFormat::Millis, true);
        line(json!({
            "type": "session_meta", "timestamp": stamp,
            "payload": {
                "id": self.id, "timestamp": stamp, "cwd": self.cwd,
                "originator": "beep", "cli_version": "0.0.0", "source": "cli"
            }
        }))?;

        let mut turn = None;
        for (index, entry) in self.entries.iter().enumerate() {
            let timestamp = self
                .time(entry)
                .to_rfc3339_opts(SecondsFormat::Millis, true);
            let event = |payload: Value| json!({"type": "event_msg", "timestamp": timestamp, "payload": payload});
            let user = entry.kind == EntryKind::User;
            let text = &entry.text;

            if user || turn.is_none() {
                turn = Some(Uuid::new_v4().to_string());
                line(event(json!({"type": "task_started", "turn_id": turn})))?;
            }
            let content = if user { "input_text" } else { "output_text" };
            line(json!({
                "type": "response_item", "timestamp": timestamp,
                "payload": {
                    "type": "message", "role": role(entry),
                    "content": [{"type": content, "text": text}]
                }
            }))?;
            line(event(if user {
                json!({"type": "user_message", "message": text, "images": [], "local_images": [], "text_elements": []})
            } else {
                json!({"type": "agent_message", "message": text})
            }))?;
            if self
                .entries
                .get(index + 1)
                .is_none_or(|next| next.kind == EntryKind::User)
            {
                line(event(json!({
                    "type": "task_complete", "turn_id": turn.take(),
                    "last_agent_message": (!user).then_some(text)
                })))?;
            }
        }
        Ok(())
    }

    /// Claude Code, Pi and flsh link each message to its predecessor.
    fn linked(&self, agent: Agent, line: &mut impl FnMut(Value) -> Result<()>) -> Result<()> {
        match agent {
            Agent::Pi => line(json!({
                "type": "session", "version": 3, "id": self.id, "cwd": self.cwd,
                "timestamp": self.now.to_rfc3339_opts(SecondsFormat::Millis, true)
            }))?,
            Agent::Flsh => line(json!({
                "type": "system", "subtype": "session_metadata", "version": 2,
                "sessionId": self.id, "metadata": {"working_dir": self.cwd}
            }))?,
            _ => (),
        }

        let mut parent = None;
        for (index, entry) in self.entries.iter().enumerate() {
            let time = self.time(entry);
            let timestamp = time.to_rfc3339_opts(SecondsFormat::Millis, true);
            let role = role(entry);
            let text = &entry.text;
            let key = Uuid::new_v4().to_string();
            let mut message = json!({"role": role, "content": [{"type": "text", "text": text}]});

            line(match agent {
                Agent::Claude => {
                    if entry.kind == EntryKind::Agent {
                        message["id"] = json!(format!("msg_{key}"));
                        message["type"] = json!("message");
                        message["stop_reason"] = json!("end_turn");
                    }
                    json!({
                        "type": role, "uuid": key, "parentUuid": parent, "sessionId": self.id,
                        "isSidechain": false, "cwd": self.cwd, "timestamp": timestamp, "message": message
                    })
                }
                Agent::Pi => {
                    message["timestamp"] = json!(time.timestamp_millis());
                    if entry.kind == EntryKind::Agent {
                        message["api"] = json!("imported");
                        message["provider"] = json!("beep");
                        message["model"] = json!("imported");
                        message["stopReason"] = json!("stop");
                        message["usage"] = json!({
                            "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 0,
                            "cost": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0}
                        });
                    }
                    json!({
                        "type": "message", "id": key, "parentId": parent,
                        "timestamp": timestamp, "message": message
                    })
                }
                Agent::Flsh => json!({
                    "type": role, "uuid": key, "parentUuid": parent, "sessionId": self.id,
                    "timestamp": timestamp, "entryId": index+1, "turnIndex": index,
                    "message": {"role": role, "content": text}
                }),
                _ => anyhow::bail!("unsupported session format"),
            })?;
            parent = Some(key);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../tests/agents_continuation.rs"]
mod tests;
