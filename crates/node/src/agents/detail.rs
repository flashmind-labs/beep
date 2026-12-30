//! A transcript at a lower `Detail`: tool entries without their bodies
//! (`slim`), and runs of tools or a finished turn's steps as one fold
//! (`project`). The apps read the kept lines and count the folded calls by
//! their own rules (`agentlog.ts`, `agentturns.ts`, `artifacts-state.ts`,
//! `worktree-state.ts`), so the rules here follow those.

use crate::{calls::Tool as BeepTool, text::cut_str};
use beep_proto::{
    AgentToolCall, Fold, FoldKind,
    node::agent::{Detail, Entry, EntryKind, Presence, SessionSource, State, Status},
};
use regex::Regex;
use serde_json::{Map, Value};
use std::{borrow::Cow, collections::HashSet, sync::LazyLock};

/// The longest input string a slim call keeps, in bytes.
const MAX_VALUE: usize = 200;
/// The longest folder a slim call keeps, whole: a cut path names another one.
const MAX_FOLDER: usize = 4096;
/// The tools harnesses ask the user with: Claude Code's, Codex's two,
/// pi's and flsh's `ask_user`, Antigravity's and OpenCode's.
const ASKING: [&str; 6] = [
    "AskUserQuestion",
    "request_user_input",
    "request_user_input_async",
    "ask_user",
    "ask_question",
    "question",
];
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

pattern!(BEEP_ASK, r"^Beep: Ask(?::|$)");
pattern!(IMAGE, r"^\[image: .+\]$");
pattern!(STATUS, r" \[(pending|in_progress|completed|failed)\](\n|$)");
pattern!(
    MCP,
    r"^mcp(__[A-Za-z0-9_-]+?__|\.[A-Za-z0-9_-]+\.)[A-Za-z0-9_-]"
);
pattern!(AGY_MCP, r"^MCP Tool \S");
pattern!(NAMED, r"^([A-Za-z][A-Za-z_]*): ");
pattern!(WEB_SEARCH, r"(?i)^web search\b");
pattern!(TARGET_NAME, r"^[A-Za-z][A-Za-z_]*:? ");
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
pattern!(
    NESTED,
    r"^((?:.*?/)?\.(?:worktrees|claude/worktrees)/[^/]+)"
);
pattern!(
    EDITING,
    r"(?i-u)^(?:Edit|Write|Create|Delete|Move|apply_patch)\b"
);
pattern!(
    WARNING,
    r"(?m)^\s*(?:Warning: |API Error: |\x{26a0}\x{fe0f}?\s)"
);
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
    #[cfg(test)]
    fn of(text: &str) -> Self {
        Self::of_title(&Tool::read(text).title)
    }

    fn of_title(title: &str) -> Self {
        let title = title.trim();

        if MCP.is_match(title) || AGY_MCP.is_match(title) {
            return Self::Mcp;
        }

        if let Some(named) = NAMED.captures(title) {
            let name = &named[1];
            if let Some(kind) = Self::named(name) {
                return kind;
            }
            if !name.contains('_') {
                return Self::Other;
            }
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
            "bash" | "shell" | "exec" | "run" | "terminal" | "execute" | "run_command"
            | "execute_command" | "command_status" | "send_command_input" | "bash_command"
            | "shell_command" | "run_shell" => Self::Command,
            "edit"
            | "multiedit"
            | "write"
            | "notebookedit"
            | "delete"
            | "move"
            | "create"
            | "patch"
            | "edit_file"
            | "write_file"
            | "write_to_file"
            | "create_file"
            | "delete_file"
            | "move_file"
            | "replace_file_content"
            | "multi_replace_file_content"
            | "apply_patch"
            | "notebook_edit"
            | "patch_file" => Self::Edit,
            "read" | "view" | "cat" | "open" | "read_file" | "view_file" | "view_file_outline"
            | "view_code_item" | "cat_file" | "open_file" | "read_terminal" => Self::Read,
            "grep" | "glob" | "search" | "find" | "ls" | "list" | "rg" | "grep_search"
            | "find_by_name" | "list_dir" | "list_files" | "glob_files" | "search_files"
            | "file_search" | "code_search" | "ripgrep" => Self::Search,
            "webfetch" | "websearch" | "fetch" | "web_fetch" | "web_search"
            | "read_url_content" | "search_web" | "fetch_url" => Self::Web,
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

        // `parseTool` strips the backticks only from a title with a status.
        let (title, status, rest) = if let Some(found) = STATUS.captures(text) {
            let (marker, [status, _]) = found.extract();
            let at = found.get_match().start();
            (plain_title(&text[..at]), status, &text[at + marker.len()..])
        } else {
            // With no output, the image lines are the only ones after the title.
            let mut title = text.trim_end();
            while let Some((head, _)) = title.rsplit_once('\n').filter(|(_, last)| is_image(last)) {
                title = head.trim_end();
            }
            match title.strip_suffix(" (failed)") {
                Some(title) => (Cow::Borrowed(title.trim()), "failed", ""),
                None => (Cow::Borrowed(title.trim()), "", ""),
            }
        };

        Self {
            title,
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
        MOVES.is_match(&self.title) || WORKTREE_WORD.is_match(&self.title)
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

        // A subagent's answer goes whole: its card loads it when opened.
        let answers = !self.subagent();
        let mut kept: Vec<bool> = self
            .output
            .iter()
            .map(|line| answers && (DIFF.is_match(line) || CHANGED.is_match(line.trim())))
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
        if answers
            && publishes
            && let Some(at) = self
                .output
                .iter()
                .position(|line| ARTIFACT_LINK.is_match(line))
        {
            kept[at] = true;
        }

        // A row shows the first exit code or the last one.
        if answers && self.failed() {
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

/// The kept value of `key`: a scalar, or a command's words, within
/// `MAX_VALUE` bytes.
fn short(key: &str, value: &Value) -> Option<Value> {
    match value {
        Value::String(text) if key == "description" && text.len() > MAX_VALUE => {
            let start = cut_str(text, MAX_VALUE - '…'.len_utf8());
            Some(format!("{start}…").into())
        }
        Value::String(text) => Some(cut_str(text, MAX_VALUE).into()),
        Value::Bool(_) | Value::Number(_) => Some(value.clone()),
        Value::Array(words) => {
            let mut room = MAX_VALUE;
            let mut kept = Vec::new();

            for word in words {
                let word = word.as_str()?;
                let start = cut_str(word, room);
                if start.is_empty() && (room == 0 || !word.is_empty()) {
                    break;
                }
                room -= start.len();
                kept.push(Value::from(start));
            }

            Some(Value::Array(kept))
        }
        Value::Null | Value::Object(_) => None,
    }
}

/// The keys of `input` closed rows read, with `command` when the row has no
/// other name. The apps read `cmd` as a command too.
fn row_keys(input: &Map<String, Value>, command: bool) -> Map<String, Value> {
    let mut kept: Map<String, Value> = input
        .iter()
        .filter(|(key, _)| {
            let key = key.as_str();
            ROW_KEYS.contains(&key) || FOLDER_KEYS.contains(&key)
        })
        .filter_map(|(key, value)| {
            let kept = if FOLDER_KEYS.contains(&key.as_str()) {
                value
                    .as_str()
                    .filter(|folder| folder.len() <= MAX_FOLDER)
                    .map(Value::from)
            } else {
                short(key, value)
            };
            Some((key.clone(), kept?))
        })
        .collect();

    let words = input
        .get("command")
        .filter(|words| !words.is_null())
        .or_else(|| input.get("cmd"));
    if command && let Some(words) = words.and_then(|words| short("command", words)) {
        kept.insert("command".to_owned(), words);
    }

    kept
}

fn slim_input(input: &Map<String, Value>, command: bool) -> Map<String, Value> {
    let mut kept = row_keys(input, command);

    if let Some(nested) = wrapped(input) {
        for key in ["server", "tool", "ServerName", "ToolName"] {
            if let Some(name) = input.get(key).filter(|name| name.is_string()) {
                kept.extend(short(key, name).map(|name| (key.to_owned(), name)));
            }
        }

        if let Some(args) = input.get(nested).and_then(Value::as_object) {
            kept.insert(nested.to_owned(), Value::Object(row_keys(args, command)));
        }
    }

    kept
}

/// `call` without its body, and whether anything went. The body is not copied.
fn slim_call(call: &AgentToolCall) -> (AgentToolCall, bool) {
    let whole = input(Some(call));
    let kept = whole
        .as_ref()
        .map(|input| slim_input(input, call.name.is_none()));
    let changed = whole != kept || (whole.is_none() && call.input.is_some());
    let went = changed || call.result.is_some();

    let (input, input_truncated) = if changed {
        let kept = kept.filter(|input| !input.is_empty());
        (kept.map(|input| Value::Object(input).to_string()), false)
    } else {
        (call.input.clone(), call.input_truncated)
    };
    let slim = AgentToolCall {
        name: call.name.clone(),
        input,
        input_truncated,
        result: None,
        result_truncated: false,
        omitted: call.omitted || went,
        call: call.call,
    };

    (slim, went)
}

/// The call asks the user something: by its tool's name, else by its title
/// or by an input that wraps Beep's `ask_user`.
fn asks_user(name: Option<&str>, title: &str, input: Option<&Value>) -> bool {
    // A title names the tool only when the call has no name of its own.
    let titled = || {
        let head = title.split_once(':').map_or(title, |(head, _)| head);
        name.is_none() && ASKING.contains(&head.trim())
    };

    name.is_some_and(|name| ASKING.contains(&name))
        || BEEP_ASK.is_match(title)
        || BeepTool::of_call(name, title, None, input) == Some(BeepTool::AskUser)
        || titled()
}

/// Whether the tool entry `entry`, read as `tool`, asks the user.
fn asking(entry: &Entry, tool: &Tool<'_>) -> bool {
    let call = entry.tool.as_ref();
    let name = call.and_then(|call| call.name.as_deref());

    // The input is parsed only when it can wrap the tool.
    asks_user(name, &tool.title, None)
        || call
            .and_then(|call| call.input.as_deref())
            .filter(|input| input.contains("ask_user"))
            .and_then(|input| serde_json::from_str(input).ok())
            .is_some_and(|input| asks_user(name, &tool.title, Some(&input)))
}

/// Whether the call of `entry` has a hash to open it by.
fn opens(entry: &Entry) -> bool {
    entry.tool.as_ref().is_some_and(|call| call.call != 0)
}

/// `entry` without the body of its call, and with only what a closed row reads.
/// A call that cannot be opened keeps all.
pub(crate) fn slim(entry: &Entry) -> Entry {
    if entry.kind != EntryKind::Tool || !opens(entry) {
        return entry.clone();
    }

    let tool = Tool::read(&entry.text);

    // The question and its answer read without opening the call. A file may
    // hold the answer only in the result, and a long question only in the
    // input, so all of it stays.
    if asking(entry, &tool) {
        return entry.clone();
    }

    let kept = tool.kept();
    let (mut call, mut omitted) = match entry.tool.as_ref().map(slim_call) {
        Some((call, went)) => (Some(call), went),
        None => (None, false),
    };

    let text = if kept.contains(&false) {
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

        text
    } else {
        entry.text.clone()
    };

    if let Some(call) = &mut call {
        call.omitted |= omitted;
    }

    Entry {
        kind: entry.kind,
        text,
        ms: entry.ms,
        tool: call,
        sent_at: entry.sent_at,
        fold: entry.fold.clone(),
    }
}

/// Whether the tool entry `entry` failed.
pub(crate) fn failed(entry: &Entry) -> bool {
    entry.kind == EntryKind::Tool && Tool::read(&entry.text).failed()
}

/// Whether the newest turn of a session in `state` runs, as the apps say it:
/// an idle one with subagents at work still does.
pub(crate) fn turn_runs(state: &State) -> bool {
    matches!(
        state.status,
        Status::Starting | Status::Working | Status::Asking
    ) || (state.status == Status::Idle && state.subagents > 0)
}

/// Whether the newest turn of `source` runs. A session outside Beep that only
/// its process tells of counts as running, which folds less.
pub(crate) fn source_runs(source: &SessionSource) -> bool {
    match source {
        SessionSource::Owned(info) => turn_runs(&info.state),
        SessionSource::External(session) => matches!(
            session.presence,
            Presence::Working | Presence::Waiting | Presence::Running
        ),
    }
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

/// The questions the input of the asking call `entry` holds, as the apps'
/// `askedQuestions` reads them.
fn asked_questions(entry: &Entry) -> Vec<String> {
    let Some(input) = input(entry.tool.as_ref()) else {
        return Vec::new();
    };
    let wrapped = input
        .get("arguments")
        .or_else(|| input.get("Arguments"))
        .and_then(Value::as_object);
    let args = wrapped.unwrap_or(&input);
    let question = |asked: &Value| Some(asked.get("question")?.as_str()?.trim().to_owned());

    match args.get("questions").and_then(Value::as_array) {
        Some(asked) => asked.iter().filter_map(question).collect(),
        None => args
            .get("question")
            .and_then(Value::as_str)
            .map(|asked| asked.trim().to_owned())
            .into_iter()
            .collect(),
    }
}

/// `turn[at]` asks the user, and no question entry of the session shows what
/// it asked before the next call or message: its own questions when its input
/// holds them, so that a permission prompt does not stand in for them. Past
/// the end of `turn` nothing is known, so the call stays: twice is better
/// than never.
fn only_asks(turn: &[Entry], at: usize) -> bool {
    let entry = &turn[at];

    if !asking(entry, &Tool::read(&entry.text)) {
        return false;
    }

    let mut missing = asked_questions(entry);
    let named = !missing.is_empty();
    let mut following = turn[at + 1..]
        .iter()
        .take_while(|next| !matches!(next.kind, EntryKind::Tool | EntryKind::Agent))
        .filter(|next| next.kind == EntryKind::Question);

    !following.any(|next| {
        let asked = next.text.starts_with("Asked: ");

        if !named {
            return asked || next.text.starts_with("Answered: ");
        }

        if asked {
            missing.retain(|question| !next.text.contains(question.as_str()));
        }

        missing.is_empty()
    })
}

/// Which entries of one turn fold at `level`, where the turn ends as `end`.
fn foldable(turn: &[Entry], level: Detail, end: End) -> Vec<bool> {
    // The answer is the agent text the turn ends with, before its last notes,
    // as `splitTurns` in the apps. A cut turn has it when the rest holds no
    // call: its last messages may be the answer's start.
    let (more_calls, more_messages) = match end {
        End::Cut { call, message } => (call, message),
        End::Running | End::Done => (false, false),
    };
    let after = turn
        .iter()
        .rposition(|entry| !is_note(entry))
        .map_or(0, |at| at + 1);
    let answer = if more_calls {
        after
    } else {
        turn[..after]
            .iter()
            .rposition(|entry| entry.kind != EntryKind::Agent)
            .map_or(0, |at| at + 1)
    };
    let last_message = (!more_messages && answer == after)
        .then(|| {
            turn.iter()
                .rposition(|entry| entry.kind == EntryKind::Agent)
        })
        .flatten();
    // The call in progress while the turn runs, and after it the error it
    // ended on.
    let last_call = (!more_calls)
        .then(|| turn.iter().rposition(|entry| entry.kind == EntryKind::Tool))
        .flatten()
        .filter(|&at| end == End::Running || Tool::read(&turn[at].text).failed());

    turn.iter()
        .enumerate()
        .map(|(at, entry)| match entry.kind {
            EntryKind::Tool => {
                opens(entry) && Some(at) != last_call && !stays(entry) && !only_asks(turn, at)
            }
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
                    && !WARNING.is_match(&entry.text)
            }
            _ => false,
        })
        .collect()
}

/// The folders one call names, and the one it edits in.
#[derive(Default)]
struct Named {
    folders: Vec<String>,
    edited: Option<String>,
}

/// `path` as a fold names it: a path inside a worktree is the worktree's root.
/// `None` for a device file and for nothing.
fn folder(path: &str) -> Option<String> {
    let path = NESTED.find(path).map_or(path, |root| root.as_str());
    let path = path.trim_end_matches('/');

    (!path.is_empty() && !path.starts_with("/dev/")).then(|| path.to_owned())
}

/// The paths a title names, as `places` in the apps scans it: absolute ones,
/// the word after one that takes a folder, and those in a worktree.
fn title_paths(title: &str) -> impl Iterator<Item = &str> {
    let mut before = "";

    WORD.find_iter(title)
        .map(|word| word.as_str())
        .filter(move |word| {
            let after = std::mem::replace(&mut before, word);
            let plain = !word.starts_with(['-', '~']);
            let takes_folder = matches!(
                after,
                "cd" | "pushd" | "-C" | "--cwd" | "--directory" | "--work-tree" | "--prefix"
            );

            !word.contains("://")
                && (word.starts_with('/')
                    || (plain
                        && (takes_folder
                            || word.contains(".worktrees/")
                            || word.contains(".claude/worktrees/"))))
        })
}

/// The folder of the file `tool` edits, when its input or title names it in
/// full, and that file.
fn edited_file<'a>(
    input: Option<&'a Map<String, Value>>,
    tool: &'a Tool<'_>,
) -> Option<(String, &'a str)> {
    let named = input.and_then(|input| {
        ["file_path", "path", "notebook_path"]
            .iter()
            .find_map(|key| input.get(*key)?.as_str())
    });
    let file = named.filter(|file| file.starts_with('/')).or_else(|| {
        let first = tool.title.lines().next().unwrap_or_default();
        let target = TARGET_NAME
            .find(first)
            .map_or(first, |verb| &first[verb.end()..]);
        target.starts_with('/').then_some(target)
    })?;

    Some((folder(parent(file))?, file))
}

/// The folders a call names, as `places` and `workingDirectory` in the apps
/// find them: the paths in its title, the folders of its diffs, its working
/// directory and the folder of the file it edits. A relative one is in the
/// session's folder.
fn folders(entry: &Entry, tool: &Tool<'_>, kind: ToolKind) -> Named {
    if tool.failed() {
        return Named::default();
    }

    let input = input(entry.tool.as_ref());
    let file = (kind == ToolKind::Edit)
        .then(|| edited_file(input.as_ref(), tool))
        .flatten();
    // The file an edit names counts once, as its folder.
    let mut folders: Vec<String> = title_paths(&tool.title)
        .filter(|path| file.as_ref().is_none_or(|(_, file)| path != file))
        .filter_map(folder)
        .collect();
    let diffs: Vec<String> = tool
        .output
        .iter()
        .filter_map(|line| DIFF.captures(line))
        .filter_map(|diff| folder(parent(&diff[1])))
        .collect();
    let editing = kind == ToolKind::Edit || EDITING.is_match(&tool.title) || !diffs.is_empty();
    let last_diff = diffs.last().cloned();
    folders.extend(diffs);

    // A Beep tool naming a machine works in that machine's folder.
    let elsewhere = input.as_ref().is_some_and(|input| {
        input
            .get("machine")
            .and_then(Value::as_str)
            .is_some_and(|machine| !machine.is_empty())
    });
    let working = input.as_ref().filter(|_| !elsewhere).and_then(|input| {
        FOLDER_KEYS
            .iter()
            .filter_map(|key| input.get(*key)?.as_str())
            .find(|folder| !folder.is_empty())
    });
    folders.extend(working.and_then(folder));

    let file = file.map(|(folder, _)| folder);
    folders.extend(file.clone());
    let edited = editing
        .then(|| file.or(last_diff).or_else(|| folders.last().cloned()))
        .flatten();

    Named { folders, edited }
}

/// The folder of `file`, `.` for a bare name.
fn parent(file: &str) -> &str {
    file.rsplit_once('/').map_or(".", |(folder, _)| folder)
}

/// The one entry that stands for `entries`.
fn fold(entries: &[Entry]) -> Entry {
    let mut fold = Fold {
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

                let calls = match kind {
                    ToolKind::Command => &mut fold.commands,
                    ToolKind::Edit => &mut fold.edits,
                    ToolKind::Read => &mut fold.reads,
                    ToolKind::Search => &mut fold.searches,
                    ToolKind::Web => &mut fold.web,
                    ToolKind::Beep => &mut fold.beep,
                    ToolKind::Mcp => &mut fold.mcp,
                    ToolKind::Other => &mut fold.other,
                };
                calls.calls += 1;
                calls.failed += u32::from(tool.failed());

                match kind {
                    ToolKind::Edit => {
                        edited.insert(target());
                    }
                    ToolKind::Read => {
                        read.insert(target());
                    }
                    _ => {}
                }

                let named = folders(entry, &tool, kind);
                fold.edited = named.edited.or(fold.edited.take());
                for folder in named.folders {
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

    for calls in [
        &mut fold.commands,
        &mut fold.searches,
        &mut fold.web,
        &mut fold.beep,
        &mut fold.mcp,
        &mut fold.other,
    ] {
        calls.files = calls.calls;
    }
    fold.edits.files = u32::try_from(edited.len()).unwrap_or(u32::MAX);
    fold.reads.files = u32::try_from(read.len()).unwrap_or(u32::MAX);
    fold.first = first.unwrap_or(0);
    fold.kind = if fold.messages > 0 {
        FoldKind::Turn
    } else {
        FoldKind::Run
    };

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
    /// More entries of the last turn follow these: `call` and `message` say
    /// whether a call and an agent message are among them.
    Cut { call: bool, message: bool },
}

/// `entries` at `detail`. Folds keep their places by their lengths. Folds
/// never start or end inside another.
pub(crate) fn project(entries: &[Entry], end: End, detail: Detail) -> Vec<Entry> {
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
        let folds = foldable(turn, level, end);
        let mut start = 0;

        for stretch in folds.chunk_by(|a, b| a == b) {
            let entries = &turn[start..start + stretch.len()];
            start += stretch.len();

            if stretch.first() == Some(&true) && entries.len() > 1 {
                shown.push(fold(entries));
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
