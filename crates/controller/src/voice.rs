//! Tauri-free voice dictation state machine ready for local `transcribe-cpp` GGUF models
//! (`Parakeet Unified`, `Nemotron 3.5`) and realtime cloud speech-to-text streams.

use serde::{Deserialize, Serialize};
use std::path::Path;

pub const DEFAULT_VOICE_MODEL_LABEL: &str = "Parakeet Unified";

/// Known on-device GGUF speech-to-text models stored under `<data_dir>/dictation-models`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LocalVoiceModel {
    ParakeetUnified,
    Nemotron35Asr,
}

impl LocalVoiceModel {
    pub const ALL: [Self; 2] = [Self::ParakeetUnified, Self::Nemotron35Asr];

    pub const fn label(self) -> &'static str {
        match self {
            Self::ParakeetUnified => "Parakeet Unified",
            Self::Nemotron35Asr => "Nemotron 3.5",
        }
    }

    pub const fn filename(self) -> &'static str {
        match self {
            Self::ParakeetUnified => "parakeet-unified-en-0.6b-Q8_0.gguf",
            Self::Nemotron35Asr => "nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf",
        }
    }

    /// Detects the first installed local GGUF dictation model under `<data_root>/dictation-models`.
    pub fn detect_installed(data_root: &Path) -> Option<Self> {
        let dir = data_root.join("dictation-models");
        Self::ALL
            .into_iter()
            .find(|model| dir.join(model.filename()).is_file())
    }
}

/// Lifecycle phase of composer voice dictation.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum VoiceStatus {
    #[default]
    Idle,
    Listening,
    Transcribing,
    Unavailable(String),
    Error(String),
}

/// Snapshot of voice dictation state exposed by `AppController`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceState {
    pub status: VoiceStatus,
    pub partial_transcript: String,
    pub model_label: String,
    #[serde(default)]
    pub committed_text: String,
    #[serde(default)]
    pub committed_seq: u64,
    #[serde(default)]
    pub audio_level: u8,
}

impl Default for VoiceState {
    fn default() -> Self {
        Self {
            status: VoiceStatus::Idle,
            partial_transcript: String::new(),
            model_label: DEFAULT_VOICE_MODEL_LABEL.to_owned(),
            committed_text: String::new(),
            committed_seq: 0,
            audio_level: 0,
        }
    }
}

impl VoiceState {
    /// Initializes voice state using any installed model under `data_root`, falling back to the
    /// default local model label.
    pub fn for_data_root(data_root: &Path) -> Self {
        let model_label = LocalVoiceModel::detect_installed(data_root)
            .map(|m| m.label().to_owned())
            .unwrap_or_else(|| DEFAULT_VOICE_MODEL_LABEL.to_owned());
        Self {
            model_label,
            ..Self::default()
        }
    }

    /// Non-blocking toggle invoked by UI dictation controls or shortcuts.
    ///
    /// Transitions `Idle`, `Unavailable`, or `Error` into `Listening` (clearing any stale partial
    /// transcript), and transitions `Listening` or `Transcribing` back to `Idle`.
    pub fn toggle(&mut self) {
        match self.status {
            VoiceStatus::Idle | VoiceStatus::Unavailable(_) | VoiceStatus::Error(_) => {
                self.status = VoiceStatus::Listening;
                self.clear_capture();
            }
            VoiceStatus::Listening | VoiceStatus::Transcribing => {
                self.cancel();
            }
        }
    }

    /// Updates the rolling interim transcript while listening or transcribing.
    pub fn set_partial_transcript(&mut self, text: impl Into<String>) {
        self.partial_transcript = text.into();
    }

    /// Marks the session as draining final audio frames into text.
    pub fn begin_transcribing(&mut self) {
        self.status = VoiceStatus::Transcribing;
        self.audio_level = 0;
    }

    /// Completes transcription with the final text and returns status to `Idle`.
    pub fn finish_transcription(&mut self, final_text: impl Into<String>) {
        self.commit(&final_text.into());
        self.cancel();
    }

    /// Marks voice dictation unavailable (for example when no microphone or model is configured).
    pub fn set_unavailable(&mut self, reason: impl Into<String>) {
        self.clear_capture();
        self.status = VoiceStatus::Unavailable(reason.into());
    }

    /// Records a recoverable dictation failure.
    pub fn set_error(&mut self, message: impl Into<String>) {
        self.clear_capture();
        self.status = VoiceStatus::Error(message.into());
    }

    pub(crate) fn cancel(&mut self) {
        self.clear_capture();
        self.status = VoiceStatus::Idle;
    }

    pub(crate) fn commit(&mut self, text: &str) {
        let text = text.trim();
        self.partial_transcript.clear();
        if !text.is_empty() {
            self.committed_text = text.to_owned();
            self.committed_seq = self.committed_seq.saturating_add(1);
        }
    }

    fn clear_capture(&mut self) {
        self.partial_transcript.clear();
        self.audio_level = 0;
    }
}

#[cfg(test)]
#[path = "tests/voice.rs"]
mod tests;
