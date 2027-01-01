//! What a session's live state keeps and cuts.

use agent_client_protocol::v1::schema::ToolKind;

/// The tail of an agent that keeps no transcript file Beep reads: its live
/// transcript is all there is, so it keeps more.
pub(super) const KEPT_ENTRIES: usize = 1000;
pub(super) const KEPT_BYTES: usize = 512 * 1024;

/// Whether the agent keeps a transcript file Beep reads, so a session's live
/// state keeps only a tail.
pub(in crate::agents) fn keeps_history(agent: &str) -> bool {
    matches!(
        agent,
        "claude" | "codex" | "pi" | "omp" | "grok" | "flsh" | "agy"
    )
}

/// The most transcript entries a live session keeps, and the most bytes of
/// them: older ones are dropped, and read from the agent's own log.
pub(in crate::agents) const TAIL_ENTRIES: usize = 200;
pub(super) const TAIL_BYTES: usize = 256 * 1024;
pub(super) use crate::logs::tool_output::MAX_CALL_ENTRY as MAX_ENTRY;
/// The longest last message sent to the caller.
pub(super) const MAX_LAST_MESSAGE: usize = 4 * 1024;
/// The most files and plan entries reported.
pub(super) const MAX_FILES: usize = 50;
pub(super) const MAX_PLAN: usize = 30;
/// The most commands kept of those the agent advertises.
pub(super) const MAX_COMMANDS: usize = 200;
/// The longest command description kept; skills describe themselves at
/// length.
pub(super) const MAX_DESCRIPTION: usize = 240;
/// The most compactions remembered, so an update of one is shown once.
pub(super) const MAX_COMPACTIONS: usize = 100;
/// The longest summary or question detail.
pub(super) const MAX_LINE: usize = beep_proto::node::agent::MAX_QUESTION_LINE;
pub(in crate::agents) use crate::logs::window::{ARTIFACT_TOOL, SKILL_TOOL};

/// The `_meta` key claude-agent-acp and claude_direct forward Claude Code's rate limit
/// events under, in a `usage_update`.
pub(super) const CLAUDE_RATE_LIMIT: &str = "_claude/rateLimit";
/// The `_meta` key codex_direct forwards Codex's `account/rateLimits/updated`
/// notifications under, in a `usage_update`.
pub(super) const CODEX_RATE_LIMIT: &str = "_codex/rateLimits";
/// The `_meta` key flsh sets on a thought chunk that is a status line, such
/// as a retry after the model's stream broke, rather than thinking.
pub(super) const FLSH_NOTICE: &str = "flsh/notice";

/// The most background tasks kept.
pub(super) const MAX_TASKS: usize = 20;

/// The most of a thought kept to find its line.
pub(super) const MAX_THOUGHT: usize = 8 * 1024;

/// The most of a subagent's steps its entry names; it counts them all.
pub(super) const MAX_STEPS: usize = 60;

/// ACP tool kinds that change files.
pub(super) const EDIT_KINDS: &[ToolKind] = &[ToolKind::Edit, ToolKind::Delete, ToolKind::Move];
