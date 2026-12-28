//! A transcript at a lower `Detail`: tool entries without their bodies
//! (`slim`), and runs of tools or a finished turn's steps as one fold
//! (`project`). The apps read the kept lines and count the folded calls by
//! their own rules (`agentlog.ts`, `agentturns.ts`, `artifacts-state.ts`,
//! `worktree-state.ts`), so the rules here follow those.

use crate::text::cut_str;
use beep_proto::{
    AgentToolCall, Fold, FoldKind,
    node::agent::{Detail, Entry, EntryKind},
};
use regex::Regex;
use serde_json::{Map, Value};
use std::{borrow::Cow, collections::HashSet, sync::LazyLock};

/// The longest input string a slim call keeps, in bytes.
const MAX_VALUE: usize = 200;
/// The longest folder a slim call keeps, whole: a cut path names another one.
const MAX_FOLDER: usize = 4096;
/// The most folders a fold names.
const MAX_FOLDERS: usize = 8;
/// The input keys that name the folder a call works in.
const FOLDER_KEYS: [&str; 3] = ["workdir", "cwd", "working_directory"];
/// The other input keys closed rows read.
const ROW_KEYS: [&str; 5] = [
    "description",
    "run_in_background",
    "machine",
    "id",
    "session",
];

fn regex(pattern: &str) -> Regex {
    #[expect(clippy::expect_used, reason = "the patterns are constants")]
    Regex::new(pattern).expect("a valid pattern")
}

macro_rules! pattern {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| regex($pattern));
    };
}

pattern!(IMAGE, r"^\[image: .+\]$");
pattern!(STATUS, r" \[(pending|in_progress|completed|failed)\](\n|$)");
pattern!(
    MCP,
    r"^mcp(__[A-Za-z0-9_-]+?__|\.[A-Za-z0-9_-]+\.)[A-Za-z0-9_-]"
);
pattern!(AGY_MCP, r"^MCP Tool \S");
pattern!(NAMED, r"^([A-Za-z]+): ");
pattern!(WEB_SEARCH, r"(?i)^web search\b");
pattern!(TARGET_NAME, r"^[A-Za-z]+:? ");
pattern!(STEPS, r"^\[steps\] \d+$");
pattern!(STEP, r"^\[step (pending|in_progress|completed|failed)\] ");
pattern!(SENT, r"^\[sent\] \d+ \d+$");
pattern!(DIFF, r"^\[diff\] (.+) \+\d+ -\d+$");
pattern!(CHANGED, r"^\(changed (.+)\)$");
pattern!(
    ARTIFACT_TITLE,
    r"(?i)^(Artifact|Write(?:_?(?:to_)?file)?|Edit(?:_?file)?|MultiEdit|Create(?:_?file)?|Update|(?:multi_)?replace_file_content)\b:?\s+(\S.*)$"
);
pattern!(
    EDIT_TOOL,
    r"(?i)^(?:write(?:_?(?:to_)?file)?|edit(?:_?file)?|multiedit|create(?:_?file)?|update|(?:multi_)?replace_file_content)$"
);
pattern!(FILE_TITLE, r"^File\s+(\S.*)$");
pattern!(
    ARTIFACT_LINK,
    r#"https://claude\.ai/[^\s"'<>)\]`]*artifact/[^\s"'<>)\]`]+"#
);
pattern!(
    EXIT_CODE,
    r"(?i-u)\b(?:exit(?:ed with)?(?:\s+(?:code|status))?|status)\s*:?\s*-?\d+\b"
);
pattern!(
    DEVICE_CALL,
    r"^Beep: (?:(?:Boot|Shut down|Show|Capture|Tap|Swipe|Type into) .+? on [^\s:]+(?:: (?s:.*))?|Press \S+ on .+? on [^\s:]+)$"
);
pattern!(
    WORKTREE,
    r"^worktree(?:: Worktree (?:create|switch|list|status))?$"
);
pattern!(MOVES, r"^(?:Enter|Exit)Worktree\b");
pattern!(WORKTREE_WORD, r"(?i-u)\bworktree\b");
pattern!(WORD, r#"[^\s"'`;|&()<>=,]+"#);

/// The kind of call an entry's title names, as `toolKind` in the apps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, strum::Display)]
#[strum(serialize_all = "lowercase")]
pub(crate) enum ToolKind {
    Command,
    Edit,
    Read,
    Search,
    Web,
    Beep,
    Mcp,
    Other,
}

impl ToolKind {
    /// The kind of the tool entry `text`.
    fn of(text: &str) -> Self {
        Self::of_title(&Tool::read(text).title)
    }

    fn of_title(title: &str) -> Self {
        let title = title.trim();

        if MCP.is_match(title) || AGY_MCP.is_match(title) {
            return Self::Mcp;
        }

        if let Some(named) = NAMED.captures(title) {
            return Self::named(&named[1]).unwrap_or(Self::Other);
        }

        if WEB_SEARCH.is_match(title) {
            return Self::Web;
        }

        let first = title.split(char::is_whitespace).next().unwrap_or_default();
        Self::named(first).unwrap_or(Self::Command)
    }

    fn named(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "beep" => Self::Beep,
            "bash" | "shell" | "exec" | "run" | "terminal" | "execute" => Self::Command,
            "edit" | "multiedit" | "write" | "notebookedit" | "delete" | "move" | "create"
            | "patch" => Self::Edit,
            "read" | "view" | "cat" | "open" => Self::Read,
            "grep" | "glob" | "search" | "find" | "ls" | "list" | "rg" => Self::Search,
            "webfetch" | "websearch" | "fetch" => Self::Web,
            _ => return None,
        })
    }
}

/// A tool entry's text, read as `parseTool` reads it without its image lines.
struct Tool<'a> {
    title: Cow<'a, str>,
    /// Empty when the text does not say.
    status: &'a str,
    output: Vec<&'a str>,
    /// It shows a picture.
    images: bool,
}

impl<'a> Tool<'a> {
    fn read(text: &'a str) -> Self {
        let images = text.lines().any(is_image);

        let (title, status, rest) = if let Some(found) = STATUS.captures(text) {
            let (marker, [status, _]) = found.extract();
            let at = found.get_match().start();
            (&text[..at], status, &text[at + marker.len()..])
        } else {
            // With no output, the image lines are the only ones after the title.
            let mut title = text.trim_end();
            while let Some((head, _)) = title.rsplit_once('\n').filter(|(_, last)| is_image(last)) {
                title = head.trim_end();
            }
            match title.strip_suffix(" (failed)") {
                Some(title) => (title, "failed", ""),
                None => (title, "", ""),
            }
        };

        Self {
            title: plain_title(title),
            status,
            output: rest.lines().filter(|line| !is_image(line)).collect(),
            images,
        }
    }

    fn failed(&self) -> bool {
        self.status == "failed"
    }

    fn running(&self) -> bool {
        matches!(self.status, "pending" | "in_progress")
    }

    /// A call the apps read the chat's worktree from.
    fn moves(&self) -> bool {
        let title = self.title.as_ref();

        WORKTREE.is_match(title)
            || MOVES.is_match(title)
            || (ToolKind::of_title(title) == ToolKind::Command && WORKTREE_WORD.is_match(title))
    }

    fn subagent(&self) -> bool {
        self.output.first().is_some_and(|line| STEPS.is_match(line))
    }

    /// The call published or wrote a file the Artifacts tab lists.
    fn artifact(&self, name: Option<&str>) -> bool {
        if self.failed() || self.running() {
            return false;
        }

        let first = self.title.split('\n').next().unwrap_or_default();
        let named = if let Some(titled) = ARTIFACT_TITLE.captures(first) {
            titled.get(2)
        } else if name.is_some_and(|name| EDIT_TOOL.is_match(name)) {
            FILE_TITLE.captures(first).and_then(|file| file.get(1))
        } else {
            None
        };

        named.is_some_and(|file| artifact_file(file.as_str()))
            || self.output.iter().any(|line| {
                CHANGED
                    .captures(line.trim())
                    .or_else(|| DIFF.captures(line))
                    .is_some_and(|file| artifact_file(&file[1]))
            })
    }

    /// Which lines of the output a closed row, or a reader of the whole log,
    /// takes something from.
    fn kept(&self) -> Vec<bool> {
        let title = self.title.as_ref();

        // The apps parse a worktree call's whole output.
        if WORKTREE.is_match(title) || MOVES.is_match(title) {
            return vec![true; self.output.len()];
        }

        let mut kept: Vec<bool> = self
            .output
            .iter()
            .map(|line| DIFF.is_match(line) || CHANGED.is_match(line.trim()))
            .collect();

        for line in kept.iter_mut().take(self.header()) {
            *line = true;
        }

        if self.output.first().is_some_and(|line| SENT.is_match(line)) {
            kept[0] = true;
        }

        let publishes = ARTIFACT_TITLE
            .captures(title.split('\n').next().unwrap_or_default())
            .is_some_and(|titled| &titled[1] == "Artifact");
        if publishes
            && let Some(at) = self
                .output
                .iter()
                .position(|line| ARTIFACT_LINK.is_match(line))
        {
            kept[at] = true;
        }

        // A row shows the first exit code or the last one.
        if self.failed() && !self.subagent() {
            let output = self.output.join("\n");
            let mut found = EXIT_CODE.find_iter(&output);
            let first = found.next();

            for hit in first.into_iter().chain(found.last()) {
                let line = |at: usize| output[..at].matches('\n').count();
                for line in &mut kept[line(hit.start())..=line(hit.end())] {
                    *line = true;
                }
            }
        }

        kept
    }

    /// The lines of a subagent's card before its answer, as `subagent` in
    /// the apps walks them. 0 for any other call.
    fn header(&self) -> usize {
        if !self.subagent() {
            return 0;
        }

        let mut at = 1;
        let mut lines = self.output.iter().skip(1).peekable();

        while lines.next_if(|line| STEP.is_match(line)).is_some() {
            at += 1;
        }

        let mut child = false;
        for mark in ["[agent] ", "[session] ", "[child] ", "[spend] ", "[model] "] {
            if mark == "[spend] " && !child {
                continue;
            }

            if lines.next_if(|line| line.starts_with(mark)).is_some() {
                child |= mark == "[child] ";
                at += 1;
            }
        }

        at
    }
}

fn is_image(line: &str) -> bool {
    IMAGE.is_match(line.trim())
}

/// The title without the backticks its first line quotes names in.
fn plain_title(title: &str) -> Cow<'_, str> {
    let title = title.trim();

    if title.starts_with("Beep: ") || !title.contains('`') {
        return Cow::Borrowed(title);
    }

    let (first, rest) = title.split_at(title.find('\n').unwrap_or(title.len()));
    let mut parts: Vec<&str> = first.split('`').collect();
    // An odd backtick at the end quotes nothing.
    let open = if parts.len().is_multiple_of(2) {
        parts.pop()
    } else {
        None
    };
    let mut plain = parts.concat();

    if let Some(open) = open {
        plain.push('`');
        plain.push_str(open);
    }

    plain.push_str(rest);
    Cow::Owned(plain)
}

fn artifact_file(name: &str) -> bool {
    let name = name.trim();
    let file = name.rsplit('/').next().unwrap_or_default();

    file.rsplit_once('.').is_some_and(|(stem, extension)| {
        !stem.is_empty()
            && matches!(
                extension.to_ascii_lowercase().as_str(),
                "html"
                    | "htm"
                    | "md"
                    | "markdown"
                    | "svg"
                    | "png"
                    | "jpg"
                    | "jpeg"
                    | "gif"
                    | "webp"
                    | "pdf"
                    | "xlsx"
                    | "csv"
                    | "tsv"
            )
    })
}

/// A call's input as an object; `None` when it was cut or is not one.
fn input(call: Option<&AgentToolCall>) -> Option<Map<String, Value>> {
    let call = call.filter(|call| !call.input_truncated)?;
    match serde_json::from_str(call.input.as_deref()?).ok()? {
        Value::Object(input) => Some(input),
        _ => None,
    }
}

/// The key a wrapped MCP call holds the tool's own arguments in (Codex, then
/// Antigravity).
fn wrapped(input: &Map<String, Value>) -> Option<&'static str> {
    if input.get("tool").is_some_and(Value::is_string) {
        Some("arguments")
    } else if input.get("ToolName").is_some_and(Value::is_string) {
        Some("Arguments")
    } else {
        None
    }
}

fn runs_in_background(call: Option<&AgentToolCall>) -> bool {
    let Some(input) = input(call) else {
        return false;
    };
    let args = wrapped(&input)
        .and_then(|key| input.get(key)?.as_object())
        .unwrap_or(&input);

    args.get("run_in_background") == Some(&Value::Bool(true))
}

/// A kept value: a scalar, or a command's words, within `MAX_VALUE` bytes.
fn short(value: &Value) -> Option<Value> {
    match value {
        Value::String(text) => Some(cut_str(text, MAX_VALUE).into()),
        Value::Bool(_) | Value::Number(_) => Some(value.clone()),
        Value::Array(words) => {
            let mut room = MAX_VALUE;
            let mut kept = Vec::new();

            for word in words {
                let word = cut_str(word.as_str()?, room);
                room -= word.len();
                kept.push(Value::from(word));
                if room == 0 {
                    break;
                }
            }

            Some(Value::Array(kept))
        }
        Value::Null | Value::Object(_) => None,
    }
}

/// The keys of `input` closed rows read, with `command` when the row has no
/// other name.
fn row_keys(input: &Map<String, Value>, command: bool) -> Map<String, Value> {
    input
        .iter()
        .filter(|(key, _)| {
            let key = key.as_str();
            ROW_KEYS.contains(&key) || FOLDER_KEYS.contains(&key) || (command && key == "command")
        })
        .filter_map(|(key, value)| {
            let kept = if FOLDER_KEYS.contains(&key.as_str()) {
                value
                    .as_str()
                    .filter(|folder| folder.len() <= MAX_FOLDER)
                    .map(Value::from)
            } else {
                short(value)
            };
            Some((key.clone(), kept?))
        })
        .collect()
}

fn slim_input(input: &Map<String, Value>, command: bool) -> Map<String, Value> {
    let mut kept = row_keys(input, command);

    if let Some(nested) = wrapped(input) {
        for key in ["server", "tool", "ServerName", "ToolName"] {
            if let Some(name) = input.get(key).filter(|name| name.is_string()) {
                kept.extend(short(name).map(|name| (key.to_owned(), name)));
            }
        }

        if let Some(args) = input.get(nested).and_then(Value::as_object) {
            kept.insert(nested.to_owned(), Value::Object(row_keys(args, command)));
        }
    }

    kept
}

/// Takes the body from `call`, and whether anything went.
fn slim_call(call: &mut AgentToolCall) -> bool {
    let mut cut = call.result.take().is_some();
    call.result_truncated = false;

    let whole = input(Some(call));
    let kept = whole
        .as_ref()
        .map(|input| slim_input(input, call.name.is_none()));

    if whole != kept || (whole.is_none() && call.input.is_some()) {
        cut = true;
        call.input = kept
            .filter(|input| !input.is_empty())
            .map(|input| Value::Object(input).to_string());
        call.input_truncated = false;
    }

    cut
}

/// `entry` without the body of its call, and with only what a closed row reads.
pub(crate) fn slim(entry: &Entry) -> Entry {
    let mut slim = entry.clone();

    if entry.kind != EntryKind::Tool {
        return slim;
    }

    let tool = Tool::read(&entry.text);
    let kept = tool.kept();
    let mut omitted = slim.tool.as_mut().is_some_and(slim_call);

    if kept.contains(&false) {
        omitted = true;
        // The title's lines, then the output's kept ones and every image line.
        let head = STATUS
            .find(&entry.text)
            .map_or(entry.text.len(), |status| status.end());
        let (head, rest) = entry.text.split_at(head);
        let mut kept = kept.into_iter();
        let mut text = head.trim_end_matches('\n').to_owned();

        for line in rest.lines() {
            if is_image(line) || kept.next() == Some(true) {
                text.push('\n');
                text.push_str(line);
            }
        }

        slim.text = text;
    }

    if omitted {
        slim.tool.get_or_insert_default().omitted = true;
    }

    slim
}

/// Positions `entry` stands for: `fold.len`, else 1.
pub(crate) fn span(entry: &Entry) -> u64 {
    entry.fold.as_ref().map_or(1, |fold| u64::from(fold.len))
}

/// Notes and compactions, which the apps draw as notes.
fn is_note(entry: &Entry) -> bool {
    matches!(entry.kind, EntryKind::Other | EntryKind::Compacted)
}

/// A call the apps show, or read facts from, while its turn is folded.
fn stays(entry: &Entry) -> bool {
    let tool = Tool::read(&entry.text);
    let call = entry.tool.as_ref();

    tool.running()
        || tool.moves()
        || tool.images
        || tool.subagent()
        || DEVICE_CALL.is_match(&tool.title)
        || tool.artifact(call.and_then(|call| call.name.as_deref()))
        || runs_in_background(call)
}

/// Which entries of one turn fold at `level`, where the turn ends as `end`.
fn foldable(turn: &[Entry], level: Detail, end: End) -> Vec<bool> {
    // The answer is the agent text the turn ends with, before its last notes,
    // as `splitTurns` in the apps. A cut turn has none yet.
    let after = turn
        .iter()
        .rposition(|entry| !is_note(entry))
        .map_or(0, |at| at + 1);
    let answer = if end == End::Cut {
        after
    } else {
        turn[..after]
            .iter()
            .rposition(|entry| entry.kind != EntryKind::Agent)
            .map_or(0, |at| at + 1)
    };
    let last_message = (end != End::Cut && answer == after)
        .then(|| {
            turn.iter()
                .rposition(|entry| entry.kind == EntryKind::Agent)
        })
        .flatten();
    // The call in progress while the turn runs, and after it the error it
    // ended on.
    let last_call = (end != End::Cut)
        .then(|| turn.iter().rposition(|entry| entry.kind == EntryKind::Tool))
        .flatten()
        .filter(|&at| end == End::Running || Tool::read(&turn[at].text).failed());

    turn.iter()
        .enumerate()
        .map(|(at, entry)| match entry.kind {
            EntryKind::Tool => Some(at) != last_call && !stays(entry),
            // The thought still arriving is the last entry, with no length.
            EntryKind::Thought => {
                let live = end == End::Running && at + 1 == turn.len() && entry.ms.is_none();
                !live && !entry.text.lines().any(is_image)
            }
            EntryKind::Agent => {
                level == Detail::Turns
                    && !(answer..after).contains(&at)
                    && Some(at) != last_message
                    && !entry.text.lines().any(is_image)
            }
            _ => false,
        })
        .collect()
}

/// The folders a call names, as `places` and `workingDirectory` in the apps
/// find them: the absolute paths in its title, the folders of its diffs, its
/// working directory and the folder of the file it edits. A relative one is in
/// the session's folder.
fn folders(entry: &Entry, tool: &Tool<'_>, kind: ToolKind) -> Vec<String> {
    let mut found = Vec::new();

    if tool.failed() {
        return found;
    }

    let mut add = |folder: &str| {
        let folder = folder.trim_end_matches('/');
        if !folder.is_empty() {
            found.push(folder.to_owned());
        }
    };

    for word in WORD.find_iter(&tool.title).map(|word| word.as_str()) {
        if word.starts_with('/') {
            add(word);
        }
    }

    for diff in tool.output.iter().filter_map(|line| DIFF.captures(line)) {
        add(parent(&diff[1]));
    }

    let input = input(entry.tool.as_ref());

    // A Beep tool naming a machine works in that machine's folder.
    let elsewhere = input.as_ref().is_some_and(|input| {
        input
            .get("machine")
            .and_then(Value::as_str)
            .is_some_and(|machine| !machine.is_empty())
    });
    if let Some(input) = input.as_ref().filter(|_| !elsewhere)
        && let Some(folder) = FOLDER_KEYS
            .iter()
            .filter_map(|key| input.get(*key)?.as_str())
            .find(|folder| !folder.is_empty())
    {
        add(folder);
    }

    if kind == ToolKind::Edit {
        let file = input.as_ref().and_then(|input| {
            ["file_path", "path", "notebook_path"]
                .iter()
                .find_map(|key| input.get(*key)?.as_str())
        });
        if let Some(file) = file.filter(|file| file.starts_with('/')) {
            add(parent(file));
        } else {
            let first = tool.title.lines().next().unwrap_or_default();
            let target = TARGET_NAME.replace(first, "");
            if target.starts_with('/') {
                add(parent(&target));
            }
        }
    }

    found
}

/// The folder of `file`, `.` for a bare name.
fn parent(file: &str) -> &str {
    file.rsplit_once('/').map_or(".", |(folder, _)| folder)
}

/// The one entry that stands for `entries`.
fn fold(entries: &[Entry], kind: FoldKind) -> Entry {
    let mut fold = Fold {
        kind,
        len: u32::try_from(entries.len()).unwrap_or(u32::MAX),
        ..Fold::default()
    };
    let (mut edited, mut read) = (HashSet::new(), HashSet::new());
    let mut first = None;

    for entry in entries {
        fold.started_at = fold.started_at.or(entry.sent_at);
        fold.ended_at = entry.sent_at.or(fold.ended_at);

        match entry.kind {
            EntryKind::Agent => fold.messages += 1,
            EntryKind::Thought => {
                fold.thoughts += 1;
                fold.thought_ms = fold.thought_ms.saturating_add(entry.ms.unwrap_or(0));
            }
            EntryKind::Tool => {
                first.get_or_insert(entry.tool.as_ref().map_or(0, |call| call.call));

                let tool = Tool::read(&entry.text);
                let kind = ToolKind::of_title(&tool.title);
                let target = || TARGET_NAME.replace(&tool.title, "").into_owned();

                match kind {
                    ToolKind::Command => fold.commands += 1,
                    ToolKind::Edit => {
                        edited.insert(target());
                    }
                    ToolKind::Read => {
                        read.insert(target());
                    }
                    ToolKind::Search => fold.searches += 1,
                    ToolKind::Web => fold.web += 1,
                    ToolKind::Beep => fold.beep += 1,
                    ToolKind::Mcp | ToolKind::Other => fold.other += 1,
                }

                if tool.failed() {
                    match kind {
                        ToolKind::Command => fold.failed_commands += 1,
                        _ => fold.failed_other += 1,
                    }
                }

                for folder in folders(entry, &tool, kind) {
                    fold.folders.retain(|had| *had != folder);
                    fold.folders.push(folder);
                    if fold.folders.len() > MAX_FOLDERS {
                        fold.folders.remove(0);
                    }
                }
            }
            _ => {}
        }
    }

    fold.first = first.unwrap_or(0);
    fold.edits = u32::try_from(edited.len()).unwrap_or(u32::MAX);
    fold.reads = u32::try_from(read.len()).unwrap_or(u32::MAX);

    let mut entry = Entry::new(EntryKind::Folded, String::new());
    entry.fold = Some(fold);
    entry
}

/// How the entries given to `project` end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    /// The newest turn runs.
    Running,
    /// The last turn is finished.
    Done,
    /// More entries of the last turn follow these.
    Cut,
}

/// `entries` at `detail`. `_earlier` is the position of the first; folds keep
/// their places by their lengths, so nothing needs it. Folds never start or
/// end inside another.
pub(crate) fn project(entries: &[Entry], _earlier: u64, end: End, detail: Detail) -> Vec<Entry> {
    match detail {
        Detail::Full => return entries.to_vec(),
        Detail::Slim => return entries.iter().map(slim).collect(),
        Detail::Runs | Detail::Turns => {}
    }

    let mut shown = Vec::new();
    let mut at = 0;

    for turn in entries.chunk_by(|_, next| next.kind != EntryKind::User) {
        at += turn.len();
        let end = if at == entries.len() { end } else { End::Done };
        let level = if end == End::Running {
            Detail::Runs
        } else {
            detail
        };
        let kind = match level {
            Detail::Turns => FoldKind::Turn,
            _ => FoldKind::Run,
        };
        let folds = foldable(turn, level, end);
        let mut start = 0;

        for stretch in folds.chunk_by(|a, b| a == b) {
            let entries = &turn[start..start + stretch.len()];
            start += stretch.len();

            if stretch.first() == Some(&true) && entries.len() > 1 {
                shown.push(fold(entries, kind));
            } else {
                shown.extend(entries.iter().map(slim));
            }
        }
    }

    shown
}

#[cfg(test)]
#[path = "../tests/agents_detail.rs"]
mod tests;
