//! Beep companion SDK: thin Rust wrapper over `beep-mesh` and `beep-proto` for
//! external assistants, bots, CLIs, and MCP servers joining a Beep mesh.

mod client;
mod desktop;
mod diagnostics;
mod error;
mod events;
mod identity;
pub mod mcp;
mod types;
pub mod update;
pub mod work;

pub use beep_mesh::{DeviceKind, Mesh};
pub use beep_proto::SessionId;
pub use beep_proto::node::agent::{AnswerOption, OptionKind, Question, Status as SessionStatus};
pub use beep_proto::node::device::{Button as DeviceButton, DeviceId, Key as DeviceKey};
pub use client::{Companion, MULTI_HOST_SETTLE};
pub use error::{CompanionError, Result};
pub use events::EventStream;
pub use mcp::{Access, Tools, access, resource_catalog, tool_catalog};
pub use types::{
    AgentView, CloneProjectArgs, CompanionEvent, CompanionPaths, CreateProjectArgs, DEFAULT_MODEL,
    DeviceAction, DeviceResult, EVENT_NAMES, EventFilter, LogsQuery, MachineDetail, MachineDevices,
    MachineInfo, MetricsQueryArgs, NewRepoArgs, ProjectCheckout, ProjectInfo, RecordedEvent,
    RemoteRun, ReviewArgs, ReviewView, SessionSummary, StartAgent, TranscriptEntry, TranscriptPage,
};
pub use work::WorkTarget;
