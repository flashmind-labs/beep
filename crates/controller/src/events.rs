//! Push notifications from `AppController` to any native UI shell (GPUI, SwiftUI, Compose).

use crate::state::{MeshBanner, SendPromptRequest};
#[cfg(feature = "desktop")]
use crate::{devices::DeviceScreenFrame, voice::VoiceState};
use std::sync::Arc;

/// High-level change events pushed to UI subscribers so views redraw only when state changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppEvent {
    MeshStatusChanged(MeshBanner),
    ProjectsChanged,
    SessionsChanged,
    MachinesChanged,
    SettingsChanged,
    UsageChanged,
    NoticesChanged,
    /// The bell's notes changed.
    NotesChanged,
    /// Something the system's notifications show, once for the whole app.
    Notify {
        title: String,
        body: String,
        /// A coding agent asks or finished, which the user can turn off.
        agent: bool,
    },
    TerminalsChanged,
    TurnHistoryChanged,
    TranscriptUpdated {
        machine_id: String,
        session_id: String,
    },
    DiffUpdated {
        machine_id: String,
        session_id: String,
    },
    WorktreesUpdated,
    FilesUpdated,
    SessionImageLoaded {
        session_id: String,
        key: String,
    },
    #[cfg(feature = "desktop")]
    DevicesChanged,
    #[cfg(feature = "desktop")]
    DeviceFrameUpdated(DeviceScreenFrame),
    #[cfg(feature = "desktop")]
    VoiceChanged(VoiceState),
    /// A machine did not take a message: it goes back to the user to send again.
    PromptRefused(SendPromptRequest),
    /// The node let go of a queued message the user took back to edit.
    SteerTaken(SendPromptRequest),
    Notice(String),
    Error(String),
}

/// Target implemented by each UI shell to wake its event loop on state updates.
pub trait UiSink: Send + Sync + 'static {
    fn emit(&self, event: AppEvent);
}

/// Discards all events (useful in headless CLI checks and tests).
#[derive(Debug, Default)]
pub struct NullSink;

impl UiSink for NullSink {
    fn emit(&self, _event: AppEvent) {}
}

/// Fan-out sink backed by a closure for lightweight tests and GPUI/UniFFI adapters.
pub struct FnSink<F>(pub F);

impl<F> UiSink for FnSink<F>
where
    F: Fn(AppEvent) + Send + Sync + 'static,
{
    fn emit(&self, event: AppEvent) {
        (self.0)(event);
    }
}

/// Shared trait object passed into `AppController`.
pub type SharedSink = Arc<dyn UiSink>;
