//! Desktop live voice mode: a full-duplex speech session with OpenAI Realtime, Gemini Live
//! or ElevenLabs. The window streams microphone PCM in and plays agent PCM out; the model
//! reaches Beep through direct mesh tools. Keys stay in this process.

use crate::chat::dictation::{HANDSHAKE_TIMEOUT, decode_chunk};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use beep_app::store::lock;
use beep_app::{App, voice_usage::ELEVENLABS_BASE};
use beep_app::{
    error::{DesktopError, Result},
    fleet::projects::desk,
};
use beep_proto::{
    ApiKey,
    node::mesh_state::{VoiceProvider, VoiceSettings},
};
use flashmind_llm::{
    elevenlabs::{create_voice_agent, elevenlabs_agent, list_voices},
    gemini_live::{gemini_live, list_live_models},
    openai_realtime::openai_realtime,
    voice::{VoiceEvent, VoiceSession, VoiceSessionConfig, VoiceSink, VoiceTool},
};
use futures::StreamExt as _;
use secrecy::{ExposeSecret as _, SecretString};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tauri::{Manager as _, State, Window, ipc::Channel};
use tokio::time::timeout;
use uuid::Uuid;

/// Counts the voice windows built, so a start begun in one that closed is not taken for a start
/// in the one that replaced it, which has the same label.
static WINDOWS: AtomicU64 = AtomicU64::new(0);

/// A voice window was built: starts begun before it are for a window that is gone.
pub(crate) fn window_built() {
    WINDOWS.fetch_add(1, Ordering::SeqCst);
}

const VOICE_INSTRUCTIONS: &str = "You are the voice of Beep, a tool for running coding agents across the user's machines and projects. Speak in short, plain sentences. Never read out code, paths, markdown or lists longer than three items.
You know nothing about the user's machines, projects, sessions, PRs or issues yourself. Always look them up with your Beep tools before answering, and never invent results.
Use list_machines, list_projects, list_sessions, read_session, list_project_threads, send_to_session and answer_session directly for querying status, reading transcripts, checking PRs or issues, messaging a session or answering a session's question. Say briefly what you are doing first, like \"Let me check.\"";

/// How a session starts for one provider, from the saved settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StartPlan {
    pub provider: VoiceProvider,
    /// Empty lets the client pick its default.
    pub model: String,
    pub voice: Option<String>,
    /// The ElevenLabs agent to join.
    pub agent: Option<String>,
}

/// What the window hears of a voice session.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VoiceUpdate {
    Ready,
    UserSpeechStarted,
    UserText {
        text: String,
        done: bool,
    },
    #[serde(rename_all = "camelCase")]
    AgentAudio {
        pcm_base64: String,
    },
    AgentText {
        text: String,
        done: bool,
    },
    #[serde(rename_all = "camelCase")]
    ToolCall {
        call_id: String,
        name: String,
        arguments: serde_json::Value,
    },
    TurnDone,
    MissingKey {
        provider: VoiceProvider,
    },
    Error {
        message: String,
    },
    Closed,
}

impl VoiceUpdate {
    /// The update for a session event. Warnings are only logged.
    pub(crate) fn from_event(event: VoiceEvent) -> Option<Self> {
        Some(match event {
            VoiceEvent::Ready => Self::Ready,
            VoiceEvent::UserSpeechStarted => Self::UserSpeechStarted,
            VoiceEvent::UserTranscript { text, done } => Self::UserText { text, done },
            VoiceEvent::AgentAudio { pcm } => Self::AgentAudio {
                pcm_base64: STANDARD.encode(pcm),
            },
            VoiceEvent::AgentTranscript { text, done } => Self::AgentText { text, done },
            VoiceEvent::ToolCall {
                call_id,
                name,
                arguments,
            } => Self::ToolCall {
                call_id,
                name,
                arguments,
            },
            VoiceEvent::TurnDone => Self::TurnDone,
            VoiceEvent::Warning(warning) => {
                log::warn!("voice warning: {warning}");
                return None;
            }
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStarted {
    id: Uuid,
    input_rate: u32,
    output_rate: u32,
}

struct Running {
    window: String,
    sink: VoiceSink,
    task: tauri::async_runtime::JoinHandle<()>,
}

/// Active voice sessions across open windows, at most one per window. The session's event
/// task is the only thing that ends it besides `voice_stop` and a closing window.
#[derive(Default)]
pub struct Voices {
    sessions: Mutex<HashMap<Uuid, Running>>,
}

impl Voices {
    /// Starts a session for `window`, ending its others. `spawn` runs under the lock, so a task
    /// that ends at once waits in `finish` for the entry.
    fn start(
        &self,
        id: Uuid,
        window: String,
        sink: VoiceSink,
        spawn: impl FnOnce() -> tauri::async_runtime::JoinHandle<()>,
    ) {
        let mut sessions = lock(&self.sessions);
        let ended = stop_window(&mut sessions, &window);
        let task = spawn();
        sessions.insert(id, Running { window, sink, task });
        drop(sessions);
        end_all(ended);
    }

    /// Ends every session owned by `window`.
    pub fn clear(&self, window: &str) {
        let ended = stop_window(&mut lock(&self.sessions), window);
        end_all(ended);
    }

    fn sink(&self, id: Uuid) -> Option<VoiceSink> {
        let sessions = lock(&self.sessions);
        sessions.get(&id).map(|running| running.sink.clone())
    }

    fn take(&self, id: Uuid) -> Option<Running> {
        let mut sessions = lock(&self.sessions);
        sessions.remove(&id)
    }

    fn finish(&self, id: Uuid) {
        let mut sessions = lock(&self.sessions);
        sessions.remove(&id);
    }
}

/// Removes the sessions owned by `window`, for `end_all` to close once the lock is released.
fn stop_window(sessions: &mut HashMap<Uuid, Running>, window: &str) -> Vec<Running> {
    let ids: Vec<Uuid> = sessions
        .iter()
        .filter(|(_, running)| running.window == window)
        .map(|(id, _)| *id)
        .collect();

    ids.iter().filter_map(|id| sessions.remove(id)).collect()
}

/// Ends each session gracefully: its provider channel closes, and the task is aborted if that
/// gets stuck.
fn end_all(ended: Vec<Running>) {
    for running in ended {
        tauri::async_runtime::spawn(async move {
            let _ = running.sink.close().await;
            running.task.abort();
        });
    }
}

#[tauri::command]
pub async fn voice_settings_get(backend: State<'_, App>) -> Result<VoiceSettings> {
    Ok(desk(&backend.state()).await?.voice())
}

#[tauri::command]
pub async fn voice_settings_save(backend: State<'_, App>, settings: VoiceSettings) -> Result<()> {
    Ok(desk(&backend.state()).await?.save_voice(&settings).await?)
}

/// A Gemini model that speaks live.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct VoiceModel {
    id: String,
    name: String,
}

/// An ElevenLabs voice to pick.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceChoice {
    id: String,
    name: String,
    preview_url: Option<String>,
}

fn key_or_refuse(desk: &beep_fleet::Desk, provider: VoiceProvider) -> Result<SecretString> {
    desk.api_key_secret(api_key(provider)).ok_or_else(|| {
        DesktopError::BadRequest(format!(
            "Add your {} API key in Settings first.",
            provider_label(provider)
        ))
    })
}

fn upstream(error: anyhow::Error, secret: &SecretString) -> DesktopError {
    DesktopError::Other(anyhow::anyhow!(failure_text(&error, secret)))
}

#[tauri::command]
pub async fn voice_gemini_models(backend: State<'_, App>) -> Result<Vec<VoiceModel>> {
    let desk = desk(&backend.state()).await?;
    let secret = key_or_refuse(&desk, VoiceProvider::Gemini)?;
    let models = list_live_models(&secret)
        .await
        .map_err(|e| upstream(e, &secret))?;

    Ok(models
        .into_iter()
        .map(|model| VoiceModel {
            id: model.id,
            name: model.display_name,
        })
        .collect())
}

#[tauri::command]
pub async fn voice_elevenlabs_voices(backend: State<'_, App>) -> Result<Vec<VoiceChoice>> {
    let desk = desk(&backend.state()).await?;
    let secret = key_or_refuse(&desk, VoiceProvider::ElevenLabs)?;
    let voices = list_voices(&secret)
        .await
        .map_err(|e| upstream(e, &secret))?;

    Ok(voices
        .into_iter()
        .map(|voice| VoiceChoice {
            id: voice.voice_id,
            name: voice.name,
            preview_url: voice.preview_url,
        })
        .collect())
}

/// Creates the "Beep voice" agent in the user's ElevenLabs account and saves its id.
#[tauri::command]
pub async fn voice_create_agent(backend: State<'_, App>) -> Result<String> {
    let desk = desk(&backend.state()).await?;
    let secret = key_or_refuse(&desk, VoiceProvider::ElevenLabs)?;
    let settings = desk.voice();
    if let Some(saved) = set(&settings.elevenlabs_agent) {
        return Ok(saved);
    }

    let config = VoiceSessionConfig {
        model: String::new(),
        voice: set(&settings.elevenlabs_voice),
        instructions: VOICE_INSTRUCTIONS.to_owned(),
        tools: voice_tools(),
    };
    let id = timeout(HANDSHAKE_TIMEOUT, create_voice_agent(&secret, &config))
        .await
        .map_err(|_| DesktopError::TimedOut("Timed out waiting for ElevenLabs.".into()))?
        .map_err(|e| upstream(e, &secret))?;

    // Saved over the settings read just now; a change made in between is not kept.
    let settings = VoiceSettings {
        elevenlabs_agent: Some(id.clone()),
        ..desk.voice()
    };
    desk.save_voice(&settings).await?;

    Ok(id)
}

#[tauri::command]
pub async fn voice_start(
    window: Window,
    backend: State<'_, App>,
    voices: State<'_, Voices>,
    on_event: Channel<VoiceUpdate>,
) -> Result<VoiceStarted> {
    // The voice window this start belongs to: a close and reopen while it connects is another.
    let generation = WINDOWS.load(Ordering::SeqCst);
    let desk = desk(&backend.state()).await?;
    let settings = desk.voice();
    let has_key = |provider: VoiceProvider| desk.api_key_secret(api_key(provider)).is_some();
    let provider = resolve_provider(&settings, has_key).unwrap_or(VoiceProvider::OpenAi);
    let secret = desk.api_key_secret(api_key(provider));

    let Some(secret) = secret else {
        let _ = on_event.send(VoiceUpdate::MissingKey { provider });
        let message = format!(
            "Add your {} API key in Settings first.",
            provider_label(provider)
        );
        log::warn!("voice start refused window={}: {message}", window.label());
        return Err(DesktopError::BadRequest(message));
    };
    let plan = plan_start(provider, &settings).map_err(|message| {
        let _ = on_event.send(VoiceUpdate::Error {
            message: message.to_owned(),
        });
        log::warn!("voice start refused window={}: {message}", window.label());
        DesktopError::BadRequest(message.to_owned())
    })?;

    let config = VoiceSessionConfig {
        model: plan.model.clone(),
        voice: plan.voice.clone(),
        instructions: VOICE_INSTRUCTIONS.to_owned(),
        tools: voice_tools(),
    };
    let label_text = provider_label(provider);
    let session = timeout(HANDSHAKE_TIMEOUT, connect(&plan, &secret, config))
        .await
        .map_err(|_| DesktopError::TimedOut(format!("Timed out waiting for {label_text}.")))?
        .map_err(|e| {
            DesktopError::Other(anyhow::anyhow!(
                "Could not start voice: {}",
                failure_text(&e, &secret)
            ))
        })?;

    let app = window.app_handle().clone();
    let replaced = WINDOWS.load(Ordering::SeqCst) != generation;
    if replaced || app.get_webview_window(window.label()).is_none() {
        let (sink, _events) = session.split();
        let _ = sink.close().await;
        return Err(DesktopError::BadRequest("The window was closed.".into()));
    }

    let id = Uuid::new_v4();
    let started = VoiceStarted {
        id,
        input_rate: session.input_rate(),
        output_rate: session.output_rate(),
    };
    let (sink, mut events) = session.split();
    let label = window.label().to_owned();
    log::info!("voice started id={id} window={label} provider={provider}");

    voices.start(id, label, sink, || {
        tauri::async_runtime::spawn(async move {
            let mut failed = false;
            while let Some(event) = events.next().await {
                match event {
                    Ok(event) => {
                        let Some(update) = VoiceUpdate::from_event(event) else {
                            continue;
                        };
                        if on_event.send(update).is_err() {
                            log::info!("voice window gone id={id}");
                            break;
                        }
                    }
                    Err(e) => {
                        let message = failure_text(&e, &secret);
                        log::warn!("voice failed id={id}: {message}");
                        let _ = on_event.send(VoiceUpdate::Error { message });
                        failed = true;
                        break;
                    }
                }
            }
            if !failed {
                log::info!("voice closed id={id}");
            }
            let _ = on_event.send(VoiceUpdate::Closed);
            app.state::<Voices>().finish(id);
        })
    });

    Ok(started)
}

#[tauri::command]
pub async fn voice_audio(voices: State<'_, Voices>, id: Uuid, pcm_base64: String) -> Result<()> {
    let Some(bytes) = decode_chunk(&pcm_base64)? else {
        return Ok(());
    };

    if let Some(sink) = voices.sink(id) {
        let _ = sink.send_audio(bytes).await;
    }

    Ok(())
}

#[tauri::command]
pub async fn voice_tool_result(
    voices: State<'_, Voices>,
    id: Uuid,
    call_id: String,
    output: String,
) -> Result<()> {
    if let Some(sink) = voices.sink(id) {
        let _ = sink.tool_result(call_id, output).await;
    }

    Ok(())
}

#[tauri::command]
pub async fn voice_interrupted(voices: State<'_, Voices>, id: Uuid, played_ms: u32) -> Result<()> {
    if let Some(sink) = voices.sink(id) {
        let _ = sink.interrupted(played_ms).await;
    }

    Ok(())
}

#[tauri::command]
pub async fn voice_stop(voices: State<'_, Voices>, id: Uuid) -> Result<()> {
    if let Some(running) = voices.take(id) {
        let _ = running.sink.close().await;
        // The event task ends when the provider task closes the stream; abort covers a stuck close.
        running.task.abort();
    }

    Ok(())
}

fn provider_label(provider: VoiceProvider) -> &'static str {
    match provider {
        VoiceProvider::OpenAi => "OpenAI",
        VoiceProvider::Gemini => "Gemini",
        VoiceProvider::ElevenLabs => "ElevenLabs",
    }
}

fn set(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// The model, voice and agent to start `provider` with, or why it cannot start.
pub(crate) fn plan_start(
    provider: VoiceProvider,
    settings: &VoiceSettings,
) -> std::result::Result<StartPlan, &'static str> {
    let (model, voice, agent) = match provider {
        VoiceProvider::OpenAi => (None, set(&settings.openai_voice), None),
        VoiceProvider::Gemini => (
            set(&settings.gemini_model),
            set(&settings.gemini_voice),
            None,
        ),
        VoiceProvider::ElevenLabs => {
            let agent = set(&settings.elevenlabs_agent)
                .ok_or("Create the voice agent in Settings first.")?;
            (None, set(&settings.elevenlabs_voice), Some(agent))
        }
    };

    Ok(StartPlan {
        provider,
        model: model.unwrap_or_default(),
        voice,
        agent,
    })
}

async fn connect(
    plan: &StartPlan,
    secret: &SecretString,
    config: VoiceSessionConfig,
) -> anyhow::Result<VoiceSession> {
    match (plan.provider, &plan.agent) {
        (VoiceProvider::OpenAi, _) => openai_realtime(secret, config).await,
        (VoiceProvider::Gemini, _) => gemini_live(secret, config).await,
        (VoiceProvider::ElevenLabs, Some(agent)) => {
            if let Err(error) = sync_elevenlabs_tools(secret, agent, &config.tools).await {
                log::warn!(
                    "syncing ElevenLabs voice tools on agent={agent}: {}",
                    failure_text(&error, secret)
                );
            }
            elevenlabs_agent(secret, agent, config).await
        }
        (VoiceProvider::ElevenLabs, None) => anyhow::bail!("No ElevenLabs agent."),
    }
}

const ELEVENLABS_TOOL_PAGES: usize = 10;

/// ElevenLabs agents whose client tools have already been synced during this app run.
fn synced_elevenlabs_agents() -> &'static Mutex<HashSet<String>> {
    static SYNCED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SYNCED.get_or_init(|| Mutex::new(HashSet::new()))
}

#[derive(Deserialize)]
struct ElevenAgentRead {
    #[serde(default)]
    conversation_config: ElevenConversationConfig,
}

#[derive(Default, Deserialize)]
struct ElevenConversationConfig {
    #[serde(default)]
    agent: ElevenAgentConfig,
}

#[derive(Default, Deserialize)]
struct ElevenAgentConfig {
    #[serde(default)]
    prompt: ElevenPromptConfig,
}

#[derive(Default, Deserialize)]
struct ElevenPromptConfig {
    #[serde(default)]
    tool_ids: Vec<String>,
}

#[derive(Deserialize)]
struct ElevenToolsPage {
    #[serde(default)]
    tools: Vec<ElevenToolItem>,
    #[serde(default)]
    has_more: bool,
    #[serde(default)]
    next_cursor: Option<String>,
}

#[derive(Deserialize)]
struct ElevenToolItem {
    id: String,
    #[serde(default)]
    tool_config: Value,
}

/// Ensures an existing ElevenLabs agent has all client tools in `tools` attached.
async fn sync_elevenlabs_tools(
    secret: &SecretString,
    agent_id: &str,
    tools: &[VoiceTool],
) -> anyhow::Result<()> {
    if lock(synced_elevenlabs_agents()).contains(agent_id) {
        return Ok(());
    }

    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(15))
        .build()?;
    let base = url::Url::parse(ELEVENLABS_BASE)?;

    let agent_url = base.join(&format!("v1/convai/agents/{agent_id}"))?;
    let current: ElevenAgentRead = client
        .get(agent_url.clone())
        .header("xi-api-key", secret.expose_secret())
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let current_ids = current.conversation_config.agent.prompt.tool_ids;

    let mut existing = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..ELEVENLABS_TOOL_PAGES {
        let mut url = base.join("v1/convai/tools")?;
        if let Some(c) = &cursor {
            url.query_pairs_mut().append_pair("cursor", c);
        }
        let page: ElevenToolsPage = client
            .get(url)
            .header("xi-api-key", secret.expose_secret())
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        existing.extend(page.tools);
        match page.next_cursor {
            Some(next) if page.has_more && !next.is_empty() => cursor = Some(next),
            _ => break,
        }
    }

    let tools_url = base.join("v1/convai/tools")?;
    let mut desired_ids = Vec::with_capacity(tools.len());
    for tool in tools {
        if let Some(found) = existing
            .iter()
            .find(|item| elevenlabs_tool_matches(&item.tool_config, tool))
        {
            desired_ids.push(found.id.clone());
            continue;
        }

        #[derive(Deserialize)]
        struct Created {
            id: String,
        }
        let body = json!({
            "tool_config": {
                "type": "client",
                "name": tool.name,
                "description": tool.description,
                "parameters": tool.parameters,
                "expects_response": true,
                "response_timeout_secs": 120,
            }
        });
        let created: Created = client
            .post(tools_url.clone())
            .header("xi-api-key", secret.expose_secret())
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        desired_ids.push(created.id);
    }

    if current_ids != desired_ids {
        client
            .patch(agent_url)
            .header("xi-api-key", secret.expose_secret())
            .json(&json!({
                "conversation_config": {
                    "agent": {
                        "prompt": {
                            "tool_ids": desired_ids,
                        }
                    }
                }
            }))
            .send()
            .await?
            .error_for_status()?;
        log::info!(
            "updated ElevenLabs voice agent={agent_id} with {} client tools",
            desired_ids.len()
        );
    }

    lock(synced_elevenlabs_agents()).insert(agent_id.to_owned());
    Ok(())
}

pub(crate) fn elevenlabs_tool_matches(remote: &Value, tool: &VoiceTool) -> bool {
    if remote.get("type").and_then(Value::as_str) != Some("client")
        || remote.get("name").and_then(Value::as_str) != Some(tool.name.as_str())
        || remote.get("description").and_then(Value::as_str) != Some(tool.description.as_str())
    {
        return false;
    }

    let wanted = tool.parameters.get("properties").and_then(Value::as_object);
    let actual = remote
        .get("parameters")
        .and_then(|p| p.get("properties"))
        .and_then(Value::as_object);

    match (wanted, actual) {
        (Some(w), Some(a)) => {
            w.len() == a.len()
                && w.iter().all(|(key, schema)| {
                    a.get(key).is_some_and(|other| {
                        other.get("type") == schema.get("type")
                            && other.get("description") == schema.get("description")
                    })
                })
        }
        (Some(w), None) => w.is_empty(),
        (None, Some(a)) => a.is_empty(),
        (None, None) => true,
    }
}

/// An error chain as one line, without the key.
pub(crate) fn failure_text(error: &anyhow::Error, secret: &SecretString) -> String {
    scrub(&format!("{error:#}"), secret)
}

/// Error text without the key, which some providers carry in their URL.
fn scrub(text: &str, secret: &SecretString) -> String {
    let key = secret.expose_secret();

    if key.is_empty() {
        return text.to_owned();
    }

    text.replace(key, "[key]")
}

fn api_key(provider: VoiceProvider) -> ApiKey {
    match provider {
        VoiceProvider::OpenAi => ApiKey::OpenAi,
        VoiceProvider::Gemini => ApiKey::Gemini,
        VoiceProvider::ElevenLabs => ApiKey::ElevenLabs,
    }
}

/// The saved provider, else the first with a key, else `None`.
pub(crate) fn resolve_provider(
    settings: &VoiceSettings,
    has_key: impl Fn(VoiceProvider) -> bool,
) -> Option<VoiceProvider> {
    settings.provider.or_else(|| {
        [
            VoiceProvider::OpenAi,
            VoiceProvider::Gemini,
            VoiceProvider::ElevenLabs,
        ]
        .into_iter()
        .find(|provider| has_key(*provider))
    })
}

pub(crate) fn voice_tools() -> Vec<VoiceTool> {
    vec![
        VoiceTool {
            name: "list_machines".to_owned(),
            description: "List the user's machines, online state, OS, and running session counts."
                .to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {},
            }),
        },
        VoiceTool {
            name: "list_projects".to_owned(),
            description: "List the user's Beep projects, their groups, and which machines have them."
                .to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Optional filter matching project name, display name, or group name.",
                    },
                    "machine": {
                        "type": "string",
                        "description": "Optional machine name to filter by.",
                    },
                },
            }),
        },
        VoiceTool {
            name: "list_sessions".to_owned(),
            description: "List open coding-agent sessions and threads across machines, with status, open questions, and last reply."
                .to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "project": {
                        "type": "string",
                        "description": "Optional project or group name to filter sessions by.",
                    },
                    "machine": {
                        "type": "string",
                        "description": "Optional machine name to filter sessions by.",
                    },
                    "query": {
                        "type": "string",
                        "description": "Optional text matching session title, id, activity, or folder.",
                    },
                    "active_only": {
                        "type": "boolean",
                        "description": "When true, only return sessions currently working or asking a question.",
                    },
                },
            }),
        },
        VoiceTool {
            name: "read_session".to_owned(),
            description: "Read the recent messages, open question, and tool outcomes from a specific session."
                .to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "session": {
                        "type": "string",
                        "description": "Session id or part of its title.",
                    },
                    "machine": {
                        "type": "string",
                        "description": "Optional machine name when two sessions have similar titles.",
                    },
                    "last": {
                        "type": "integer",
                        "description": "How many recent entries to read, from 1 to 30 (default 10).",
                    },
                },
                "required": ["session"],
            }),
        },
        VoiceTool {
            name: "list_project_threads".to_owned(),
            description: "List open pull requests and issues for a project.".to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "project": {
                        "type": "string",
                        "description": "Project name, display name, or unique part of it.",
                    },
                    "kind": {
                        "type": "string",
                        "description": "What to return: all, prs, or issues (default all).",
                    },
                },
                "required": ["project"],
            }),
        },
        VoiceTool {
            name: "send_to_session".to_owned(),
            description: "Send a message or steer to an open coding-agent session.".to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "session": {
                        "type": "string",
                        "description": "Session id or part of its title.",
                    },
                    "message": {
                        "type": "string",
                        "description": "The message to send to the session.",
                    },
                    "machine": {
                        "type": "string",
                        "description": "Optional machine name when two sessions have similar titles.",
                    },
                },
                "required": ["session", "message"],
            }),
        },
        VoiceTool {
            name: "answer_session".to_owned(),
            description: "Answer an open question asked by a coding-agent session.".to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "session": {
                        "type": "string",
                        "description": "Session id or part of its title.",
                    },
                    "answer": {
                        "type": "string",
                        "description": "The user's answer to the session's question.",
                    },
                    "machine": {
                        "type": "string",
                        "description": "Optional machine name when two sessions have similar titles.",
                    },
                },
                "required": ["session", "answer"],
            }),
        },
    ]
}

#[cfg(test)]
#[path = "../tests/chat_voice.rs"]
mod tests;
