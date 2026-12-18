use super::*;
use tempfile::TempDir;

#[test]
fn voice_state_machine_toggles_and_handles_streaming_transitions() {
    let mut state = VoiceState::default();
    assert_eq!(state.status, VoiceStatus::Idle);
    assert_eq!(state.model_label, DEFAULT_VOICE_MODEL_LABEL);
    assert!(state.partial_transcript.is_empty());

    // First toggle starts listening.
    state.toggle();
    assert_eq!(state.status, VoiceStatus::Listening);

    // Partial transcript updates and transcribing -> finish cycle.
    state.set_partial_transcript("run cargo");
    assert_eq!(state.partial_transcript, "run cargo");
    state.begin_transcribing();
    assert_eq!(state.status, VoiceStatus::Transcribing);
    state.finish_transcription("run cargo test");
    assert_eq!(state.status, VoiceStatus::Idle);
    assert!(state.partial_transcript.is_empty());
    assert_eq!(state.committed_text, "run cargo test");
    assert_eq!(state.committed_seq, 1);

    // Starting a new dictation clears the previous transcript, and second toggle stops cleanly.
    state.toggle();
    assert_eq!(state.status, VoiceStatus::Listening);
    assert!(state.partial_transcript.is_empty());
    state.toggle();
    assert_eq!(state.status, VoiceStatus::Idle);

    // Recovering from Error or Unavailable via toggle transitions back to Listening.
    state.set_unavailable("No microphone detected");
    assert_eq!(
        state.status,
        VoiceStatus::Unavailable("No microphone detected".to_owned())
    );
    state.toggle();
    assert_eq!(state.status, VoiceStatus::Listening);

    state.set_error("Stream disconnected");
    assert_eq!(
        state.status,
        VoiceStatus::Error("Stream disconnected".to_owned())
    );
    state.toggle();
    assert_eq!(state.status, VoiceStatus::Listening);
}

#[test]
fn detects_installed_local_gguf_model_in_data_root() {
    let dir = TempDir::new().expect("temp dir");
    let initial = VoiceState::for_data_root(dir.path());
    assert_eq!(initial.model_label, "Parakeet Unified");

    let models_dir = dir.path().join("dictation-models");
    std::fs::create_dir_all(&models_dir).expect("models dir");
    std::fs::write(
        models_dir.join(LocalVoiceModel::Nemotron35Asr.filename()),
        b"gguf",
    )
    .expect("write stub model");

    let detected = VoiceState::for_data_root(dir.path());
    assert_eq!(detected.model_label, "Nemotron 3.5");
}

#[test]
fn cancel_discards_partial_and_keeps_commit_sequence_across_turns() {
    let mut state = VoiceState::default();
    state.toggle();
    state.commit(" first ");
    state.commit(" ");
    assert_eq!(state.committed_seq, 1);
    state.audio_level = 48;
    state.set_partial_transcript("unfinished");
    state.cancel();
    assert_eq!(state.status, VoiceStatus::Idle);
    assert_eq!(state.audio_level, 0);
    assert!(state.partial_transcript.is_empty());
    assert_eq!(state.committed_text, "first");
    state.toggle();
    state.commit("second");
    assert_eq!(state.committed_text, "second");
    assert_eq!(state.committed_seq, 2);
}
