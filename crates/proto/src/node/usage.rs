//! What coding agents cost and how much of their plans is left, as a node
//! reports it on a `SessionsRequest::FollowUsage` stream.
//!
//! Like the rest of the node link these are compact msgpack, so a field is
//! added only at the end with `#[serde(default)]`.

use crate::SessionId;
use crate::{AccountName, AgentSlug, ModelId, ProviderCredits};
use serde::{Deserialize, Serialize};

/// The longest window a plan limit may name, in minutes: a month.
pub const MAX_WINDOW_MINUTES: u32 = 31 * 24 * 60;

/// What one finished turn of a session spent.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TurnUsage {
    /// The node's id of the session, such as `a3f9c1`.
    pub session: SessionId,
    /// The agent, such as `claude`.
    pub agent: AgentSlug,
    /// The folder the session runs in.
    pub cwd: String,
    /// When the turn ended, in Unix seconds.
    pub at: u64,
    /// What the turn cost at API prices, in US dollars, when the agent
    /// reports a cost (an ACP `usage_update`'s running `cost`, counted per
    /// turn). Codex reports none.
    pub cost_usd: Option<f64>,
    /// Every token the turn used: input, cached input, output.
    pub tokens: u64,
    /// The same by model, when the agent says; they may add up to more
    /// than `tokens`, counting subagents.
    pub models: Vec<ModelTokens>,
    /// The agent's own id of the session, such as Claude Code's session
    /// id, when it said: the key a `SessionSpend` of the same session
    /// has, so the caller counts the session once.
    pub agent_session: Option<SessionId>,
}

/// The tokens one model used.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelTokens {
    /// The model as the agent names it, such as `claude-opus-4-1`.
    pub model: ModelId,
    pub tokens: u64,
}

/// The longest model name kept.
pub const MAX_MODEL_NAME: usize = 200;
/// The most models one turn reports.
pub const MAX_TURN_MODELS: usize = 16;

/// The most hour buckets one `SessionSpend` carries.
pub const MAX_SESSION_HOURS: usize = 4_000;

/// What one session of a coding agent spent, as the node read it from the
/// agent's own session log, sessions started outside Beep included. Sent
/// on a `FollowUsage` stream that asked for `history`. Each report is whole
/// from `since` on: it replaces what the reader kept for the session from
/// that hour, so reading a log again never counts it twice.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionSpend {
    /// The agent, such as `claude`.
    pub agent: AgentSlug,
    /// The agent's own id of the session, as `TurnUsage::agent_session`
    /// names it.
    pub session: SessionId,
    /// The folder it ran in.
    pub cwd: String,
    /// The start of what the report covers, in Unix seconds.
    pub since: u64,
    /// What it spent each hour with each model.
    pub hours: Vec<HourSpend>,
    /// Session totals without dated usage, replaced in full on every report.
    #[serde(default)]
    pub historical: Vec<HistoricalSpend>,
}

/// A place in a node's record of what sessions spent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpendCursor {
    /// Names the record: a node that lost its record starts another.
    pub epoch: String,
    /// Rises with each change of a session in the record.
    pub revision: u64,
}

/// The remaining undated usage and its known transcript bounds, in Unix seconds.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoricalSpend {
    pub first: Option<u64>,
    pub last: Option<u64>,
    pub tokens: u64,
    pub cost_usd: f64,
    pub billing: Billing,
}

/// What one session spent with one model in one hour.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HourSpend {
    /// The start of the hour, in Unix seconds.
    pub hour: u64,
    /// The model as the agent names it, such as `claude-opus-4-1`.
    pub model: ModelId,
    /// Input tokens read fresh, not from the cache.
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// What the priced tokens cost at API prices, in US dollars.
    pub cost_usd: f64,
    /// The tokens no price covered, of a model the node has no price for.
    pub unpriced_tokens: u64,
    /// How it was paid for. `Unknown` from a node from before it said.
    pub billing: Billing,
}

/// How what an agent spent was paid for.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
#[derive(strum::AsRefStr, strum::IntoStaticStr, strum::EnumString)]
pub enum Billing {
    /// A subscription covered it, such as a Claude or ChatGPT plan or
    /// GitHub Copilot: the tokens cost nothing more.
    #[strum(serialize = "subscription")]
    Subscription,
    /// Paid by the token: an API key, OpenRouter, Bedrock, Vertex.
    #[strum(serialize = "metered")]
    Metered,
    /// The node could not tell, or a newer node named a way this one does
    /// not know.
    #[default]
    #[serde(other)]
    #[strum(serialize = "unknown")]
    Unknown,
}

impl Billing {
    /// Whether a subscription covered `agent`'s use. Unknown is one for Claude
    /// Code and Codex, whose logs do not say and which mostly run on a plan.
    pub fn on_subscription(self, agent: &AgentSlug) -> bool {
        match self {
            Self::Subscription => true,
            Self::Metered => false,
            Self::Unknown => *agent == AgentSlug::CLAUDE || *agent == AgentSlug::CODEX,
        }
    }
}

impl HourSpend {
    /// Every token: input, cached input, cache writes and output.
    pub fn tokens(&self) -> u64 {
        self.input_tokens
            .saturating_add(self.output_tokens)
            .saturating_add(self.cache_read_tokens)
            .saturating_add(self.cache_write_tokens)
    }
}

/// An agent's plan usage and provider balances, as the node last found them. Each
/// report is whole: it replaces the one before for that agent.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanUsage {
    /// The agent, such as `claude`, `codex` or `flsh`.
    pub agent: AgentSlug,
    /// The plan, such as `max` or `pro`, when the agent says: free-form
    /// text the agent reports.
    pub plan: Option<String>,
    pub windows: Vec<LimitWindow>,
    /// When it was read, in Unix seconds.
    pub at: u64,
    /// Provider balances reported by the agent, separate from its session cost.
    #[serde(default)]
    pub credits: Vec<ProviderCredits>,
    /// The agent's named account it is for; `None` for the default one. A
    /// node from before named accounts reports only the default one.
    #[serde(default)]
    pub account: Option<AccountName>,
    /// Signed-in identity reported by the CLI that measured usage.
    #[serde(default)]
    pub email: Option<String>,
}

/// One rate limit window of a plan.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LimitWindow {
    /// How long the window is: 300 for five hours, 10080 for a week.
    pub minutes: u32,
    /// How much of it is used, from 0 to 100.
    pub used_percent: f64,
    /// When it resets, in Unix seconds, when known.
    pub resets_at: Option<u64>,
    /// What it is limited to, such as `Opus`; `None` for the whole plan.
    /// Free-form text the agent reports.
    pub scope: Option<String>,
}

impl LimitWindow {
    /// Whether `other` is the same window, perhaps at another moment.
    pub fn same(&self, other: &LimitWindow) -> bool {
        self.minutes == other.minutes && self.scope == other.scope
    }
}
