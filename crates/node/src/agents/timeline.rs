//! Persistent turn log for the Timeline (`SessionsRequest::Timeline`) and the
//! Agents view (`SessionsRequest::Family`).
//!
//! Records every session turn on this node, reviewers and assistants left out:
//! when its prompt was sent, tool call ticks, permission question wait spans,
//! user steers, messages from other sessions, and how the turn ended. Persists as JSON lines in the node's data directory so history
//! survives restarts and closed sessions.

use crate::logs::unix_now;
use crate::tags::{self, Part};
use beep_proto::SessionId;
use beep_proto::node::agent::{
    Entry, EntryKind, ParentLink, SessionInfo, StopReason, TimelineTurn, ToolWork, TurnFrom,
    TurnMessage, TurnQuestion, TurnSteer,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        mpsc::{self, Sender},
    },
};

/// How long recorded turns stay in the log (30 days).
const KEEP_SECS: u64 = 30 * 24 * 60 * 60;
/// Maximum turns retained in memory and on disk.
const MAX_TURNS: usize = 20_000;
/// Maximum tool ticks recorded per turn.
const MAX_TOOLS: usize = 200;
/// Maximum characters kept for prompt, steer, or reply snippets.
const MAX_TEXT: usize = 200;
/// Maximum messages recorded per turn.
const MAX_MESSAGES: usize = 50;
/// Maximum characters kept of a message between sessions.
const MAX_MESSAGE: usize = 500;
/// Maximum turns returned by one `Timeline` or `Family` request.
pub(crate) const MAX_QUERY_LIMIT: u32 = 500;
/// Compact the on-disk journal once this many incremental ops accumulate.
const COMPACT_AFTER: usize = 256;

#[derive(Serialize, Deserialize)]
enum LogOp {
    Upsert(Box<TimelineTurn>),
    Rename { from: SessionId, to: SessionId },
    Delete(SessionId),
}

enum WriteCmd {
    Append(Box<LogOp>),
    Compact(Vec<TimelineTurn>),
}

/// Identifying metadata for a session turn when it starts.
#[derive(Debug, Clone)]
pub(crate) struct TurnMeta {
    pub(crate) session: SessionId,
    pub(crate) agent: String,
    pub(crate) cwd: String,
    pub(crate) title: Option<String>,
    /// The root of the family, for an agent-started session.
    pub(crate) root: Option<SessionId>,
}

struct Inner {
    turns: Vec<TimelineTurn>,
    ops_since_compact: usize,
    existed_on_open: bool,
}

/// Owned by `Agents`; records and queries dated session turns.
pub(crate) struct TimelineLog {
    inner: Mutex<Inner>,
    writer: Option<Sender<WriteCmd>>,
}

impl std::fmt::Debug for TimelineLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let len = self.inner.lock().map(|g| g.turns.len()).unwrap_or(0);
        f.debug_struct("TimelineLog").field("turns", &len).finish()
    }
}

impl Default for TimelineLog {
    fn default() -> Self {
        Self::open(None)
    }
}

impl TimelineLog {
    /// Opens the log at `path`, replaying existing records and compacting
    /// expired entries. When `path` is `None`, keeps turns in memory only.
    pub(crate) fn open(path: Option<PathBuf>) -> Self {
        let now = unix_now();
        let (turns, existed, needs_compact) = match path.as_deref() {
            Some(path) if path.exists() => {
                let (mut loaded, ops) = read_journal(path);
                let before = loaded.len();
                let mut closed_orphan = false;
                for turn in &mut loaded {
                    if turn.ended_at.is_none() {
                        let max_off =
                            turn.tools
                                .iter()
                                .copied()
                                .chain(turn.steers.iter().map(|s| s.at))
                                .chain(turn.questions.iter().flat_map(|q| {
                                    [Some(q.asked), q.answered].into_iter().flatten()
                                }))
                                .max()
                                .unwrap_or(0);
                        turn.ended_at = Some(turn.at.saturating_add(u64::from(max_off)));
                        turn.stop = Some(StopReason::Cancelled);
                        for q in &mut turn.questions {
                            if q.answered.is_none() {
                                q.answered = Some(max_off.max(q.asked));
                            }
                        }
                        closed_orphan = true;
                    }
                }
                prune(&mut loaded, now);
                let dirty = closed_orphan
                    || ops > loaded.len().saturating_add(32)
                    || loaded.len() != before;
                (loaded, true, dirty)
            }
            _ => (Vec::new(), false, false),
        };

        let writer = path.map(|path| spawn_writer(path, needs_compact.then(|| turns.clone())));

        Self {
            inner: Mutex::new(Inner {
                turns,
                ops_since_compact: 0,
                existed_on_open: existed,
            }),
            writer,
        }
    }

    /// True when no log file existed on disk yet (first run after upgrade).
    pub(crate) fn is_fresh(&self) -> bool {
        let guard = crate::lock(&self.inner);
        !guard.existed_on_open && guard.turns.is_empty()
    }

    /// Records the start of a new turn.
    pub(crate) fn prompt_started(&self, meta: TurnMeta, at: u64, raw_text: &str) {
        let (from, text) = classify_prompt(raw_text);
        let turn = TimelineTurn {
            session: meta.session,
            agent: meta.agent,
            cwd: meta.cwd,
            title: meta.title.map(|t| cut_line(&t, MAX_TEXT)),
            at,
            from,
            text,
            ended_at: None,
            stop: None,
            tools: Vec::new(),
            questions: Vec::new(),
            steers: Vec::new(),
            reply: String::new(),
            root: meta.root,
            tool_works: Vec::new(),
            messages: messages(raw_text, 0),
        };

        let mut guard = crate::lock(&self.inner);
        upsert_in(&mut guard.turns, turn.clone());
        prune(&mut guard.turns, at.max(unix_now()));
        self.persist_op(&mut guard, LogOp::Upsert(Box::new(turn)));
    }

    /// Notes a tool call starting on the active turn `(session, at)`.
    pub(crate) fn tool_started(&self, session: &SessionId, at: u64, now: u64, work: ToolWork) {
        let mut guard = crate::lock(&self.inner);
        let Some(turn) = find_turn_mut(&mut guard.turns, session, at) else {
            return;
        };
        if turn.tools.len() >= MAX_TOOLS {
            return;
        }
        let offset = u32::try_from(now.saturating_sub(turn.at)).unwrap_or(u32::MAX);
        turn.tools.push(offset);
        turn.tool_works.push(work);
        let updated = turn.clone();
        self.persist_op(&mut guard, LogOp::Upsert(Box::new(updated)));
    }

    /// Notes a permission question asked during the active turn `(session, at)`.
    pub(crate) fn question_asked(&self, session: &SessionId, at: u64, now: u64) {
        let mut guard = crate::lock(&self.inner);
        let Some(turn) = find_turn_mut(&mut guard.turns, session, at) else {
            return;
        };
        let offset = u32::try_from(now.saturating_sub(turn.at)).unwrap_or(u32::MAX);
        turn.questions.push(TurnQuestion {
            asked: offset,
            answered: None,
        });
        let updated = turn.clone();
        self.persist_op(&mut guard, LogOp::Upsert(Box::new(updated)));
    }

    /// Notes a permission question answered during the active turn `(session, at)`.
    pub(crate) fn question_answered(&self, session: &SessionId, at: u64, now: u64) {
        let mut guard = crate::lock(&self.inner);
        let Some(turn) = find_turn_mut(&mut guard.turns, session, at) else {
            return;
        };
        let Some(open) = turn
            .questions
            .iter_mut()
            .rev()
            .find(|q| q.answered.is_none())
        else {
            return;
        };
        let offset = u32::try_from(now.saturating_sub(turn.at)).unwrap_or(u32::MAX);
        open.answered = Some(offset.max(open.asked));
        let updated = turn.clone();
        self.persist_op(&mut guard, LogOp::Upsert(Box::new(updated)));
    }

    /// Notes a steer joining the active turn `(session, at)`: the user's
    /// words and what other sessions sent.
    pub(crate) fn steered(&self, session: &SessionId, at: u64, now: u64, raw_text: &str) {
        let (_, text) = classify_prompt(raw_text);
        let mut guard = crate::lock(&self.inner);
        let Some(turn) = find_turn_mut(&mut guard.turns, session, at) else {
            return;
        };
        let offset = u32::try_from(now.saturating_sub(turn.at)).unwrap_or(u32::MAX);
        let mut sent = messages(raw_text, offset);
        sent.truncate(MAX_MESSAGES.saturating_sub(turn.messages.len()));
        if text.is_empty() && sent.is_empty() {
            return;
        }
        if !text.is_empty() {
            turn.steers.push(TurnSteer { at: offset, text });
        }
        turn.messages.append(&mut sent);
        let updated = turn.clone();
        self.persist_op(&mut guard, LogOp::Upsert(Box::new(updated)));
    }

    /// Completes the turn `(session, at)` with its stop reason, title, and last reply snippet.
    pub(crate) fn turn_ended(
        &self,
        session: &SessionId,
        at: u64,
        ended_at: u64,
        stop: StopReason,
        title: Option<&str>,
        reply: &str,
    ) {
        let mut guard = crate::lock(&self.inner);
        let Some(turn) = find_turn_mut(&mut guard.turns, session, at) else {
            return;
        };
        let end = ended_at.max(turn.at);
        turn.ended_at = Some(end);
        turn.stop = Some(stop);
        if let Some(title) = title.filter(|t| !t.is_empty()) {
            turn.title = Some(cut_line(title, MAX_TEXT));
        }
        if !reply.is_empty() {
            turn.reply = cut_line(reply, MAX_TEXT);
        }
        let end_offset = u32::try_from(end.saturating_sub(turn.at)).unwrap_or(u32::MAX);
        for q in &mut turn.questions {
            if q.answered.is_none() {
                q.answered = Some(end_offset.max(q.asked));
            }
        }
        let updated = turn.clone();
        self.persist_op(&mut guard, LogOp::Upsert(Box::new(updated)));
    }

    /// Follows a session when the agent assigns its persistent session id.
    pub(crate) fn rename_session(&self, from: &SessionId, to: &SessionId) {
        if from == to {
            return;
        }
        let mut guard = crate::lock(&self.inner);
        let mut changed = false;
        for turn in &mut guard.turns {
            if turn.session == *from {
                turn.session = to.clone();
                changed = true;
            }
        }
        if !changed {
            return;
        }
        dedupe_turns(&mut guard.turns);
        self.persist_op(
            &mut guard,
            LogOp::Rename {
                from: from.clone(),
                to: to.clone(),
            },
        );
    }

    /// Forgets a deleted session: its turns and those of its family, prompt
    /// text included. A session in `moved` outlives its root, so its turns
    /// stay, under its new root if it has one. A deleted member keeps its
    /// turns' times for the root's Agents view, without any text.
    pub(crate) fn delete_session(&self, id: &SessionId, moved: &[(SessionId, Option<ParentLink>)]) {
        let mut guard = crate::lock(&self.inner);
        let mut changed = false;

        guard.turns.retain_mut(|turn| {
            if turn.root.as_ref() == Some(id) {
                changed = true;
                let Some((_, link)) = moved.iter().find(|(child, _)| *child == turn.session) else {
                    return false;
                };
                turn.root = link.as_ref().map(|link| link.root.clone());
                return true;
            }
            if turn.session != *id {
                return true;
            }

            changed = true;
            if turn.root.is_none() {
                return false;
            }
            turn.title = None;
            turn.text.clear();
            turn.reply.clear();
            turn.steers.iter_mut().for_each(|steer| steer.text.clear());
            turn.messages
                .iter_mut()
                .for_each(|message| message.text.clear());
            true
        });

        if !changed {
            return;
        }
        // Compact immediately so deleted prompt text does not stay in the journal.
        guard.ops_since_compact = 0;
        if let Some(writer) = &self.writer {
            let _ = writer.send(WriteCmd::Compact(guard.turns.clone()));
        }
    }

    /// The turns of the family whose root goes by any id in `root`, newest
    /// first, and whether older ones were cut.
    pub(crate) fn family(&self, root: &[SessionId]) -> (Vec<TimelineTurn>, bool) {
        let guard = crate::lock(&self.inner);
        let matched = guard
            .turns
            .iter()
            .filter(|turn| {
                root.contains(&turn.session)
                    || turn.root.as_ref().is_some_and(|id| root.contains(id))
            })
            .cloned()
            .collect();

        newest(matched, MAX_QUERY_LIMIT as usize)
    }

    /// First-run seed from dated transcript entries held in memory.
    pub(crate) fn seed_from_entries(&self, info: &SessionInfo, entries: &[Entry]) {
        if info.parent.is_some() || info.reviewer || info.assistant {
            return;
        }
        let mut turns = turns_from_entries(info, entries);
        if turns.is_empty() {
            return;
        }
        let mut guard = crate::lock(&self.inner);
        for turn in turns.drain(..) {
            upsert_in(&mut guard.turns, turn);
        }
        prune(&mut guard.turns, unix_now());
        guard.ops_since_compact = 0;
        if let Some(writer) = &self.writer {
            let _ = writer.send(WriteCmd::Compact(guard.turns.clone()));
        }
    }

    /// Returns turns with `since <= at < before`, newest first, capped at
    /// `limit` (at most `MAX_QUERY_LIMIT`). When `before` is `None`, running
    /// turns are always included even if started before `since`.
    pub(crate) fn query(
        &self,
        before: Option<u64>,
        since: Option<u64>,
        limit: u32,
    ) -> (Vec<TimelineTurn>, bool) {
        let cap = usize::try_from(if limit == 0 {
            200
        } else {
            limit.min(MAX_QUERY_LIMIT)
        })
        .unwrap_or(200);

        let guard = crate::lock(&self.inner);
        let matched: Vec<TimelineTurn> = guard
            .turns
            .iter()
            // The Timeline lists chats: a family's turns are its Agents view's.
            .filter(|turn| turn.root.is_none())
            .filter(|turn| {
                let running = turn.ended_at.is_none();
                if before.is_none() && running {
                    return true;
                }
                if let Some(before) = before
                    && turn.at >= before
                {
                    return false;
                }
                if let Some(since) = since
                    && turn.at < since
                {
                    return false;
                }
                true
            })
            .cloned()
            .collect();

        newest(matched, cap)
    }

    fn persist_op(&self, guard: &mut Inner, op: LogOp) {
        let Some(writer) = &self.writer else {
            return;
        };
        guard.ops_since_compact += 1;
        if guard.ops_since_compact >= COMPACT_AFTER {
            guard.ops_since_compact = 0;
            let _ = writer.send(WriteCmd::Compact(guard.turns.clone()));
        } else {
            let _ = writer.send(WriteCmd::Append(Box::new(op)));
        }
    }
}

/// `turns` newest first, ties by session id, cut to `cap`; true when cut.
fn newest(mut turns: Vec<TimelineTurn>, cap: usize) -> (Vec<TimelineTurn>, bool) {
    turns.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.session.cmp(&b.session)));
    let more = turns.len() > cap;
    turns.truncate(cap);
    (turns, more)
}

/// What other sessions sent in `raw`, `at` seconds into its turn.
fn messages(raw: &str, at: u32) -> Vec<TurnMessage> {
    tags::parts(raw)
        .into_iter()
        .filter_map(|part| match part {
            Part::Session { id, text, .. } => Some(TurnMessage {
                at,
                from: SessionId::from(id),
                text: text.chars().take(MAX_MESSAGE).collect(),
            }),
            _ => None,
        })
        .take(MAX_MESSAGES)
        .collect()
}

/// Splits raw prompt text into who sent it and the user's trimmed words.
pub(crate) fn classify_prompt(raw: &str) -> (TurnFrom, String) {
    let parts = tags::parts(raw);
    let mut user_words = Vec::new();
    let mut has_agent = false;

    for part in parts {
        match part {
            Part::User(text) => {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    user_words.push(trimmed);
                }
            }
            Part::Child { .. } | Part::Session { .. } => has_agent = true,
            Part::Context(_) => {}
        }
    }

    if !user_words.is_empty() {
        return (TurnFrom::User, cut_line(&user_words.join(" "), MAX_TEXT));
    }
    if has_agent {
        return (TurnFrom::Agent, String::new());
    }
    (TurnFrom::Node, String::new())
}

/// Collapses whitespace onto one line and cuts to at most `max_chars` characters.
pub(crate) fn cut_line(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut prev_space = true;

    for ch in text.chars() {
        if ch.is_whitespace() {
            if !prev_space && count < max_chars {
                out.push(' ');
                count += 1;
                prev_space = true;
            }
            continue;
        }
        if count >= max_chars {
            break;
        }
        out.push(ch);
        count += 1;
        prev_space = false;
    }

    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn find_turn_mut<'a>(
    turns: &'a mut [TimelineTurn],
    session: &SessionId,
    at: u64,
) -> Option<&'a mut TimelineTurn> {
    turns
        .iter_mut()
        .rev()
        .find(|turn| turn.session == *session && turn.at == at)
}

fn upsert_in(turns: &mut Vec<TimelineTurn>, turn: TimelineTurn) {
    if let Some(existing) = find_turn_mut(turns, &turn.session, turn.at) {
        *existing = turn;
    } else {
        turns.push(turn);
    }
}

fn dedupe_turns(turns: &mut Vec<TimelineTurn>) {
    let mut out: Vec<TimelineTurn> = Vec::with_capacity(turns.len());
    for turn in turns.drain(..) {
        upsert_in(&mut out, turn);
    }
    *turns = out;
}

fn prune(turns: &mut Vec<TimelineTurn>, now: u64) {
    let cutoff = now.saturating_sub(KEEP_SECS);
    turns.retain(|turn| turn.ended_at.is_none() || turn.at >= cutoff);
    if turns.len() > MAX_TURNS {
        turns.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.session.cmp(&b.session)));
        let drop_count = turns.len() - MAX_TURNS;
        turns.drain(..drop_count);
    }
}

fn turns_from_entries(info: &SessionInfo, entries: &[Entry]) -> Vec<TimelineTurn> {
    let mut out = Vec::new();
    let mut current: Option<TimelineTurn> = None;

    for entry in entries {
        match entry.kind {
            EntryKind::User => {
                let Some(at) = entry.sent_at else {
                    continue;
                };
                if let Some(mut prev) = current.take() {
                    if prev.ended_at.is_none() {
                        prev.ended_at = Some(at.max(prev.at));
                        prev.stop = Some(StopReason::EndTurn);
                    }
                    out.push(prev);
                }
                let (from, text) = classify_prompt(&entry.text);
                current = Some(TimelineTurn {
                    session: info.id.clone(),
                    agent: info.agent.clone(),
                    cwd: info.cwd.clone(),
                    title: info.title.as_deref().map(|t| cut_line(t, MAX_TEXT)),
                    at,
                    from,
                    text,
                    ended_at: None,
                    stop: None,
                    tools: Vec::new(),
                    questions: Vec::new(),
                    steers: Vec::new(),
                    reply: String::new(),
                    root: None,
                    tool_works: Vec::new(),
                    messages: messages(&entry.text, 0),
                });
            }
            EntryKind::Tool => {
                if let (Some(turn), Some(ts)) = (current.as_mut(), entry.sent_at)
                    && turn.tools.len() < MAX_TOOLS
                {
                    let offset = u32::try_from(ts.saturating_sub(turn.at)).unwrap_or(u32::MAX);
                    turn.tools.push(offset);
                    turn.tool_works.push(ToolWork::Other);
                }
            }
            EntryKind::Agent => {
                if let Some(turn) = current.as_mut() {
                    if let Some(ts) = entry.sent_at {
                        turn.ended_at = Some(ts.max(turn.at));
                        turn.stop = Some(StopReason::EndTurn);
                    }
                    let snippet = cut_line(&entry.text, MAX_TEXT);
                    if !snippet.is_empty() {
                        turn.reply = snippet;
                    }
                }
            }
            _ => {}
        }
    }

    if let Some(turn) = current {
        out.push(turn);
    }
    out
}

fn read_journal(path: &Path) -> (Vec<TimelineTurn>, usize) {
    let Ok(file) = File::open(path) else {
        return (Vec::new(), 0);
    };
    let reader = BufReader::new(file);
    let mut turns = Vec::new();
    let mut ops = 0;

    // By bytes: a write cut inside a character spoils its own line, not the
    // ones after it.
    for line in reader.split(b'\n').map_while(Result::ok) {
        let trimmed = line.trim_ascii();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(op) = serde_json::from_slice::<LogOp>(trimmed) else {
            continue;
        };
        ops += 1;
        match op {
            LogOp::Upsert(turn) => upsert_in(&mut turns, *turn),
            LogOp::Rename { from, to } => {
                for turn in &mut turns {
                    if turn.session == from {
                        turn.session = to.clone();
                    }
                }
                dedupe_turns(&mut turns);
            }
            LogOp::Delete(id) => turns.retain(|turn| turn.session != id),
        }
    }

    (turns, ops)
}

fn spawn_writer(path: PathBuf, initial_compact: Option<Vec<TimelineTurn>>) -> Sender<WriteCmd> {
    let (tx, rx) = mpsc::channel::<WriteCmd>();
    let _ = std::thread::Builder::new()
        .name("timeline-log".into())
        .spawn(move || {
            if let Some(turns) = initial_compact {
                let _ = write_compact(&path, &turns);
            }
            while let Ok(cmd) = rx.recv() {
                match cmd {
                    WriteCmd::Append(op) => {
                        let _ = append_op(&path, &op);
                    }
                    WriteCmd::Compact(turns) => {
                        let _ = write_compact(&path, &turns);
                    }
                }
            }
        });
    tx
}

fn append_op(path: &Path, op: &LogOp) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    serde_json::to_writer(&mut file, op).map_err(std::io::Error::other)?;
    file.write_all(b"\n")?;
    Ok(())
}

fn write_compact(path: &Path, turns: &[TimelineTurn]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("jsonl.tmp");
    {
        let mut file = File::create(&tmp)?;
        for turn in turns {
            serde_json::to_writer(&mut file, &LogOp::Upsert(Box::new(turn.clone())))
                .map_err(std::io::Error::other)?;
            file.write_all(b"\n")?;
        }
        file.sync_all()?;
    }
    fs::rename(tmp, path)?;
    Ok(())
}
