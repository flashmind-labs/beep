//! The calls of a paginated Codex rollout, as the live chat showed them. Codex
//! saves one `item_completed` event for each item it showed, under the same id,
//! also for the calls code mode runs inside `exec`, whose `response_item` lines
//! name only the `exec`.

use super::codex_run::call_title;
use super::common::{CodexTranscript, unix_millis};
use crate::calls::Tool as BeepTool;
use crate::logs::codex_items;
use crate::logs::subagent::{Activity, Conversation, Run, Subagent};
use crate::logs::tool_details;
use crate::logs::tool_output::{MAX_CALL_ENTRY, output};
use crate::logs::window::{content_text, entry, of_call, window};
use crate::text::cut;
use agent_client_protocol::v1::schema::ToolCallContent;
use beep_proto::node::agent::{Entry, EntryKind};
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    mem::take,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};

/// The most entries a call saved late moves down to make room for it. Apps
/// hold entries by their place, so nothing further from the end ever moves: a
/// call that ran past that many goes at the end, where it was saved.
const MAX_MOVED: usize = 8;

/// A rollout's entries while lines are read into them.
pub(super) struct Log {
    pub(super) entries: Arc<Vec<Entry>>,
    /// When each entry started, in Unix milliseconds.
    times: Arc<Vec<u64>>,
    cards: Arc<HashMap<String, u32>>,
    /// The calls with no output yet, by id.
    running: Vec<(String, Entry)>,
}

impl Log {
    /// Takes the reading over from `state`, without a copy of it.
    pub(super) fn of(state: &mut CodexTranscript) -> Self {
        Self {
            entries: take(&mut state.entries),
            times: take(&mut state.times),
            cards: take(&mut state.cards),
            running: take(&mut state.running),
        }
    }

    pub(super) fn save(self, state: &mut CodexTranscript) {
        state.entries = self.entries;
        state.times = self.times;
        state.cards = self.cards;
        state.running = self.running;
    }

    /// Gives the entries `line` added its time.
    pub(super) fn stamp(&mut self, line: &Value) {
        if self.times.len() == self.entries.len() {
            return;
        }

        let at = line["timestamp"].as_str().and_then(unix_millis);
        Arc::make_mut(&mut self.times).resize(self.entries.len(), at.unwrap_or_default());
    }

    /// Takes a line about a call: a saved item's entry is added, and the
    /// `response_item` lines of calls only say which one runs. False for any
    /// other line.
    pub(super) fn item(&mut self, line: &Value, cwd: &Path) -> bool {
        let payload = &line["payload"];

        match (line["type"].as_str(), payload["type"].as_str()) {
            (Some("response_item"), Some("function_call" | "custom_tool_call")) => {
                let id = payload["call_id"].as_str().unwrap_or_default();
                if let Some(title) = call_title(payload) {
                    let text = format!("{} [in_progress]", redacted(&title));
                    let call = of_call(Entry::new(EntryKind::Tool, text), id);
                    self.running.push((id.to_owned(), call));
                }

                true
            }
            (Some("response_item"), Some("function_call_output" | "custom_tool_call_output")) => {
                self.running
                    .retain(|(id, _)| payload["call_id"] != id.as_str());

                true
            }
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

    /// Puts a call where the live chat had it, at most `MAX_MOVED` entries
    /// up: an item is saved when it ends, and the chat showed it when it
    /// started. Only entries written while it ran can have started after it.
    fn insert(&mut self, entry: Entry, payload: &Value) {
        let started = payload["started_at_ms"].as_u64().unwrap_or(u64::MAX);
        let completed = payload["completed_at_ms"].as_u64().unwrap_or_default();
        let later = self
            .times
            .iter()
            .rev()
            .take(MAX_MOVED + 1)
            .take_while(|&&at| at > started && at <= completed)
            .count();
        // One left at the end counts as of its end, for the calls after it.
        let (later, time) = if later > MAX_MOVED {
            (0, completed)
        } else {
            (later, started.min(completed))
        };
        let at = self.entries.len() - later;

        Arc::make_mut(&mut self.entries).insert(at, entry);
        Arc::make_mut(&mut self.times).insert(at, time);
    }

    /// The entry of the call `item` records; `None` for an item the chat shows
    /// no entry of its own for.
    fn entry(&mut self, item: &Value, cwd: &Path) -> Option<Entry> {
        // The rollout's `compacted` line stands for a compaction.
        if item["type"] == "ContextCompaction" {
            return None;
        }
        // What a call told or asked the user while the turn went on. The other
        // messages are lines of their own.
        if item["type"] == "AgentMessage" && !item["delivery"].is_null() {
            return entry(EntryKind::Agent, &content_text(&item["content"])?);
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
        if activity.is_some_and(|activity| self.cards.contains_key(&session_of(&activity.thread))) {
            return None;
        }
        if let Some(sub) = Subagent::of_call(None, title, input, None).filter(|sub| sub.codex) {
            let sessions: Vec<String> = sub
                .threads
                .iter()
                .map(|thread| session_of(thread))
                .collect();
            let cards = Arc::make_mut(&mut self.cards);
            // The first thread's work shows on this card; any other gets its
            // own at the end.
            for (nth, session) in sessions.iter().enumerate() {
                let card = if nth == 0 {
                    tool_details::call_hash(id)
                } else {
                    0
                };
                cards.entry(session.clone()).or_insert(card);
            }
            let session = sessions.first().cloned().map(Into::into);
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
        // A saved item's content has no pictures.
        let shown = output(&content, cwd).text;
        let mut text = format!("{title} [{status}]");
        if !shown.is_empty() {
            text.push('\n');
            text.push_str(&shown);
        }
        let text = cut(&text, MAX_CALL_ENTRY);

        Some(of_call(Entry::new(EntryKind::Tool, text), id))
    }
}

fn session_of(thread: &str) -> String {
    Conversation::Codex(thread).to_string()
}

/// The entries `window` picks, with each subagent's work on the card its call
/// left (`cards`, by session), and how many come earlier. The calls still
/// `running` and a card for each subagent no call shows are at the end. Only
/// the picked entries are copied.
pub(super) fn page(
    entries: &[Entry],
    cards: &HashMap<String, u32>,
    children: &[Run],
    running: &[(String, Entry)],
    last: usize,
    before: Option<u64>,
) -> (usize, Vec<Entry>) {
    let card = |run: &Run| {
        let session = run.session.as_ref()?;
        cards
            .get(session.as_ref())
            .copied()
            .filter(|&call| call != 0)
    };
    let running = running.iter().map(|(_, call)| call.clone());
    let unshown = children.iter().filter(|run| card(run).is_none());
    let added: Vec<Entry> = running.chain(unshown.map(Run::entry)).collect();
    let len = entries.len();
    let range = window(0, len + added.len(), last, before);
    let mut page = entries[range.start.min(len)..range.end.min(len)].to_vec();
    page.extend_from_slice(&added[range.start.saturating_sub(len)..range.end.saturating_sub(len)]);

    for run in children {
        let Some(call) = card(run) else {
            continue;
        };
        if let Some(entry) = page.iter_mut().find(|entry| {
            entry.kind == EntryKind::Tool && entry.tool.as_ref().is_some_and(|t| t.call == call)
        }) {
            entry.text = run.entry().text;
        }
    }

    (range.start, page)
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
            let cwd = local_path(item["cwd"].as_str().unwrap_or_default());
            let actions: Vec<Value> = item["parsed_cmd"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|parsed| action(parsed, &cwd))
                .collect();

            // The joined command names a call only when it has not one action.
            item["command"] = match actions.len() {
                1 => Value::Null,
                _ => json!(redacted(&joined(&item["command"]))),
            };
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

/// A command's arguments as the one line Codex shows.
fn joined(argv: &Value) -> String {
    let argv = argv.as_array().into_iter().flatten();
    shlex::try_join(argv.filter_map(Value::as_str))
        .unwrap_or_else(|_| "<command included NUL byte>".to_owned())
}

/// One of a command's parsed actions, a read file's path made whole.
fn action(parsed: &Value, cwd: &Path) -> Value {
    let mut action = parsed.clone();
    action["command"] = json!(redacted(parsed["cmd"].as_str().unwrap_or_default()));
    if let Some(query) = parsed["query"].as_str() {
        action["query"] = json!(redacted(query));
    }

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

/// `text` with the secrets Codex masks in a command before the chat shows it
/// (`codex-rs/secrets/src/sanitizer.rs`, `redact_secrets`).
fn redacted(text: &str) -> String {
    static PATTERNS: LazyLock<[(Regex, &str); 4]> = LazyLock::new(|| {
        [
            (
                r"(?i:\bBearer)[ \t]+[A-Za-z0-9._~+/-]{16,}=*",
                "Bearer [REDACTED_SECRET]",
            ),
            (r"sk-[A-Za-z0-9]{20,}", "[REDACTED_SECRET]"),
            (r"\bAKIA[0-9A-Z]{16}\b", "[REDACTED_SECRET]"),
            (
                r#"(?i)\b(api[_-]?key|token|secret|password)\b(\s*[:=]\s*)(["']?)[^\s"']{8,}"#,
                "$1$2$3[REDACTED_SECRET]",
            ),
        ]
        .map(|(pattern, mask)| (Regex::new(pattern).expect("a valid pattern"), mask))
    });

    // Searched no further than an entry can show, with room for a secret
    // that starts in it.
    PATTERNS
        .iter()
        .fold(cut(text, MAX_CALL_ENTRY * 2), |text, (pattern, mask)| {
            pattern.replace_all(&text, *mask).into_owned()
        })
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
