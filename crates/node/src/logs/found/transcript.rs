//! A transcript read from the files Codex, pi, flsh and Antigravity keep (`Stores::transcript`):
//! the last entries as the node answers a transcript request with them.

use super::common::{Agent, CodexTranscript, Launches, Seen, unix_millis};
use super::{Stores, agy, codex_calls, codex_run};
use crate::calls::Tool as BeepTool;
use crate::logs::picture::{each_picture, image_line};
use crate::logs::subagent::Subagent;
use crate::logs::subagent::{
    Conversation, Run as SubagentRun, RunStep, flsh_agent_key, flsh_conversation, flsh_spawned,
};
use crate::logs::window::Excerpt;
use crate::logs::window::{
    MAX_ENTRY, MAX_HEAD, MAX_LINE_BYTES, STARTED_AGENT, append_started_child, contains_bytes,
    content_text, entry, finish_tool_call, of_call, read_jsonl_line, titled_call, window,
};
use crate::tags;
use crate::text::cut;
use anyhow::{Result, bail};
use beep_proto::SessionId;
use beep_proto::node::agent::{Entry, EntryKind};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::Arc,
};

/// Streams parsed JSON objects from byte 0 of `path` without truncating old history.
struct JsonLines {
    reader: BufReader<File>,
    buf: Vec<u8>,
}

impl Iterator for JsonLines {
    type Item = Value;

    fn next(&mut self) -> Option<Self::Item> {
        while let Ok(Some(raw)) = read_jsonl_line(&mut self.reader, &mut self.buf, MAX_LINE_BYTES) {
            if raw.oversized {
                continue;
            }
            if let Ok(value) = serde_json::from_slice::<Value>(&self.buf) {
                return Some(value);
            }
        }
        None
    }
}

fn json_lines(path: &Path) -> io::Result<JsonLines> {
    Ok(JsonLines {
        reader: BufReader::new(File::open(path)?),
        buf: Vec::new(),
    })
}

impl Stores {
    /// The last `last` entries of session `id` in the files these stores
    /// keep; `None` when no store has it. Blocks: run it with
    /// `spawn_blocking`.
    pub(crate) fn transcript(
        &self,
        id: &SessionId,
        last: usize,
        before: Option<u64>,
    ) -> Result<Option<Excerpt>> {
        let Some(seen) = self.seen(None, id) else {
            return Ok(None);
        };
        if seen.agent == Agent::Agy {
            let database = match Conversation::try_from(id.as_ref()) {
                Ok(Conversation::Agy(_)) => seen.file,
                _ => self.agy_database(self.agy.as_deref(), id),
            };
            let Some(database) = database else {
                bail!(
                    "Antigravity conversation {} is not on this machine",
                    id.as_ref()
                );
            };

            let log = agy::transcript(&database, &self.memos)?;
            let range = window(0, log.entries.len(), last, before);
            let earlier = range.start;
            let mut entries = log.entries[range].to_vec();
            for (index, card) in log.child_cards(
                &database,
                &self.memos,
                entries.len(),
                log.spawns()
                    .filter_map(|(index, id)| Some((index.checked_sub(earlier)?, id))),
            ) {
                entries[index].text = card;
            }

            return Ok(Some(Excerpt {
                earlier: earlier as u64,
                entries,
            }));
        }

        let kept = self.kept(id, &seen)?;
        let (start, entries) = codex_calls::page(
            &kept.entries,
            &kept.cards,
            &kept.children,
            &kept.running,
            last,
            before,
        );
        Ok(Some(Excerpt {
            earlier: start as u64,
            entries,
        }))
    }

    /// The file or database session `id` is read from.
    pub(crate) fn session_file(&self, id: &SessionId) -> Option<PathBuf> {
        self.seen(None, id)?.file
    }

    /// Every entry of session `id`, without the subagents' work on their
    /// cards, shared with the memo where nothing is added: to line a replay
    /// up with. Blocks, as `transcript`.
    pub(crate) fn whole_transcript(&self, id: &SessionId) -> Result<Option<Arc<Vec<Entry>>>> {
        let Some(seen) = self.seen(None, id) else {
            return Ok(None);
        };
        if seen.agent == Agent::Agy {
            let read = self.transcript(id, usize::MAX, None)?;
            return Ok(read.map(|read| Arc::new(read.entries)));
        }

        let Kept {
            mut entries,
            cards,
            children,
            running,
        } = self.kept(id, &seen)?;
        let unshown = children
            .iter()
            .filter(|run| {
                run.session
                    .as_ref()
                    .is_none_or(|session| cards.get(session.as_ref()).is_none_or(|&call| call == 0))
            })
            .map(SubagentRun::entry);
        let added: Vec<Entry> = running
            .into_iter()
            .map(|(_, call)| call)
            .chain(unshown)
            .collect();
        if !added.is_empty() {
            Arc::make_mut(&mut entries).extend(added);
        }

        Ok(Some(entries))
    }

    /// The entries of the file `seen` as the memo keeps them, and what a
    /// Codex session's subagents add.
    fn kept(&self, id: &SessionId, seen: &Seen) -> Result<Kept> {
        let mut cards = Arc::default();
        let mut running = Vec::new();
        let entries = match (seen.agent, &seen.file) {
            (Agent::Codex, Some(file)) => {
                let read = self
                    .memos
                    .codex_transcripts
                    .update(file, |reading| codex_since(file, reading))?;
                cards = read.cards;
                running = read.running;
                read.entries
            }
            (Agent::Pi | Agent::Omp, Some(file)) => self
                .memos
                .transcripts
                .read(file, || pi(file).map(Arc::new))?,
            (Agent::Grok, Some(file)) => self
                .memos
                .transcripts
                .read(file, || grok(file).map(Arc::new))?,
            (Agent::Flsh, Some(file)) => self
                .memos
                .transcripts
                .read(file, || flsh(file).map(Arc::new))?,
            (agent, _) => bail!(
                "{}'s transcript cannot be read yet, only its title and folder",
                agent.as_ref()
            ),
        };
        let children = if seen.agent == Agent::Codex {
            let parent = id
                .as_ref()
                .strip_prefix("subagent:codex:")
                .map_or_else(|| id.clone(), Into::<SessionId>::into);
            self.codex_children(&parent)
        } else {
            Vec::new()
        };

        Ok(Kept {
            entries,
            cards,
            children,
            running,
        })
    }
}

/// A file's entries and what a Codex session's subagents add to them.
struct Kept {
    entries: Arc<Vec<Entry>>,
    cards: Arc<HashMap<String, u32>>,
    children: Vec<SubagentRun>,
    /// The calls with no output yet, by id.
    running: Vec<(String, Entry)>,
}

impl Stores {
    /// Use the invocation IDs shared by ACP and the saved Antigravity conversation.
    pub(crate) fn agy_child_cards(
        &self,
        parent: &SessionId,
        calls: &[(usize, String)],
        len: usize,
    ) -> Result<Vec<(usize, String)>> {
        let Some(database) = self.agy_database(self.agy.as_deref(), parent) else {
            return Ok(Vec::new());
        };
        let log = agy::transcript(&database, &self.memos)?;
        Ok(log.child_cards(
            &database,
            &self.memos,
            len,
            calls.iter().map(|(at, call)| (*at, call.as_str())),
        ))
    }

    /// How many native Antigravity subagents started by `calls` still run.
    pub(crate) fn agy_running_subagents(&self, parent: &SessionId, calls: &[String]) -> u32 {
        if calls.is_empty() {
            return 0;
        }
        let Some(database) = self.agy_database(self.agy.as_deref(), parent) else {
            return 0;
        };
        let Ok(log) = agy::transcript(&database, &self.memos) else {
            return 0;
        };
        log.running_children(&database, &self.memos, calls.iter().map(String::as_str))
    }

    /// The database of Antigravity conversation `id`, local or in WSL.
    pub(super) fn agy_database(&self, root: Option<&Path>, id: &SessionId) -> Option<PathBuf> {
        let wsl = (!self.in_wsl).then(super::wsl_stores).into_iter().flatten();
        root.map(|root| agy::database(root, id))
            .into_iter()
            .chain(wsl.filter_map(|(_, stores)| Some(agy::database(stores.agy.as_deref()?, id))))
            .find(|database| database.is_file())
    }
}

const HEAD_CHECK_BYTES: usize = 4096;

fn head_prefix(file: &mut File) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(0))?;
    let mut buf = vec![0u8; HEAD_CHECK_BYTES];
    let mut total = 0;

    while total < buf.len() {
        let read = file.read(&mut buf[total..])?;
        if read == 0 {
            break;
        }
        total += read;
    }

    buf.truncate(total);
    Ok(buf)
}

fn prefix_hash(head: &[u8], offset: u64) -> [u8; 32] {
    let check = usize::try_from(offset)
        .unwrap_or(head.len())
        .min(head.len());
    *blake3::hash(&head[..check]).as_bytes()
}

fn codex_relevant(line: &[u8]) -> bool {
    contains_bytes(line, b"response_item")
        || contains_bytes(line, b"user_message")
        || contains_bytes(line, b"item_completed")
        || contains_bytes(line, b"compacted")
}

/// A prompt's text from its `content`, a bare brief Beep sent ahead of it
/// tagged as Beep's context (`tags`), then a line for each picture or file
/// sent with it (`attached`).
fn prompt_of(content: &Value) -> String {
    match content {
        Value::String(text) => tags::untagged(text),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .map(tags::bare_block)
            .chain(
                parts
                    .iter()
                    .filter(|part| part["text"].is_null())
                    .flat_map(attached),
            )
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// The lines of a picture or file sent with a prompt: a picture by its key,
/// which the node finds again in the session's file, and a local picture
/// Codex read by its path, in a paragraph of its own.
fn attached(part: &Value) -> Vec<String> {
    if part["type"] == "local_image" {
        return part["path"]
            .as_str()
            .map(|path| match path.contains(char::is_whitespace) {
                true => format!("\n@\"{path}\""),
                false => format!("\n@{path}"),
            })
            .into_iter()
            .collect();
    }

    let mut lines = Vec::new();
    let _: ControlFlow<()> = each_picture(part, &mut |picture| {
        lines.push(image_line(&picture.data));
        ControlFlow::Continue(())
    });
    lines
}

/// A Codex rollout: prompts from `user_message` events (the `response_item`
/// ones also hold the context Codex adds), its replies, reasoning summaries
/// and calls, named as a subagent's steps are (`codex_run::call_title`). A
/// paginated rollout saves each call as an item instead (`codex_calls`).
/// Reads on in `state` when the file grew by append. When a read fails,
/// `state` holds what was read before it.
fn codex_since(path: &Path, state: &mut CodexTranscript) -> io::Result<()> {
    let mut file = File::open(path)?;
    let file_len = file.metadata()?.len();
    let head = head_prefix(&mut file)?;
    let grew = state.offset > 0
        && state.offset <= file_len
        && prefix_hash(&head, state.offset) == state.head_hash;
    if !grew {
        *state = CodexTranscript::default();
    }

    file.seek(SeekFrom::Start(state.offset))?;
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    let mut log: Option<codex_calls::Log> = None;

    // Forked threads start with copied parent history. Count original lines,
    // including malformed ones, before parsing only the child's own entries.
    let failed = loop {
        let raw = match read_jsonl_line(&mut reader, &mut line, MAX_LINE_BYTES) {
            Ok(Some(raw)) => raw,
            Ok(None) => break None,
            Err(error) => break Some(error),
        };
        let at = state.line_count;

        if raw.oversized {
            if !raw.complete {
                break None;
            }
            state.offset += raw.consumed as u64;
            state.line_count += 1;
            continue;
        }

        if at > 0 && raw.complete && !codex_relevant(&line) {
            state.offset += raw.consumed as u64;
            state.line_count += 1;
            continue;
        }

        let parsed = serde_json::from_slice::<Value>(&line);
        if !raw.complete && !matches!(parsed, Ok(Value::Object(_))) {
            break None;
        }

        state.offset += raw.consumed as u64;
        state.line_count += 1;

        let Ok(value) = parsed else {
            continue;
        };

        if at == 0 && value["type"] == "session_meta" {
            state.native = value["payload"]["source"].is_object();
            state.paginated = value["payload"]["history_mode"] == "paginated";
            state.cwd = value["payload"]["cwd"].as_str().unwrap_or_default().into();
            state.skip = value["payload"]["subagent_history_start_ordinal"]
                .as_u64()
                .unwrap_or(0);
            continue;
        }

        if at < state.skip {
            continue;
        }

        let log = log.get_or_insert_with(|| codex_calls::Log::of(state));

        if state.paginated && log.item(&value, &state.cwd) {
            continue;
        }

        codex_line(
            &value,
            state.native,
            Arc::make_mut(&mut log.entries),
            Arc::make_mut(&mut state.calls),
        );
        log.stamp(&value);
    };

    if let Some(log) = log {
        log.save(state);
    }
    state.head_hash = prefix_hash(&head, state.offset);

    failed.map_or(Ok(()), Err)
}

fn codex_line(
    value: &Value,
    native: bool,
    entries: &mut Vec<Entry>,
    calls: &mut HashMap<String, usize>,
) {
    let payload = &value["payload"];
    let kind = payload["type"].as_str();
    let made = match (value["type"].as_str(), kind) {
        (Some("event_msg"), Some("user_message")) => entry(
            EntryKind::User,
            &tags::untagged(payload["message"].as_str().unwrap_or_default()),
        ),
        (Some("event_msg"), Some("item_completed")) if payload["item"]["type"] == "UserMessage" => {
            entry(EntryKind::User, &prompt_of(&payload["item"]["content"]))
        }
        (Some("response_item"), Some("message")) if payload["role"] == "assistant" => entry(
            EntryKind::Agent,
            &content_text(&payload["content"]).unwrap_or_default(),
        ),
        (Some("response_item"), Some("reasoning")) => entry(
            EntryKind::Thought,
            &content_text(&payload["summary"]).unwrap_or_default(),
        ),
        (Some("response_item"), Some("function_call" | "custom_tool_call")) => {
            let name = payload["name"].as_str().unwrap_or("tool");
            let args = payload["arguments"]
                .as_str()
                .and_then(|text| serde_json::from_str::<Value>(text).ok());
            let beep = BeepTool::of_name(name).map(|beep| beep.title(args.as_ref()));
            let title = if let Some(beep) = beep {
                Some(beep)
            } else if native {
                let detail = args
                    .as_ref()
                    .and_then(|args| {
                        ["cmd", "command", "file_path", "path", "pattern", "query"]
                            .iter()
                            .find_map(|key| args[key].as_str())
                    })
                    .or_else(|| payload["input"].as_str());
                Some(detail.map_or_else(|| name.to_owned(), |detail| format!("{name}: {detail}")))
            } else {
                codex_run::call_title(payload)
            };
            if (native
                || title
                    .as_deref()
                    .is_some_and(|t| t.starts_with(STARTED_AGENT)))
                && let Some(id) = payload["call_id"].as_str()
            {
                calls.insert(id.to_owned(), entries.len());
            }
            title
                .and_then(|title| {
                    entry(
                        EntryKind::Tool,
                        &if native {
                            format!("{title} [in_progress]")
                        } else {
                            title
                        },
                    )
                })
                .map(|made| of_call(made, payload["call_id"].as_str().unwrap_or_default()))
        }
        (Some("response_item"), Some("function_call_output" | "custom_tool_call_output")) => {
            if let Some(call) = payload["call_id"]
                .as_str()
                .and_then(|id| calls.get(id))
                .and_then(|&at| entries.get_mut(at))
            {
                let output = content_text(&payload["output"])
                    .unwrap_or_else(|| payload["output"].to_string());
                if native {
                    let failed = payload["output"]["exit_code"]
                        .as_i64()
                        .is_some_and(|code| code != 0)
                        || output.lines().any(|line| {
                            ["Process exited with code", "Exit code:"]
                                .iter()
                                .any(|prefix| {
                                    line.trim()
                                        .strip_prefix(prefix)
                                        .and_then(|code| {
                                            code.trim_start_matches([' ', ':'])
                                                .split_whitespace()
                                                .next()
                                        })
                                        .and_then(|code| code.parse::<i32>().ok())
                                        .is_some_and(|code| code != 0)
                                })
                        });
                    finish_tool_call(&mut call.text, failed, &output, MAX_ENTRY);
                } else {
                    append_started_child(&mut call.text, &output, MAX_ENTRY);
                }
            }

            None
        }
        (Some("compacted"), _) => entry(EntryKind::Compacted, "[conversation compacted]"),
        _ => None,
    };
    entries.extend(made);
}

/// The most steps kept for a saved flsh subagent card; all are counted.
const FLSH_CHILD_MAX_STEPS: usize = 60;
/// The longest step title on a saved flsh subagent card.
const FLSH_CHILD_MAX_STEP: usize = 120;
/// The longest answer kept on a saved flsh subagent card.
const FLSH_CHILD_MAX_RESULT: usize = 8 * 1024;

/// A tool call's title as a saved `pi` or `flsh` transcript shows it.
fn call_title(call: &Value) -> String {
    let name = call["name"].as_str().unwrap_or("tool");
    match BeepTool::of_name(name) {
        Some(beep) => beep.title(Some(&call["arguments"])),
        None => titled_call(name, codex_run::detail(&call["arguments"]).as_deref()),
    }
}

/// A tool call entry for `pi` or `flsh`: a subagent card (and what it shows
/// of the subagent) when the call starts one, else its Beep or tool title.
fn tool_call_entry(call: &Value) -> (Option<SubagentRun>, Option<Entry>) {
    let id = call["id"].as_str().unwrap_or_default();
    let name = call["name"].as_str().unwrap_or("tool");
    if let Some(sub) = Subagent::of_call(Some(name), name, Some(&call["arguments"]), None) {
        let run = SubagentRun {
            task: sub.title,
            name: sub.name,
            model: sub.model,
            ..Default::default()
        };
        let card = run.entry();
        return (Some(run), Some(of_call(card, id)));
    }

    let made = entry(EntryKind::Tool, &call_title(call));
    (None, made.map(|made| of_call(made, id)))
}

/// A subagent card among a parsed transcript's entries, shown again once
/// its conversation is known.
struct Card {
    at: usize,
    run: SubagentRun,
}

impl Card {
    /// The card at the next entry for `run`.
    fn new(entries: &[Entry], run: SubagentRun) -> Self {
        Self {
            at: entries.len(),
            run,
        }
    }

    /// Shows its card with the conversation `link` and any work read from the
    /// child's file.
    fn apply_flsh_child(
        &mut self,
        entries: &mut [Entry],
        link: String,
        child: Option<(usize, Vec<RunStep>, Option<String>)>,
    ) {
        self.run.session = Some(link.into());
        if let Some((count, steps, result)) = child {
            self.run.count = count;
            self.run.steps = steps;
            self.run.result = result;
        }
        if let Some(entry) = entries.get_mut(self.at) {
            entry.text = self.run.entry().text;
        }
    }
}

/// A pi session: `message` lines, each a user prompt, an assistant message
/// of text, thinking and tool calls, or a tool result that marks its call.
///
/// A subagent forked from its parent (`parentSession` in its header) starts
/// with a copy of its parent's branch, stamped as the parent had it: only what
/// came after the fork is its own. The conversation of each subagent card is named once its file is found
/// (`pi::children`).
fn pi(path: &Path) -> io::Result<Vec<Entry>> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut calls: HashMap<String, usize> = HashMap::new();
    let mut cards: HashMap<String, Card> = HashMap::new();
    let mut launches = Launches::default();
    let mut id = None;
    let mut forked = None;

    for value in json_lines(path)? {
        launches.note(&value);

        if value["type"] == "session" {
            id = value["id"].as_str().map(str::to_owned);
            // Only a subagent's file (under its parent's folder) starts with
            // the parent's branch; a fork the user made keeps it as history.
            forked = value["parentSession"]
                .as_str()
                .filter(|parent| path.starts_with(Path::new(parent).with_extension("")))
                .and_then(|_| value["timestamp"].as_str().and_then(unix_millis));
        }

        if value["type"] != "message" {
            continue;
        }

        let copied = value["timestamp"]
            .as_str()
            .and_then(unix_millis)
            .zip(forked)
            .is_some_and(|(at, fork)| at < fork);
        if copied {
            continue;
        }

        let message = &value["message"];

        match message["role"].as_str() {
            Some("user") => entries.extend(entry(EntryKind::User, &prompt_of(&message["content"]))),
            Some("assistant") => {
                if let Value::Array(parts) = &message["content"] {
                    for part in parts {
                        let made = match part["type"].as_str() {
                            Some("text") => {
                                entry(EntryKind::Agent, part["text"].as_str().unwrap_or_default())
                            }
                            Some("thinking") => entry(
                                EntryKind::Thought,
                                part["thinking"].as_str().unwrap_or_default(),
                            ),
                            Some("toolCall") => {
                                let (subagent, made) = tool_call_entry(part);
                                if let Some(call) = part["id"].as_str() {
                                    match subagent {
                                        Some(run) => {
                                            cards.insert(call.to_owned(), Card::new(&entries, run));
                                        }
                                        None => {
                                            calls.insert(call.to_owned(), entries.len());
                                        }
                                    }
                                }
                                made
                            }
                            _ => None,
                        };
                        entries.extend(made);
                    }
                }

                if message["stopReason"] == "error"
                    && let Some(err) = message["errorMessage"].as_str()
                {
                    entries.extend(entry(EntryKind::Other, err));
                }
            }
            Some("toolResult") => {
                let id = message["toolCallId"].as_str().unwrap_or_default();

                if let Some(call) = calls.get(id).and_then(|&at| entries.get_mut(at)) {
                    if message["isError"] == true {
                        call.text.push_str(" (failed)");
                    } else if call.text.starts_with(STARTED_AGENT)
                        && let Some(output) = content_text(&message["content"])
                    {
                        append_started_child(&mut call.text, &output, MAX_ENTRY);
                    }
                }
            }
            _ => {}
        }
    }

    if let Some(parent) = id.filter(|_| !cards.is_empty()) {
        for (call, child) in launches.children(path) {
            if let Some(card) = cards.get_mut(&call) {
                let link = Conversation::Pi {
                    parent: &parent,
                    child: child.as_ref(),
                };
                card.apply_flsh_child(&mut entries, link.to_string(), None);
            }
        }
    }

    Ok(entries)
}

/// A Grok session's updates: its prompt in one or more `user_message_chunk`s,
/// its words and thoughts in chunks, each tool call and how it ended.
fn grok(path: &Path) -> io::Result<Vec<Entry>> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut calls: HashMap<String, usize> = HashMap::new();
    // The chunks of one message, until something else comes.
    let mut said: Option<(EntryKind, Vec<Value>)> = None;

    for value in json_lines(path)? {
        let update = &value["params"]["update"];
        let kind = match update["sessionUpdate"].as_str() {
            Some("user_message_chunk") => Some(EntryKind::User),
            Some("agent_message_chunk") => Some(EntryKind::Agent),
            Some("agent_thought_chunk") => Some(EntryKind::Thought),
            Some("tool_call" | "tool_call_update" | "turn_completed") => None,
            // Updates about the session itself do not end a message.
            _ => continue,
        };

        if said.as_ref().is_some_and(|(held, _)| Some(*held) != kind)
            && let Some((held, parts)) = said.take()
        {
            entries.extend(grok_message(held, parts));
        }

        if let Some(kind) = kind {
            let content = update["content"].clone();

            if kind == EntryKind::User && content["text"].as_str().is_some_and(tags::is_reminder) {
                continue;
            }

            match &mut said {
                Some((_, parts)) => parts.push(content),
                None => said = Some((kind, vec![content])),
            }
            continue;
        }

        let id = update["toolCallId"].as_str().unwrap_or_default();

        if update["sessionUpdate"] == "tool_call" {
            let name = update["_meta"]["x.ai/tool"]["name"]
                .as_str()
                .or_else(|| update["title"].as_str());
            let call = serde_json::json!({
                "id": id,
                "name": name,
                "arguments": update["rawInput"],
            });
            if let (_, Some(made)) = tool_call_entry(&call) {
                calls.insert(id.to_owned(), entries.len());
                entries.push(made);
            }
        } else if update["status"] == "failed"
            && let Some(call) = calls.get(id).and_then(|&at| entries.get_mut(at))
        {
            call.text.push_str(" (failed)");
        }
    }

    if let Some((held, parts)) = said {
        entries.extend(grok_message(held, parts));
    }

    Ok(entries)
}

fn grok_message(kind: EntryKind, parts: Vec<Value>) -> Option<Entry> {
    if kind == EntryKind::User {
        return entry(kind, &prompt_of(&Value::Array(parts)));
    }

    let text: String = parts
        .iter()
        .filter_map(|part| part["text"].as_str())
        .collect();
    entry(kind, &text)
}

/// A flsh session file: one line per message, `user`, `assistant` (its
/// text, `metadata.reasoning` and `toolCalls`) or `tool`. A `rewind` line
/// undoes the saved lines before it, which are left out. A `delegate` card
/// shows its subagent's conversation when flsh saved it: the call's result
/// gives the agent's short id (`Agent spawned: <name> (<short id>)`), and the
/// notice that it finished gives its whole id (`flsh_finished`).
fn flsh(path: &Path) -> io::Result<Vec<Entry>> {
    let (undone, session) = flsh_scan(path)?;
    let session = session.as_str();
    let mut entries = Vec::new();
    let mut delegations: Vec<Delegation> = Vec::new();
    let mut started: HashMap<String, usize> = HashMap::new();

    for (number, value) in json_lines(path)?.enumerate() {
        if undone.contains(&number) {
            continue;
        }

        let message = &value["message"];
        let content = message["content"].as_str().unwrap_or_default();

        match value["type"].as_str() {
            Some("user") => entries.extend(entry(EntryKind::User, &tags::untagged(content))),
            Some("assistant") => {
                let reasoning = message["metadata"]["reasoning"].as_str();
                entries.extend(entry(EntryKind::Thought, reasoning.unwrap_or_default()));
                entries.extend(entry(EntryKind::Agent, content));

                for call in message["toolCalls"].as_array().into_iter().flatten() {
                    let (run, made) = tool_call_entry(call);
                    delegations.extend(run.zip(call["id"].as_str()).map(|(run, call)| {
                        Delegation {
                            card: Card::new(&entries, run),
                            call: call.to_owned(),
                            short: None,
                            child: None,
                        }
                    }));
                    if let Some(id) = call["id"].as_str()
                        && made
                            .as_ref()
                            .is_some_and(|entry| entry.text.starts_with(STARTED_AGENT))
                    {
                        started.insert(id.to_owned(), entries.len());
                    }
                    entries.extend(made);
                }
            }
            Some("tool") => {
                if let Some(id) = message["toolCallId"].as_str() {
                    if let Some((_, short, _)) = flsh_spawned(content)
                        && let Some(one) = delegations.iter_mut().find(|one| one.call == id)
                    {
                        one.short = Some(short.to_ascii_lowercase());
                    } else if let Some(&at) = started.get(id)
                        && let Some(entry) = entries.get_mut(at)
                    {
                        append_started_child(&mut entry.text, content, MAX_ENTRY);
                    }
                }
            }
            Some("developer") => {
                let Some(uuid) = flsh_finished(content) else {
                    continue;
                };
                let simple = uuid.replace('-', "");
                let Some(key) = flsh_agent_key(uuid) else {
                    continue;
                };
                let child_path = path
                    .parent()
                    .map(|dir| dir.join(super::flsh::file_name(&key)))
                    .filter(|file| file.is_file());
                let link = flsh_conversation((session, uuid));

                if let Some((link, child_path)) = link.zip(child_path)
                    && let Some(one) = delegations.iter_mut().find(|one| {
                        one.child.is_none()
                            && one
                                .short
                                .as_deref()
                                .is_some_and(|short| simple.to_ascii_lowercase().starts_with(short))
                    })
                {
                    one.child = Some((link, child_path));
                }
            }
            _ => {}
        }
    }

    if !session.is_empty()
        && delegations
            .iter()
            .any(|one| one.child.is_none() && one.short.is_some())
        && let Some(dir) = path.parent()
    {
        let mut claimed: HashSet<PathBuf> = delegations
            .iter()
            .filter_map(|one| Some(one.child.as_ref()?.1.clone()))
            .collect();
        let siblings = flsh_children_in_dir(dir, session);

        for one in &mut delegations {
            if one.child.is_some() {
                continue;
            }
            let Some(short) = one.short.as_deref() else {
                continue;
            };
            let Some((agent, child_path)) = siblings.iter().find(|(agent, file)| {
                !claimed.contains(file)
                    && agent
                        .strip_prefix("agent_")
                        .is_some_and(|hex| hex.to_ascii_lowercase().starts_with(short))
            }) else {
                continue;
            };
            let link = Conversation::Flsh {
                parent: session,
                agent,
            }
            .to_string();
            if Conversation::try_from(link.as_str()).is_ok() {
                claimed.insert(child_path.clone());
                one.child = Some((link, child_path.clone()));
            }
        }
    }

    for mut one in delegations {
        if let Some((link, child_path)) = one.child {
            let child = read_flsh_child(&child_path).ok();
            one.card.apply_flsh_child(&mut entries, link, child);
        }
    }

    Ok(entries)
}

/// Child session files in `dir` whose header names `parent`, as `(sessionId, path)`.
fn flsh_children_in_dir(dir: &Path, parent: &str) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("jsonl") || !path.is_file() {
            continue;
        }
        let Ok(file) = File::open(&path) else {
            continue;
        };
        let mut first = String::new();
        if BufReader::new(file.take(MAX_HEAD))
            .read_line(&mut first)
            .is_err()
        {
            continue;
        }
        let Ok(header) = serde_json::from_str::<Value>(&first) else {
            continue;
        };
        if header["subtype"] != "session_metadata"
            || header["metadata"]["parent"].as_str() != Some(parent)
        {
            continue;
        }
        if let Some(id) = header["sessionId"]
            .as_str()
            .filter(|id| id.starts_with("agent_"))
        {
            found.push((id.to_owned(), path));
        }
    }

    found
}

/// The tool steps and last answer recorded in a flsh subagent's own JSONL file.
fn read_flsh_child(path: &Path) -> io::Result<(usize, Vec<RunStep>, Option<String>)> {
    let (undone, _) = flsh_scan(path)?;
    let mut count = 0usize;
    let mut dropped = 0usize;
    let mut steps: Vec<RunStep> = Vec::new();
    let mut calls: HashMap<String, usize> = HashMap::new();
    let mut result: Option<String> = None;

    for (number, value) in json_lines(path)?.enumerate() {
        if undone.contains(&number) {
            continue;
        }

        let message = &value["message"];
        match value["type"].as_str() {
            Some("user") => result = None,
            Some("assistant") => {
                let content = message["content"].as_str().unwrap_or_default().trim();
                if !content.is_empty() {
                    result = Some(cut(content, FLSH_CHILD_MAX_RESULT));
                }

                for call in message["toolCalls"].as_array().into_iter().flatten() {
                    let at = count;
                    count += 1;
                    if let Some(id) = call["id"].as_str() {
                        calls.insert(id.to_owned(), at);
                    }
                    steps.push(RunStep {
                        title: cut(&call_title(call), FLSH_CHILD_MAX_STEP),
                        done: false,
                    });
                    if steps.len() > FLSH_CHILD_MAX_STEPS {
                        steps.remove(0);
                        dropped += 1;
                    }
                }
            }
            Some("tool") => {
                if let Some(id) = message["toolCallId"].as_str()
                    && let Some(&at) = calls.get(id)
                    && let Some(index) = at.checked_sub(dropped)
                    && let Some(step) = steps.get_mut(index)
                {
                    step.done = true;
                }
            }
            _ => {}
        }
    }

    Ok((count, steps, result))
}

/// A `delegate` call and what flsh said of the agent it started.
struct Delegation {
    card: Card,
    call: String,
    /// The first 8 characters of the agent's id.
    short: Option<String>,
    /// Matched child conversation id and file path on disk, once found.
    child: Option<(String, PathBuf)>,
}

/// The id of the subagent a finished-notice to its parent names:
/// `Subagent <name> (<id>) completed:` (or `failed:`, or `was cancelled.`),
/// then its result.
fn flsh_finished(content: &str) -> Option<&str> {
    let line = content.lines().next()?.strip_prefix("Subagent ")?;
    let line = ["completed:", "failed:", "was cancelled."]
        .iter()
        .find_map(|outcome| line.strip_suffix(outcome))?;
    Some(line.trim_end().strip_suffix(')')?.rsplit_once(" (")?.1)
}

/// The lines of a flsh session a rewind undid, by their place in the file.
/// This counts as flsh does: its window holds every line but the system
/// prompt, the extra system instructions and the lines it rebuilds for each
/// turn (memories, reminders, progress, the interaction mode). A rewind
/// removes the last `dropped` of them. A compaction keeps the last `kept`
/// before it and puts its summary ahead of them, and a summary without `kept`
/// replaces the window.
fn flsh_scan(path: &Path) -> io::Result<(HashSet<usize>, String)> {
    let mut window: Vec<usize> = Vec::new();
    let mut undone = HashSet::new();
    let mut session = String::new();

    for (number, value) in json_lines(path)?.enumerate() {
        if session.is_empty()
            && value["subtype"] == "session_metadata"
            && let Some(id) = value["sessionId"].as_str()
        {
            session = id.to_owned();
        }

        let message = &value["message"];
        let developer = match value["type"].as_str() {
            Some("user" | "assistant" | "tool") => None,
            Some("developer") => Some(message["tag"].as_str()),
            _ => continue,
        };
        let tag = developer.flatten();

        if matches!(
            tag,
            Some(
                "acp_system_instructions"
                    | "memory"
                    | "reminder"
                    | "agent_progress"
                    | "interaction_mode"
            )
        ) {
            continue;
        }

        let number_in = |field: &str| {
            message["metadata"][field]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
        };

        match tag {
            Some("rewind") if number_in("dropped").is_some() => {
                let dropped = number_in("dropped").unwrap_or_default();
                let keep = window.len().saturating_sub(dropped);
                undone.extend(window.split_off(keep));
            }
            Some("summary" | "native_compaction") => match number_in("kept") {
                Some(kept) => {
                    let tail = window.split_off(window.len().saturating_sub(kept));
                    window.clear();
                    window.push(number);
                    window.extend(tail);
                }
                None if tag == Some("summary") => {
                    window.clear();
                    window.push(number);
                }
                None => window.push(number),
            },
            _ => window.push(number),
        }
    }

    Ok((undone, session))
}

#[cfg(test)]
#[path = "../../tests/logs_found_transcript.rs"]
mod tests;
