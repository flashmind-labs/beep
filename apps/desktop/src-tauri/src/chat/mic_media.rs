//! Pauses active media playback while voice dictation uses the microphone, and
//! resumes it once microphone capture ends and the audio output device leaves
//! call mode (such as Bluetooth HFP/SCO returning to stereo A2DP).

use async_trait::async_trait;
use beep_proto::watched;
use serde::Serialize;
use std::{collections::HashMap, sync::Arc, time::Duration};
use tauri::{AppHandle, Emitter as _, State, Window};
use tokio::{
    sync::{Mutex as AsyncMutex, watch},
    time::timeout,
};
use uuid::Uuid;

/// Stereo playback codecs (SBC, AAC, aptX, LDAC) run at 44.1 kHz or above,
/// whereas Bluetooth HFP/HSP/BLE voice call modes run at 8, 16, 24 or 32 kHz.
pub(crate) const NON_CALL_MIN_RATE: u32 = 44_100;
const NON_CALL_DEADLINE: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OutputKind {
    BuiltInSpeaker,
    HeadphonesOrExternal,
    Bluetooth,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OutputState {
    pub device_id: String,
    pub kind: OutputKind,
    pub sample_rate: u32,
    pub channels: u16,
    pub mic_input_active: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InputState {
    pub default_uid: String,
    pub default_name: String,
    pub built_in: bool,
    #[allow(dead_code)]
    pub sample_rate: u32,
    #[allow(dead_code)]
    pub channels: u16,
    #[allow(dead_code)]
    pub volume_percent: Option<u8>,
    #[allow(dead_code)]
    pub muted: Option<bool>,
    pub clamshell_closed: Option<bool>,
    pub devices: Vec<String>,
}

pub(crate) fn built_in_mic_closed_lid(input: &InputState) -> bool {
    input.built_in && input.clamshell_closed == Some(true)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum MicStatus {
    Available,
    NoDevice,
    LidClosed { has_external: bool },
}

impl MicStatus {
    pub(crate) fn from_input(input: Option<&InputState>) -> Self {
        let Some(inp) = input else {
            return Self::Available;
        };
        if inp.default_uid.is_empty() {
            return Self::NoDevice;
        }
        if built_in_mic_closed_lid(inp) {
            let has_external = inp.devices.iter().any(|name| name != &inp.default_name);
            return Self::LidClosed { has_external };
        }
        Self::Available
    }

    pub(crate) fn error_message(self) -> Option<&'static str> {
        match self {
            Self::Available => None,
            Self::NoDevice => Some("No microphone available."),
            Self::LidClosed { has_external: true } => Some("Built-in mic off (lid closed)."),
            Self::LidClosed {
                has_external: false,
            } => Some("No microphone available (lid closed)."),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResumeCheck {
    /// Output is back in non-call mode and ready for media playback.
    Ready,
    /// Microphone teardown or Bluetooth call-to-stereo profile switch is still in progress.
    WaitForNonCall,
    /// Headphones disconnected onto built-in speakers; leave playback paused.
    AbortDisconnected,
}

/// Evaluates whether `current` has returned from call mode relative to `baseline`.
pub(crate) fn check_output_ready(
    baseline: &OutputState,
    current: &OutputState,
    baseline_present: bool,
) -> ResumeCheck {
    if matches!(
        baseline.kind,
        OutputKind::Bluetooth | OutputKind::HeadphonesOrExternal
    ) && current.kind == OutputKind::BuiltInSpeaker
        && !baseline_present
    {
        return ResumeCheck::AbortDisconnected;
    }

    if !baseline.mic_input_active && current.mic_input_active {
        return ResumeCheck::WaitForNonCall;
    }

    if baseline.kind == OutputKind::Bluetooth
        && !baseline.device_id.is_empty()
        && current.device_id != baseline.device_id
        && baseline_present
    {
        return ResumeCheck::WaitForNonCall;
    }

    let min_rate = baseline.sample_rate.min(NON_CALL_MIN_RATE);
    if min_rate > 0 && current.sample_rate > 0 && current.sample_rate < min_rate {
        return ResumeCheck::WaitForNonCall;
    }

    if baseline.channels > 1 && current.channels > 0 && current.channels < baseline.channels {
        return ResumeCheck::WaitForNonCall;
    }

    ResumeCheck::Ready
}

/// Fallback decision if the OS never reports the original sample rate before the deadline.
pub(crate) fn should_resume_after_deadline(
    baseline: &OutputState,
    current: &OutputState,
    baseline_present: bool,
) -> bool {
    if check_output_ready(baseline, current, baseline_present) == ResumeCheck::AbortDisconnected {
        return false;
    }

    baseline.mic_input_active || !current.mic_input_active
}

#[async_trait]
pub(crate) trait OutputWatch: Send {
    /// Resolves with `true` when an audio device/route property changed, or `false` if closed.
    async fn changed(&mut self) -> bool;
}

#[async_trait]
pub(crate) trait MediaBackend: Send + Sync + 'static {
    type Paused: Send + 'static;

    async fn output_state(&self) -> Option<OutputState>;
    async fn input_state(&self) -> Option<InputState> {
        None
    }
    async fn device_present(&self, device_id: &str) -> bool;
    async fn pause_if_playing(&self) -> Option<Self::Paused>;
    async fn resume(&self, paused: Self::Paused);
    async fn watch_output(&self) -> Option<Box<dyn OutputWatch>>;

    fn non_call_deadline(&self) -> Duration {
        NON_CALL_DEADLINE
    }
}

async fn probe_ready<B: MediaBackend>(backend: &B, baseline: &OutputState) -> Option<bool> {
    let Some(state) = backend.output_state().await else {
        return Some(true);
    };
    let present = backend.device_present(&baseline.device_id).await;
    match check_output_ready(baseline, &state, present) {
        ResumeCheck::Ready => Some(true),
        ResumeCheck::AbortDisconnected => Some(false),
        ResumeCheck::WaitForNonCall => None,
    }
}

async fn wait_for_non_call<B: MediaBackend>(
    backend: &B,
    baseline: &OutputState,
    mut cancel: watch::Receiver<u64>,
    expected_gen: u64,
) -> Option<bool> {
    if watched::read(&cancel, |&cur| cur != expected_gen) {
        return None;
    }
    if let Some(decision) = probe_ready(backend, baseline).await {
        return Some(decision);
    }

    let Some(mut watcher) = backend.watch_output().await else {
        let current = backend.output_state().await?;
        let present = backend.device_present(&baseline.device_id).await;
        return Some(should_resume_after_deadline(baseline, &current, present));
    };

    // Re-read after subscribing so a transition between the initial check and
    // listener registration is never missed.
    if let Some(decision) = probe_ready(backend, baseline).await {
        return Some(decision);
    }

    let waited = timeout(backend.non_call_deadline(), async {
        loop {
            tokio::select! {
                _ = watched::wait_for(&mut cancel, |&cur| cur != expected_gen) => {
                    return Ok(None);
                }
                open = watcher.changed() => {
                    if !open {
                        return Err(());
                    }
                    if let Some(decision) = probe_ready(backend, baseline).await {
                        return Ok(Some(decision));
                    }
                }
            }
        }
    })
    .await;

    if watched::read(&cancel, |&cur| cur != expected_gen) {
        return None;
    }

    if let Ok(Ok(decision)) = waited {
        return decision;
    }

    let Some(current) = backend.output_state().await else {
        return Some(true);
    };
    let present = backend.device_present(&baseline.device_id).await;
    Some(should_resume_after_deadline(baseline, &current, present))
}

struct PausedSession<P> {
    baseline: OutputState,
    paused_system: Option<P>,
    paused_page: bool,
}

struct Inner<P> {
    leases: HashMap<Uuid, String>,
    active: Option<PausedSession<P>>,
    /// Counts enters and releases; a watcher of the last release stops
    /// waiting when it changes.
    generation_tx: watch::Sender<u64>,
}

impl<P> Inner<P> {
    fn bump(&self) -> u64 {
        self.generation_tx
            .send_modify(|generation| *generation = generation.wrapping_add(1));
        watched::read_sent(&self.generation_tx, |&generation| generation)
    }

    /// With the last lease gone and a session paused: counts the release and
    /// gives what the wait for the end of the call needs.
    fn release(&self) -> Option<(OutputState, watch::Receiver<u64>, u64)> {
        let baseline = self.active.as_ref()?.baseline.clone();
        let expected_gen = self.bump();
        Some((baseline, self.generation_tx.subscribe(), expected_gen))
    }
}

pub(crate) struct Coordinator<B: MediaBackend> {
    backend: B,
    inner: AsyncMutex<Inner<B::Paused>>,
}

impl<B: MediaBackend> Coordinator<B> {
    pub(crate) fn new(backend: B) -> Self {
        let (generation_tx, _) = watch::channel(0);
        Self {
            backend,
            inner: AsyncMutex::new(Inner {
                leases: HashMap::new(),
                active: None,
                generation_tx,
            }),
        }
    }

    pub(crate) async fn status(&self) -> MicStatus {
        let input = self.backend.input_state().await;
        MicStatus::from_input(input.as_ref())
    }

    pub(crate) async fn enter(
        &self,
        window: String,
        page_paused: bool,
    ) -> std::result::Result<Uuid, MicStatus> {
        let id = Uuid::new_v4();
        let mut inner = self.inner.lock().await;

        if inner.active.is_some() || (!inner.leases.is_empty() && !page_paused) {
            let status = self.status().await;
            if status != MicStatus::Available {
                return Err(status);
            }
            inner.bump();
            inner.leases.insert(id, window);
            if let Some(existing) = inner.active.as_mut() {
                existing.paused_page |= page_paused;
            }
            return Ok(id);
        }

        let (output, input) = tokio::join!(self.backend.output_state(), self.backend.input_state());
        let baseline = output.unwrap_or_else(unknown_output_state);
        log_mic_lease(&window, input.as_ref(), &baseline);
        let status = MicStatus::from_input(input.as_ref());
        if status != MicStatus::Available {
            return Err(status);
        }

        inner.bump();
        inner.leases.insert(id, window);
        let paused_system = self.backend.pause_if_playing().await;
        if paused_system.is_some() || page_paused {
            inner.active = Some(PausedSession {
                baseline,
                paused_system,
                paused_page: page_paused,
            });
        }
        Ok(id)
    }

    pub(crate) async fn leave(&self, id: Uuid) -> bool {
        self.release_where(|leases| leases.remove(&id).is_some())
            .await
    }

    pub(crate) async fn clear_window(&self, window: &str) {
        let _ = self
            .release_where(|leases| {
                let before = leases.len();
                leases.retain(|_, owner| owner != window);
                leases.len() != before
            })
            .await;
    }

    async fn release_where(&self, remove: impl FnOnce(&mut HashMap<Uuid, String>) -> bool) -> bool {
        let (baseline, cancel_rx, expected_gen) = {
            let mut inner = self.inner.lock().await;
            if !remove(&mut inner.leases) || !inner.leases.is_empty() {
                return false;
            }
            let Some(release) = inner.release() else {
                return false;
            };
            release
        };
        self.finish_when_ready(baseline, cancel_rx, expected_gen)
            .await
    }

    async fn finish_when_ready(
        &self,
        baseline: OutputState,
        cancel_rx: watch::Receiver<u64>,
        expected_gen: u64,
    ) -> bool {
        let Some(allow_resume) =
            wait_for_non_call(&self.backend, &baseline, cancel_rx, expected_gen).await
        else {
            return false;
        };

        let session = {
            let mut inner = self.inner.lock().await;
            if watched::read_sent(&inner.generation_tx, |&generation| {
                generation != expected_gen
            }) || !inner.leases.is_empty()
            {
                return false;
            }
            inner.active.take()
        };

        let Some(session) = session else {
            return false;
        };
        if !allow_resume {
            return false;
        }
        if let Some(paused) = session.paused_system {
            self.backend.resume(paused).await;
        }
        session.paused_page
    }
}

fn unknown_output_state() -> OutputState {
    OutputState {
        device_id: String::new(),
        kind: OutputKind::Unknown,
        sample_rate: 0,
        channels: 0,
        mic_input_active: false,
    }
}

fn log_mic_lease(window: &str, input: Option<&InputState>, output: &OutputState) {
    log::info!(
        "dictation mic lease window={window} input={:?} output={:?} ({:?})",
        input.map(|i| (
            &i.default_name,
            &i.default_uid,
            i.built_in,
            i.clamshell_closed
        )),
        output.device_id,
        output.kind,
    );
}

#[cfg(any(
    test,
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
pub(crate) fn parse_pactl_state(
    default_sink: &str,
    sinks_short: &str,
    source_outputs_short: &str,
) -> Option<(OutputState, Vec<String>)> {
    let target = default_sink.trim();
    let mut sinks = Vec::new();
    let mut matched: Option<(String, u32, u16)> = None;

    for line in sinks_short.lines() {
        let mut cols = line.split('\t');
        let _id = cols.next()?;
        let name = cols.next()?.trim();
        if name.is_empty() {
            continue;
        }
        let _driver = cols.next();
        let (mut rate, mut channels) = parse_sample_spec(cols.next().unwrap_or(""));
        if is_bluetooth_call_sink_name(name) {
            rate = if rate == 0 { 16_000 } else { rate.min(32_000) };
            channels = 1;
        }
        sinks.push(name.to_owned());
        if name == target || (target.is_empty() && matched.is_none()) {
            matched = Some((name.to_owned(), rate, channels));
        }
    }

    let (device_id, sample_rate, channels) = matched?;
    Some((
        OutputState {
            kind: classify_sink_name(&device_id),
            device_id,
            sample_rate,
            channels,
            mic_input_active: source_outputs_short.lines().any(|l| !l.trim().is_empty()),
        },
        sinks,
    ))
}

#[cfg(any(
    test,
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
pub(crate) fn pactl_device_present(baseline_id: &str, sinks: &[String]) -> bool {
    !baseline_id.is_empty()
        && (sinks.iter().any(|s| s == baseline_id)
            || bluetooth_card_prefix(baseline_id)
                .is_some_and(|p| sinks.iter().any(|s| bluetooth_card_prefix(s) == Some(p))))
}

#[cfg(any(
    test,
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
fn bluetooth_card_prefix(sink_name: &str) -> Option<&str> {
    let end = sink_name.strip_prefix("bluez_output.")?.find('.')?;
    Some(&sink_name[..("bluez_output.".len() + end)])
}

#[cfg(any(
    test,
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
fn parse_sample_spec(spec: &str) -> (u32, u16) {
    let (mut rate, mut channels) = (0u32, 0u16);
    for part in spec.split_whitespace() {
        if let Some(Ok(ch)) = part.strip_suffix("ch").map(str::parse) {
            channels = ch;
        } else if let Some(Ok(hz)) = part.strip_suffix("Hz").map(str::parse) {
            rate = hz;
        }
    }
    (rate, channels)
}

#[cfg(any(
    test,
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
fn is_bluetooth_call_sink_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [
        "headset-head-unit",
        "handsfree_head_unit",
        "hfp_hf",
        "hsp_hs",
    ]
    .iter()
    .any(|pat| lower.contains(pat))
}

#[cfg(any(
    test,
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
fn classify_sink_name(name: &str) -> OutputKind {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("bluez_") || lower.contains("bluetooth") {
        OutputKind::Bluetooth
    } else if lower.contains("usb") || lower.contains("headphone") || lower.contains("hdmi") {
        OutputKind::HeadphonesOrExternal
    } else if lower.starts_with("alsa_output.") {
        OutputKind::BuiltInSpeaker
    } else {
        OutputKind::Unknown
    }
}

#[cfg(any(
    test,
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
pub(crate) fn parse_pactl_input_state(default_source: &str, sources_short: &str) -> InputState {
    let target = default_source.trim();
    let (mut devices, mut matched, mut fallback) = (Vec::new(), None, None);

    for line in sources_short.lines() {
        let mut cols = line.split('\t');
        let (Some(_), Some(raw_name)) = (cols.next(), cols.next()) else {
            continue;
        };
        let name = raw_name.trim();
        if name.is_empty() || name.ends_with(".monitor") {
            continue;
        }
        let _ = cols.next();
        let (rate, channels) = parse_sample_spec(cols.next().unwrap_or(""));
        devices.push(name.to_owned());
        if fallback.is_none() {
            fallback = Some((name.to_owned(), rate, channels));
        }
        if name == target {
            matched = Some((name.to_owned(), rate, channels));
        }
    }

    let (default_uid, sample_rate, channels) = matched.or(fallback).unwrap_or_default();
    InputState {
        built_in: default_uid.starts_with("alsa_input."),
        default_name: default_uid.clone(),
        default_uid,
        sample_rate,
        channels,
        volume_percent: None,
        muted: None,
        clamshell_closed: None,
        devices,
    }
}

// ----- macOS playback detection policy -----

#[cfg(any(test, target_os = "macos"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MacAudioProc {
    pub object_id: u32,
    pub pid: i32,
    pub ppid: i32,
    pub bundle_id: String,
    pub running_output: bool,
    pub running_input: bool,
    pub has_audio_assertion: bool,
}

#[cfg(any(test, target_os = "macos"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MacPausedTarget {
    pub object_id: u32,
    pub pid: i32,
}

#[cfg(any(test, target_os = "macos"))]
pub(crate) fn mac_is_system_audio_daemon(bundle_id: &str) -> bool {
    matches!(
        bundle_id,
        "systemsoundserverd"
            | "com.apple.systemsoundserverd"
            | "com.apple.PowerChime"
            | "com.apple.CoreSpeech"
            | "com.apple.corespeechd_system"
            | "com.apple.assistantd"
            | "com.apple.SiriNCService"
            | "com.apple.SiriSetup.SiriSetupSettingsIntents"
            | "com.apple.universalaccessd"
            | "com.apple.accessibility.heard"
            | "com.apple.cloudpaird"
            | "com.apple.avconferenced"
            | "com.apple.TelephonyUtilities"
            | "com.apple.mediaremoted"
            | "com.apple.audiomxd"
            | "com.apple.controlcenter"
            | "com.apple.cmio.ContinuityCaptureAgent"
    )
}

#[cfg(any(test, target_os = "macos"))]
pub(crate) fn mac_is_chromium_helper(bundle_id: &str, ppid: i32) -> bool {
    if ppid <= 1 {
        return false;
    }
    let lower = bundle_id.to_ascii_lowercase();
    lower.ends_with(".helper") || lower.contains(".helper.")
}

#[cfg(any(test, target_os = "macos"))]
pub(crate) fn mac_is_playing_media(proc: &MacAudioProc, self_pid: i32) -> bool {
    if !proc.running_output || proc.running_input {
        return false;
    }
    if proc.pid <= 0 || proc.pid == self_pid || proc.ppid == self_pid {
        return false;
    }
    if mac_is_system_audio_daemon(&proc.bundle_id) {
        return false;
    }
    if mac_is_chromium_helper(&proc.bundle_id, proc.ppid) && !proc.has_audio_assertion {
        return false;
    }
    true
}

#[cfg(any(test, target_os = "macos"))]
pub(crate) fn mac_playing_targets(procs: &[MacAudioProc], self_pid: i32) -> Vec<MacPausedTarget> {
    procs
        .iter()
        .filter(|proc| mac_is_playing_media(proc, self_pid))
        .map(|proc| MacPausedTarget {
            object_id: proc.object_id,
            pid: proc.pid,
        })
        .collect()
}

#[cfg(any(test, target_os = "macos"))]
pub(crate) fn mac_should_resume_targets(
    paused: &[MacPausedTarget],
    current: &[MacAudioProc],
    self_pid: i32,
) -> bool {
    paused.iter().any(|target| {
        current
            .iter()
            .find(|proc| proc.object_id == target.object_id && proc.pid == target.pid)
            .is_some_and(|proc| !mac_is_playing_media(proc, self_pid))
    })
}

// ----- macOS backend -----

#[cfg(target_os = "macos")]
mod platform {
    use super::{
        InputState, MacAudioProc, MacPausedTarget, MediaBackend, OutputKind, OutputState,
        OutputWatch, mac_playing_targets, mac_should_resume_targets,
    };
    use async_trait::async_trait;
    use std::{
        ffi::{CStr, CString, c_char, c_void},
        ptr::NonNull,
        sync::Arc,
    };
    use tokio::sync::Notify;

    const INITIAL_PROC_CAP: usize = 128;

    #[repr(C)]
    struct BeepMacOutputState {
        uid: [c_char; 256],
        kind: u32,
        sample_rate: u32,
        channels: u16,
        mic_input_active: bool,
    }

    #[repr(C)]
    struct BeepMacInputState {
        uid: [c_char; 256],
        name: [c_char; 256],
        devices: [c_char; 1024],
        clamshell_closed: i8,
        built_in: bool,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct BeepMacAudioProc {
        object_id: u32,
        pid: i32,
        ppid: i32,
        bundle_id: [c_char; 256],
        running_output: bool,
        running_input: bool,
        has_audio_assertion: bool,
    }

    impl Default for BeepMacAudioProc {
        fn default() -> Self {
            Self {
                object_id: 0,
                pid: 0,
                ppid: 0,
                bundle_id: [0; 256],
                running_output: false,
                running_input: false,
                has_audio_assertion: false,
            }
        }
    }

    unsafe extern "C" {
        fn beep_macos_output_state(out: *mut BeepMacOutputState) -> bool;
        fn beep_macos_input_state(out: *mut BeepMacInputState) -> bool;
        fn beep_macos_device_present(uid: *const c_char) -> bool;
        fn beep_macos_audio_processes(
            out: *mut BeepMacAudioProc,
            cap: usize,
            out_len: *mut usize,
        ) -> bool;
        fn beep_macos_default_output_running() -> bool;
        fn beep_macos_send_media_command(play: bool) -> bool;
        fn beep_macos_watch_start(
            callback: extern "C" fn(*mut c_void),
            ctx: *mut c_void,
        ) -> *mut c_void;
        fn beep_macos_watch_stop(watcher: *mut c_void);
    }

    fn read_audio_processes() -> Option<Vec<MacAudioProc>> {
        let mut buf = vec![BeepMacAudioProc::default(); INITIAL_PROC_CAP];
        let mut total = 0usize;
        // SAFETY: `buf` has `buf.len()` writable `BeepMacAudioProc` entries and `total` is valid.
        if !unsafe { beep_macos_audio_processes(buf.as_mut_ptr(), buf.len(), &mut total) } {
            return None;
        }
        if total > buf.len() {
            buf.resize(total, BeepMacAudioProc::default());
            // SAFETY: `buf` was resized to `total` writable entries and `total` is valid.
            if !unsafe { beep_macos_audio_processes(buf.as_mut_ptr(), buf.len(), &mut total) } {
                return None;
            }
        }

        let count = total.min(buf.len());
        Some(
            buf[..count]
                .iter()
                .map(|raw| {
                    // SAFETY: `beep_macos_audio_processes` zero-initializes and NUL-terminates `bundle_id`.
                    let bundle_id = unsafe { CStr::from_ptr(raw.bundle_id.as_ptr()) }
                        .to_string_lossy()
                        .into_owned();
                    MacAudioProc {
                        object_id: raw.object_id,
                        pid: raw.pid,
                        ppid: raw.ppid,
                        bundle_id,
                        running_output: raw.running_output,
                        running_input: raw.running_input,
                        has_audio_assertion: raw.has_audio_assertion,
                    }
                })
                .collect(),
        )
    }

    fn current_pid() -> i32 {
        i32::try_from(std::process::id()).unwrap_or(0)
    }

    pub(crate) enum MacPaused {
        Targets(Vec<MacPausedTarget>),
        Fallback,
    }

    extern "C" fn notify_coreaudio_change(ctx: *mut c_void) {
        if ctx.is_null() {
            return;
        }
        // SAFETY: `ctx` points to an `Arc<Notify>` kept alive until `beep_macos_watch_stop`
        // drains the serial listener queue in `MacOutputWatch::drop`.
        let notify = unsafe { &*(ctx as *const Notify) };
        notify.notify_one();
    }

    struct MacOutputWatch {
        notify: Arc<Notify>,
        raw_ctx: *const Notify,
        handle: NonNull<c_void>,
    }

    // SAFETY: `handle` is only touched on drop via `beep_macos_watch_stop`, which is
    // thread-safe, and `notify` is `Send + Sync`.
    unsafe impl Send for MacOutputWatch {}

    impl Drop for MacOutputWatch {
        fn drop(&mut self) {
            let ptr = self.handle.as_ptr();
            // SAFETY: `ptr` was returned by `beep_macos_watch_start` and has not been stopped;
            // `beep_macos_watch_stop` drains its serial queue before returning, so `raw_ctx`
            // is never dereferenced again afterwards.
            unsafe {
                beep_macos_watch_stop(ptr);
                drop(Arc::from_raw(self.raw_ctx));
            }
        }
    }

    #[async_trait]
    impl OutputWatch for MacOutputWatch {
        async fn changed(&mut self) -> bool {
            self.notify.notified().await;
            true
        }
    }

    #[derive(Default)]
    pub(crate) struct SystemBackend;

    #[async_trait]
    impl MediaBackend for SystemBackend {
        type Paused = MacPaused;

        async fn output_state(&self) -> Option<OutputState> {
            tokio::task::spawn_blocking(|| {
                let mut raw = BeepMacOutputState {
                    uid: [0; 256],
                    kind: 3,
                    sample_rate: 0,
                    channels: 0,
                    mic_input_active: false,
                };
                // SAFETY: `raw` is a valid writable `BeepMacOutputState` on the stack.
                if !unsafe { beep_macos_output_state(&mut raw) } {
                    return None;
                }
                // SAFETY: `beep_macos_output_state` zero-initializes and NUL-terminates `uid`.
                let device_id = unsafe { CStr::from_ptr(raw.uid.as_ptr()) }
                    .to_string_lossy()
                    .into_owned();
                let kind = match raw.kind {
                    0 => OutputKind::BuiltInSpeaker,
                    1 => OutputKind::HeadphonesOrExternal,
                    2 => OutputKind::Bluetooth,
                    _ => OutputKind::Unknown,
                };
                Some(OutputState {
                    device_id,
                    kind,
                    sample_rate: raw.sample_rate,
                    channels: raw.channels,
                    mic_input_active: raw.mic_input_active,
                })
            })
            .await
            .ok()
            .flatten()
        }

        async fn input_state(&self) -> Option<InputState> {
            tokio::task::spawn_blocking(|| {
                let mut raw = BeepMacInputState {
                    uid: [0; 256],
                    name: [0; 256],
                    devices: [0; 1024],
                    clamshell_closed: -1,
                    built_in: false,
                };
                // SAFETY: `raw` is a valid writable `BeepMacInputState` on the stack.
                if !unsafe { beep_macos_input_state(&mut raw) } {
                    return None;
                }
                // SAFETY: `beep_macos_input_state` zero-initializes and NUL-terminates all char buffers.
                let default_uid = unsafe { CStr::from_ptr(raw.uid.as_ptr()) }
                    .to_string_lossy()
                    .into_owned();
                let default_name = unsafe { CStr::from_ptr(raw.name.as_ptr()) }
                    .to_string_lossy()
                    .into_owned();
                let devices = unsafe { CStr::from_ptr(raw.devices.as_ptr()) }
                    .to_string_lossy()
                    .lines()
                    .filter(|line| !line.is_empty())
                    .map(str::to_owned)
                    .collect();
                let clamshell_closed = match raw.clamshell_closed {
                    0 => Some(false),
                    1 => Some(true),
                    _ => None,
                };
                Some(InputState {
                    default_uid,
                    default_name,
                    built_in: raw.built_in,
                    sample_rate: 0,
                    channels: 0,
                    volume_percent: None,
                    muted: None,
                    clamshell_closed,
                    devices,
                })
            })
            .await
            .ok()
            .flatten()
        }

        async fn device_present(&self, device_id: &str) -> bool {
            let Ok(c_uid) = CString::new(device_id) else {
                return false;
            };
            tokio::task::spawn_blocking(move || {
                // SAFETY: `c_uid` is a valid NUL-terminated string for this call.
                unsafe { beep_macos_device_present(c_uid.as_ptr()) }
            })
            .await
            .unwrap_or(false)
        }

        async fn pause_if_playing(&self) -> Option<Self::Paused> {
            tokio::task::spawn_blocking(|| {
                let self_pid = current_pid();
                if let Some(procs) = read_audio_processes() {
                    let targets = mac_playing_targets(&procs, self_pid);
                    if targets.is_empty() {
                        return None;
                    }
                    // SAFETY: FFI call takes a plain bool and dispatches a MediaRemote command.
                    let sent = unsafe { beep_macos_send_media_command(false) };
                    return sent.then_some(MacPaused::Targets(targets));
                }

                // SAFETY: FFI calls take no pointers.
                let running = unsafe { beep_macos_default_output_running() };
                if !running {
                    return None;
                }
                let sent = unsafe { beep_macos_send_media_command(false) };
                sent.then_some(MacPaused::Fallback)
            })
            .await
            .ok()
            .flatten()
        }

        async fn resume(&self, paused: Self::Paused) {
            let _ = tokio::task::spawn_blocking(move || {
                let should_resume = match paused {
                    MacPaused::Targets(targets) => read_audio_processes().is_some_and(|procs| {
                        mac_should_resume_targets(&targets, &procs, current_pid())
                    }),
                    MacPaused::Fallback => true,
                };
                if should_resume {
                    // SAFETY: FFI call takes a plain bool and dispatches a MediaRemote command.
                    unsafe { beep_macos_send_media_command(true) };
                }
            })
            .await;
        }

        async fn watch_output(&self) -> Option<Box<dyn OutputWatch>> {
            tokio::task::spawn_blocking(|| {
                let notify = Arc::new(Notify::new());
                let raw_ctx = Arc::into_raw(Arc::clone(&notify));
                // SAFETY: `notify_coreaudio_change` only reads `raw_ctx` as `&Notify` until
                // `beep_macos_watch_stop` drains its queue.
                let ptr =
                    unsafe { beep_macos_watch_start(notify_coreaudio_change, raw_ctx as *mut _) };
                let Some(handle) = NonNull::new(ptr) else {
                    // SAFETY: `beep_macos_watch_start` failed and kept no reference to `raw_ctx`.
                    unsafe { drop(Arc::from_raw(raw_ctx)) };
                    return None;
                };
                Some(Box::new(MacOutputWatch {
                    notify,
                    raw_ctx,
                    handle,
                }) as Box<dyn OutputWatch>)
            })
            .await
            .ok()
            .flatten()
        }
    }
}

// ----- Linux / BSD backend (MPRIS over D-Bus + PipeWire/PulseAudio) -----

#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
mod platform {
    use super::{
        InputState, MediaBackend, OutputState, OutputWatch, pactl_device_present,
        parse_pactl_input_state, parse_pactl_state,
    };
    use async_trait::async_trait;
    use std::{process::Stdio, time::Duration};
    use tokio::{
        io::{AsyncBufReadExt as _, BufReader},
        process::{Child, ChildStdout, Command},
        time::timeout,
    };
    use zbus::OwnedVariant;

    const DBUS_CALL_TIMEOUT: Duration = Duration::from_millis(400);
    const PACTL_TIMEOUT: Duration = Duration::from_millis(600);
    const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2.";
    const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
    const MPRIS_PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";

    struct PactlWatch {
        _child: Child,
        lines: tokio::io::Lines<BufReader<ChildStdout>>,
    }

    #[async_trait]
    impl OutputWatch for PactlWatch {
        async fn changed(&mut self) -> bool {
            matches!(self.lines.next_line().await, Ok(Some(_)))
        }
    }

    #[derive(Default)]
    pub(crate) struct SystemBackend;

    async fn run_pactl(args: &[&str]) -> Option<String> {
        let output = timeout(
            PACTL_TIMEOUT,
            Command::new("pactl")
                .args(args)
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output(),
        )
        .await
        .ok()?
        .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }

    async fn read_pactl_snapshot() -> Option<(OutputState, Vec<String>)> {
        let (default_sink, sinks_short, source_outputs_short) = tokio::join!(
            run_pactl(&["get-default-sink"]),
            run_pactl(&["list", "sinks", "short"]),
            run_pactl(&["list", "source-outputs", "short"]),
        );
        parse_pactl_state(
            default_sink.as_deref()?,
            sinks_short.as_deref()?,
            source_outputs_short.as_deref().unwrap_or(""),
        )
    }

    async fn mpris_playback_status(conn: &zbus::Connection, bus_name: &str) -> Option<String> {
        let reply = timeout(
            DBUS_CALL_TIMEOUT,
            conn.call_method(
                Some(bus_name),
                MPRIS_PATH,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(MPRIS_PLAYER_IFACE, "PlaybackStatus"),
            ),
        )
        .await
        .ok()?
        .ok()?;
        let value: OwnedVariant = reply.body().deserialize().ok()?;
        <&str>::try_from(&value).ok().map(str::to_owned)
    }

    #[async_trait]
    impl MediaBackend for SystemBackend {
        type Paused = Vec<String>;

        async fn output_state(&self) -> Option<OutputState> {
            read_pactl_snapshot().await.map(|(state, _)| state)
        }

        async fn input_state(&self) -> Option<InputState> {
            let (default_source, sources_short) = tokio::join!(
                run_pactl(&["get-default-source"]),
                run_pactl(&["list", "sources", "short"]),
            );
            Some(parse_pactl_input_state(
                default_source.as_deref().unwrap_or(""),
                sources_short.as_deref()?,
            ))
        }

        async fn device_present(&self, device_id: &str) -> bool {
            let Some((_, sinks)) = read_pactl_snapshot().await else {
                return true;
            };
            pactl_device_present(device_id, &sinks)
        }

        async fn pause_if_playing(&self) -> Option<Self::Paused> {
            let conn = timeout(DBUS_CALL_TIMEOUT, zbus::Connection::session())
                .await
                .ok()?
                .ok()?;
            let reply = timeout(
                DBUS_CALL_TIMEOUT,
                conn.call_method(
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    Some("org.freedesktop.DBus"),
                    "ListNames",
                    &(),
                ),
            )
            .await
            .ok()?
            .ok()?;
            let names: Vec<String> = reply.body().deserialize().ok()?;
            let mut paused = Vec::new();

            for name in names
                .into_iter()
                .filter(|candidate| candidate.starts_with(MPRIS_PREFIX))
            {
                if mpris_playback_status(&conn, &name).await.as_deref() != Some("Playing") {
                    continue;
                }
                let ok = timeout(
                    DBUS_CALL_TIMEOUT,
                    conn.call_method(
                        Some(name.as_str()),
                        MPRIS_PATH,
                        Some(MPRIS_PLAYER_IFACE),
                        "Pause",
                        &(),
                    ),
                )
                .await
                .is_ok_and(|res| res.is_ok());
                if ok {
                    paused.push(name);
                }
            }

            (!paused.is_empty()).then_some(paused)
        }

        async fn resume(&self, paused: Self::Paused) {
            let Ok(Ok(conn)) = timeout(DBUS_CALL_TIMEOUT, zbus::Connection::session()).await else {
                return;
            };
            for name in paused {
                if mpris_playback_status(&conn, &name).await.as_deref() != Some("Paused") {
                    continue;
                }
                let _ = timeout(
                    DBUS_CALL_TIMEOUT,
                    conn.call_method(
                        Some(name.as_str()),
                        MPRIS_PATH,
                        Some(MPRIS_PLAYER_IFACE),
                        "Play",
                        &(),
                    ),
                )
                .await;
            }
        }

        async fn watch_output(&self) -> Option<Box<dyn OutputWatch>> {
            let mut child = Command::new("pactl")
                .arg("subscribe")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .ok()?;
            let stdout = child.stdout.take()?;
            Some(Box::new(PactlWatch {
                _child: child,
                lines: BufReader::new(stdout).lines(),
            }))
        }
    }
}

// ----- Windows backend (GSMTC + MMDeviceEnumerator) -----

#[cfg(target_os = "windows")]
mod platform {
    use super::{InputState, MediaBackend, OutputKind, OutputState, OutputWatch};
    use async_trait::async_trait;
    use std::sync::Arc;
    use tokio::sync::Notify;
    use windows::{
        Media::Control::{
            GlobalSystemMediaTransportControlsSessionManager,
            GlobalSystemMediaTransportControlsSessionPlaybackStatus,
        },
        Win32::{
            Foundation::PROPERTYKEY,
            Media::Audio::{
                AudioSessionStateActive, DEVICE_STATE, DEVICE_STATE_ACTIVE, EDataFlow, ERole,
                IAudioClient, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
                IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator, eCapture,
                eMultimedia, eRender,
            },
            System::Com::{
                CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
                STGM_READ, StructuredStorage::PropVariantClear,
            },
            System::Variant::VT_LPWSTR,
        },
        core::{GUID, HSTRING, PCWSTR},
    };
    use windows_core::implement;

    const DEVPKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };

    #[implement(IMMNotificationClient)]
    struct EndpointListener {
        notify: Arc<Notify>,
    }

    impl IMMNotificationClient_Impl for EndpointListener_Impl {
        fn OnDeviceStateChanged(
            &self,
            _pwstrdeviceid: &PCWSTR,
            _dwnewstate: DEVICE_STATE,
        ) -> windows::core::Result<()> {
            self.notify.notify_one();
            Ok(())
        }

        fn OnDeviceAdded(&self, _pwstrdeviceid: &PCWSTR) -> windows::core::Result<()> {
            self.notify.notify_one();
            Ok(())
        }

        fn OnDeviceRemoved(&self, _pwstrdeviceid: &PCWSTR) -> windows::core::Result<()> {
            self.notify.notify_one();
            Ok(())
        }

        fn OnDefaultDeviceChanged(
            &self,
            _flow: EDataFlow,
            _role: ERole,
            _pwstrdefaultdeviceid: &PCWSTR,
        ) -> windows::core::Result<()> {
            self.notify.notify_one();
            Ok(())
        }

        fn OnPropertyValueChanged(
            &self,
            _pwstrdeviceid: &PCWSTR,
            _key: &PROPERTYKEY,
        ) -> windows::core::Result<()> {
            self.notify.notify_one();
            Ok(())
        }
    }

    struct WinOutputWatch {
        enumerator: IMMDeviceEnumerator,
        client: IMMNotificationClient,
        notify: Arc<Notify>,
    }

    // SAFETY: `MMDeviceEnumerator` is registered in the multithreaded apartment (`COINIT_MULTITHREADED`),
    // so unregistering the callback on drop from another worker thread is supported by COM.
    unsafe impl Send for WinOutputWatch {}

    impl Drop for WinOutputWatch {
        fn drop(&mut self) {
            // SAFETY: `client` was registered on `enumerator` in `watch_output`.
            unsafe {
                let _ = self
                    .enumerator
                    .UnregisterEndpointNotificationCallback(&self.client);
            }
        }
    }

    #[async_trait]
    impl OutputWatch for WinOutputWatch {
        async fn changed(&mut self) -> bool {
            self.notify.notified().await;
            true
        }
    }

    #[derive(Default)]
    pub(crate) struct SystemBackend;

    fn init_mta() {
        // SAFETY: safe to call per thread; returns `S_FALSE` or `RPC_E_CHANGED_MODE` if already initialized.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
    }

    fn device_id_string(device: &IMMDevice) -> Option<String> {
        // SAFETY: `GetId` allocates a CoTaskMem wide string that we copy and free immediately.
        unsafe {
            let raw = device.GetId().ok()?;
            let text = raw.to_string().ok();
            CoTaskMemFree(Some(raw.0 as *const _));
            text
        }
    }

    fn classify_windows_device(device: &IMMDevice) -> OutputKind {
        // SAFETY: reading `DEVPKEY_DEVICE_FRIENDLY_NAME` from the read-only property store
        // and freeing the returned `PROPVARIANT` via `PropVariantClear`.
        let friendly = unsafe {
            device
                .OpenPropertyStore(STGM_READ)
                .ok()
                .and_then(|store| store.GetValue(&DEVPKEY_DEVICE_FRIENDLY_NAME).ok())
                .map(|mut prop| {
                    let text = if prop.Anonymous.Anonymous.vt == VT_LPWSTR {
                        prop.Anonymous
                            .Anonymous
                            .Anonymous
                            .pwszVal
                            .to_string()
                            .unwrap_or_default()
                            .to_ascii_lowercase()
                    } else {
                        String::new()
                    };
                    let _ = PropVariantClear(&mut prop);
                    text
                })
                .unwrap_or_default()
        };
        if friendly.contains("bluetooth")
            || friendly.contains("hands-free")
            || friendly.contains("airpods")
        {
            OutputKind::Bluetooth
        } else if friendly.contains("headphone") || friendly.contains("headset") {
            OutputKind::HeadphonesOrExternal
        } else if friendly.contains("speaker") {
            OutputKind::BuiltInSpeaker
        } else {
            OutputKind::Unknown
        }
    }

    fn any_capture_session_active(enumerator: &IMMDeviceEnumerator) -> bool {
        // SAFETY: COM calls on an initialized MTA thread with owned interface pointers.
        unsafe {
            let Ok(capture) = enumerator.GetDefaultAudioEndpoint(eCapture, eMultimedia) else {
                return false;
            };
            let Ok(manager) = capture.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                return false;
            };
            let Ok(sessions) = manager.GetSessionEnumerator() else {
                return false;
            };
            let count = sessions.GetCount().unwrap_or(0);
            for idx in 0..count {
                if let Ok(session) = sessions.GetSession(idx)
                    && session.GetState() == Ok(AudioSessionStateActive)
                {
                    return true;
                }
            }
            false
        }
    }

    #[async_trait]
    impl MediaBackend for SystemBackend {
        type Paused = Vec<String>;

        async fn output_state(&self) -> Option<OutputState> {
            tokio::task::spawn_blocking(|| {
                init_mta();
                // SAFETY: COM calls on an initialized MTA thread; `GetMixFormat` buffer freed via `CoTaskMemFree`.
                unsafe {
                    let enumerator: IMMDeviceEnumerator =
                        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
                    let render = enumerator
                        .GetDefaultAudioEndpoint(eRender, eMultimedia)
                        .ok()?;
                    let device_id = device_id_string(&render)?;
                    let kind = classify_windows_device(&render);
                    let mut sample_rate = 0u32;
                    let mut channels = 0u16;
                    if let Ok(client) = render.Activate::<IAudioClient>(CLSCTX_ALL, None)
                        && let Ok(fmt) = client.GetMixFormat()
                        && !fmt.is_null()
                    {
                        sample_rate = (*fmt).nSamplesPerSec;
                        channels = (*fmt).nChannels;
                        CoTaskMemFree(Some(fmt as *const _));
                    }
                    let mic_input_active = any_capture_session_active(&enumerator);
                    Some(OutputState {
                        device_id,
                        kind,
                        sample_rate,
                        channels,
                        mic_input_active,
                    })
                }
            })
            .await
            .ok()
            .flatten()
        }

        async fn input_state(&self) -> Option<InputState> {
            tokio::task::spawn_blocking(|| {
                init_mta();
                // SAFETY: COM calls on an initialized MTA thread; `GetMixFormat` buffer freed via `CoTaskMemFree`.
                unsafe {
                    let enumerator: IMMDeviceEnumerator =
                        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
                    let default_uid = enumerator
                        .GetDefaultAudioEndpoint(eCapture, eMultimedia)
                        .ok()
                        .and_then(|capture| device_id_string(&capture))
                        .unwrap_or_default();
                    Some(InputState {
                        default_name: default_uid.clone(),
                        default_uid,
                        built_in: false,
                        sample_rate: 0,
                        channels: 0,
                        volume_percent: None,
                        muted: None,
                        clamshell_closed: None,
                        devices: Vec::new(),
                    })
                }
            })
            .await
            .ok()
            .flatten()
        }

        async fn device_present(&self, device_id: &str) -> bool {
            let id = HSTRING::from(device_id);
            tokio::task::spawn_blocking(move || {
                init_mta();
                // SAFETY: COM query for `id` on an initialized MTA thread.
                unsafe {
                    let Ok(enumerator) = CoCreateInstance::<_, IMMDeviceEnumerator>(
                        &MMDeviceEnumerator,
                        None,
                        CLSCTX_ALL,
                    ) else {
                        return false;
                    };
                    let Ok(dev) = enumerator.GetDevice(&id) else {
                        return false;
                    };
                    dev.GetState() == Ok(DEVICE_STATE_ACTIVE)
                }
            })
            .await
            .unwrap_or(false)
        }

        async fn pause_if_playing(&self) -> Option<Self::Paused> {
            tokio::task::spawn_blocking(|| {
                init_mta();
                let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                    .ok()?
                    .join()
                    .ok()?;
                let sessions = manager.GetSessions().ok()?;
                let mut paused = Vec::new();
                for session in sessions {
                    let status = session
                        .GetPlaybackInfo()
                        .ok()
                        .and_then(|info| info.PlaybackStatus().ok());
                    if status
                        != Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
                    {
                        continue;
                    }
                    let Ok(app_id) = session.SourceAppUserModelId() else {
                        continue;
                    };
                    let ok = session
                        .TryPauseAsync()
                        .ok()
                        .and_then(|op| op.join().ok())
                        .unwrap_or(false);
                    if ok {
                        paused.push(app_id.to_string_lossy());
                    }
                }
                (!paused.is_empty()).then_some(paused)
            })
            .await
            .ok()
            .flatten()
        }

        async fn resume(&self, paused: Self::Paused) {
            let _ = tokio::task::spawn_blocking(move || {
                init_mta();
                let Ok(manager) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                    .and_then(|op| op.join())
                else {
                    return;
                };
                let Ok(sessions) = manager.GetSessions() else {
                    return;
                };
                for session in sessions {
                    let Ok(app_id) = session.SourceAppUserModelId() else {
                        continue;
                    };
                    if !paused
                        .iter()
                        .any(|saved| saved == &app_id.to_string_lossy())
                    {
                        continue;
                    }
                    let status = session
                        .GetPlaybackInfo()
                        .ok()
                        .and_then(|info| info.PlaybackStatus().ok());
                    if status
                        == Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused)
                    {
                        let _ = session.TryPlayAsync().and_then(|op| op.join());
                    }
                }
            })
            .await;
        }

        async fn watch_output(&self) -> Option<Box<dyn OutputWatch>> {
            tokio::task::spawn_blocking(|| {
                init_mta();
                let notify = Arc::new(Notify::new());
                // SAFETY: COM object creation and callback registration on an MTA thread.
                unsafe {
                    let enumerator: IMMDeviceEnumerator =
                        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
                    let client: IMMNotificationClient = EndpointListener {
                        notify: Arc::clone(&notify),
                    }
                    .into();
                    enumerator
                        .RegisterEndpointNotificationCallback(&client)
                        .ok()?;
                    Some(Box::new(WinOutputWatch {
                        enumerator,
                        client,
                        notify,
                    }) as Box<dyn OutputWatch>)
                }
            })
            .await
            .ok()
            .flatten()
        }
    }
}

/// The media coordinator of the app, across open desktop windows.
pub(crate) type SystemMic = Arc<Coordinator<platform::SystemBackend>>;

/// The coordinator over this computer's media.
pub(crate) fn system() -> SystemMic {
    Arc::new(Coordinator::new(platform::SystemBackend))
}

/// Pushes microphone availability changes from the OS audio/clamshell watcher to open windows.
pub(crate) struct MicStatusWatch(tauri::async_runtime::JoinHandle<()>);

impl Drop for MicStatusWatch {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(crate) fn watch_status(coord: &SystemMic, app: AppHandle) -> MicStatusWatch {
    let coord = Arc::clone(coord);
    MicStatusWatch(tauri::async_runtime::spawn(async move {
        let Some(mut watcher) = coord.backend.watch_output().await else {
            return;
        };
        let mut last = coord.status().await;
        let _ = app.emit("dictation-mic-status", last);

        while watcher.changed().await {
            let next = coord.status().await;
            if next != last {
                last = next;
                let _ = app.emit("dictation-mic-status", next);
            }
        }
    }))
}

/// Releases any active microphone leases owned by a destroyed window.
pub(crate) fn clear_window(coord: &SystemMic, window: &str) {
    let coord = Arc::clone(coord);
    let owner = window.to_owned();
    tauri::async_runtime::spawn(async move {
        coord.clear_window(&owner).await;
    });
}

#[tauri::command]
pub(crate) async fn dictation_mic_status(
    mic_media: State<'_, SystemMic>,
) -> std::result::Result<MicStatus, String> {
    Ok(mic_media.status().await)
}

#[tauri::command]
pub(crate) async fn dictation_mic_enter(
    window: Window,
    mic_media: State<'_, SystemMic>,
    page_paused: bool,
) -> std::result::Result<Uuid, String> {
    mic_media
        .enter(window.label().to_owned(), page_paused)
        .await
        .map_err(|status| {
            status
                .error_message()
                .unwrap_or("No microphone available.")
                .to_owned()
        })
}

#[tauri::command]
pub(crate) async fn dictation_mic_leave(
    mic_media: State<'_, SystemMic>,
    id: Uuid,
) -> std::result::Result<bool, String> {
    Ok(mic_media.leave(id).await)
}

#[cfg(test)]
#[path = "../tests/chat_mic_media.rs"]
mod tests;
