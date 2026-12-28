//! Voice dictation: streams 16 kHz mono PCM from the composer to an
//! on-device `transcribe-cpp` model (`Parakeet Unified` or `Nemotron 3.5`) or a
//! cloud realtime stream (`ElevenLabs` or `Mistral`) with the API keys saved in
//! the mesh. Secrets never leave this process.

use super::local_dictation::{
    AudioCommand, AudioStats, DictationEvent, LocalModelId, ModelPaths, installed_model_path,
    next_audio,
};
use super::local_engine::{LocalEngine, run_local};
use crate::{
    App, Channel, State, View,
    error::{DesktopError, Result},
    fleet::projects::desk,
    store::lock,
    voice_usage::{ELEVENLABS_BASE, VoiceUsage},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use beep_proto::ApiKey;
use bytes::Bytes;
use flashmind_llm::{ElevenLabsProvider, MistralProvider, elevenlabs, mistral};
use futures::StreamExt as _;
use secrecy::{ExposeSecret as _, SecretString};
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
use tokio::{sync::mpsc, task::JoinHandle, time::timeout};
use url::Url;
use uuid::Uuid;

/// 16 kHz mono PCM16, the format the page sends.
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
    view: String,
    /// Gone once the dictation was told to stop: the task then only finishes its words.
    audio: Option<mpsc::Sender<AudioCommand>>,
    task: JoinHandle<()>,
}

/// Active dictation sessions across views, at most one per view takes sound.
#[derive(Default)]
pub(crate) struct Dictations {
    sessions: Mutex<HashMap<Uuid, Running>>,
}

impl Dictations {
    /// Starts a session for `view`, stopping the others that still take sound, unless the view
    /// lost its connection. `spawn` runs under the lock, so a task that ends at once waits in
    /// `finish` for the entry.
    fn start(
        &self,
        id: Uuid,
        view: &View,
        audio: mpsc::Sender<AudioCommand>,
        spawn: impl FnOnce() -> JoinHandle<()>,
    ) -> Result<()> {
        let mut sessions = lock(&self.sessions);
        // Read under the lock that `clear` takes: a view that goes from here on is cleared.
        if !view.is_connected() {
            return Err(DesktopError::BadRequest("The window was closed.".into()));
        }

        abort(&mut sessions, |running| {
            running.view == view.label() && running.audio.is_some()
        });
        let task = spawn();
        sessions.insert(
            id,
            Running {
                view: view.label().to_owned(),
                audio: Some(audio),
                task,
            },
        );

        Ok(())
    }

    /// Ends every session of view `label`, those that still finish too.
    pub(crate) fn clear(&self, label: &str) {
        abort(&mut lock(&self.sessions), |running| running.view == label);
    }

    fn sender(&self, id: Uuid) -> Option<mpsc::Sender<AudioCommand>> {
        lock(&self.sessions).get(&id)?.audio.clone()
    }

    fn take_sender(&self, id: Uuid) -> Option<mpsc::Sender<AudioCommand>> {
        lock(&self.sessions).get_mut(&id)?.audio.take()
    }

    fn cancel(&self, id: Uuid) {
        if let Some(running) = lock(&self.sessions).remove(&id) {
            log::info!("dictation cancelled id={id} view={}", running.view);
            running.task.abort();
        }
    }

    fn finish(&self, id: Uuid) {
        lock(&self.sessions).remove(&id);
    }
}

fn abort(sessions: &mut HashMap<Uuid, Running>, ended: impl Fn(&Running) -> bool) {
    sessions.retain(|_, running| {
        let ended = ended(running);
        if ended {
            running.task.abort();
        }
        !ended
    });
}

pub(crate) async fn dictation_start(
    app: App,
    view: View,
    dictations: State<Dictations>,
    engine: State<Arc<LocalEngine>>,
    model: Option<String>,
    on_event: Channel<DictationEvent>,
) -> Result<Uuid> {
    let desk = desk(&app.state()).await?;
    let settings = desk.dictation();
    let chosen = model
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
        .or(settings.model);
    let language = settings
        .language
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty());
    let paths = ModelPaths::from_app(&app)?;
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
            "dictation start refused view={} model={chosen:?}: {e}",
            view.label()
        );
    })?;

    let id = Uuid::new_v4();
    let (audio_tx, audio_rx) = mpsc::channel(AUDIO_QUEUE);
    let engine = engine.inner().clone();
    let label = view.label();
    log::info!("dictation started id={id} view={label} target={target} language={language:?}");

    dictations.start(id, &view, audio_tx, || {
        let billed = matches!(target, Target::ElevenLabs { .. });
        tokio::spawn(async move {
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
                engine,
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
    })?;

    Ok(id)
}

/// Adds the audio sent to ElevenLabs to the usage when the dictation task ends or is dropped.
struct Billing {
    app: App,
    sent: Arc<AtomicUsize>,
}

impl Drop for Billing {
    fn drop(&mut self) {
        let bytes = u64::try_from(self.sent.load(Ordering::Relaxed)).unwrap_or(u64::MAX);

        if bytes > 0 {
            let ms = bytes.saturating_mul(1000) / PCM_BYTES_PER_SECOND;
            self.app
                .state::<Arc<VoiceUsage>>()
                .dictated(&self.app, Duration::from_millis(ms));
        }
    }
}

pub(crate) async fn dictation_audio(
    dictations: State<Dictations>,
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

/// A page's base64 audio chunk as 16-bit PCM; `None` when it is empty.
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

pub(crate) async fn dictation_stop(dictations: State<Dictations>, id: Uuid) -> Result<()> {
    if let Some(sender) = dictations.take_sender(id) {
        let _ = sender.send(AudioCommand::Stop).await;
    }

    Ok(())
}

pub(crate) fn dictation_cancel(dictations: State<Dictations>, id: Uuid) {
    dictations.cancel(id);
}

#[derive(Clone)]
pub(crate) struct Urls {
    pub elevenlabs: Url,
    pub mistral: Url,
}

impl Urls {
    fn production() -> Self {
        let urls = Self {
            elevenlabs: Url::parse(ELEVENLABS_BASE).expect("static ElevenLabs URL is valid"),
            mistral: Url::parse(MISTRAL_BASE).expect("static Mistral URL is valid"),
        };
        // A test of a host's program answers for Mistral itself. A release is built without
        // `test-support`.
        #[cfg(feature = "test-support")]
        if let Some(mistral) = std::env::var("BEEP_TEST_MISTRAL_URL")
            .ok()
            .and_then(|url| Url::parse(&url).ok())
        {
            return Self { mistral, ..urls };
        }

        urls
    }
}

/// Error text without the key, which some providers carry in their URL.
pub(super) fn scrub(text: &str, secret: &SecretString) -> String {
    let key = secret.expose_secret();

    if key.is_empty() {
        return text.to_owned();
    }

    text.replace(key, "[key]")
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
    engine: Arc<LocalEngine>,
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
    let secret = match &credential {
        Credential::ApiKey(secret) => Some(secret.clone()),
        Credential::Local(_) => None,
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
            run_local(
                engine,
                model,
                path,
                language,
                audio,
                &mut stats,
                &mut notify,
            )
            .await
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
            let message = match &secret {
                Some(secret) => scrub(&message, secret),
                None => message,
            };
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
    ($name:literal, $session:expr, $audio:expr, $stats:expr, $emit:expr, $apply:expr) => {{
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
    let key = secret.clone();
    let apply = |event, transcript: &mut Transcript, emit: &mut _| {
        apply_elevenlabs(event, transcript, emit, &key);
    };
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
    drive_realtime!("ElevenLabs", session, audio, stats, emit, apply)
}

fn apply_elevenlabs(
    event: elevenlabs::TranscriptionEvent,
    transcript: &mut Transcript,
    emit: &mut impl FnMut(DictationEvent),
    secret: &SecretString,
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
            log::warn!("ElevenLabs dictation warning: {}", scrub(&warning, secret));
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
