//! Desktop voice dictation: streams 16 kHz mono PCM from the composer to an
//! on-device `transcribe-cpp` model (`Parakeet Unified` or `Nemotron 3.5`) or a
//! cloud realtime stream (`ElevenLabs` or `Mistral`) with the API keys saved in
//! the mesh. Secrets never leave this process.

use crate::chat::local_dictation::{
    AudioCommand, AudioStats, DictationEvent, LocalDictation, LocalModelId, ModelPaths,
    installed_model_path, next_audio, run_local,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use beep_app::store::lock;
use beep_app::{
    App,
    voice_usage::{ELEVENLABS_BASE, VoiceUsage},
};
use beep_app::{
    error::{DesktopError, Result},
    fleet::projects::desk,
};
use beep_proto::ApiKey;
use bytes::Bytes;
use flashmind_llm::{ElevenLabsProvider, MistralProvider, elevenlabs, mistral};
use futures::StreamExt as _;
use secrecy::SecretString;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::{
    collections::HashMap,
    fmt,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager as _, State, Window, ipc::Channel};
use tokio::{sync::mpsc, time::timeout};
use url::Url;
use uuid::Uuid;

/// 16 kHz mono PCM16, the format the window sends.
const PCM_BYTES_PER_SECOND: u64 = 32_000;
const AUDIO_QUEUE: usize = 128;
const MAX_CHUNK_BYTES: usize = 262_144;
pub(super) const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);
const DRAIN_TIMEOUT: Duration = Duration::from_millis(2500);

const DEFAULT_ELEVENLABS_MODEL: &str = "scribe_v3_live";
const DEFAULT_MISTRAL_MODEL: &str = "voxtral-mini-transcribe-realtime-3-0";

const MISTRAL_BASE: &str = "https://api.mistral.ai/";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Local { model: LocalModelId },
    ElevenLabs { model: String },
    Mistral { model: String },
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local { model } => write!(f, "{model}"),
            Self::ElevenLabs { model } => write!(f, "elevenlabs:{model}"),
            Self::Mistral { model } => write!(f, "mistral:{model}"),
        }
    }
}

pub(crate) enum Credential {
    Local(PathBuf),
    ApiKey(SecretString),
}

struct Running {
    window: String,
    audio: mpsc::Sender<AudioCommand>,
    task: tauri::async_runtime::JoinHandle<()>,
}

/// Active dictation sessions across open windows, at most one per window.
#[derive(Default)]
pub struct Dictations {
    sessions: Mutex<HashMap<Uuid, Running>>,
}

impl Dictations {
    /// Starts a session for `window`, stopping its others. `spawn` runs under
    /// the lock, so a task that ends at once waits in `finish` for the entry.
    pub(crate) fn start(
        &self,
        id: Uuid,
        window: String,
        audio: mpsc::Sender<AudioCommand>,
        spawn: impl FnOnce() -> tauri::async_runtime::JoinHandle<()>,
    ) {
        let mut sessions = lock(&self.sessions);
        stop_window(&mut sessions, &window);
        let task = spawn();
        sessions.insert(
            id,
            Running {
                window,
                audio,
                task,
            },
        );
    }

    /// Stops every session owned by `window`.
    pub fn clear(&self, window: &str) {
        let mut sessions = lock(&self.sessions);
        stop_window(&mut sessions, window);
    }

    fn sender(&self, id: Uuid) -> Option<mpsc::Sender<AudioCommand>> {
        let sessions = lock(&self.sessions);
        sessions.get(&id).map(|running| running.audio.clone())
    }

    fn take_sender(&self, id: Uuid) -> Option<mpsc::Sender<AudioCommand>> {
        let mut sessions = lock(&self.sessions);
        sessions.remove(&id).map(|running| running.audio)
    }

    fn abort(&self, id: Uuid) {
        let mut sessions = lock(&self.sessions);
        if let Some(running) = sessions.remove(&id) {
            log::info!("dictation cancelled id={id} window={}", running.window);
            running.task.abort();
        }
    }

    pub(crate) fn finish(&self, id: Uuid) {
        let mut sessions = lock(&self.sessions);
        sessions.remove(&id);
    }
}

fn stop_window(sessions: &mut HashMap<Uuid, Running>, window: &str) {
    sessions.retain(|_, running| {
        let owned = running.window == window;
        if owned {
            running.task.abort();
        }
        !owned
    });
}

#[tauri::command]
pub async fn dictation_start(
    window: Window,
    backend: State<'_, App>,
    dictations: State<'_, Dictations>,
    local: State<'_, Arc<LocalDictation>>,
    model: Option<String>,
    on_event: Channel<DictationEvent>,
) -> Result<Uuid> {
    let desk = desk(&backend.state()).await?;
    let settings = desk.dictation();
    let chosen = model
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
        .or(settings.model);
    let language = settings
        .language
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty());
    let paths = ModelPaths::from_app(window.app_handle())?;
    let installed_paths: HashMap<LocalModelId, PathBuf> = tokio::task::spawn_blocking(move || {
        LocalModelId::ALL
            .into_iter()
            .filter_map(|id| installed_model_path(&paths, id).map(|path| (id, path)))
            .collect()
    })
    .await
    .map_err(|e| DesktopError::Other(e.into()))?;

    let (target, credential) = resolve_model(
        chosen.as_deref(),
        |id| installed_paths.get(&id).cloned(),
        |provider| desk.api_key_secret(provider),
    )
    .inspect_err(|e| {
        log::warn!(
            "dictation start refused window={} model={chosen:?}: {e}",
            window.label()
        );
    })?;

    let id = Uuid::new_v4();
    let (audio_tx, audio_rx) = mpsc::channel(AUDIO_QUEUE);
    let label = window.label().to_owned();
    let app = window.app_handle().clone();
    let local_state = Arc::clone(&local);
    log::info!("dictation started id={id} window={label} target={target} language={language:?}");

    dictations.start(id, label, audio_tx, || {
        let billed = matches!(target, Target::ElevenLabs { .. });
        tauri::async_runtime::spawn(async move {
            let sent = Arc::new(AtomicUsize::new(0));
            // Bills what was sent however the task ends, even when it is aborted.
            let _bill = billed.then(|| Billing {
                app: app.clone(),
                sent: sent.clone(),
            });
            run_dictation(
                id,
                target,
                credential,
                language,
                local_state,
                audio_rx,
                move |event| {
                    let _ = on_event.send(event);
                },
                Urls::production(),
                sent,
            )
            .await;
            app.state::<Dictations>().finish(id);
        })
    });

    // Closed while the models were checked: nothing else would end the session.
    if window
        .app_handle()
        .get_webview_window(window.label())
        .is_none()
    {
        dictations.clear(window.label());
        return Err(DesktopError::BadRequest("The window was closed.".into()));
    }

    Ok(id)
}

/// Adds the audio sent to ElevenLabs to the usage when the dictation task ends or is dropped.
struct Billing {
    app: AppHandle,
    sent: Arc<AtomicUsize>,
}

impl Drop for Billing {
    fn drop(&mut self) {
        let bytes = u64::try_from(self.sent.load(Ordering::Relaxed)).unwrap_or(u64::MAX);

        if bytes > 0 {
            let ms = bytes.saturating_mul(1000) / PCM_BYTES_PER_SECOND;
            let backend = self.app.state::<App>();
            backend
                .state::<Arc<VoiceUsage>>()
                .dictated(&backend, Duration::from_millis(ms));
        }
    }
}

#[tauri::command]
pub async fn dictation_audio(
    dictations: State<'_, Dictations>,
    id: Uuid,
    pcm_base64: String,
) -> Result<()> {
    let Some(bytes) = decode_chunk(&pcm_base64)? else {
        return Ok(());
    };

    let Some(sender) = dictations.sender(id) else {
        return Ok(());
    };
    let _ = sender.send(AudioCommand::Append(bytes)).await;
    Ok(())
}

/// A window's base64 audio chunk as 16-bit PCM; `None` when it is empty.
pub(crate) fn decode_chunk(pcm_base64: &str) -> Result<Option<Bytes>> {
    let bytes = STANDARD
        .decode(pcm_base64.trim())
        .map_err(|_| DesktopError::BadRequest("Invalid audio chunk.".into()))?;

    if bytes.is_empty() {
        return Ok(None);
    }

    if bytes.len() > MAX_CHUNK_BYTES || bytes.len() % 2 != 0 {
        return Err(DesktopError::BadRequest(
            "Audio chunk must be 16-bit PCM within 256 KB.".into(),
        ));
    }

    Ok(Some(Bytes::from(bytes)))
}

#[tauri::command]
pub async fn dictation_stop(dictations: State<'_, Dictations>, id: Uuid) -> Result<()> {
    if let Some(sender) = dictations.take_sender(id) {
        let _ = sender.send(AudioCommand::Stop).await;
    }

    Ok(())
}

#[tauri::command]
pub fn dictation_cancel(dictations: State<'_, Dictations>, id: Uuid) {
    dictations.abort(id);
}

#[derive(Clone)]
pub(crate) struct Urls {
    pub elevenlabs: Url,
    pub mistral: Url,
}

impl Urls {
    fn production() -> Self {
        Self {
            elevenlabs: Url::parse(ELEVENLABS_BASE).expect("static ElevenLabs URL is valid"),
            mistral: Url::parse(MISTRAL_BASE).expect("static Mistral URL is valid"),
        }
    }
}

pub(crate) fn resolve_model(
    model: Option<&str>,
    mut local_path: impl FnMut(LocalModelId) -> Option<PathBuf>,
    mut key_for: impl FnMut(ApiKey) -> Option<SecretString>,
) -> Result<(Target, Credential)> {
    let explicit = model
        .map(str::trim)
        .filter(|raw| !raw.is_empty() && !raw.starts_with("openrouter:"));

    if let Some(raw) = explicit {
        let target = parse_target(raw)?;
        return match target {
            Target::Local { model } => {
                let path = local_path(model).ok_or_else(|| {
                    DesktopError::BadRequest(format!(
                        "Download {} in Settings > General first.",
                        model.display_name()
                    ))
                })?;
                Ok((target, Credential::Local(path)))
            }
            Target::ElevenLabs { .. } => {
                let secret = key_for(ApiKey::ElevenLabs).ok_or_else(|| {
                    DesktopError::BadRequest(
                        "Add your ElevenLabs API key in Settings first.".into(),
                    )
                })?;
                Ok((target, Credential::ApiKey(secret)))
            }
            Target::Mistral { .. } => {
                let secret = key_for(ApiKey::Mistral).ok_or_else(|| {
                    DesktopError::BadRequest("Add your Mistral API key in Settings first.".into())
                })?;
                Ok((target, Credential::ApiKey(secret)))
            }
        };
    }

    for id in LocalModelId::ALL {
        if let Some(path) = local_path(id) {
            return Ok((Target::Local { model: id }, Credential::Local(path)));
        }
    }

    for (provider, default) in [
        (
            ApiKey::ElevenLabs,
            Target::ElevenLabs {
                model: DEFAULT_ELEVENLABS_MODEL.to_owned(),
            },
        ),
        (
            ApiKey::Mistral,
            Target::Mistral {
                model: DEFAULT_MISTRAL_MODEL.to_owned(),
            },
        ),
    ] {
        if let Some(secret) = key_for(provider) {
            return Ok((default, Credential::ApiKey(secret)));
        }
    }

    Err(DesktopError::BadRequest(
        "Download a local model or add an ElevenLabs or Mistral API key in Settings first.".into(),
    ))
}

pub(crate) fn parse_target(model: &str) -> Result<Target> {
    let (prefix, slug) = model.split_once(':').unwrap_or(("elevenlabs", model));
    let slug = slug.trim();

    if slug.is_empty() || slug.len() > 128 || slug.chars().any(char::is_whitespace) {
        return Err(DesktopError::BadRequest(
            "Pick a valid dictation model.".into(),
        ));
    }

    match prefix {
        "local" => LocalModelId::from_slug(slug)
            .map(|model| Target::Local { model })
            .ok_or_else(|| DesktopError::BadRequest("Unknown local dictation model.".into())),
        "elevenlabs" => Ok(Target::ElevenLabs {
            model: slug.to_owned(),
        }),
        "mistral" => Ok(Target::Mistral {
            model: slug.to_owned(),
        }),
        _ => Err(DesktopError::BadRequest(
            "Unsupported dictation provider.".into(),
        )),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_dictation(
    id: Uuid,
    target: Target,
    credential: Credential,
    language: Option<String>,
    local: Arc<LocalDictation>,
    audio: mpsc::Receiver<AudioCommand>,
    mut emit: impl FnMut(DictationEvent) + Send,
    urls: Urls,
    sent: Arc<AtomicUsize>,
) {
    let started = Instant::now();
    let target_label = target.to_string();
    let mut stats = AudioStats {
        sent,
        ..AudioStats::default()
    };
    let mut notify = |event: DictationEvent| {
        if matches!(event, DictationEvent::Ready) {
            log::info!(
                "dictation ready id={id} target={target_label} startup_ms={}",
                started.elapsed().as_millis(),
            );
        }
        emit(event);
    };

    let outcome = match (target, credential) {
        (Target::Local { model }, Credential::Local(path)) => {
            run_local(local, model, path, language, audio, &mut stats, &mut notify).await
        }
        (Target::ElevenLabs { model }, Credential::ApiKey(secret)) => {
            run_elevenlabs(
                &urls.elevenlabs,
                model,
                language,
                secret,
                audio,
                &mut stats,
                &mut notify,
            )
            .await
        }
        (Target::Mistral { model }, Credential::ApiKey(secret)) => {
            run_mistral(
                &urls.mistral,
                model,
                language,
                secret,
                audio,
                &mut stats,
                &mut notify,
            )
            .await
        }
        _ => Err("Mismatched dictation credential.".into()),
    };

    let elapsed_ms = started.elapsed().as_millis();
    match outcome {
        Ok(nothing_heard) => {
            log::info!(
                "dictation finished id={id} target={target_label} nothing_heard={nothing_heard} chunks={} bytes={} peak={} elapsed_ms={elapsed_ms}",
                stats.chunks,
                stats.bytes,
                stats.peak,
            );
            if nothing_heard && stats.chunks > 0 && stats.peak == 0 {
                log::warn!(
                    "dictation id={id} captured {} bytes of pure silence (peak=0); microphone may be hardware-muted or disconnected",
                    stats.bytes,
                );
                notify(DictationEvent::Error {
                    message: "Microphone is muted or unavailable.".into(),
                });
            } else {
                notify(DictationEvent::Done { nothing_heard });
            }
        }
        Err(message) => {
            log::warn!(
                "dictation failed id={id} target={target_label} chunks={} bytes={} peak={} elapsed_ms={elapsed_ms}: {message}",
                stats.chunks,
                stats.bytes,
                stats.peak,
            );
            notify(DictationEvent::Error { message });
        }
    }
}

/// Committed words plus the current interim segment of one dictation turn.
#[derive(Default)]
struct Transcript {
    committed: String,
    partial: String,
}

impl Transcript {
    fn event(&self) -> DictationEvent {
        DictationEvent::Transcript {
            committed: self.committed.clone(),
            partial: self.partial.clone(),
        }
    }

    fn commit(&mut self, segment: &str) {
        append_segment(&mut self.committed, segment);
        self.partial.clear();
    }

    /// Keeps an unfinished interim segment once the session ends, and reports whether nothing
    /// was heard.
    fn settle(mut self, emit: &mut impl FnMut(DictationEvent)) -> bool {
        if !self.partial.is_empty() {
            let partial = std::mem::take(&mut self.partial);
            self.commit(&partial);
            emit(self.event());
        }

        self.committed.trim().is_empty()
    }
}

macro_rules! drive_realtime {
    ($name:literal, $session:expr, $audio:expr, $stats:expr, $emit:expr, $apply:ident) => {{
        let (sink, mut events) = $session.split();
        $emit(DictationEvent::Ready);

        let mut transcript = Transcript::default();
        loop {
            tokio::select! {
                command = $audio.recv() => match next_audio(command, $stats) {
                    Some(pcm) => sink
                        .send(pcm)
                        .await
                        .map_err(|e| format!(concat!("Lost connection to ", $name, ": {:#}"), e))?,
                    None => break,
                },
                event = events.next() => match event {
                    Some(Ok(event)) => $apply(event, &mut transcript, $emit),
                    Some(Err(e)) => return Err(format!("{e:#}")),
                    None => return Err(concat!($name, " closed the transcription stream.").into()),
                },
            }
        }

        $emit(DictationEvent::Thinking);
        let _ = sink.finish().await;
        let _ = timeout(DRAIN_TIMEOUT, async {
            while let Some(Ok(event)) = events.next().await {
                $apply(event, &mut transcript, $emit);
            }
        })
        .await;

        Ok(transcript.settle($emit))
    }};
}

pub(crate) fn elevenlabs_language(requested: Option<&str>) -> Option<String> {
    let code = requested.map(str::trim).filter(|code| !code.is_empty())?;
    let base = code.split('-').next().unwrap_or(code).to_ascii_lowercase();
    match base.as_str() {
        "nb" | "nn" => Some("no".to_owned()),
        _ if (2..=3).contains(&base.len()) && base.bytes().all(|b| b.is_ascii_alphabetic()) => {
            Some(base)
        }
        _ => None,
    }
}

pub(crate) fn mistral_language(requested: Option<&str>) -> Option<String> {
    let code = requested.map(str::trim).filter(|code| !code.is_empty())?;
    let base = code.split('-').next().unwrap_or(code).to_ascii_lowercase();
    match base.as_str() {
        "nb" | "nn" => Some("no".to_owned()),
        _ if base.len() == 2 && base.bytes().all(|b| b.is_ascii_alphabetic()) => Some(base),
        _ => {
            log::warn!(
                "dictation language={code} is not an ISO 639-1 code for Mistral; falling back to automatic"
            );
            None
        }
    }
}

async fn run_elevenlabs(
    base: &Url,
    model: String,
    language: Option<String>,
    secret: SecretString,
    mut audio: mpsc::Receiver<AudioCommand>,
    stats: &mut AudioStats,
    emit: &mut (impl FnMut(DictationEvent) + Send),
) -> std::result::Result<bool, String> {
    let provider = ElevenLabsProvider::new(secret)
        .map_err(|e| format!("{e:#}"))?
        .with_base_url(base.clone());
    let mut request = elevenlabs::RealtimeTranscriptionRequest::new(model)
        .with_commit_strategy(elevenlabs::CommitStrategy::Vad);
    if let Some(code) = elevenlabs_language(language.as_deref()) {
        request = request.with_language_code(code);
    }
    let session = timeout(HANDSHAKE_TIMEOUT, provider.realtime_transcription(request))
        .await
        .map_err(|_| "Timed out waiting for ElevenLabs.".to_owned())?
        .map_err(|e| format!("Could not start ElevenLabs dictation: {e:#}"))?;
    drive_realtime!("ElevenLabs", session, audio, stats, emit, apply_elevenlabs)
}

fn apply_elevenlabs(
    event: elevenlabs::TranscriptionEvent,
    transcript: &mut Transcript,
    emit: &mut impl FnMut(DictationEvent),
) {
    match event {
        elevenlabs::TranscriptionEvent::Partial(text) => {
            transcript.partial = text.trim().to_owned();
            emit(transcript.event());
        }
        elevenlabs::TranscriptionEvent::Committed(text) => {
            transcript.commit(&text);
            emit(transcript.event());
        }
        elevenlabs::TranscriptionEvent::Warning(warning) => {
            log::warn!("ElevenLabs dictation warning: {warning}");
        }
        _ => {}
    }
}

async fn run_mistral(
    base: &Url,
    model: String,
    language: Option<String>,
    secret: SecretString,
    mut audio: mpsc::Receiver<AudioCommand>,
    stats: &mut AudioStats,
    emit: &mut (impl FnMut(DictationEvent) + Send),
) -> std::result::Result<bool, String> {
    let provider = MistralProvider::new(secret)
        .with_base_url(base.as_str())
        .map_err(|e| format!("{e:#}"))?;
    let mut request = mistral::RealtimeTranscriptionRequest::new(model);
    if let Some(code) = mistral_language(language.as_deref()) {
        request = request.with_language(code);
    }
    let session = timeout(HANDSHAKE_TIMEOUT, provider.realtime_transcription(request))
        .await
        .map_err(|_| "Timed out waiting for Mistral.".to_owned())?
        .map_err(|e| format!("Could not start Mistral dictation: {e:#}"))?;
    drive_realtime!("Mistral", session, audio, stats, emit, apply_mistral)
}

fn apply_mistral(
    event: mistral::TranscriptionEvent,
    transcript: &mut Transcript,
    emit: &mut impl FnMut(DictationEvent),
) {
    match event {
        mistral::TranscriptionEvent::TextDelta(text) => {
            append_delta(&mut transcript.committed, &text);
            emit(transcript.event());
        }
        mistral::TranscriptionEvent::Done(done)
            if transcript.committed.trim().is_empty() && !done.text.trim().is_empty() =>
        {
            transcript.committed = done.text.trim().to_owned();
            emit(transcript.event());
        }
        _ => {}
    }
}

fn append_segment(committed: &mut String, segment: &str) {
    let trimmed = segment.trim();
    if trimmed.is_empty() {
        return;
    }

    if !committed.is_empty() && !committed.ends_with(char::is_whitespace) {
        committed.push(' ');
    }
    committed.push_str(trimmed);
}

fn append_delta(committed: &mut String, delta: &str) {
    if delta.is_empty() {
        return;
    }

    if committed.is_empty() {
        committed.push_str(delta.trim_start());
    } else {
        committed.push_str(delta);
    }
}

#[cfg(test)]
#[path = "../tests/chat_dictation.rs"]
mod tests;
