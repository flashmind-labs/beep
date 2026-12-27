//! UniFFI bindings exposing `beep-controller` to native iOS (Swift 6) and Android (Kotlin 2).

mod openui;
pub mod types;

pub use types::{
    MobileAppEvent, MobileChatEntry, MobileChatEntryKind, MobileDiffFile, MobileDiffLine,
    MobileDiffLineKind, MobileError, MobileMachine, MobileMeshBanner, MobileModelChoice,
    MobilePendingQuestion, MobileProject, MobileQuestionOption, MobileRowStatus,
    MobileSessionDetail, MobileSessionRow, MobileTodoItem, MobileTodoStatus, MobileToolStep,
    MobileTranscriptLoad, MobileWorktreeDiff,
};

use beep_controller::{
    AppController, AppEvent, AppPaths, ControllerHandle, UiSink,
    events::SharedSink,
    state::{SendPromptRequest, StartSessionRequest},
};
use std::{path::PathBuf, sync::Arc};
use tokio::runtime::{Builder, Runtime};

uniffi::setup_scaffolding!();

const MOBILE_WORKER_THREADS: usize = 4;

/// Callback implemented on iOS and Android to wake native views when domain state updates.
#[uniffi::export(callback_interface)]
pub trait MobileUiListener: Send + Sync {
    fn on_event(&self, event: MobileAppEvent);
}

struct MobileListenerSink {
    listener: Box<dyn MobileUiListener>,
}

impl UiSink for MobileListenerSink {
    fn emit(&self, event: AppEvent) {
        if let Some(mobile_event) = MobileAppEvent::from_app_event(event) {
            self.listener.on_event(mobile_event);
        }
    }
}

/// Drops the owned multi-thread Tokio runtime in the background so UI `deinit` / `Cleaner`
/// threads never block or panic across FFI.
struct BackgroundRuntime(Option<Runtime>);

impl Drop for BackgroundRuntime {
    fn drop(&mut self) {
        if let Some(runtime) = self.0.take() {
            runtime.shutdown_background();
        }
    }
}

/// Shared mobile observer and controller bridge owning the Tokio runtime and `AppController`.
#[derive(uniffi::Object)]
pub struct BeepMobileCore {
    controller: ControllerHandle,
    _runtime: BackgroundRuntime,
}

fn prepare_runtime_and_paths(data_dir: &str) -> Result<(AppPaths, Runtime), MobileError> {
    let trimmed = data_dir.trim();
    if trimmed.is_empty() {
        return Err(MobileError::InvalidDataDir {
            reason: "data_dir cannot be empty".to_owned(),
        });
    }

    let paths =
        AppPaths::new(PathBuf::from(trimmed)).map_err(|err| MobileError::InvalidDataDir {
            reason: format!("{err:#}"),
        })?;

    let runtime = Builder::new_multi_thread()
        .worker_threads(MOBILE_WORKER_THREADS)
        .thread_name("beep-mobile")
        .enable_all()
        .build()
        .map_err(|err| MobileError::RuntimeInit {
            reason: err.to_string(),
        })?;

    Ok((paths, runtime))
}

#[uniffi::export]
impl BeepMobileCore {
    /// Starts `BeepMobileCore` against the live Beep mesh in mobile observer/controller mode.
    #[uniffi::constructor]
    pub fn start(
        data_dir: String,
        listener: Box<dyn MobileUiListener>,
    ) -> Result<Arc<Self>, MobileError> {
        let (paths, runtime) = prepare_runtime_and_paths(&data_dir)?;
        let sink: SharedSink = Arc::new(MobileListenerSink { listener });

        let controller = {
            let _guard = runtime.enter();
            AppController::start(paths, sink, runtime.handle().clone()).map_err(|err| {
                MobileError::ControllerInit {
                    reason: format!("{err:#}"),
                }
            })?
        };

        Ok(Arc::new(Self {
            controller,
            _runtime: BackgroundRuntime(Some(runtime)),
        }))
    }

    /// Starts `BeepMobileCore` with deterministic in-memory preview state without touching sockets.
    #[uniffi::constructor]
    pub fn start_offline_preview(
        data_dir: String,
        listener: Box<dyn MobileUiListener>,
    ) -> Result<Arc<Self>, MobileError> {
        let (paths, runtime) = prepare_runtime_and_paths(&data_dir)?;
        let sink: SharedSink = Arc::new(MobileListenerSink { listener });

        let controller = {
            let _guard = runtime.enter();
            AppController::start_offline_preview(paths, sink, runtime.handle().clone()).map_err(
                |err| MobileError::ControllerInit {
                    reason: format!("{err:#}"),
                },
            )?
        };

        Ok(Arc::new(Self {
            controller,
            _runtime: BackgroundRuntime(Some(runtime)),
        }))
    }

    pub fn mesh_banner(&self) -> MobileMeshBanner {
        MobileMeshBanner::from(self.controller.banner())
    }

    pub fn machines(&self) -> Vec<MobileMachine> {
        self.controller
            .machines()
            .into_iter()
            .map(MobileMachine::from)
            .collect()
    }

    pub fn projects(&self) -> Vec<MobileProject> {
        self.controller
            .projects()
            .into_iter()
            .map(MobileProject::from)
            .collect()
    }

    pub fn sessions(&self) -> Vec<MobileSessionRow> {
        self.controller
            .sessions()
            .into_iter()
            .map(MobileSessionRow::from)
            .collect()
    }

    pub fn open_session(&self) -> Option<MobileSessionDetail> {
        self.controller
            .open_session()
            .map(MobileSessionDetail::from)
    }

    pub fn open_diff(&self) -> Option<MobileWorktreeDiff> {
        self.controller.open_diff().map(MobileWorktreeDiff::from)
    }

    pub fn models(&self) -> Vec<MobileModelChoice> {
        self.controller
            .models()
            .into_iter()
            .map(MobileModelChoice::from)
            .collect()
    }

    pub fn select_session(&self, machine_id: String, session_id: String) {
        self.controller.select_session(machine_id, session_id);
    }

    pub fn send_prompt(&self, machine_id: String, session_id: String, text: String) {
        self.controller.send_prompt(SendPromptRequest {
            machine_id,
            session_id,
            text,
            images: Vec::new(),
        });
    }

    pub fn answer_question(
        &self,
        machine_id: String,
        session_id: String,
        question_id: String,
        answer: String,
    ) {
        self.controller
            .answer_question(machine_id, session_id, question_id, answer);
    }

    pub fn start_session(
        &self,
        machine_id: String,
        project_id: Option<String>,
        agent: String,
        model: Option<String>,
        prompt: String,
    ) {
        self.controller.start_session(StartSessionRequest {
            machine_id,
            project_id,
            cwd: None,
            agent,
            model,
            prompt,
            images: Vec::new(),
            title: None,
        });
    }

    pub fn parse_openui_json(&self, raw: String) -> Option<String> {
        openui::parse_openui_to_json(&raw)
    }
}

/// Stateless helper parsing an OpenUI Lang block into normalized `OpenUiNode` JSON.
#[uniffi::export]
pub fn parse_openui_json(raw: String) -> Option<String> {
    openui::parse_openui_to_json(&raw)
}

#[cfg(test)]
mod tests;
