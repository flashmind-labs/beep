//! The transcript and state of a session: entries, spend and questions.

use super::{
    Live, TurnTokens,
    content::{cut, detail},
    limits::{
        CLAUDE_RATE_LIMIT, CODEX_RATE_LIMIT, KEPT_BYTES, KEPT_ENTRIES, MAX_ENTRY, MAX_LAST_MESSAGE,
        TAIL_BYTES, TAIL_ENTRIES, keeps_history,
    },
    tools::CodexChild,
};
use crate::agents::{
    acp::wire_name,
    images::Images,
    plans,
    timeline::{TimelineLog, TurnMeta},
    usage::{UsageHub, claude_rate_limit, flsh_credits},
};
use crate::calls::Tool as BeepTool;
use crate::logs::picture::Picture;
use crate::logs::subagent::Run;
use crate::logs::unix_now;
use crate::logs::window::window;
use agent_client_protocol::v1::schema::{
    RequestPermissionRequest, SessionUpdate, ToolCallId, ToolCallStatus, ToolKind,
};
use beep_proto::{
    AgentSlug, SessionId,
    node::{
        agent::{
            AnswerOption, Entry, EntryKind, OptionKind, Question, SessionInfo, Status, StopReason,
            ToolWork,
        },
        usage::TurnUsage,
    },
};
use serde_json::Value;
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::Arc,
    time::{Instant, SystemTime},
};

impl Live {
    pub(crate) fn new(mut info: SessionInfo, images: Arc<Images>, usage: Arc<UsageHub>) -> Self {
        info.title = info.title.as_deref().and_then(crate::tags::title);
        let folder = PathBuf::from(&info.cwd);
        Self {
            folder: Some(folder.clone()),
            place_wanted: Some(folder),
            info,
            images,
            usage,
            ..Self::default()
        }
    }

    pub(crate) fn with_timeline(mut self, timeline: Arc<TimelineLog>) -> Self {
        self.timeline = timeline;
        self
    }

    /// The start of the turn the timeline records into, when this session records one.
    fn recorded_turn(&self) -> Option<u64> {
        self.timeline_turn_at.filter(|_| self.records_timeline())
    }

    fn records_timeline(&self) -> bool {
        !self.info.reviewer && !self.info.assistant && !self.info.id.as_ref().is_empty()
    }

    pub(super) fn timeline_tool_started(&self, kind: ToolKind) {
        if let Some(at) = self.recorded_turn() {
            let work = match kind {
                ToolKind::Edit | ToolKind::Delete | ToolKind::Move => ToolWork::Edit,
                ToolKind::Execute => ToolWork::Run,
                ToolKind::Read | ToolKind::Search | ToolKind::Fetch => ToolWork::Read,
                _ => ToolWork::Other,
            };
            self.timeline
                .tool_started(&self.info.id, at, unix_now(), work);
        }
    }

    pub(crate) fn timeline_question_asked(&self) {
        if let Some(at) = self.recorded_turn() {
            self.timeline.question_asked(&self.info.id, at, unix_now());
        }
    }

    pub(crate) fn timeline_question_answered(&self) {
        if let Some(at) = self.recorded_turn() {
            self.timeline
                .question_answered(&self.info.id, at, unix_now());
        }
    }

    pub(crate) fn timeline_turn_ended(&mut self, stop: StopReason) {
        let Some(at) = self.timeline_turn_at.take() else {
            return;
        };
        if !self.records_timeline() {
            return;
        }
        let start = usize::try_from(self.turn_start.saturating_sub(self.dropped)).unwrap_or(0);
        let reply = self
            .transcript
            .iter()
            .skip(start)
            .rev()
            .find(|entry| entry.kind == EntryKind::Agent && !entry.text.trim().is_empty())
            .map(|entry| entry.text.as_str())
            .unwrap_or("");
        self.timeline.turn_ended(
            &self.info.id,
            at,
            unix_now(),
            stop,
            self.info.title.as_deref(),
            reply,
        );
    }

    pub(crate) fn timeline_rename(&self, from: &SessionId, to: &SessionId) {
        if !from.as_ref().is_empty() && from != to {
            self.timeline.rename_session(from, to);
        }
    }

    pub(in crate::agents) fn seed_timeline(&self, timeline: &TimelineLog) {
        let entries: Vec<Entry> = self.transcript.iter().cloned().collect();
        timeline.seed_from_entries(&self.info, &entries);
    }

    /// Counts what the session spent since the last count, with `tokens`
    /// the turn used, as a finished turn. Nothing when it spent nothing.
    pub(crate) fn spent(&mut self, mut tokens: TurnTokens) {
        if let Some(total) = self.flsh_tokens {
            tokens.total = total.checked_sub(self.info.tokens).unwrap_or(total);
        }

        let cost_usd = self.unbilled.take();

        if tokens.total == 0 && tokens.models.is_empty() && cost_usd.is_none() {
            return;
        }

        self.info.tokens = self
            .flsh_tokens
            .unwrap_or_else(|| self.info.tokens.saturating_add(tokens.total));

        self.usage.record(TurnUsage {
            session: self.info.id.clone(),
            agent: AgentSlug::new(self.info.agent.as_str()),
            cwd: self.info.cwd.clone(),
            at: unix_now(),
            cost_usd,
            tokens: tokens.total,
            models: tokens.models,
            agent_session: self.agent_session.clone(),
        });
        // The restart note keeps what each session used.
        crate::events::open_changed();
    }

    /// Takes a `usage_update`'s running cost and the rate limits it carries.
    pub(crate) fn usage_update(
        &mut self,
        cost: Option<(f64, &str)>,
        meta: Option<&serde_json::Map<String, Value>>,
    ) {
        let flsh_usage = (self.info.agent == "flsh")
            .then(|| meta.and_then(|meta| meta.get("flsh/sessionUsage")))
            .flatten();
        let amount = cost
            .filter(|(amount, currency)| *currency == "USD" && amount.is_finite() && *amount >= 0.0)
            .map(|(amount, _)| amount)
            .or_else(|| {
                // flsh omits the ACP cost if any request was unpriced.
                // Its metadata still carries the subtotal of priced requests.
                flsh_usage?
                    .get("total_cost")?
                    .as_str()?
                    .parse::<f64>()
                    .ok()
                    .filter(|amount| amount.is_finite() && *amount > 0.0)
            });

        if let Some(amount) = amount {
            // A total lower than before starts again, as after a restart.
            let delta = if amount >= self.cost_seen {
                amount - self.cost_seen
            } else {
                amount
            };
            self.cost_seen = amount;

            if delta > 0.0 {
                *self.info.cost_usd.get_or_insert(0.0) += delta;
                *self.unbilled.get_or_insert(0.0) += delta;
            }
        }

        if let Some(total) = flsh_usage
            && total.get("tokens_unknown") == Some(&Value::Bool(false))
            && let Some(tokens) = total
                .get("input_tokens")
                .and_then(Value::as_u64)
                .zip(total.get("output_tokens").and_then(Value::as_u64))
                .and_then(|(input, output)| input.checked_add(output))
        {
            self.flsh_tokens = Some(tokens);
        }

        if self.info.agent == "flsh"
            && let Some(credits) = meta
                .and_then(|meta| meta.get("flsh/credits"))
                .and_then(flsh_credits)
        {
            match self
                .info
                .credits
                .iter_mut()
                .find(|held| held.provider == credits.provider)
            {
                Some(held) => *held = credits.clone(),
                None => self.info.credits.push(credits.clone()),
            }

            self.usage.update_credits(
                &(
                    AgentSlug::new(self.info.agent.as_str()),
                    self.info.account.clone(),
                ),
                credits,
                unix_now(),
            );
        }

        if let Some(info) = meta.and_then(|meta| meta.get(CLAUDE_RATE_LIMIT)) {
            self.usage.update_windows(
                &(AgentSlug::CLAUDE, self.info.account.clone()),
                claude_rate_limit(info),
                unix_now(),
            );
        }

        if let Some(info) = meta.and_then(|meta| meta.get(CODEX_RATE_LIMIT))
            && let Some(plan) = plans::codex_plan(info, unix_now())
        {
            self.usage.update_plan_windows(
                &(AgentSlug::CODEX, self.info.account.clone()),
                plan.plan,
                plan.windows,
                plan.at,
            );
        }
    }

    /// Notes that a tool finished in this session so plan limits refresh when due.
    pub(crate) fn note_activity(&self) {
        self.usage.note_activity();
    }

    /// Keeps a picture the transcript shows, for the apps to ask for.
    pub(crate) fn keep(&self, picture: Picture) {
        self.images.keep(&self.info.id, picture);
    }

    pub(crate) fn status(&self) -> Status {
        self.info.state.status
    }

    /// Whether it is idle with nothing queued and no subagent at work.
    pub(crate) fn at_rest(&self) -> bool {
        self.status() == Status::Idle
            && self.info.state.queued == 0
            && self.info.state.subagents == 0
            && !self.orphaned_subagents
    }

    /// The Codex subagents shown at entry `from` or later.
    pub(crate) fn codex_children(&self, from: u64) -> Vec<CodexChild> {
        self.tools
            .iter()
            .filter(|(_, tool)| tool.entry >= from && tool.parent.is_none())
            .filter_map(|(id, tool)| {
                let subagent = tool.subagent.as_ref().filter(|sub| sub.codex)?;
                (!subagent.threads.is_empty()).then(|| CodexChild {
                    call: id.clone(),
                    threads: subagent.threads.clone(),
                })
            })
            .collect()
    }

    pub(crate) fn claude_children(&self, from: u64, len: usize) -> Vec<(usize, String)> {
        self.tools
            .iter()
            .filter_map(|(id, tool)| {
                if tool.parent.is_some() || tool.subagent.as_ref().is_none_or(|sub| sub.codex) {
                    return None;
                }

                let at = usize::try_from(tool.entry.checked_sub(from)?).ok()?;
                (at < len).then(|| (at, id.to_string()))
            })
            .collect()
    }

    /// The entry of call `id` with its subagent's `run` read from disk,
    /// and where that entry is.
    pub(crate) fn with_run(&self, id: &ToolCallId, run: &Run) -> Option<(u64, String)> {
        let tool = self.tools.get(id)?;
        Some((tool.entry, tool.entry_with(&self.steps_of(tool), Some(run))))
    }

    /// The last `last` entries and how many came before them.
    #[cfg(all(test, unix))]
    pub(crate) fn transcript(&self, last: usize) -> (Vec<Entry>, u64) {
        self.transcript_before(last, None)
    }

    /// The last `last` entries before the one with index `before` (the end
    /// when `None`) and how many came before them. Entries the session
    /// dropped are gone: past them the answer is empty.
    pub(crate) fn transcript_before(&self, last: usize, before: Option<u64>) -> (Vec<Entry>, u64) {
        let range = window(self.dropped, self.transcript.len(), last, before);
        let earlier = self.dropped + range.start as u64;
        let entries = self.transcript.range(range).cloned().collect();
        (entries, earlier)
    }

    /// Notes whether the user stopped the turn that ended, or closed the
    /// session: a child's log says so, since its parent may have too.
    pub(crate) fn stopped(&mut self, by_user: bool) {
        self.stopped_by_user = by_user;
        if by_user && self.info.parent.is_some() {
            self.push(EntryKind::Other, "Stopped by you");
        }
    }

    pub(crate) fn push(&mut self, kind: EntryKind, text: &str) {
        self.end_thought(Instant::now());
        self.in_message = false;
        self.push_entry(kind, cut(text, MAX_ENTRY));
    }

    pub(super) fn push_entry(&mut self, kind: EntryKind, text: String) -> u64 {
        let mut entry = Entry::new(kind, text);

        if self.info.state.status != Status::Starting {
            entry.sent_at = Some(unix_now());
        }

        self.push_whole(entry)
    }

    /// Inserts an out-of-band entry (such as a late background subagent card
    /// with no prior spawn call) before any open thought or reply, so
    /// streaming text is never split across two entries.
    pub(super) fn push_background_entry(&mut self, kind: EntryKind, text: String) -> u64 {
        let mut entry = Entry::new(kind, text);

        if self.info.state.status != Status::Starting {
            entry.sent_at = Some(unix_now());
        }

        let len = self.transcript.len();
        let open_thought = self.open_thought.as_ref().and_then(|open| open.entry);
        let mut index = len;

        let open_back = len > 0
            && ((self.in_message && self.transcript[len - 1].kind == EntryKind::Agent)
                || (open_thought == Some(self.dropped + (len - 1) as u64)
                    && self.transcript[len - 1].kind == EntryKind::Thought));

        if open_back {
            index = len - 1;
        } else if self.turn_running() && self.autonomous_turn.is_none() {
            while index > 0 {
                let pos = self.dropped + (index - 1) as u64;
                if pos < self.turn_start || self.transcript[index - 1].kind != EntryKind::Agent {
                    break;
                }
                index -= 1;
            }
        }

        let at = self.dropped + index as u64;
        self.transcript.insert(index, entry);
        if let Some(open) = &mut self.open_thought
            && let Some(pos) = &mut open.entry
            && *pos >= at
        {
            *pos += 1;
        }
        self.trim();

        at
    }

    fn push_whole(&mut self, entry: Entry) -> u64 {
        self.transcript.push_back(entry);
        let at = self.dropped + self.transcript.len() as u64 - 1;
        self.trim();

        at
    }

    /// Drops the oldest entries until the tail is within `TAIL_ENTRIES` and
    /// `TAIL_BYTES`, always keeping the newest, and the tools whose entries
    /// went with them.
    fn trim(&mut self) {
        let mut bytes: usize = self.transcript.iter().map(entry_bytes).sum();
        let mut popped = false;
        let (entries, budget) = if keeps_history(&self.info.agent) && !self.unlined {
            (TAIL_ENTRIES, TAIL_BYTES)
        } else {
            (KEPT_ENTRIES, KEPT_BYTES)
        };

        while self.transcript.len() > 1 && (self.transcript.len() > entries || bytes > budget) {
            let Some(entry) = self.transcript.pop_front() else {
                break;
            };
            bytes = bytes.saturating_sub(entry_bytes(&entry));

            // A running turn still names the image files its messages link.
            if self.turn_running()
                && self.dropped > self.turn_start
                && entry.kind == EntryKind::Agent
            {
                self.link(&entry.text);
            }

            self.dropped += 1;
            popped = true;
        }

        if popped {
            self.prune_tools();
        }
    }

    /// Shows again `earlier`, the transcript the session had before the
    /// node restarted, for an agent that resumes without replaying it.
    pub(crate) fn restore(&mut self, earlier: Vec<Entry>) {
        self.end_thought(Instant::now());
        self.in_message = false;

        for entry in earlier {
            self.push_whole(entry);
        }
    }

    /// Replaces any partial replay from a failed `session/load` with `earlier`,
    /// preserving any leading startup note pushed before loading began and
    /// keeping the longer live history cap because the fallback disk file lacks `earlier`.
    pub(crate) fn replace_replay(&mut self, earlier: Vec<Entry>, initial_title: Option<String>) {
        let keep = if self.dropped == 0 {
            self.transcript
                .iter()
                .take_while(|entry| entry.kind == EntryKind::Other && entry.sent_at.is_none())
                .count()
        } else {
            0
        };
        self.transcript.truncate(keep);
        self.dropped = 0;
        self.keep_longer();
        self.info.title = initial_title;
        self.info.last_message.clear();
        self.info.state.subagents = 0;
        self.info.state.summary.clear();
        self.info.state.plan.clear();
        self.compacted = false;
        self.turn_links.clear();
        self.turn_images.clear();
        self.tools.clear();
        self.compactions.clear();
        self.open_thought = None;
        self.message_id = None;
        self.naming = false;
        self.restore(earlier);
    }

    pub(super) fn entry_mut(&mut self, at: u64) -> Option<&mut Entry> {
        let index = usize::try_from(at.checked_sub(self.dropped)?).ok()?;
        self.transcript.get_mut(index)
    }

    /// The agent opened its session: background subagents a replay shows ran
    /// in an earlier process, which ended them.
    ///
    /// Older Claude adapters send a compaction summary as ordinary user chunks.
    /// Wait for all chunks before removing the adapter's context wrapper.
    pub(crate) fn finish_replay(&mut self) {
        use crate::agents::compaction::{CLAUDE_CONTINUATION, summary_note};
        if self.info.agent != "claude" {
            return;
        }

        self.end_background_subagents(&self.background_subagents());

        for entry in &mut self.transcript {
            if entry.kind != EntryKind::User {
                continue;
            }

            if let Some((context, rest)) = entry.text.split_once(CLAUDE_CONTINUATION)
                && rest.starts_with(" that ran out of context.")
                && crate::tags::parts(context)
                    .iter()
                    .all(|part| matches!(part, crate::tags::Part::Context(_)))
            {
                entry.kind = EntryKind::Compacted;
                entry.text = summary_note(&entry.text[context.len()..]);
            }
        }
    }

    /// Frees what a session that ended no longer needs: its tool records,
    /// commands and marks, and with `history_on_disk` its transcript too,
    /// which the agent's own file then answers. Entry numbers go on.
    pub(crate) fn release(&mut self, history_on_disk: bool) {
        self.tools = Default::default();
        self.codex_threads = Default::default();
        self.codex_known = Default::default();
        self.commands = Vec::new();
        self.compactions = Default::default();
        self.seen = Default::default();

        if history_on_disk && self.agent_session.is_some() {
            self.dropped += self.transcript.len() as u64;
            self.transcript = Default::default();
        }
    }

    pub(in crate::agents) fn retained_range(&self) -> (u64, usize) {
        (self.dropped, self.transcript.len())
    }

    /// Copies known dates onto replayed entries in transcript order.
    pub(crate) fn restore_times(&mut self, earlier: &[Entry]) {
        let mut saved = earlier.iter().rev();

        for entry in self.transcript.iter_mut().rev() {
            if let Some(index) = saved
                .clone()
                .position(|old| old.kind == entry.kind && old.text == entry.text)
            {
                entry.sent_at = saved.nth(index).and_then(|old| old.sent_at);
            }
        }
    }

    /// The index the next pushed transcript entry will get.
    pub(crate) fn next_entry(&self) -> u64 {
        self.dropped + self.transcript.len() as u64
    }

    /// The newest entry's text when it arrived at or after `from` and is an
    /// agent message.
    pub(crate) fn last_turn_agent_text(&self, from: u64) -> Option<&str> {
        let last_index = self.next_entry().checked_sub(1)?;
        if last_index < from {
            return None;
        }
        let last = self.transcript.back()?;
        (last.kind == EntryKind::Agent).then_some(last.text.as_str())
    }

    /// Drops a trailing agent entry from this turn (`>= from`) when an ACP v1
    /// adapter echoed the turn's terminal `error` as a message chunk before
    /// failing `session/prompt`.
    pub(crate) fn drop_echoed_error(&mut self, from: u64, error: &str) {
        let wanted = error.trim();
        if wanted.is_empty() {
            return;
        }
        let Some(last_index) = self.next_entry().checked_sub(1) else {
            return;
        };
        if last_index < from {
            return;
        }
        if !self
            .transcript
            .back()
            .is_some_and(|entry| entry.kind == EntryKind::Agent && entry.text.trim() == wanted)
        {
            return;
        }

        self.transcript.pop_back();
        self.in_message = false;
        self.info.last_message = self
            .transcript
            .iter()
            .rev()
            .find(|entry| entry.kind == EntryKind::Agent)
            .map(|entry| cut(&entry.text, MAX_LAST_MESSAGE))
            .unwrap_or_default();
    }

    /// Prepares the transcript for a retry attempt of the running turn without
    /// adding a duplicate user message or starting a new timeline turn.
    pub(crate) fn prepare_retry(&mut self) {
        self.end_thought(Instant::now());
        self.active_at = Some(Instant::now());
        self.in_message = false;
        let state = &mut self.info.state;
        state.status = Status::Working;
        state.summary = "Thinking".into();
        state.error = None;
    }

    /// A prompt went to the agent.
    pub(crate) fn prompted(&mut self, text: &str) {
        // Until the agent names the session, its first prompt does.
        if self.info.title.is_none() {
            self.info.title = crate::tags::title(text);
        }

        let at = unix_now();
        self.end_thought(Instant::now());
        self.active_at = Some(Instant::now());
        self.info.last_activity = at;
        self.in_message = false;
        self.turn_start =
            self.push_entry(EntryKind::User, crate::tags::cut_prompt(text, MAX_ENTRY));
        if let Some(entry) = self.entry_mut(self.turn_start) {
            entry.sent_at = Some(at);
        }
        if self.records_timeline() {
            self.timeline_turn_at = Some(at);
            self.timeline.prompt_started(
                TurnMeta {
                    session: self.info.id.clone(),
                    agent: self.info.agent.clone(),
                    cwd: self.info.cwd.clone(),
                    title: self.info.title.clone(),
                    root: self.info.parent.as_ref().map(|link| link.root.clone()),
                },
                at,
                text,
            );
        } else {
            self.timeline_turn_at = None;
        }
        self.turn_links.clear();
        self.turn_images.clear();
        self.turn_began = Some(SystemTime::now());
        // A tool whose entry left the transcript has nothing left to show.
        self.prune_tools();
        // The prompt's turn tells the status now.
        if let Some(turn) = &mut self.autonomous_turn {
            turn.shown = false;
        }
        let state = &mut self.info.state;
        state.status = Status::Working;
        state.summary = "Thinking".into();
        state.error = None;
    }

    /// A message joined the running turn, keeping its files and timing.
    pub(crate) fn steered(&mut self, text: &str) {
        let now = unix_now();
        self.end_thought(Instant::now());
        self.active_at = Some(Instant::now());
        self.info.last_activity = now;
        self.in_message = false;
        self.push_entry(EntryKind::User, crate::tags::cut_prompt(text, MAX_ENTRY));
        if let Some(at) = self.recorded_turn() {
            self.timeline.steered(&self.info.id, at, now, text);
        }
    }

    /// Keeps a longer tail from now on. True when that changed anything.
    pub(crate) fn keep_longer(&mut self) -> bool {
        !std::mem::replace(&mut self.unlined, true)
    }

    fn turn_running(&self) -> bool {
        matches!(self.info.state.status, Status::Working | Status::Asking)
    }

    /// Forgets the tools whose entries left the transcript, but not those
    /// still running, nor those of the running turn (its files are found from
    /// them when it ends, so they are cut down), nor the steps of a call that
    /// stays.
    fn prune_tools(&mut self) {
        let dropped = self.dropped;
        let turn = self.turn_running().then_some(self.turn_start);
        self.tools.retain(|_, tool| {
            tool.parent.is_some()
                || tool.entry >= dropped
                || turn.is_some_and(|start| tool.entry > start)
                || tool
                    .subagent
                    .as_ref()
                    .is_some_and(|sub| sub.flsh_agent || sub.flsh_delegate)
                || matches!(
                    tool.shown_status(None),
                    ToolCallStatus::Pending | ToolCallStatus::InProgress
                )
        });
        let owners: HashSet<ToolCallId> = self
            .tools
            .iter()
            .filter(|(_, tool)| tool.parent.is_none())
            .map(|(id, _)| id.clone())
            .collect();
        self.tools.retain(|_, tool| {
            tool.parent
                .as_ref()
                .is_none_or(|owner| owners.contains(owner))
        });
        // A call still running needs its input and output.
        for tool in self.tools.values_mut().filter(|tool| {
            tool.entry < dropped
                && matches!(
                    tool.status,
                    ToolCallStatus::Completed | ToolCallStatus::Failed
                )
        }) {
            tool.shrink();
        }

        self.codex_threads
            .retain(|_, call| self.tools.contains_key(call));
    }

    /// The question the agent asked in `session/request_permission`.
    pub(crate) fn question(&self, request: &RequestPermissionRequest) -> Question {
        let call = &request.tool_call;
        let known = self.tools.get(&call.tool_call_id);
        let title = call
            .fields
            .title
            .clone()
            .or_else(|| known.map(|tool| tool.title.clone()))
            .unwrap_or_else(|| "Use a tool".into());
        // A call to Beep's own tools asks in its words, not by the tool's name.
        let name = call
            .fields
            .name
            .as_deref()
            .or_else(|| known.and_then(|tool| tool.details.name.as_deref()));
        let beep = BeepTool::of_call(
            name,
            &title,
            call.meta.as_ref(),
            call.fields.raw_input.as_ref(),
        )
        .or_else(|| known.and_then(|tool| tool.beep.as_ref().map(|beep| beep.tool)));
        let text = match beep {
            Some(tool) => {
                let input = call
                    .fields
                    .raw_input
                    .as_ref()
                    .or_else(|| known.and_then(|tool| tool.beep.as_ref()?.input.as_ref()));
                tool.title(input)
            }
            None => title,
        };
        let options = request
            .options
            .iter()
            .map(|option| AnswerOption {
                id: option.option_id.0.to_string(),
                name: option.name.clone(),
                kind: wire_name(&option.kind).parse().unwrap_or(OptionKind::Other),
            })
            .collect();
        // Some agents title the question with the command itself.
        let detail = call
            .fields
            .raw_input
            .as_ref()
            .and_then(detail)
            .filter(|detail| *detail != text);
        Question {
            id: 0,
            text,
            detail,
            options,
        }
    }

    /// Applies one `session/update`. True when the compact state changed;
    /// transcript and metadata changes can still need publishing.
    pub(crate) fn apply(&mut self, update: &SessionUpdate) -> bool {
        self.apply_at(update, Instant::now())
    }
}

/// What an entry holds, for the tail's byte budget: its text and its tool's
/// input and result.
fn entry_bytes(entry: &Entry) -> usize {
    let tool = entry.tool.as_ref().map_or(0, |tool| {
        tool.input.as_ref().map_or(0, String::len) + tool.result.as_ref().map_or(0, String::len)
    });

    entry.text.len() + tool
}
