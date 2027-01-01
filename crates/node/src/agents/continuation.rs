//! Convert the messages Beep shows into a new session the destination can load.

use super::{
    AgentKind, Begin, kinds,
    session::{ImportedTranscript, prompt_history},
};
use crate::logs::{
    claude_dir,
    found::{self, Agent},
};
use anyhow::{Context, Result};
use beep_proto::{
    AccountName, SessionId,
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

        let Some((agent, root)) = destination(kind, self.account.as_ref()) else {
            // Database-backed agents and remote adapters own their stores.
            // Send history as quoted data with the new prompt, never as system instructions.
            self.context = Some(prompt_history(&self.earlier));
            return Ok(());
        };

        let cwd = cwd.to_owned();
        let mut entries = std::mem::take(&mut self.earlier);
        if agent == Agent::Agy {
            entries = coalesce_same_role(entries);
        }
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

fn destination(kind: &AgentKind, account: Option<&AccountName>) -> Option<(Agent, PathBuf)> {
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
        // An extra account's CLI reads its own folder, whatever the kind sets.
        Agent::Claude => account
            .and_then(|name| super::profiles::selected("claude", name).ok().flatten())
            .or_else(|| dir("CLAUDE_CONFIG_DIR"))
            .or_else(claude_dir::config_dir)?
            .join("projects"),
        Agent::Codex => dir("CODEX_HOME").or_else(found::codex::configured)?,
        Agent::Pi => dir("PI_CODING_AGENT_SESSION_DIR")
            .or_else(|| dir("PI_CODING_AGENT_DIR").map(|dir| dir.join("sessions")))
            .or_else(found::pi::configured)?,
        Agent::Omp => dir("PI_CODING_AGENT_SESSION_DIR")
            .or_else(|| dir("PI_CODING_AGENT_DIR").map(|dir| dir.join("sessions")))
            .or_else(found::omp::configured)?,
        Agent::Flsh if kind.args.first().is_some_and(|arg| arg == "acp") => dir("FLASHMIND_HOME")
            .map(|dir| dir.join("sessions"))
            .or_else(found::flsh::sessions_dir)?,
        Agent::Agy => agy_conversations_dir(kind)?,
        _ => return None,
    };
    root.is_absolute().then_some((agent, root))
}

fn agy_conversations_dir(kind: &AgentKind) -> Option<PathBuf> {
    let home = || {
        let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        kind.env
            .get(var)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(dirs::home_dir)
    };
    let app_data =
        flag_value(&kind.args, "app-data-dir", "app_data_dir").unwrap_or("antigravity-cli");
    let app_path = Path::new(app_data);
    if app_path.is_absolute()
        || app_path.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return None;
    }
    let gemini = match flag_value(&kind.args, "gemini-dir", "gemini_dir") {
        Some(dir) => expand_home(dir, home)?,
        None => home()?.join(".gemini"),
    };
    let gemini = if gemini.is_absolute() {
        gemini
    } else {
        home()?.join(gemini)
    };
    Some(gemini.join(app_path).join("conversations"))
}

fn expand_home(raw: &str, home: impl FnOnce() -> Option<PathBuf>) -> Option<PathBuf> {
    if raw == "~" {
        return home();
    }
    if let Some(rest) = raw
        .strip_prefix("~/")
        .or_else(|| cfg!(windows).then(|| raw.strip_prefix(r"~\")).flatten())
    {
        return Some(home()?.join(rest));
    }
    Some(PathBuf::from(raw))
}

/// Parses a Go `flag.FlagSet`-style flag (`-name`, `--name`, `=value`, last match wins, stops at `--`).
fn flag_value<'a>(args: &'a [String], dashed: &str, underscored: &str) -> Option<&'a str> {
    let mut found = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--" {
            break;
        }
        let Some(stripped) = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-')) else {
            continue;
        };
        if stripped == dashed || stripped == underscored {
            if let Some(val) = iter.next().map(String::as_str).filter(|s| !s.is_empty()) {
                found = Some(val);
            }
            continue;
        }
        for name in [dashed, underscored] {
            if let Some(rest) = stripped
                .strip_prefix(name)
                .and_then(|s| s.strip_prefix('='))
                && !rest.is_empty()
            {
                found = Some(rest);
            }
        }
    }
    found
}

/// Merges consecutive same-role entries with `\n\n` so `agy` replay chunks never glue
/// adjacent turns together without a separator and `restore_times` stays aligned 1-to-1.
fn coalesce_same_role(entries: Vec<Entry>) -> Vec<Entry> {
    let mut merged: Vec<Entry> = Vec::with_capacity(entries.len());
    for entry in entries {
        if let Some(prev) = merged.last_mut()
            && prev.kind == entry.kind
        {
            if !prev.text.is_empty() && !entry.text.is_empty() {
                prev.text.push_str("\n\n");
            }
            prev.text.push_str(&entry.text);
            prev.sent_at = match (prev.sent_at, entry.sent_at) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
        } else {
            merged.push(entry);
        }
    }
    merged
}

fn role(entry: &Entry) -> &'static str {
    if entry.kind == EntryKind::User {
        "user"
    } else {
        "assistant"
    }
}

pub(super) fn write_history(
    agent: Agent,
    root: &Path,
    cwd: &Path,
    entries: &[Entry],
) -> Result<(SessionId, ImportedTranscript)> {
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
        Agent::Omp => root
            .join(found::omp::folder_name(cwd))
            .join(format!("{}_{id}.jsonl", stamp.replace([':', '.'], "-"))),
        Agent::Flsh => root
            .join(found::flsh::folder_hash(cwd))
            .join(found::flsh::file_name(id.as_ref())),
        Agent::Agy => {
            let path = found::agy::database(root, &id);
            let file = agy::write(&id, &path, cwd, now, entries)?;
            return Ok((id, file));
        }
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
        Agent::Claude | Agent::Pi | Agent::Omp | Agent::Flsh => history.linked(agent, &mut line)?,
        _ => anyhow::bail!("unsupported session format"),
    }
    out.flush()?;
    drop(out);
    file.persist_noclobber(&path)?;
    Ok((
        id,
        ImportedTranscript::new(TempPath::try_from_path(path)?, false),
    ))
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
            Agent::Pi | Agent::Omp => line(json!({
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
                Agent::Pi | Agent::Omp => {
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

/// Native Antigravity (`agy`) SQLite + protobuf conversation writer.
/// Field numbers and schema match what `agy` reads on `session/load` (`PRAGMA user_version = 1`).
mod agy {
    use super::ImportedTranscript;
    use crate::logs::found::agy::file_uri;
    use anyhow::{Context, Result};
    use beep_proto::{
        SessionId,
        node::agent::{Entry, EntryKind},
    };
    use chrono::{DateTime, Utc};
    use prost::Message;
    use rusqlite::{Connection, params};
    use std::{fs, path::Path};
    use tempfile::{NamedTempFile, TempPath};
    use uuid::Uuid;

    const STEP_USER: i32 = 14;
    const STEP_REPLY: i32 = 15;
    const STATUS_DONE: i32 = 3;
    const SOURCE_MODEL: u32 = 2;
    const SOURCE_USER: u32 = 4;
    const TRAJECTORY_TYPE_CASCADE: i64 = 4;
    const TRAJECTORY_SOURCE_CLI: i64 = 17;

    const SCHEMA: &str = r#"
        PRAGMA user_version = 1;
        CREATE TABLE trajectory_meta (
            trajectory_id text,
            cascade_id text,
            trajectory_type integer,
            source integer,
            PRIMARY KEY (trajectory_id)
        );
        CREATE TABLE steps (
            idx integer,
            step_type integer NOT NULL DEFAULT 0,
            status integer NOT NULL DEFAULT 0,
            has_subtrajectory numeric NOT NULL DEFAULT false,
            metadata blob,
            error_details blob,
            permissions blob,
            task_details blob,
            render_info blob,
            step_payload blob,
            step_format integer NOT NULL DEFAULT 0,
            PRIMARY KEY (idx)
        );
        CREATE INDEX idx_steps_status ON steps(status);
        CREATE INDEX idx_steps_step_type ON steps(step_type);
        CREATE TABLE gen_metadata (
            idx integer,
            data blob,
            size integer NOT NULL DEFAULT 0,
            PRIMARY KEY (idx)
        );
        CREATE TABLE executor_metadata (
            idx integer,
            data blob,
            PRIMARY KEY (idx)
        );
        CREATE TABLE parent_references (
            idx integer,
            data blob,
            PRIMARY KEY (idx)
        );
        CREATE TABLE trajectory_metadata_blob (
            id text DEFAULT 'main',
            data blob,
            PRIMARY KEY (id)
        );
        CREATE TABLE battle_mode_infos (
            idx integer,
            data blob,
            PRIMARY KEY (idx)
        );
    "#;

    #[derive(Clone, PartialEq, Message)]
    struct Timestamp {
        #[prost(int64, tag = "1")]
        seconds: i64,
    }

    #[derive(Clone, PartialEq, Message)]
    struct Workspace {
        #[prost(string, tag = "1")]
        uri: String,
        #[prost(string, tag = "2")]
        root: String,
    }

    #[derive(Clone, PartialEq, Message)]
    struct TrajectoryBlob {
        #[prost(message, repeated, tag = "1")]
        workspaces: Vec<Workspace>,
        #[prost(message, optional, tag = "2")]
        created: Option<Timestamp>,
        #[prost(string, tag = "6")]
        cascade_id: String,
        #[prost(string, tag = "7")]
        workspace_uri: String,
    }

    #[derive(Clone, PartialEq, Message)]
    struct StepMeta {
        #[prost(message, optional, tag = "1")]
        created: Option<Timestamp>,
        #[prost(uint32, tag = "3")]
        source: u32,
    }

    #[derive(Clone, PartialEq, Message)]
    struct UserItem {
        #[prost(string, tag = "1")]
        text: String,
    }

    #[derive(Clone, PartialEq, Message)]
    struct UserConfig {
        #[prost(string, tag = "12")]
        workspace_uri: String,
    }

    #[derive(Clone, PartialEq, Message)]
    struct UserInput {
        #[prost(string, tag = "2")]
        text: String,
        #[prost(message, repeated, tag = "3")]
        items: Vec<UserItem>,
        #[prost(message, optional, tag = "12")]
        config: Option<UserConfig>,
    }

    #[derive(Clone, PartialEq, Message)]
    struct Reply {
        #[prost(string, tag = "1")]
        text: String,
        #[prost(string, tag = "8")]
        modified: String,
    }

    #[derive(Clone, PartialEq, Message)]
    struct StepPayload {
        #[prost(int32, tag = "1")]
        step_type: i32,
        #[prost(int32, tag = "4")]
        status: i32,
        #[prost(message, optional, tag = "5")]
        meta: Option<StepMeta>,
        #[prost(message, optional, tag = "19")]
        user: Option<UserInput>,
        #[prost(message, optional, tag = "20")]
        reply: Option<Reply>,
    }

    pub(super) fn write(
        id: &SessionId,
        path: &Path,
        cwd: &Path,
        now: DateTime<Utc>,
        entries: &[Entry],
    ) -> Result<ImportedTranscript> {
        let dir = path.parent().context("missing transcript directory")?;
        fs::create_dir_all(dir)?;
        let file = NamedTempFile::new_in(dir)?;
        let uri = file_uri(cwd);
        let created = entries
            .iter()
            .filter_map(|entry| entry.sent_at)
            .min()
            .and_then(|s| i64::try_from(s).ok())
            .unwrap_or_else(|| now.timestamp());

        {
            let mut conn = Connection::open(file.path())?;
            conn.execute_batch(SCHEMA)?;
            let tx = conn.transaction()?;

            tx.execute(
                "INSERT INTO trajectory_meta (trajectory_id, cascade_id, trajectory_type, source)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    Uuid::new_v4().to_string(),
                    id.as_ref(),
                    TRAJECTORY_TYPE_CASCADE,
                    TRAJECTORY_SOURCE_CLI,
                ],
            )?;

            let trajectory = TrajectoryBlob {
                workspaces: vec![Workspace {
                    uri: uri.clone(),
                    root: uri.clone(),
                }],
                created: Some(Timestamp { seconds: created }),
                cascade_id: id.as_ref().to_owned(),
                workspace_uri: uri.clone(),
            };
            tx.execute(
                "INSERT INTO trajectory_metadata_blob (id, data) VALUES ('main', ?1)",
                [trajectory.encode_to_vec()],
            )?;

            let mut insert_step = tx.prepare(
                "INSERT INTO steps
                    (idx, step_type, status, has_subtrajectory, metadata, step_payload, step_format)
                 VALUES (?1, ?2, ?3, 0, ?4, ?5, 0)",
            )?;

            for (index, entry) in entries.iter().enumerate() {
                let idx = i64::try_from(index)?;
                let seconds = entry
                    .sent_at
                    .and_then(|s| i64::try_from(s).ok())
                    .unwrap_or_else(|| now.timestamp());
                let is_user = entry.kind == EntryKind::User;
                let step_type = if is_user { STEP_USER } else { STEP_REPLY };
                let meta = StepMeta {
                    created: Some(Timestamp { seconds }),
                    source: if is_user { SOURCE_USER } else { SOURCE_MODEL },
                };
                let payload = if is_user {
                    StepPayload {
                        step_type,
                        status: STATUS_DONE,
                        meta: Some(meta.clone()),
                        user: Some(UserInput {
                            text: entry.text.clone(),
                            items: vec![UserItem {
                                text: entry.text.clone(),
                            }],
                            config: Some(UserConfig {
                                workspace_uri: uri.clone(),
                            }),
                        }),
                        reply: None,
                    }
                } else {
                    StepPayload {
                        step_type,
                        status: STATUS_DONE,
                        meta: Some(meta.clone()),
                        user: None,
                        reply: Some(Reply {
                            text: entry.text.clone(),
                            modified: entry.text.clone(),
                        }),
                    }
                };
                insert_step.execute(params![
                    idx,
                    step_type,
                    STATUS_DONE,
                    meta.encode_to_vec(),
                    payload.encode_to_vec(),
                ])?;
            }
            drop(insert_step);
            tx.commit()?;
        }

        file.persist_noclobber(path)?;
        Ok(ImportedTranscript::new(
            TempPath::try_from_path(path)?,
            true,
        ))
    }
}

#[cfg(test)]
#[path = "../tests/agents_continuation.rs"]
mod tests;
