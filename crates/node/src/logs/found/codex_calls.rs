//! The calls of a paginated Codex rollout, as the live chat showed them. Codex
//! saves one `item_completed` event for each item it showed, under the same id,
//! also for the calls code mode runs inside `exec`, whose `response_item` lines
//! name only the `exec`.

use super::common::{CodexTranscript, unix_millis};
use crate::calls::Tool as BeepTool;
use crate::logs::codex_items;
use crate::logs::subagent::{Activity, Conversation, Run, Subagent};
use crate::logs::tool_output::{MAX_ENTRY, output};
use crate::logs::window::of_call;
use crate::text::cut;
use agent_client_protocol::v1::schema::ToolCallContent;
use beep_proto::node::agent::{Entry, EntryKind};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

/// A rollout's entries while lines are read into them.
pub(super) struct Log {
    pub(super) entries: Vec<Entry>,
    /// When each entry started, in Unix milliseconds.
    times: Vec<u64>,
    threads: HashSet<String>,
}

impl Log {
    pub(super) fn of(state: &CodexTranscript) -> Self {
        Self {
            entries: (*state.entries).clone(),
            times: (*state.times).clone(),
            threads: (*state.threads).clone(),
        }
    }

    pub(super) fn save(self, state: &mut CodexTranscript) {
        state.entries = self.entries.into();
        state.times = self.times.into();
        state.threads = self.threads.into();
    }

    /// Gives the entries `line` added its time.
    pub(super) fn stamp(&mut self, line: &Value) {
        let at = line["timestamp"].as_str().and_then(unix_millis);
        self.times
            .resize(self.entries.len(), at.unwrap_or_default());
    }

    /// Takes a line about a call: a saved item's entry is added, and the
    /// `response_item` lines of calls are left out. False for any other line.
    pub(super) fn item(&mut self, line: &Value, cwd: &Path) -> bool {
        let payload = &line["payload"];

        match (line["type"].as_str(), payload["type"].as_str()) {
            (
                Some("response_item"),
                Some(
                    "function_call"
                    | "custom_tool_call"
                    | "function_call_output"
                    | "custom_tool_call_output",
                ),
            ) => true,
            (Some("event_msg"), Some("item_completed"))
                if payload["item"]["type"] != "UserMessage" =>
            {
                if let Some(entry) = self.entry(&payload["item"], cwd) {
                    self.insert(entry, payload);
                }

                true
            }
            _ => false,
        }
    }

    /// Puts a call where the live chat had it: an item is saved when it ends,
    /// and the chat showed it when it started. Only entries written while it
    /// ran can have started after it.
    fn insert(&mut self, entry: Entry, payload: &Value) {
        let started = payload["started_at_ms"].as_u64().unwrap_or(u64::MAX);
        let completed = payload["completed_at_ms"].as_u64().unwrap_or_default();
        let later = self
            .times
            .iter()
            .rev()
            .take_while(|&&at| at > started && at <= completed)
            .count();
        let at = self.entries.len() - later;

        self.entries.insert(at, entry);
        self.times.insert(at, started.min(completed));
    }

    /// The entry of the call `item` records; `None` for an item the chat shows
    /// no entry of its own for.
    fn entry(&mut self, item: &Value, cwd: &Path) -> Option<Entry> {
        // The rollout's `compacted` line stands for a compaction.
        if item["type"] == "ContextCompaction" {
            return None;
        }

        let item = thread_item(item)?;
        let start = codex_items::started(&item)?;
        let end = codex_items::completed(&item, false)?;
        let latest = |key: &str| end.get(key).unwrap_or(&start[key]);
        let title = start["title"].as_str()?;
        let input = Some(latest("rawInput")).filter(|input| !input.is_null());
        let id = item["id"].as_str()?;

        // As the live session does: a report on a subagent a call already
        // shows goes on that card.
        let activity = input.and_then(|input| Activity::try_from(input).ok());
        if activity.is_some_and(|activity| self.threads.contains(&activity.thread)) {
            return None;
        }
        if let Some(sub) = Subagent::of_call(None, title, input, None).filter(|sub| sub.codex) {
            let session = sub
                .threads
                .first()
                .map(|thread| Conversation::Codex(thread).to_string().into());
            self.threads.extend(sub.threads);
            let card = Run {
                session,
                task: sub.title,
                model: sub.model,
                working: !sub.ended,
                ..Run::default()
            };

            return Some(of_call(card.entry(), id));
        }

        let title = BeepTool::of_call(None, title, None, input)
            .map_or_else(|| title.to_owned(), |tool| tool.title(input));
        let status = latest("status").as_str()?;
        let content = Vec::<ToolCallContent>::deserialize(latest("content")).unwrap_or_default();
        let shown = output(&content, cwd).text;
        let mut text = format!("{title} [{status}]");
        if !shown.is_empty() {
            text.push('\n');
            text.push_str(&shown);
        }

        Some(of_call(
            Entry::new(EntryKind::Tool, cut(&text, MAX_ENTRY)),
            id,
        ))
    }
}

/// Shows each subagent's work on the card its call left, and adds a card for
/// one no call shows.
pub(super) fn show_children(entries: &mut Vec<Entry>, children: &[Run]) {
    let mut cards: HashMap<String, usize> = HashMap::new();
    for (at, entry) in entries.iter().enumerate() {
        if entry.kind == EntryKind::Tool {
            let sessions = entry
                .text
                .lines()
                .filter_map(|line| line.strip_prefix("[session] "));
            cards.extend(sessions.map(|session| (session.to_owned(), at)));
        }
    }

    for run in children {
        let card = run
            .session
            .as_ref()
            .and_then(|session| cards.get(session.as_ref()))
            .and_then(|&at| entries.get_mut(at));

        match card {
            Some(card) => card.text = run.entry().text,
            None => entries.push(run.entry()),
        }
    }
}

/// A rollout's item as `codex app-server` sends it, which is what the live
/// session reads; `None` for one the chat shows no call for.
fn thread_item(item: &Value) -> Option<Value> {
    let kind = item["type"].as_str()?;
    let mut chars = kind.chars();
    let mut name: String = chars.next()?.to_lowercase().chain(chars).collect();
    let mut item = item.clone();

    match kind {
        "CommandExecution" => {
            let argv = item["command"].as_array().into_iter().flatten();
            let command = shlex::try_join(argv.filter_map(Value::as_str))
                .unwrap_or_else(|_| "<command included NUL byte>".to_owned());
            let cwd = local_path(item["cwd"].as_str().unwrap_or_default());
            let actions: Vec<Value> = item["parsed_cmd"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|parsed| action(parsed, &cwd))
                .collect();

            item["command"] = json!(command);
            item["commandActions"] = json!(actions);
            item["aggregatedOutput"] = item["aggregated_output"].take();
            item["exitCode"] = item["exit_code"].take();
        }
        "FileChange" => {
            let mut changes: Vec<(&String, &Value)> = item["changes"].as_object()?.iter().collect();
            changes.sort_by_key(|(path, _)| *path);
            let changes: Vec<Value> = changes
                .into_iter()
                .map(|(path, change)| file_change(path, change))
                .collect();
            item["changes"] = json!(changes);
        }
        "DynamicToolCall" => item["contentItems"] = item["content_items"].take(),
        "CollabAgentToolCall" => {
            item["tool"] = json!(camel(item["tool"].as_str()?));
            item["senderThreadId"] = item["sender_thread_id"].take();
            item["receiverThreadIds"] = item["receiver_thread_ids"].take();
            item["agentsStates"] = item["agents_states"].take();
            item["reasoningEffort"] = item["reasoning_effort"].take();
        }
        "SubAgentActivity" => {
            item["agentThreadId"] = item["agent_thread_id"].take();
            item["agentPath"] = item["agent_path"].take();
        }
        "ImageView" => {
            let path = local_path(item["path"].as_str()?);
            item["path"] = json!(path);
        }
        "Extension" => {
            name = match item["kind"].as_str()? {
                "web.search" => "webSearch",
                "image_gen.generation" => "imageGeneration",
                _ => return None,
            }
            .to_owned();
        }
        "WebSearch" => {
            if let Some(action) = item["action"]["type"].as_str() {
                item["action"]["type"] = json!(camel(action));
            }
        }
        _ => {}
    }

    item["type"] = json!(name);
    Some(item)
}

/// One of a command's parsed actions, a read file's path made whole.
fn action(parsed: &Value, cwd: &Path) -> Value {
    let mut action = parsed.clone();
    action["command"] = action["cmd"].take();

    match parsed["type"].as_str() {
        Some("read") => {
            let path = parsed["path"].as_str().unwrap_or_default();
            action["path"] = json!(cwd.join(path));
        }
        Some("list_files") => action["type"] = json!("listFiles"),
        _ => {}
    }

    action
}

fn file_change(path: &str, change: &Value) -> Value {
    let moved = change["move_path"].as_str();
    let diff = change["unified_diff"]
        .as_str()
        .or_else(|| change["content"].as_str())
        .unwrap_or_default();
    let diff = moved.map_or_else(
        || diff.to_owned(),
        |moved| format!("{diff}\n\nMoved to: {moved}"),
    );

    json!({"path": path, "kind": {"type": change["type"], "move_path": moved}, "diff": diff})
}

/// A `file:` URI's path; any other text is a path already.
fn local_path(uri: &str) -> PathBuf {
    url::Url::parse(uri)
        .ok()
        .filter(|url| url.scheme() == "file")
        .and_then(|url| url.to_file_path().ok())
        .unwrap_or_else(|| uri.into())
}

/// `snake_case` as the app server spells it, `camelCase`.
fn camel(name: &str) -> String {
    let mut words = name.split('_');
    let mut camel = words.next().unwrap_or_default().to_owned();

    for word in words {
        let mut chars = word.chars();
        camel.extend(chars.next().map(|first| first.to_ascii_uppercase()));
        camel.extend(chars);
    }

    camel
}
