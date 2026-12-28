//! Runs a downloaded model through `transcribe-cpp`, and keeps its weights for a while. A
//! build without `local-dictation` says so instead.

#[cfg(feature = "local-dictation")]
pub(crate) use transcribe::{LocalEngine, run_local};

/// Refuses a processor that lacks what the engine may be built with (the web image's
/// Dockerfile): it would stop the whole program there.
pub(crate) fn runs_here() -> Result<(), String> {
    if cfg!(not(feature = "local-dictation")) {
        return Err("This build has no on-device dictation.".into());
    }

    #[cfg(target_arch = "x86_64")]
    if !(is_x86_feature_detected!("avx") && is_x86_feature_detected!("f16c")) {
        return Err(
            "This processor is too old for on-device dictation. Pick a cloud provider in \
             Settings, Voice."
                .into(),
        );
    }

    Ok(())
}

#[cfg(not(feature = "local-dictation"))]
#[derive(Default)]
pub(crate) struct LocalEngine {}

#[cfg(not(feature = "local-dictation"))]
pub(crate) async fn run_local(
    _engine: std::sync::Arc<LocalEngine>,
    _model: super::local_dictation::LocalModelId,
    _path: std::path::PathBuf,
    _language: Option<String>,
    _audio: tokio::sync::mpsc::Receiver<super::local_dictation::AudioCommand>,
    _stats: &mut super::local_dictation::AudioStats,
    _emit: &mut (impl FnMut(super::local_dictation::DictationEvent) + Send),
) -> Result<bool, String> {
    runs_here().map(|()| false)
}

#[cfg(feature = "local-dictation")]
mod transcribe {
    use crate::store::lock;
    use crate::voice::local_dictation::{
        AudioCommand, AudioStats, DictationEvent, LocalModelId, next_audio,
    };
    use std::{
        path::{Path, PathBuf},
        sync::{
            Arc, Mutex, Once,
            atomic::{AtomicU64, Ordering},
        },
        time::Duration,
    };
    use tokio::sync::mpsc;

    /// Coalesce up to one second of waiting 16 kHz mono 16-bit PCM (`32_000` bytes)
    /// per `feed` call if CPU compute briefly lags behind microphone capture.
    const MAX_COALESCED_PCM_BYTES: usize = 32_000;

    /// How long local dictation weights stay cached after a dictation session ends.
    const IDLE_UNLOAD: Duration = Duration::from_secs(120);

    static INIT_LOGGING: Once = Once::new();

    struct LoadedModel {
        id: LocalModelId,
        path: PathBuf,
        model: transcribe_cpp::Model,
    }

    /// The model whose weights are loaded.
    #[derive(Default)]
    pub(crate) struct LocalEngine {
        loaded: Mutex<Option<LoadedModel>>,
        generation: AtomicU64,
        unload_task: Mutex<Option<tokio::task::AbortHandle>>,
    }

    impl LocalEngine {
        fn load_or_cached(
            &self,
            id: LocalModelId,
            path: &Path,
        ) -> std::result::Result<(transcribe_cpp::Model, u64), String> {
            super::runs_here()?;
            INIT_LOGGING.call_once(transcribe_cpp::init_logging);

            {
                let loaded = lock(&self.loaded);
                if let Some(entry) = loaded.as_ref()
                    && entry.id == id
                    && entry.path == path
                {
                    let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
                    if let Some(handle) = lock(&self.unload_task).take() {
                        handle.abort();
                    }
                    return Ok((entry.model.clone(), generation));
                }
            }

            let model = transcribe_cpp::Model::load(path)
                .map_err(|e| format!("Could not load {}: {e}", id.display_name()))?;
            let mut loaded = lock(&self.loaded);
            let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
            if let Some(handle) = lock(&self.unload_task).take() {
                handle.abort();
            }
            *loaded = Some(LoadedModel {
                id,
                path: path.to_path_buf(),
                model: model.clone(),
            });
            Ok((model, generation))
        }

        fn schedule_unload(self: &Arc<Self>, expected: u64) {
            if self.generation.load(Ordering::Relaxed) != expected {
                return;
            }
            let state = Arc::clone(self);
            let handle = tokio::spawn(async move {
                tokio::time::sleep(IDLE_UNLOAD).await;
                if state.generation.load(Ordering::Relaxed) == expected {
                    let dropped = lock(&state.loaded).take();
                    drop(dropped);
                }
            })
            .abort_handle();

            if let Some(previous) = lock(&self.unload_task).replace(handle) {
                previous.abort();
            }
        }
    }

    pub(crate) async fn run_local(
        local: Arc<LocalEngine>,
        model_id: LocalModelId,
        model_path: PathBuf,
        language: Option<String>,
        mut audio: mpsc::Receiver<AudioCommand>,
        stats: &mut AudioStats,
        emit: &mut (impl FnMut(DictationEvent) + Send),
    ) -> std::result::Result<bool, String> {
        let (event_tx, mut event_rx) = mpsc::unbounded_channel();
        let mut worker_stats = stats.clone();
        let worker_local = Arc::clone(&local);
        let worker = tokio::task::spawn_blocking(move || {
            let (outcome, generation) = stream_blocking(
                &worker_local,
                model_id,
                &model_path,
                language.as_deref(),
                &mut audio,
                &mut worker_stats,
                |event| {
                    let _ = event_tx.send(event);
                },
            );
            // Here, where a cancelled dictation, which drops this future, cannot skip it.
            if let Some(generation) = generation {
                worker_local.schedule_unload(generation);
            }
            (outcome, worker_stats)
        });

        while let Some(event) = event_rx.recv().await {
            emit(event);
        }

        let (outcome, final_stats) = worker
            .await
            .map_err(|e| format!("Local dictation stopped unexpectedly: {e}"))?;
        *stats = final_stats;
        outcome
    }

    /// Resolves a saved language code against a local model's advertised GGUF locales.
    /// Single-language models always use their fixed language; unsupported codes fall back
    /// to automatic detection so switching models never breaks dictation.
    pub(crate) fn resolve_local_language(
        model_id: LocalModelId,
        requested: Option<&str>,
        supported: &[String],
    ) -> Option<String> {
        if let Some(fixed) = model_id.language() {
            return Some(fixed.to_owned());
        }

        let requested = requested.map(str::trim).filter(|code| !code.is_empty())?;
        if supported.is_empty() {
            return Some(requested.to_owned());
        }

        if let Some(exact) = supported
            .iter()
            .find(|locale| locale.eq_ignore_ascii_case(requested))
        {
            return Some(exact.clone());
        }

        let base = requested.split('-').next().unwrap_or(requested);
        let alias = if base.eq_ignore_ascii_case("no") {
            "nb"
        } else {
            base
        };
        if let Some(matched) = supported.iter().find(|locale| {
            let locale_base = locale.split('-').next().unwrap_or(locale);
            locale_base.eq_ignore_ascii_case(base) || locale_base.eq_ignore_ascii_case(alias)
        }) {
            return Some(matched.clone());
        }

        log::warn!(
            "dictation language={requested} is not supported by {}; falling back to automatic",
            model_id.display_name(),
        );
        None
    }

    fn stream_blocking(
        local: &LocalEngine,
        model_id: LocalModelId,
        model_path: &Path,
        language: Option<&str>,
        audio: &mut mpsc::Receiver<AudioCommand>,
        stats: &mut AudioStats,
        mut emit: impl FnMut(DictationEvent),
    ) -> (std::result::Result<bool, String>, Option<u64>) {
        let (model, generation) = match local.load_or_cached(model_id, model_path) {
            Ok(loaded) => loaded,
            Err(error) => return (Err(error), None),
        };
        let outcome = stream_with_model(model, model_id, language, audio, stats, &mut emit);
        (outcome, Some(generation))
    }

    fn stream_with_model(
        model: transcribe_cpp::Model,
        model_id: LocalModelId,
        language: Option<&str>,
        audio: &mut mpsc::Receiver<AudioCommand>,
        stats: &mut AudioStats,
        emit: &mut impl FnMut(DictationEvent),
    ) -> std::result::Result<bool, String> {
        let supported = model
            .capabilities()
            .map(|caps| caps.languages)
            .unwrap_or_default();
        let resolved_language = resolve_local_language(model_id, language, &supported);
        let mut session = model
            .session()
            .map_err(|e| format!("Could not start {}: {e}", model_id.display_name()))?;
        let run_options = transcribe_cpp::RunOptions {
            language: resolved_language,
            ..Default::default()
        };
        let mut stream = session
            .stream(&run_options, &transcribe_cpp::StreamOptions::default())
            .map_err(|e| format!("Could not start {}: {e}", model_id.display_name()))?;
        emit(DictationEvent::Ready);

        let mut samples = Vec::new();
        let mut stopped = false;

        while !stopped {
            let Some(first) = next_audio(audio.blocking_recv(), stats) else {
                break;
            };

            samples.clear();
            pcm16_to_f32(&first, &mut samples);
            let mut batch_bytes = first.len();

            while batch_bytes < MAX_COALESCED_PCM_BYTES {
                match audio.try_recv() {
                    Ok(command) => match next_audio(Some(command), stats) {
                        Some(more) => {
                            batch_bytes = batch_bytes.saturating_add(more.len());
                            pcm16_to_f32(&more, &mut samples);
                        }
                        None => {
                            stopped = true;
                            break;
                        }
                    },
                    Err(mpsc::error::TryRecvError::Empty) => break,
                    Err(mpsc::error::TryRecvError::Disconnected) => {
                        stopped = true;
                        break;
                    }
                }
            }

            if samples.is_empty() {
                continue;
            }

            let update = stream
                .feed(&samples)
                .map_err(|e| format!("Local transcription failed: {e}"))?;
            if update.result_changed {
                let text = stream.text();
                let (committed, partial) = split_stream_words(&text.committed, &text.tentative);
                emit(DictationEvent::Transcript { committed, partial });
            }
        }

        emit(DictationEvent::Thinking);
        stream
            .finalize()
            .map_err(|e| format!("Local transcription failed: {e}"))?;
        let text = stream.text();
        let combined = text.display();
        let final_text = if combined.trim().is_empty() {
            text.full.trim()
        } else {
            combined.trim()
        };

        if !final_text.is_empty() {
            emit(DictationEvent::Transcript {
                committed: final_text.to_owned(),
                partial: String::new(),
            });
        }

        Ok(final_text.is_empty())
    }

    pub(crate) fn pcm16_to_f32(pcm: &[u8], out: &mut Vec<f32>) {
        out.reserve(pcm.len() / 2);
        for pair in pcm.as_chunks::<2>().0 {
            out.push(f32::from(i16::from_le_bytes(*pair)) / 32_768.0);
        }
    }

    /// Splits `committed` and `tentative` on whole-word boundaries so subword
    /// commits never introduce spaces inside an unfinished word.
    pub(crate) fn split_stream_words(committed: &str, tentative: &str) -> (String, String) {
        if tentative.is_empty() {
            return (committed.trim().to_owned(), String::new());
        }
        if committed.is_empty() {
            return (String::new(), tentative.trim().to_owned());
        }
        if committed.ends_with(char::is_whitespace) || tentative.starts_with(char::is_whitespace) {
            return (committed.trim().to_owned(), tentative.trim().to_owned());
        }

        if let Some(split_at) = committed.rfind(char::is_whitespace) {
            let head = committed[..split_at].trim().to_owned();
            let tail = format!("{}{}", &committed[split_at..], tentative);
            (head, tail.trim().to_owned())
        } else {
            (
                String::new(),
                format!("{committed}{tentative}").trim().to_owned(),
            )
        }
    }
}
