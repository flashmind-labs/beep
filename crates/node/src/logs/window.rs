//! Which entries of a transcript a read answers with, and bounded JSONL
//! line and text helpers shared across session stores.

use crate::logs::tool_details;
use beep_proto::AgentToolCall;
use beep_proto::node::agent::{Entry, EntryKind};
use serde_json::Value;
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    ops::Range,
    path::Path,
};

/// The positions, among `len` entries whose first has the index `first`,
/// of the `last` entries before the entry with index `before` (the end of
/// the transcript when `None`). Positions before the first entry or past
/// the end are cut off, so a `before` the node no longer reaches gives an
/// empty range.
pub(crate) fn window(first: u64, len: usize, last: usize, before: Option<u64>) -> Range<usize> {
    let end = before
        .map_or(len, |at| {
            usize::try_from(at.saturating_sub(first)).unwrap_or(usize::MAX)
        })
        .min(len);
    end.saturating_sub(last)..end
}

/// How much of a session file is read for its first prompt or its name.
pub(crate) const MAX_HEAD: u64 = 1024 * 1024;
/// Longest single JSONL line buffered in memory; oversized lines are skipped
/// to their newline so multi-megabyte tool payloads cannot blow memory.
pub(crate) const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;

/// A line read from a JSONL stream: its byte length on disk (including any
/// newline), whether a trailing newline ended it, and whether it exceeded
/// `max_bytes`.
pub(crate) struct RawLine {
    pub(crate) consumed: usize,
    pub(crate) complete: bool,
    pub(crate) oversized: bool,
}

/// Reads the next line from `reader` into `buf` (without trailing `\r` or `\n`),
/// returning `Ok(None)` at EOF.
pub(crate) fn read_jsonl_line(
    reader: &mut impl BufRead,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> io::Result<Option<RawLine>> {
    buf.clear();
    let mut consumed = 0usize;
    let mut oversized = false;
    let mut complete = false;

    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            break;
        }

        if let Some(newline) = available.iter().position(|&b| b == b'\n') {
            let chunk = &available[..newline];
            if !oversized && buf.len() + chunk.len() <= max_bytes {
                buf.extend_from_slice(chunk);
            } else {
                oversized = true;
                buf.clear();
            }
            reader.consume(newline + 1);
            consumed += newline + 1;
            complete = true;
            break;
        }

        let len = available.len();
        if !oversized && buf.len() + len <= max_bytes {
            buf.extend_from_slice(available);
        } else {
            oversized = true;
            buf.clear();
        }
        reader.consume(len);
        consumed += len;
    }

    if consumed == 0 {
        return Ok(None);
    }

    if buf.last() == Some(&b'\r') {
        buf.pop();
    }

    Ok(Some(RawLine {
        consumed,
        complete,
        oversized,
    }))
}

/// Fast byte-slice substring test for JSONL pre-filtering.
pub(crate) fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

/// Bounds a caller's listing `limit` to `1..=max`, using `default` for `0`.
pub(crate) fn clamp_limit(limit: u32, default: usize, max: usize) -> usize {
    usize::try_from(limit).map_or(max, |n| if n == 0 { default } else { n.min(max) })
}

/// Complete lines within the first `max` bytes of `path`.
pub(crate) fn head_lines(path: &Path, max: u64) -> io::Result<impl Iterator<Item = String>> {
    Ok(BufReader::new(File::open(path)?.take(max))
        .lines()
        .map_while(Result::ok))
}

/// Complete lines within the last `max` bytes of `path`; a line cut by the
/// start of that stretch is skipped.
pub(crate) fn tail_lines(path: &Path, max: u64) -> io::Result<impl Iterator<Item = String>> {
    let mut file = File::open(path)?;
    let cut_at = file.metadata()?.len().saturating_sub(max);
    file.seek(SeekFrom::Start(cut_at))?;
    let mut reader = BufReader::new(file.take(max));

    if cut_at > 0 {
        reader.read_until(b'\n', &mut Vec::new())?;
    }

    Ok(reader.lines().map_while(Result::ok))
}

/// A message `content` value as plain text: a string as it is, or the `text`
/// fields of its blocks joined by newlines.
pub(crate) fn content_text(content: &Value) -> Option<String> {
    match content {
        Value::String(text) => Some(text.clone()),
        Value::Array(parts) => {
            let texts: Vec<_> = parts.iter().filter_map(|p| p["text"].as_str()).collect();
            Some(texts.join("\n"))
        }
        _ => None,
    }
}

/// Formats a tool call's name with an optional one-line detail.
pub(crate) fn titled_call(name: &str, detail: Option<&str>) -> String {
    match detail.filter(|d| !d.is_empty()) {
        Some(detail) => format!("{name}: {detail}"),
        None => name.to_owned(),
    }
}

/// The longest entry kept.
pub(crate) const MAX_ENTRY: usize = 4 * 1024;

/// An entry of `kind` with `text` trimmed and cut, `None` for blank text.
pub(crate) fn entry(kind: EntryKind, text: &str) -> Option<Entry> {
    let text = text.trim();
    (!text.is_empty()).then(|| {
        let text = match kind {
            EntryKind::User => crate::tags::cut_prompt(text, MAX_ENTRY),
            _ => crate::text::cut(text, MAX_ENTRY),
        };
        Entry::new(kind, text)
    })
}

/// `entry` for the call the agent names `id`.
pub(crate) fn of_call(mut entry: Entry, id: &str) -> Entry {
    let call = tool_details::call_hash(id);

    if call != 0 {
        entry.tool.get_or_insert_with(AgentToolCall::default).call = call;
    }

    entry
}

/// The prefix of a `start_agent` call's entry text.
pub(crate) const STARTED_AGENT: &str = "Beep: Start ";

/// Replaces an in-progress native tool call line with its completion status and output.
pub(crate) fn finish_tool_call(text: &mut String, failed: bool, output: &str, max: usize) {
    let title = text.strip_suffix(" [in_progress]").unwrap_or(text);
    let status = if failed { "failed" } else { "completed" };
    *text = crate::text::cut(&format!("{title} [{status}]\n{output}"), max);
}

/// Appends the JSON line `start_agent` returned to a `Beep: Start ...` entry
/// so `child_reach::show_children` can render its child card after the call
/// leaves the live tail.
pub(crate) fn append_started_child(text: &mut String, output: &str, max: usize) {
    if !text.starts_with(STARTED_AGENT) {
        return;
    }
    let Some(line) = output.lines().rev().map(str::trim).find(|line| {
        line.starts_with('{')
            && line.ends_with('}')
            && line.contains("\"id\"")
            && line.contains("\"harness\"")
    }) else {
        return;
    };
    if text.lines().last().is_some_and(|last| last.trim() == line) {
        return;
    }
    let room = max.saturating_sub(line.len() + 1);
    let head = crate::text::cut(text, room);
    *text = format!("{head}\n{line}");
}

/// What the transcript shows for a compaction, as Claude Code's reader does.
pub(crate) const COMPACTED_ENTRY: &str = "[conversation compacted]";
/// Upper bound for a summary carried in one chat entry.
pub(crate) const MAX_SUMMARY: usize = 128 * 1024;
/// Claude Code's tool that publishes a page or document as an artifact.
pub(crate) const ARTIFACT_TOOL: &str = "Artifact";
/// Claude Code's tool that loads a skill.
pub(crate) const SKILL_TOOL: &str = "Skill";

/// pi-acp's first line before the summary it sends for `/compact`.
const PI_COMPACTED: &str = "Compaction completed.";

pub(crate) fn summary_note(text: &str) -> String {
    let summary = match text.split_once("\nSummary:\n") {
        Some((_, summary)) => summary,
        // pi-acp heads it with the tokens before, then a blank line.
        None if text.starts_with(PI_COMPACTED) => text.split_once("\n\n").map_or("", |(_, s)| s),
        None => text,
    };
    format!(
        "{COMPACTED_ENTRY}\n{}",
        crate::text::cut_str(summary.trim(), MAX_SUMMARY)
    )
}

/// The end of a transcript, as `entries` reads it.
#[derive(Debug)]
pub(crate) struct Excerpt {
    pub(crate) entries: Vec<Entry>,
    /// Entries before these in what was read.
    pub(crate) earlier: u64,
}
