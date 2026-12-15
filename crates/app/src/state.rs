//! UI-ready domain state snapshots exposed by `AppController`.

pub use crate::approvals::{PendingQuestion, QuestionOption};
use crate::status::RowStatus;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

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
}

/// One session row in the sidebar or project list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRow {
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
}

/// One tool call step rendered quietly inside an assistant turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolStep {
    pub id: String,
    pub label: String,
    pub detail: Option<String>,
    pub running: bool,
    pub failed: bool,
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
    pub row: SessionRow,
    pub entries: Vec<ChatEntry>,
    pub todos: Vec<TodoItem>,
    pub load: TranscriptLoad,
    pub can_reply: bool,
    pub pending_question: Option<PendingQuestion>,
}

/// Model option offered in the composer picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelChoice {
    pub agent: String,
    pub model_id: String,
    pub label: String,
}

/// Request to send a follow-up prompt to an open session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendPromptRequest {
    pub machine_id: String,
    pub session_id: String,
    pub text: String,
}

/// Request to start a new session in a project or directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartSessionRequest {
    pub machine_id: String,
    pub project_id: Option<String>,
    pub cwd: Option<PathBuf>,
    pub agent: String,
    pub model: Option<String>,
    pub prompt: String,
}
