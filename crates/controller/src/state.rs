//! UI-ready domain state snapshots exposed by `AppController`.

pub use crate::approvals::{PendingQuestion, QuestionOption};
use crate::{
    machines::{BeepNode, InstalledAgent},
    status::RowStatus,
};
use beep_proto::{
    Service,
    node::{
        agent::{ModelList, ModelPick, RoutineView},
        mesh_state::SkillLibrary,
    },
};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Arc};

/// Number of deterministic accent/swatch slots used across machines and projects.
pub const PALETTE_COLOR_SLOTS: u8 = 8;

/// Computes a stable `0..PALETTE_COLOR_SLOTS` color index from a machine or project name.
pub fn deterministic_color_index(name: &str) -> u8 {
    let mut hash: u32 = 2_166_136_261;
    for byte in name.trim().bytes() {
        hash ^= u32::from(byte.to_ascii_lowercase());
        hash = hash.wrapping_mul(16_777_619);
    }
    (hash % u32::from(PALETTE_COLOR_SLOTS)) as u8
}

/// Current connectivity status of the local mesh and embedded desktop node.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MeshBanner {
    #[default]
    Opening,
    Ready {
        machine_name: String,
        online_machines: usize,
    },
    Unpaired,
    Failed(String),
}

/// Summary of a paired machine in the mesh.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineSummary {
    pub id: String,
    pub name: String,
    pub online: bool,
    pub is_local: bool,
    pub running_sessions: usize,
    #[serde(default)]
    pub free_disk_bytes: Option<u64>,
    #[serde(default)]
    pub total_disk_bytes: Option<u64>,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub color_index: u8,
    /// The coding agents it reported; `None` until it reports.
    #[serde(default)]
    pub agents: Option<Vec<InstalledAgent>>,
    /// Its beep-node; `None` on mobile.
    #[serde(default)]
    pub node: Option<BeepNode>,
}

/// Summary of a project shown in the sidebar and project switcher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSummary {
    pub id: String,
    pub name: String,
    pub local_path: Option<PathBuf>,
    pub group: Option<String>,
    pub active_count: usize,
    pub needs_you_count: usize,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub color_index: u8,
    #[serde(default)]
    pub machine_count: usize,
    #[serde(default)]
    pub primary_machine_name: Option<String>,
    #[serde(default)]
    pub synced: bool,
    #[serde(default)]
    pub last_activity_ms: i64,
    /// The name the user gave it; `name` stays its identity.
    #[serde(default)]
    pub display_name: Option<String>,
    /// Its repository's web page.
    #[serde(default)]
    pub url: Option<String>,
    /// The harnesses whose sessions may run in it; `None` is every harness.
    #[serde(default)]
    pub harnesses: Option<Vec<String>>,
}

impl ProjectSummary {
    /// What the project is called on screen.
    pub fn label(&self) -> &str {
        self.display_name.as_deref().unwrap_or(&self.name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectGroupSummary {
    pub id: String,
    pub name: String,
    pub projects: Vec<String>,
    pub folder_hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundFolderPlace {
    pub machine_id: String,
    pub machine_name: String,
    pub folder: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundFolderAgent {
    pub agent: String,
    pub sessions: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundFolderSummary {
    pub name: String,
    pub places: Vec<FoundFolderPlace>,
    pub agents: Vec<FoundFolderAgent>,
    pub last_activity_ms: i64,
}

impl SessionRow {
    pub fn overview_title(&self) -> String {
        if self.manager {
            format!("[manager] {}", self.title)
        } else {
            self.title.clone()
        }
    }
}
/// One session row in the sidebar or project list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRow {
    #[serde(default)]
    pub manager: bool,
    pub id: String,
    pub machine_id: String,
    pub machine_name: String,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    pub parent_id: Option<String>,
    pub title: String,
    pub agent: String,
    pub model: Option<String>,
    pub status: RowStatus,
    pub doing: Option<String>,
    pub updated_label: String,
    pub updated_ms: i64,
    pub changed_files: usize,
    pub cwd: Option<PathBuf>,
    pub branch: Option<String>,
    #[serde(default)]
    pub last_message_preview: Option<String>,
    #[serde(default)]
    pub last_command: Option<String>,
    #[serde(default)]
    pub is_running: bool,
    /// A live agent waiting for input, distinct from a saved transcript.
    #[serde(default)]
    pub is_idle: bool,
}

/// Visual severity tone for a top-bar usage or balance pill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UsageTone {
    #[default]
    Normal,
    Warn,
    Err,
    Ok,
}

/// One plan-limit, provider-balance, or daily-spend pill in the top usage bar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsagePill {
    pub id: String,
    pub label: String,
    pub value: String,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub percent: Option<u8>,
    #[serde(default)]
    pub five_hour_pct: Option<u8>,
    #[serde(default)]
    pub tone: UsageTone,
}

/// Aggregated plan usage, provider balances, and today's cost across online machines.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct UsageSnapshot {
    #[serde(default)]
    pub pills: Vec<UsagePill>,
    #[serde(default)]
    pub today_cost_usd: Option<f64>,
    #[serde(default)]
    pub plans: Vec<UsagePlanDetail>,
    #[serde(default)]
    pub credits: Vec<UsageCreditDetail>,
    #[serde(default)]
    pub voice: Option<UsageVoiceDetail>,
    #[serde(default)]
    pub today: UsagePeriodDetail,
    #[serde(default)]
    pub week: UsagePeriodDetail,
    #[serde(default)]
    pub month: UsagePeriodDetail,
    #[serde(default)]
    pub historical: Vec<UsageDailyRow>,
}

/// A plan as reported by a machine. Times are Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsagePlanDetail {
    pub agent: String,
    #[serde(default)]
    pub agent_label: String,
    pub account: Option<String>,
    pub plan: Option<String>,
    #[serde(default)]
    pub plan_display: Option<String>,
    pub machine_name: String,
    pub as_of: i64,
    #[serde(default)]
    pub as_of_label: String,
    pub windows: Vec<UsageWindowDetail>,
    #[serde(default)]
    pub credits: Vec<UsageCreditDetail>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageWindowDetail {
    pub minutes: u32,
    pub used_percent: f64,
    #[serde(default)]
    pub used_pct: u8,
    #[serde(default)]
    pub label: String,
    pub resets_at: Option<i64>,
    #[serde(default)]
    pub reset_label: Option<String>,
    pub scope: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageCreditDetail {
    pub provider: String,
    pub display_name: String,
    pub value_label: String,
    pub suffix_label: String,
    pub detail: Option<String>,
    pub percent_used: Option<u8>,
    pub tone: UsageTone,
    #[serde(default)]
    pub scope_label: Option<String>,
    #[serde(default)]
    pub remaining_label: String,
    #[serde(default)]
    pub used_label: String,
    #[serde(default)]
    pub total_label: String,
    #[serde(default)]
    pub resets_label: Option<String>,
    #[serde(default)]
    pub unavailable_note: Option<String>,
}

/// ElevenLabs character balance and local dictation duration counters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageVoiceDetail {
    pub provider: String,
    pub provider_label: String,
    #[serde(default)]
    pub tier_label: Option<String>,
    #[serde(default)]
    pub as_of_label: Option<String>,
    #[serde(default)]
    pub characters_used: Option<u64>,
    #[serde(default)]
    pub characters_limit: Option<u64>,
    #[serde(default)]
    pub used_percent: Option<u8>,
    #[serde(default)]
    pub reset_label: Option<String>,
    #[serde(default)]
    pub dictated_today_ms: u64,
    #[serde(default)]
    pub dictated_month_ms: u64,
}

/// Hourly spend slice inside one `UsageSpendCell`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageHourSpend {
    /// Hours from the period's first midnight on the local clock (24 per day).
    pub at: u32,
    pub tokens: u64,
    pub cost_usd: f64,
}

/// Spend for one `(project, agent, model, subscription)` cell within a period.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageSpendCell {
    pub project: Option<String>,
    pub agent: String,
    pub model: String,
    pub subscription: bool,
    pub cost_usd: f64,
    pub tokens: u64,
    #[serde(default)]
    pub hours: Vec<UsageHourSpend>,
}

/// Daily project spend and token row within a period.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageDailyRow {
    #[serde(default)]
    pub agent: Option<String>,
    pub date_label: String,
    pub project: String,
    pub cost_usd: f64,
    pub tokens: u64,
}

/// Aggregated token count for a single model within a period or harness.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageModelSpend {
    pub name: String,
    pub tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct UsagePeriodDetail {
    pub cost_usd: f64,
    pub tokens: u64,
    pub harnesses: Vec<UsageHarnessSpend>,
    #[serde(default)]
    pub cells: Vec<UsageSpendCell>,
    #[serde(default)]
    pub daily: Vec<UsageDailyRow>,
    #[serde(default)]
    pub models: Vec<UsageModelSpend>,
}

impl UsagePeriodDetail {
    pub fn total_cost_usd(&self) -> f64 {
        self.cost_usd
    }

    pub fn total_tokens(&self) -> u64 {
        self.tokens
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageHarnessSpend {
    pub agent: String,
    #[serde(default)]
    pub agent_label: String,
    /// Metered API spend in USD (`None` for subscription rows or unpriced use).
    pub cost_usd: Option<f64>,
    /// API-equivalent estimated USD for subscription rows, excluded from period totals.
    #[serde(default)]
    pub estimated_cost_usd: Option<f64>,
    pub tokens: u64,
    pub subscription: bool,
    #[serde(default)]
    pub models: Vec<UsageModelSpend>,
}

/// Discriminator for a Home review deck or forge item card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ForgeNoticeKind {
    PullRequest,
    Issue,
    Approval,
}

/// One pull request, issue, or agent approval notice surfaced on Home and PRs & Issues.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeNotice {
    pub id: String,
    pub kind: ForgeNoticeKind,
    pub title: String,
    pub project_name: String,
    #[serde(default)]
    pub project_color_index: u8,
    pub subtitle: String,
    pub action_label: String,
    #[serde(default)]
    pub secondary_action: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub needs_you: bool,
    #[serde(default)]
    pub machine_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub updated_ms: i64,
    #[serde(default)]
    pub item_number: Option<u64>,
    #[serde(default)]
    pub labels: Vec<String>,
    /// The forge state of a pull request or issue; empty for an approval.
    #[serde(default)]
    pub item: ForgeItemState,
}

/// What a forge says about one open pull request or issue.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeItemState {
    /// When it opened; 0 when the host did not say.
    pub opened_ms: i64,
    pub authored: bool,
    pub assigned: bool,
    pub review_requested: bool,
    pub draft: bool,
    pub review: ForgeReview,
    pub checks_failing: bool,
}

/// How a pull request's reviews stand.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ForgeReview {
    #[default]
    None,
    Approved,
    ChangesRequested,
}

/// Summary of an interactive PTY or background task running on a mesh machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSummary {
    pub id: String,
    pub machine_id: String,
    pub machine_name: String,
    pub title: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub running: bool,
    /// The project it was opened in, as `org/repo`.
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub started_ms: Option<i64>,
    /// How it stopped running, such as "exited 1" or "offline".
    #[serde(default)]
    pub ended: Option<String>,
}

/// Chronological activity entry shown in the Timeline view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineEntry {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    #[serde(default)]
    pub project_name: Option<String>,
    #[serde(default)]
    pub project_color_index: u8,
    #[serde(default)]
    pub agent: Option<String>,
    pub machine_name: String,
    #[serde(default)]
    pub updated_ms: i64,
    pub updated_label: String,
    #[serde(default)]
    pub machine_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
}

/// One file or directory entry inside an active session worktree (local or remote).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RemoteFileEntry {
    pub path: String,
    pub is_dir: bool,
}

/// Alias for [`RemoteFileEntry`] representing one entry in a worktree directory tree.
pub type RemoteTreeEntry = RemoteFileEntry;

/// File browser mutation requested on a local or remote worktree root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileBrowserAction {
    CreateFile {
        rel_path: String,
    },
    CreateFolder {
        rel_path: String,
    },
    Rename {
        from_rel: String,
        to_rel: String,
    },
    Copy {
        rel_paths: Vec<String>,
        dest_dir_rel: String,
    },
    Move {
        rel_paths: Vec<String>,
        dest_dir_rel: String,
    },
    Delete {
        rel_paths: Vec<String>,
    },
}

/// Cache and fetch state for a session transcript image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionImageState {
    NotRequested,
    Loading,
    Loaded(Arc<[u8]>),
    Missing,
}

/// Summary of one git worktree belonging to a session's repository.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WorktreeSummary {
    pub path: PathBuf,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub head: String,
    #[serde(default)]
    pub own: bool,
    #[serde(default)]
    pub created: bool,
}

impl WorktreeSummary {
    /// Human-readable label for a worktree: its branch name when on a branch, otherwise its short commit SHA.
    pub fn display_name(&self) -> &str {
        self.branch
            .as_deref()
            .filter(|b| !b.is_empty())
            .unwrap_or(self.head.as_str())
    }
}

impl From<beep_proto::node::agent::Worktree> for WorktreeSummary {
    fn from(value: beep_proto::node::agent::Worktree) -> Self {
        Self {
            path: PathBuf::from(value.path),
            branch: value.branch,
            head: value.head,
            own: value.own,
            created: value.created,
        }
    }
}

/// Full domain snapshot across all Beep screens.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AppSnapshot {
    pub banner: MeshBanner,
    pub machines: Vec<MachineSummary>,
    pub projects: Vec<ProjectSummary>,
    pub sessions: Vec<SessionRow>,
    pub open_session: Option<SessionDetail>,
    pub models: Vec<ModelChoice>,
    pub usage: UsageSnapshot,
    pub forge_notices: Vec<ForgeNotice>,
    pub terminals: Vec<TerminalSummary>,
    pub timeline: Vec<TimelineEntry>,
    #[serde(default)]
    pub open_files: Vec<RemoteFileEntry>,
    #[serde(default)]
    pub open_files_root: Option<PathBuf>,
    #[serde(default)]
    pub project_groups: Vec<ProjectGroupSummary>,
    #[serde(default)]
    pub found_folders: Vec<FoundFolderSummary>,
}

/// One tool call step rendered quietly inside an assistant turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolStep {
    pub id: String,
    pub label: String,
    pub detail: Option<String>,
    pub running: bool,
    pub failed: bool,
    /// Unix timestamp in seconds when the call started, when the node reports it.
    #[serde(default)]
    pub started_at_secs: Option<u64>,
}

/// Status of an item in the session's collapsible todo dock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TodoStatus {
    Pending,
    InProgress,
    Completed,
}

/// One checklist item shown in the single-line collapsible todo dock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoItem {
    pub text: String,
    pub status: TodoStatus,
}

/// Discriminator for a transcript entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChatEntryKind {
    User,
    Assistant {
        agent: String,
        model: Option<String>,
        tools: Vec<ToolStep>,
    },
    SystemNote,
    Error,
}

/// One rendered message block inside a session transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatEntry {
    pub id: String,
    pub kind: ChatEntryKind,
    pub markdown: String,
    pub timestamp_label: Option<String>,
}

/// Loading state for the currently opened session transcript.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TranscriptLoad {
    #[default]
    Idle,
    Loading,
    Loaded,
    Failed(String),
}

/// Full open session view state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionDetail {
    #[serde(default)]
    pub context_usage: Option<(u64, u64)>,
    /// Every token its turns used.
    #[serde(default)]
    pub tokens: u64,
    /// What it cost so far, in millionths of a US dollar, when the agent says.
    #[serde(default)]
    pub spent_micros: Option<u64>,
    pub row: SessionRow,
    pub entries: Vec<ChatEntry>,
    pub todos: Vec<TodoItem>,
    pub load: TranscriptLoad,
    pub can_reply: bool,
    pub pending_question: Option<PendingQuestion>,
    #[serde(default)]
    pub queued_messages: Vec<String>,
    #[serde(default)]
    pub worktrees: Vec<WorktreeSummary>,
    #[serde(default)]
    pub active_worktree: Option<PathBuf>,
    #[serde(default)]
    pub manual_worktree: bool,
}

/// Model option offered in the composer picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelChoice {
    pub agent: String,
    pub model_id: String,
    pub label: String,
}

/// Which models a coding agent takes besides those it lists, as `ListAgentModels` says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelNaming {
    /// None can be picked: it runs its own.
    Fixed,
    /// It lists none, so it takes any name.
    Named,
    /// It lists its models, and with `others` takes names outside the list too.
    Listed { others: bool },
}

/// How a coding agent's model is picked besides its list, and what runs when none is picked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelRules {
    pub naming: ModelNaming,
    /// The name of the model it runs when none is picked, when it says.
    pub default: Option<String>,
}

impl From<&ModelList> for ModelRules {
    fn from(list: &ModelList) -> Self {
        let naming = match list.pick {
            ModelPick::Fixed => ModelNaming::Fixed,
            ModelPick::Named => ModelNaming::Named,
            _ if list.models.is_empty() => ModelNaming::Named,
            _ => ModelNaming::Listed { others: list.named },
        };

        Self {
            naming,
            default: default_model(list),
        }
    }
}

/// The name of the model `list` runs when none is picked: the one it says is current, else what
/// its own default entry is described as, such as "Opus 4.6 · Most capable".
fn default_model(list: &ModelList) -> Option<String> {
    let is_default = |text: &str| text.eq_ignore_ascii_case("default");
    if let Some(current) = list.current.as_deref()
        && !current.is_empty()
        && !is_default(current)
    {
        let name = list
            .models
            .iter()
            .find(|model| model.id == current)
            .map(|model| model.name.as_str())
            .filter(|name| !name.is_empty());
        return Some(name.unwrap_or(current).to_owned());
    }

    let own = list.models.iter().find(|model| {
        let word = model.name.split(|c: char| !c.is_alphanumeric()).next();
        is_default(&model.id) || word.is_some_and(is_default)
    })?;
    let description = own.description.as_deref()?;
    let end = [" · ", " - ", ". ", ", "]
        .into_iter()
        .filter_map(|cut| description.find(cut))
        .min()
        .unwrap_or(description.len());
    let name = description[..end].trim();

    (!name.is_empty()).then(|| name.to_owned())
}

/// Image attachment uploaded alongside a prompt or new session request.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ImageAttachment {
    pub name: String,
    pub mime: String,
    pub data: Vec<u8>,
}

impl From<ImageAttachment> for beep_proto::Upload {
    fn from(value: ImageAttachment) -> Self {
        Self {
            name: value.name,
            mime: value.mime,
            data: value.data,
        }
    }
}

impl From<beep_proto::Upload> for ImageAttachment {
    fn from(value: beep_proto::Upload) -> Self {
        Self {
            name: value.name,
            mime: value.mime,
            data: value.data,
        }
    }
}

/// Request to send a follow-up prompt to an open session.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SendPromptRequest {
    pub machine_id: String,
    pub session_id: String,
    pub text: String,
    #[serde(default)]
    pub images: Vec<ImageAttachment>,
}

/// Request to start a new session in a project or directory.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct StartSessionRequest {
    pub machine_id: String,
    pub project_id: Option<String>,
    pub cwd: Option<PathBuf>,
    pub agent: String,
    pub model: Option<String>,
    pub prompt: String,
    #[serde(default)]
    pub images: Vec<ImageAttachment>,
    /// Names the session, so a task such as a review is found again by it.
    #[serde(default)]
    pub title: Option<String>,
}

/// A saved credential as its row shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedCredential {
    pub id: String,
    /// What a replaced secret is saved for.
    pub service: Service,
    /// "GitHub", the server or the provider.
    pub name: String,
    /// Who the token signs in as, or the key's last four characters.
    pub account: String,
    /// Empty for a Forgejo server, whose token goes into teacli's config.
    pub env_var: String,
    /// The GitHub account the machines get.
    pub default: bool,
    /// Beep can no longer open it, so it has to be entered again.
    pub unreadable: bool,
}

/// What a project's Skills sheet starts from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectLibraries {
    pub libraries: Vec<(String, SkillLibrary)>,
    /// Lists the installed skills in `.git/info/exclude`.
    pub keep_out_of_git: bool,
}

/// The routines one machine has now, by machine id.
pub type MachineRoutines = (String, Vec<RoutineView>);

/// One routine of a project, with the chat it belongs to when it is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRoutine {
    pub machine_id: String,
    pub machine_name: String,
    pub routine: RoutineView,
    pub chat_title: Option<String>,
}

#[cfg(test)]
#[path = "tests/state.rs"]
mod tests;
