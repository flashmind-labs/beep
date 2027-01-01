//! Applying the agent's `session/update` notifications.

use super::{
    Live, OpenThought, TurnFiles, TurnMade, TurnWorktrees,
    content::{cut, image_picture, push_cut, replayed, thought_line},
    limits::{
        ARTIFACT_TOOL, EDIT_KINDS, FLSH_NOTICE, MAX_COMMANDS, MAX_COMPACTIONS, MAX_DESCRIPTION,
        MAX_ENTRY, MAX_LAST_MESSAGE, MAX_LINE, MAX_PLAN, MAX_THOUGHT,
    },
    state::ToolCall,
};
use crate::agents::{
    compaction::{CLAUDE_CONTINUATION, COMPACTED_ENTRY, MAX_SUMMARY, summary_note},
    image_files,
    limits::MAX_IMAGE,
};
use crate::logs::picture::{Picture, image_line};
use agent_client_protocol::{
    schema::MaybeUndefined,
    v1::schema::{
        AvailableCommandInput, CompactionStatus, CompactionUpdate, ContentBlock, MessageId,
        PlanEntryStatus, SessionUpdate, ToolCallStatus, ToolKind,
    },
};
use base64::{Engine, engine::general_purpose::STANDARD};
use beep_proto::{
    AgentContext,
    node::agent::{AgentCommand, EntryKind, PlanEntry, PlanStatus, Status},
};
use serde_json::Value;
use std::{
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

impl Live {
    pub(super) fn apply_at(&mut self, update: &SessionUpdate, now: Instant) -> bool {
        let before = self.info.state.clone();
        let title = self.info.title.clone();
        // Usage, commands and background subagent updates arrive in the middle
        // of a thought without ending the parent's thinking.
        let ends_thought = match update {
            SessionUpdate::AgentMessageChunk(_)
            | SessionUpdate::UserMessageChunk(_)
            | SessionUpdate::Plan(_)
            | SessionUpdate::CompactionUpdate(_) => true,
            SessionUpdate::ToolCall(call) => !self.is_background_call(call),
            SessionUpdate::ToolCallUpdate(call) => !self.is_background_update(&call.tool_call_id),
            _ => false,
        };
        if ends_thought {
            self.end_thought(now);
            self.active_at = Some(now);
        }
        match update {
            SessionUpdate::AgentMessageChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) => {
                    self.message_chunk(&text.text, chunk.message_id.as_ref())
                }
                ContentBlock::Image(image) => {
                    if let Some(picture) = image_picture(image) {
                        self.agent_image(picture);
                    }
                }
                ContentBlock::ResourceLink(link) => self.link(&link.uri),
                _ => {}
            },
            // Only a loaded session replays its prompts; a live one has
            // them from `prompted` already.
            SessionUpdate::UserMessageChunk(chunk)
                if self.info.state.status == Status::Starting =>
            {
                match &chunk.content {
                    ContentBlock::Text(text)
                        if self.info.agent == "grok" && crate::tags::is_reminder(&text.text) => {}
                    ContentBlock::Text(text) => {
                        if chunk.meta.as_ref().is_some_and(|meta| {
                            meta.get("isCompactSummary") == Some(&Value::Bool(true))
                        }) {
                            self.push_entry(EntryKind::Compacted, summary_note(&text.text));
                            self.in_message = false;
                            return self.info.state != before;
                        }
                        let mut found = Vec::new();
                        let shown = replayed(&text.text, &mut found);

                        for picture in found {
                            self.keep(picture);
                        }
                        // A brief from before the tags is Beep's context.
                        self.user_chunk(&crate::tags::bare_block(&shown));
                    }
                    ContentBlock::Image(image) => {
                        if let Ok(data) = STANDARD.decode(&image.data) {
                            self.user_image(Picture {
                                mime: image.mime_type.clone(),
                                data,
                            });
                        }
                    }
                    _ => {}
                }
            }
            SessionUpdate::AgentThoughtChunk(chunk)
                if chunk
                    .meta
                    .as_ref()
                    .is_some_and(|meta| meta.get(FLSH_NOTICE) == Some(&Value::Bool(true))) =>
            {
                if let ContentBlock::Text(text) = &chunk.content {
                    self.end_thought(now);
                    self.in_message = false;
                    self.push_entry(EntryKind::Other, cut(&text.text, MAX_ENTRY));
                    self.info.state.summary = cut(&text.text, MAX_LINE);
                    self.active_at = Some(now);
                }
            }
            SessionUpdate::AgentThoughtChunk(chunk) => self.thought_chunk(&chunk.content, now),
            SessionUpdate::ToolCall(call) => {
                self.tool_call(call);
                self.count_subagents();
            }
            SessionUpdate::ToolCallUpdate(update) => {
                self.tool_call_update(update);
                self.count_subagents();
            }
            SessionUpdate::Plan(plan) => {
                self.set_plan(plan.entries.iter().map(|entry| {
                    let status = match entry.status {
                        PlanEntryStatus::InProgress => PlanStatus::InProgress,
                        PlanEntryStatus::Completed => PlanStatus::Completed,
                        _ => PlanStatus::Pending,
                    };
                    (entry.content.as_str(), status)
                }));
            }
            SessionUpdate::SessionInfoUpdate(info) => {
                if !self.named
                    && let MaybeUndefined::Value(new) = &info.title
                    && let Some(title) = crate::tags::title(new)
                {
                    self.naming = false;
                    self.info.title = Some(title);
                }
            }
            SessionUpdate::UsageUpdate(usage) => {
                // flsh reports usage after each model call, and its log keeps
                // one line per call: the next text starts a new entry. Its
                // subagents' calls report too, mid-reply, but only the
                // session's own calls move its context.
                if self.info.agent == "flsh"
                    && usage
                        .meta
                        .as_ref()
                        .is_some_and(|meta| meta.contains_key("flsh/sessionUsage"))
                    && self.info.context.map(|context| context.used) != Some(usage.used)
                {
                    self.end_thought(now);
                    self.in_message = false;
                }
                if usage.size > 0
                    && !usage.meta.as_ref().is_some_and(|meta| {
                        meta.get("flsh/contextUsageAvailable") == Some(&Value::Bool(false))
                    })
                {
                    self.info.context = Some(AgentContext {
                        used: usage.used,
                        size: usage.size,
                    });
                }
                let cost = usage
                    .cost
                    .as_ref()
                    .map(|cost| (cost.amount, cost.currency.as_str()));
                self.usage_update(cost, usage.meta.as_ref());
            }
            SessionUpdate::AvailableCommandsUpdate(update) => {
                self.commands = update
                    .available_commands
                    .iter()
                    .take(MAX_COMMANDS)
                    .map(|command| AgentCommand {
                        name: cut(&command.name, MAX_LINE),
                        description: cut(&command.description, MAX_DESCRIPTION),
                        hint: match &command.input {
                            Some(AvailableCommandInput::Unstructured(input)) => {
                                cut(&input.hint, MAX_LINE)
                            }
                            _ => String::new(),
                        },
                    })
                    .collect();
            }
            SessionUpdate::CompactionUpdate(update) => self.compaction(update),
            _ => {}
        }

        self.info.state != before || self.info.title != title
    }

    /// Replaces the plan with `steps`. A step keeps when it started and
    /// ended from the step of the same text in the plan before; a live
    /// session dates a step when it begins to run and when it stops.
    pub(super) fn set_plan<'a>(&mut self, steps: impl Iterator<Item = (&'a str, PlanStatus)>) {
        let before = std::mem::take(&mut self.info.state.plan);
        let now = (self.info.state.status != Status::Starting).then(crate::logs::unix_now);

        self.info.state.plan = steps
            .take(MAX_PLAN)
            .map(|(content, status)| {
                let content = cut(content, MAX_LINE);
                let was = before.iter().find(|step| step.content == content);
                let mut started_at = was.and_then(|step| step.started_at);
                let mut ended_at = was.and_then(|step| step.ended_at);

                match status {
                    PlanStatus::InProgress => {
                        started_at = started_at.or(now);
                        ended_at = None;
                    }
                    _ if started_at.is_some() => ended_at = ended_at.or(now),
                    PlanStatus::Completed => {
                        started_at = now;
                        ended_at = now;
                    }
                    _ => {}
                }

                PlanEntry {
                    content,
                    status,
                    started_at,
                    ended_at,
                }
            })
            .collect();
    }

    /// Whether the agent compacted the conversation since the last ask.
    pub(crate) fn take_compacted(&mut self) -> bool {
        std::mem::take(&mut self.compacted)
    }

    /// A compaction started or ended: a finished one shows once in the
    /// transcript, and the usage before it no longer holds.
    fn compaction(&mut self, update: &CompactionUpdate) {
        let failed = match &update.status {
            CompactionStatus::InProgress => {
                self.info.state.summary = "Compacting the conversation".into();
                return;
            }
            CompactionStatus::Completed => false,
            CompactionStatus::Failed => true,
            _ => return,
        };

        if self.compactions.len() >= MAX_COMPACTIONS {
            self.compactions.clear();
        }

        if !self.compactions.insert(update.compaction_id.clone()) {
            return;
        }

        if failed {
            let why = match &update.error {
                MaybeUndefined::Value(error) => format!(": {error}"),
                _ => String::new(),
            };
            self.push(
                EntryKind::Other,
                &format!("[compacting the conversation failed{why}]"),
            );
            return;
        }

        self.push(EntryKind::Compacted, COMPACTED_ENTRY);
        self.info.context = None;
        self.compacted = true;
    }

    fn user_chunk(&mut self, text: &str) {
        if let Some(rest) = crate::tags::after_interruption(text) {
            self.push_entry(EntryKind::Other, "Interrupted".into());
            self.in_message = false;
            if !rest.trim().is_empty() {
                self.user_chunk(rest);
            }
            return;
        }

        if self.in_message
            && let Some(last) = self.transcript.back_mut()
            && last.kind == EntryKind::User
        {
            if self.info.agent == "claude"
                && (last.text.contains(CLAUDE_CONTINUATION) || text.contains(CLAUDE_CONTINUATION))
            {
                push_cut(&mut last.text, text, MAX_SUMMARY);
            } else {
                let joined = format!("{}{text}", last.text);
                last.text = crate::tags::cut_prompt(&joined, MAX_ENTRY);
            }
        } else {
            let shown = if self.info.agent == "claude" && text.contains(CLAUDE_CONTINUATION) {
                cut(text, MAX_SUMMARY)
            } else {
                crate::tags::cut_prompt(text, MAX_ENTRY)
            };
            self.push_entry(EntryKind::User, shown);
            self.in_message = true;
            // A replayed prompt starts a turn.
            self.turn_images.clear();
            // Only the first prompt of a session with no title names it.
            self.naming = self.info.title.is_none();
        }

        if self.naming
            && let Some(prompt) = self.transcript.back()
        {
            // Claude replays compaction summaries as user messages on restore.
            // Also defer partial prefixes while the message is streaming.
            self.info.title = crate::tags::title(&prompt.text).filter(|title| {
                !CLAUDE_CONTINUATION.starts_with(title) && !title.starts_with(CLAUDE_CONTINUATION)
            });
        }
    }

    /// An image the agent replays with a prompt, on its own line.
    fn user_image(&mut self, picture: Picture) {
        let line = image_line(&picture.data);
        self.keep(picture);
        let joined = match self.transcript.back() {
            Some(last)
                if self.in_message
                    && last.kind == EntryKind::User
                    && !last.text.ends_with('\n') =>
            {
                format!("\n{line}\n")
            }
            _ => format!("{line}\n"),
        };
        self.user_chunk(&joined);
    }

    /// An image the agent shows in its message, on its own line.
    fn agent_image(&mut self, picture: Picture) {
        let line = image_line(&picture.data);
        self.keep(picture);
        // Whole, and not in the last message the caller is told.
        if self.in_message
            && let Some(last) = self.transcript.back_mut()
            && last.kind == EntryKind::Agent
        {
            last.text.push('\n');
            last.text.push_str(&line);
            last.text.push('\n');
        } else {
            self.push_entry(EntryKind::Agent, format!("{line}\n"));
            self.in_message = true;
            self.info.last_message.clear();
        }
    }

    /// Pictures a tool call showed, each also on an agent line of its own
    /// so the transcript shows it with the tools folded: once a turn, at
    /// most `image_files::MAX_PER_TURN`, and none too large to send.
    pub(super) fn tool_images(&mut self, pictures: &[Picture]) {
        for picture in pictures {
            if self.turn_images.len() >= image_files::MAX_PER_TURN {
                return;
            }

            let line = image_line(&picture.data);

            if picture.data.len() > MAX_IMAGE || self.turn_images.contains(&line) {
                continue;
            }
            // `tool_output` kept it already.
            self.push_entry(EntryKind::Agent, format!("{line}\n"));
            self.in_message = false;
            self.turn_images.push(line);
        }
    }

    /// A file the agent links to: an image one shows when the turn ends.
    pub(super) fn link(&mut self, uri: &str) {
        if self.turn_links.len() < image_files::MAX_PER_TURN {
            self.turn_links
                .extend(image_files::named_in(uri).map(str::to_owned));
        }
    }

    /// The image files the turn that just ended named: in the agent's
    /// messages, its links, the files its finished edits wrote, the ones
    /// its finished reads looked at without showing them, and those its
    /// finished commands named, such as a plot one saved. Files a read
    /// showed as pictures are left out, and so is the room those pictures
    /// took. `None` when there are none.
    pub(crate) fn turn_files(&mut self) -> Option<TurnFiles> {
        let cwd = PathBuf::from(&self.info.cwd);
        let start = self.turn_start;
        let mut entry = None;
        let mut named: Vec<String> = Vec::new();

        for (at, item) in (self.dropped..).zip(&self.transcript) {
            if at > start && item.kind == EntryKind::Agent {
                entry = Some(at);
                named.extend(image_files::named_in(&item.text).map(str::to_owned));
            }
        }

        named.append(&mut self.turn_links);
        let mut done: Vec<&ToolCall> = self
            .tools
            .values()
            .filter(|tool| tool.entry > start && tool.status == ToolCallStatus::Completed)
            .collect();
        done.sort_by_key(|tool| tool.entry);
        let mut shown: Vec<PathBuf> = Vec::new();
        let mut ran: Vec<&str> = Vec::new();

        for tool in done {
            let read = tool.kind == ToolKind::Read;
            if read && !tool.pictures.is_empty() {
                shown.extend(
                    tool.paths
                        .iter()
                        .filter_map(|name| image_files::resolve(&cwd, name)),
                );
            } else if read || EDIT_KINDS.contains(&tool.kind) {
                named.extend(tool.paths.iter().cloned());
            } else if tool.kind == ToolKind::Execute {
                ran.extend(image_files::named_in(&tool.title));
                ran.extend(image_files::named_in(&tool.output));
            }
        }

        let room = image_files::MAX_PER_TURN.saturating_sub(self.turn_images.len());
        let mut paths: Vec<PathBuf> = Vec::new();

        for path in named
            .iter()
            .filter_map(|name| image_files::resolve(&cwd, name))
        {
            if paths.len() >= room {
                break;
            }

            if !paths.contains(&path) && !shown.contains(&path) {
                paths.push(path);
            }
        }

        let mut made: Vec<PathBuf> = Vec::new();

        for path in ran
            .into_iter()
            .filter_map(|name| image_files::resolve(&cwd, name))
        {
            if paths.len() + made.len() >= room {
                break;
            }

            if !paths.contains(&path) && !made.contains(&path) && !shown.contains(&path) {
                made.push(path);
            }
        }
        (!paths.is_empty() || !made.is_empty()).then_some(TurnFiles {
            cwd,
            paths,
            made,
            since: self.turn_since(),
            entry,
        })
    }

    /// When the running turn began, a little early: some file systems
    /// stamp to the second.
    fn turn_since(&self) -> SystemTime {
        let began = self.turn_began.unwrap_or_else(SystemTime::now);
        began.checked_sub(Duration::from_secs(2)).unwrap_or(began)
    }

    /// Where to look for the files the turn that just ended made with its
    /// commands; `None` when it ran none.
    pub(crate) fn turn_made(&self) -> Option<TurnMade> {
        let start = self.turn_start;
        let turn: Vec<&ToolCall> = self
            .tools
            .values()
            .filter(|tool| tool.entry > start)
            .collect();
        if !turn.iter().any(|tool| tool.kind == ToolKind::Execute) {
            return None;
        }

        let written = turn
            .iter()
            .filter(|tool| tool.status == ToolCallStatus::Completed)
            .filter(|tool| EDIT_KINDS.contains(&tool.kind) || tool.title == ARTIFACT_TOOL)
            .flat_map(|tool| tool.paths.iter().map(PathBuf::from))
            .collect();
        Some(TurnMade {
            cwd: PathBuf::from(&self.info.cwd),
            since: self.turn_since(),
            written,
        })
    }

    /// Where to look for the worktrees the turn that just ended added;
    /// `None` when none of its commands ran `git worktree add`.
    pub(crate) fn turn_worktrees(&self) -> Option<TurnWorktrees> {
        let start = self.turn_start;
        let commands: Vec<String> = self
            .tools
            .values()
            .filter(|tool| {
                tool.entry > start
                    && tool.kind == ToolKind::Execute
                    && tool.title.contains("worktree add")
            })
            .map(|tool| tool.title.clone())
            .collect();
        (!commands.is_empty()).then(|| TurnWorktrees {
            cwd: PathBuf::from(&self.info.cwd),
            since: self.turn_since(),
            commands,
        })
    }

    /// Records `trees` as worktrees the session created; true when one is new.
    pub(crate) fn created_worktrees(&mut self, trees: Vec<String>) -> bool {
        let before = self.info.worktrees.len();

        for tree in trees {
            if !self.info.worktrees.contains(&tree) {
                self.info.worktrees.push(tree);
            }
        }

        self.info.worktrees.len() != before
    }

    /// Shows `pictures`, read from the files `turn_files` gave, after the
    /// agent message `entry`: each on its own line, once.
    pub(crate) fn show_files(&mut self, entry: Option<u64>, pictures: Vec<Picture>) {
        let mut lines = String::new();

        for picture in pictures {
            let line = image_line(&picture.data);
            self.keep(picture);
            let shown = self.turn_images.contains(&line)
                || entry
                    .and_then(|at| self.entry_mut(at))
                    .is_some_and(|item| item.text.contains(&line));
            if !shown && !lines.contains(&line) {
                lines.push('\n');
                lines.push_str(&line);
            }
        }

        if lines.is_empty() {
            return;
        }
        // The lines go whole, past an entry's length if need be.
        match entry.and_then(|at| self.entry_mut(at)) {
            Some(item) => item.text.push_str(&lines),
            None => {
                self.push_entry(EntryKind::Agent, lines.trim_start().to_owned());
                self.in_message = false;
            }
        }
    }

    /// Part of a thought: the summary says "Thinking" until the thought has
    /// a line to show, then that line. The thought is a transcript entry of
    /// its own once it has text, so a redacted one shows nothing.
    fn thought_chunk(&mut self, content: &ContentBlock, now: Instant) {
        if self.open_thought.is_none() {
            self.info.state.summary = "Thinking".into();
            // A loaded session replays its thoughts all at once.
            let started = (self.info.state.status != Status::Starting)
                .then(|| self.active_at.unwrap_or(now).min(now));
            self.open_thought = Some(OpenThought {
                text: String::new(),
                entry: None,
                started,
            });
        }

        if let ContentBlock::Text(text) = content {
            if let Some(open) = &mut self.open_thought
                && open.text.len() < MAX_THOUGHT
            {
                open.text.push_str(&text.text);
            }

            self.thought_text(&text.text);
        }

        if let Some(open) = &self.open_thought
            && let Some(line) = thought_line(&open.text)
        {
            self.info.state.summary = cut(&line, MAX_LINE);
        }
    }

    /// Adds `text` to the open thought's entry, made at its first text.
    fn thought_text(&mut self, text: &str) {
        let Some(open) = &self.open_thought else {
            return;
        };

        match open.entry {
            Some(at) => {
                if let Some(entry) = self.entry_mut(at) {
                    push_cut(&mut entry.text, text, MAX_ENTRY);
                }
            }
            None if !text.trim().is_empty() => {
                self.in_message = false;
                let at = self.push_entry(EntryKind::Thought, cut(text.trim_start(), MAX_ENTRY));
                if let Some(open) = &mut self.open_thought {
                    open.entry = Some(at);
                }
            }
            None => {}
        }
    }

    /// The thought arriving ended at `now`: its entry says how long it took.
    pub(crate) fn end_thought(&mut self, now: Instant) {
        let Some(open) = self.open_thought.take() else {
            return;
        };
        let Some(entry) = open.entry.and_then(|at| self.entry_mut(at)) else {
            return;
        };
        entry.text.truncate(entry.text.trim_end().len());
        if let Some(started) = open.started {
            let took = now.saturating_duration_since(started).as_millis();
            entry.ms = Some(u64::try_from(took).unwrap_or(u64::MAX));
        }
    }

    fn message_chunk(&mut self, text: &str, id: Option<&MessageId>) {
        let same_message = id.is_none_or(|id| self.message_id.as_ref() == Some(id));
        if let Some(id) = id {
            self.message_id = Some(id.clone());
        }

        if self.in_message
            && same_message
            && let Some(last) = self.transcript.back_mut()
            && last.kind == EntryKind::Agent
        {
            push_cut(&mut last.text, text, MAX_ENTRY);
        } else {
            self.push_entry(EntryKind::Agent, cut(text, MAX_ENTRY));
            self.in_message = true;
            self.info.last_message.clear();
        }

        push_cut(&mut self.info.last_message, text, MAX_LAST_MESSAGE);
    }
}
