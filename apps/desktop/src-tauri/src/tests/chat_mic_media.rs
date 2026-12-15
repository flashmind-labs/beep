use super::*;
use std::sync::{
    Mutex,
    atomic::{AtomicUsize, Ordering},
};
use tokio::sync::Notify;

struct FakeWatch {
    notify: Arc<Notify>,
}

#[async_trait]
impl OutputWatch for FakeWatch {
    async fn changed(&mut self) -> bool {
        self.notify.notified().await;
        true
    }
}

struct FakeState {
    output: Option<OutputState>,
    input: Option<InputState>,
    present: bool,
    playing_player: Option<String>,
    resumed: Vec<String>,
}

struct FakeBackend {
    state: Arc<Mutex<FakeState>>,
    notify: Arc<Notify>,
    pause_calls: AtomicUsize,
    deadline: Duration,
}

impl FakeBackend {
    fn new(output: OutputState, playing_player: Option<&str>, deadline: Duration) -> Self {
        Self {
            state: Arc::new(Mutex::new(FakeState {
                output: Some(output),
                input: None,
                present: true,
                playing_player: playing_player.map(str::to_owned),
                resumed: Vec::new(),
            })),
            notify: Arc::new(Notify::new()),
            pause_calls: AtomicUsize::new(0),
            deadline,
        }
    }

    fn set_output(&self, output: OutputState, present: bool) {
        {
            let mut guard = self.state.lock().unwrap();
            guard.output = Some(output);
            guard.present = present;
        }
        self.notify.notify_waiters();
    }

    fn set_input(&self, input: Option<InputState>) {
        {
            let mut guard = self.state.lock().unwrap();
            guard.input = input;
        }
        self.notify.notify_waiters();
    }

    fn resumed(&self) -> Vec<String> {
        self.state.lock().unwrap().resumed.clone()
    }
}

#[async_trait]
impl MediaBackend for Arc<FakeBackend> {
    type Paused = String;

    async fn output_state(&self) -> Option<OutputState> {
        self.state.lock().unwrap().output.clone()
    }

    async fn input_state(&self) -> Option<InputState> {
        self.state.lock().unwrap().input.clone()
    }

    async fn device_present(&self, _device_id: &str) -> bool {
        self.state.lock().unwrap().present
    }

    async fn pause_if_playing(&self) -> Option<Self::Paused> {
        self.pause_calls.fetch_add(1, Ordering::SeqCst);
        self.state.lock().unwrap().playing_player.take()
    }

    async fn resume(&self, paused: Self::Paused) {
        let mut guard = self.state.lock().unwrap();
        guard.playing_player = Some(paused.clone());
        guard.resumed.push(paused);
    }

    async fn watch_output(&self) -> Option<Box<dyn OutputWatch>> {
        Some(Box::new(FakeWatch {
            notify: Arc::clone(&self.notify),
        }))
    }

    fn non_call_deadline(&self) -> Duration {
        self.deadline
    }
}

fn bt_stereo(rate: u32) -> OutputState {
    OutputState {
        device_id: "bt-headphones".into(),
        kind: OutputKind::Bluetooth,
        sample_rate: rate,
        channels: 2,
        mic_input_active: false,
    }
}

fn bt_call(rate: u32, mic_input_active: bool) -> OutputState {
    OutputState {
        device_id: "bt-headphones".into(),
        kind: OutputKind::Bluetooth,
        sample_rate: rate,
        channels: 1,
        mic_input_active,
    }
}

#[tokio::test]
async fn pauses_music_on_mic_enter_and_waits_for_bluetooth_to_leave_call_mode() {
    let backend = Arc::new(FakeBackend::new(
        bt_stereo(48_000),
        Some("spotify"),
        Duration::from_secs(2),
    ));
    let coord = Arc::new(Coordinator::new(Arc::clone(&backend)));

    let lease = coord.enter("center".into(), true).await.unwrap();
    assert_eq!(backend.pause_calls.load(Ordering::SeqCst), 1);

    // Microphone opens and headphones drop into 24 kHz mono call mode.
    backend.set_output(bt_call(24_000, true), true);

    let leaving = {
        let coord = Arc::clone(&coord);
        tokio::spawn(async move { coord.leave(lease).await })
    };
    tokio::task::yield_now().await;
    assert!(
        backend.resumed().is_empty(),
        "must not resume while mic input and call-mode sample rate are still active"
    );

    // Mic closes first, but headphones are still in 24 kHz mono call mode.
    backend.set_output(bt_call(24_000, false), true);
    tokio::task::yield_now().await;
    assert!(
        backend.resumed().is_empty(),
        "must wait until output switches back from mono call mode to stereo"
    );

    // Headphones renegotiate stereo A2DP (44.1 kHz is valid stereo even when baseline was 48 kHz).
    backend.set_output(bt_stereo(44_100), true);
    let resume_page = leaving.await.unwrap();
    assert!(resume_page);
    assert_eq!(backend.resumed(), vec!["spotify"]);
}

#[tokio::test]
async fn silent_session_never_starts_playback_on_leave() {
    let backend = Arc::new(FakeBackend::new(
        bt_stereo(48_000),
        None,
        Duration::from_secs(1),
    ));
    let coord = Coordinator::new(Arc::clone(&backend));

    let lease = coord.enter("center".into(), false).await.unwrap();
    let resume_page = coord.leave(lease).await;
    assert!(!resume_page);
    assert!(backend.resumed().is_empty());
}

#[tokio::test]
async fn back_to_back_dictations_keep_music_paused_until_last_one_leaves_call_mode() {
    let backend = Arc::new(FakeBackend::new(
        bt_stereo(48_000),
        Some("music-app"),
        Duration::from_secs(2),
    ));
    let coord = Arc::new(Coordinator::new(Arc::clone(&backend)));

    let first = coord.enter("center".into(), false).await.unwrap();
    backend.set_output(bt_call(16_000, false), true);

    let first_leave = {
        let coord = Arc::clone(&coord);
        tokio::spawn(async move { coord.leave(first).await })
    };
    tokio::task::yield_now().await;

    // User holds push-to-talk again before Bluetooth returned to stereo.
    let second = coord.enter("center".into(), true).await.unwrap();
    assert!(!first_leave.await.unwrap());
    assert!(backend.resumed().is_empty());
    assert_eq!(
        backend.pause_calls.load(Ordering::SeqCst),
        1,
        "keeps the original paused player and pre-call baseline instead of re-querying in call mode"
    );

    let second_leave = {
        let coord = Arc::clone(&coord);
        tokio::spawn(async move { coord.leave(second).await })
    };
    tokio::task::yield_now().await;
    assert!(backend.resumed().is_empty());

    backend.set_output(bt_stereo(48_000), true);
    assert!(second_leave.await.unwrap());
    assert_eq!(backend.resumed(), vec!["music-app"]);
}

#[tokio::test]
async fn disconnecting_headphones_onto_speakers_leaves_music_paused() {
    let backend = Arc::new(FakeBackend::new(
        bt_stereo(48_000),
        Some("spotify"),
        Duration::from_secs(1),
    ));
    let coord = Coordinator::new(Arc::clone(&backend));

    let lease = coord.enter("center".into(), true).await.unwrap();
    backend.set_output(
        OutputState {
            device_id: "built-in-speakers".into(),
            kind: OutputKind::BuiltInSpeaker,
            sample_rate: 48_000,
            channels: 2,
            mic_input_active: false,
        },
        false,
    );

    let resume_page = coord.leave(lease).await;
    assert!(!resume_page);
    assert!(backend.resumed().is_empty());
}

#[tokio::test]
async fn deadline_keeps_music_paused_during_external_call_but_resumes_when_mic_is_idle() {
    let in_call_backend = Arc::new(FakeBackend::new(
        bt_stereo(48_000),
        Some("spotify"),
        Duration::from_millis(30),
    ));
    let in_call_coord = Coordinator::new(Arc::clone(&in_call_backend));
    let lease = in_call_coord.enter("center".into(), true).await.unwrap();
    // Another app (e.g. voice call) keeps the microphone open past the deadline.
    in_call_backend.set_output(bt_call(16_000, true), true);
    assert!(!in_call_coord.leave(lease).await);
    assert!(in_call_backend.resumed().is_empty());

    let unusual_rate_backend = Arc::new(FakeBackend::new(
        bt_stereo(48_000),
        Some("spotify"),
        Duration::from_millis(30),
    ));
    let unusual_coord = Coordinator::new(Arc::clone(&unusual_rate_backend));
    let lease2 = unusual_coord.enter("center".into(), true).await.unwrap();
    // Microphone is closed and headphones are still connected, even if sample rate stayed low.
    unusual_rate_backend.set_output(bt_call(32_000, false), true);
    assert!(unusual_coord.leave(lease2).await);
    assert_eq!(unusual_rate_backend.resumed(), vec!["spotify"]);
}

#[test]
fn parses_pactl_bluetooth_profile_switches_and_disconnects() {
    let a2dp_sinks = "51\talsa_output.pci-0000_00_1f.3.analog-stereo\tPipeWire\ts32le 2ch 48000Hz\tSUSPENDED\n\
                      64\tbluez_output.AA_BB_CC_DD_EE_FF.a2dp-sink\tPipeWire\ts32le 2ch 48000Hz\tRUNNING\n";
    let (baseline, baseline_sinks) =
        parse_pactl_state("bluez_output.AA_BB_CC_DD_EE_FF.a2dp-sink\n", a2dp_sinks, "")
            .expect("parses A2DP sink");
    assert_eq!(baseline.kind, OutputKind::Bluetooth);
    assert_eq!(baseline.sample_rate, 48_000);
    assert_eq!(baseline.channels, 2);
    assert!(!baseline.mic_input_active);
    assert!(pactl_device_present(&baseline.device_id, &baseline_sinks));

    let hfp_sinks = "51\talsa_output.pci-0000_00_1f.3.analog-stereo\tPipeWire\ts32le 2ch 48000Hz\tSUSPENDED\n\
                     79\tbluez_output.AA_BB_CC_DD_EE_FF.headset-head-unit\tPipeWire\ts16le 1ch 16000Hz\tRUNNING\n";
    let (hfp_state, hfp_list) = parse_pactl_state(
        "bluez_output.AA_BB_CC_DD_EE_FF.headset-head-unit\n",
        hfp_sinks,
        "",
    )
    .expect("parses HFP sink");
    assert!(
        pactl_device_present(&baseline.device_id, &hfp_list),
        "same Bluetooth card in HFP profile still counts as connected"
    );
    assert_eq!(
        check_output_ready(&baseline, &hfp_state, true),
        ResumeCheck::WaitForNonCall
    );

    let (back_to_a2dp, _) =
        parse_pactl_state("bluez_output.AA_BB_CC_DD_EE_FF.a2dp-sink\n", a2dp_sinks, "").unwrap();
    assert_eq!(
        check_output_ready(&baseline, &back_to_a2dp, true),
        ResumeCheck::Ready
    );

    let unplugged_sinks =
        "51\talsa_output.pci-0000_00_1f.3.analog-stereo\tPipeWire\ts32le 2ch 48000Hz\tIDLE\n";
    let (speaker_state, speaker_list) = parse_pactl_state(
        "alsa_output.pci-0000_00_1f.3.analog-stereo\n",
        unplugged_sinks,
        "",
    )
    .unwrap();
    let present = pactl_device_present(&baseline.device_id, &speaker_list);
    assert!(!present);
    assert_eq!(
        check_output_ready(&baseline, &speaker_state, present),
        ResumeCheck::AbortDisconnected
    );
}

#[test]
fn parses_pactl_inputs_and_flags_closed_lid_builtin_mic() {
    let sources = "51\talsa_output.pci-0000_00_1f.3.analog-stereo.monitor\tPipeWire\ts32le 2ch 48000Hz\tIDLE\n\
                   52\talsa_input.pci-0000_00_1f.3.analog-stereo\tPipeWire\ts32le 2ch 48000Hz\tSUSPENDED\n\
                   60\talsa_input.usb-Display_Audio-00.mono-fallback\tPipeWire\ts16le 1ch 48000Hz\tSUSPENDED\n";
    let parsed =
        parse_pactl_input_state("alsa_input.usb-Display_Audio-00.mono-fallback\n", sources);
    assert_eq!(
        parsed.default_uid,
        "alsa_input.usb-Display_Audio-00.mono-fallback"
    );
    assert_eq!(parsed.sample_rate, 48_000);
    assert_eq!(parsed.channels, 1);
    assert_eq!(
        parsed.devices,
        vec![
            "alsa_input.pci-0000_00_1f.3.analog-stereo",
            "alsa_input.usb-Display_Audio-00.mono-fallback",
        ]
    );

    let empty = parse_pactl_input_state(
        "",
        "51\talsa_output.pci.monitor\tPipeWire\ts32le 2ch 48000Hz\tIDLE\n",
    );
    assert!(empty.default_uid.is_empty());
    assert!(empty.devices.is_empty());

    // When PulseAudio/PipeWire sets `default_source` to a sink `.monitor` on a mic-less host,
    // we must still report `NoDevice` rather than treating the output monitor as a microphone.
    let monitor_default = parse_pactl_input_state(
        "alsa_output.pci.monitor\n",
        "51\talsa_output.pci.monitor\tPipeWire\ts32le 2ch 48000Hz\tIDLE\n",
    );
    assert!(monitor_default.default_uid.is_empty());
    assert!(monitor_default.devices.is_empty());
    assert_eq!(
        MicStatus::from_input(Some(&monitor_default)),
        MicStatus::NoDevice
    );

    // Conversely, when `default_source` is `@DEFAULT_SOURCE@`, a `.monitor`, or a stale unplugged
    // source while a real non-monitor input exists, fall back to the first real input so dictation
    // is not falsely blocked.
    for symbolic_or_stale in [
        "@DEFAULT_SOURCE@\n",
        "alsa_output.pci-0000_00_1f.3.analog-stereo.monitor\n",
        "alsa_input.unplugged-usb-mic\n",
    ] {
        let fallback = parse_pactl_input_state(symbolic_or_stale, sources);
        assert_eq!(
            fallback.default_uid,
            "alsa_input.pci-0000_00_1f.3.analog-stereo"
        );
        assert_eq!(MicStatus::from_input(Some(&fallback)), MicStatus::Available);
    }

    let mut mac_builtin = InputState {
        default_uid: "BuiltInMicrophoneDevice".into(),
        default_name: "Built-in Microphone".into(),
        built_in: true,
        sample_rate: 48_000,
        channels: 1,
        volume_percent: Some(35),
        muted: Some(false),
        clamshell_closed: Some(true),
        devices: vec![
            "External Display Microphone".into(),
            "Built-in Microphone".into(),
        ],
    };
    assert!(built_in_mic_closed_lid(&mac_builtin));
    assert_eq!(
        MicStatus::from_input(Some(&mac_builtin)),
        MicStatus::LidClosed { has_external: true }
    );
    mac_builtin.devices = vec!["Built-in Microphone".into()];
    assert_eq!(
        MicStatus::from_input(Some(&mac_builtin)),
        MicStatus::LidClosed {
            has_external: false
        }
    );
    mac_builtin.clamshell_closed = Some(false);
    assert!(!built_in_mic_closed_lid(&mac_builtin));
    assert_eq!(
        MicStatus::from_input(Some(&mac_builtin)),
        MicStatus::Available
    );
    mac_builtin.clamshell_closed = Some(true);
    mac_builtin.built_in = false;
    assert!(!built_in_mic_closed_lid(&mac_builtin));
    assert_eq!(
        MicStatus::from_input(Some(&mac_builtin)),
        MicStatus::Available
    );
    assert_eq!(MicStatus::from_input(Some(&empty)), MicStatus::NoDevice);
}

#[tokio::test]
async fn unavailable_microphone_refuses_lease_without_pausing_music() {
    let backend = Arc::new(FakeBackend::new(
        bt_stereo(48_000),
        Some("spotify"),
        Duration::from_secs(1),
    ));
    backend.set_input(Some(InputState {
        default_uid: String::new(),
        default_name: String::new(),
        built_in: false,
        sample_rate: 0,
        channels: 0,
        volume_percent: None,
        muted: None,
        clamshell_closed: None,
        devices: Vec::new(),
    }));
    let coord = Coordinator::new(Arc::clone(&backend));

    assert_eq!(
        coord.enter("center".into(), true).await,
        Err(MicStatus::NoDevice)
    );
    assert_eq!(
        backend.pause_calls.load(Ordering::SeqCst),
        0,
        "must not pause system playback when no microphone is available"
    );

    backend.set_input(Some(InputState {
        default_uid: "BuiltInMicrophoneDevice".into(),
        default_name: "Built-in Microphone".into(),
        built_in: true,
        sample_rate: 48_000,
        channels: 1,
        volume_percent: Some(40),
        muted: Some(false),
        clamshell_closed: Some(true),
        devices: vec![
            "External Display Microphone".into(),
            "Built-in Microphone".into(),
        ],
    }));
    assert_eq!(
        coord.enter("center".into(), false).await,
        Err(MicStatus::LidClosed { has_external: true })
    );
    assert_eq!(backend.pause_calls.load(Ordering::SeqCst), 0);

    backend.set_input(Some(InputState {
        default_uid: "usb-display-mic".into(),
        default_name: "External Display Microphone".into(),
        built_in: false,
        sample_rate: 48_000,
        channels: 1,
        volume_percent: Some(50),
        muted: Some(false),
        clamshell_closed: Some(true),
        devices: vec![
            "External Display Microphone".into(),
            "Built-in Microphone".into(),
        ],
    }));
    let lease = coord.enter("center".into(), false).await.unwrap();
    assert_eq!(backend.pause_calls.load(Ordering::SeqCst), 1);
    assert!(!coord.leave(lease).await);
}

#[tokio::test]
async fn overlapping_silent_lease_does_not_recheck_system_media() {
    let backend = Arc::new(FakeBackend::new(
        bt_stereo(48_000),
        None,
        Duration::from_secs(1),
    ));
    let coord = Coordinator::new(Arc::clone(&backend));

    let first = coord.enter("center".into(), false).await.unwrap();
    assert_eq!(backend.pause_calls.load(Ordering::SeqCst), 1);

    let second = coord.enter("other".into(), false).await.unwrap();
    assert_eq!(
        backend.pause_calls.load(Ordering::SeqCst),
        1,
        "overlapping silent lease must not call pause_if_playing while the first mic is open"
    );

    assert!(!coord.leave(first).await);
    assert!(!coord.leave(second).await);
    assert!(backend.resumed().is_empty());
}

#[test]
fn mac_playback_filter_ignores_paused_chromium_helpers_system_daemons_and_active_mics() {
    let self_pid = 9000;
    let proc = |object_id, pid, ppid, bundle_id: &str, out, inp, assertion| MacAudioProc {
        object_id,
        pid,
        ppid,
        bundle_id: bundle_id.into(),
        running_output: out,
        running_input: inp,
        has_audio_assertion: assertion,
    };

    // Paused Chromium helper still keeping its CoreAudio stream alive without "Playing audio".
    let paused_chrome = proc(
        10,
        1001,
        700,
        "com.google.Chrome.helper",
        true,
        false,
        false,
    );
    assert!(!mac_is_playing_media(&paused_chrome, self_pid));

    // Paused Electron helper (e.g., notification sound or idle WebAudio) without "Playing audio".
    let idle_electron = proc(
        11,
        1002,
        701,
        "com.example.App.helper.renderer",
        true,
        false,
        false,
    );
    assert!(!mac_is_playing_media(&idle_electron, self_pid));

    // Actively playing Chromium helper with parent's "Playing audio" assertion.
    let playing_chrome = proc(10, 1001, 700, "com.google.Chrome.helper", true, false, true);
    assert!(mac_is_playing_media(&playing_chrome, self_pid));

    // Native audio players (not Chromium helpers) rely on running_output directly.
    let playing_music = proc(12, 2001, 1, "com.apple.Music", true, false, false);
    let paused_music = proc(12, 2001, 1, "com.apple.Music", false, false, false);
    assert!(mac_is_playing_media(&playing_music, self_pid));
    assert!(!mac_is_playing_media(&paused_music, self_pid));

    // System sound daemons (with or without com.apple. prefix), self/children, and mic-active calls are ignored.
    assert!(!mac_is_playing_media(
        &proc(13, 3001, 1, "systemsoundserverd", true, false, false),
        self_pid,
    ));
    assert!(!mac_is_playing_media(
        &proc(
            14,
            3002,
            1,
            "com.apple.systemsoundserverd",
            true,
            false,
            false
        ),
        self_pid,
    ));
    assert!(!mac_is_playing_media(
        &proc(15, 3003, 1, "com.apple.PowerChime", true, false, false),
        self_pid,
    ));
    assert!(!mac_is_playing_media(
        &proc(
            16,
            self_pid,
            1,
            "com.flashmind.beep.desktop",
            true,
            false,
            true
        ),
        self_pid,
    ));
    assert!(!mac_is_playing_media(
        &proc(
            17,
            9001,
            self_pid,
            "com.apple.WebKit.GPU",
            true,
            false,
            true
        ),
        self_pid,
    ));
    assert!(!mac_is_playing_media(
        &proc(18, 4001, 1, "us.zoom.xos", true, true, true),
        self_pid,
    ));

    // Target collection and resume checks.
    let targets = mac_playing_targets(&[paused_chrome.clone(), playing_music.clone()], self_pid);
    assert_eq!(
        targets,
        vec![MacPausedTarget {
            object_id: 12,
            pid: 2001,
        }]
    );
    assert!(mac_should_resume_targets(
        &targets,
        &[paused_music],
        self_pid
    ));
    assert!(!mac_should_resume_targets(
        &targets,
        &[playing_music],
        self_pid
    ));
    assert!(!mac_should_resume_targets(&targets, &[], self_pid));

    // Chromium target resumes even if CoreAudio keep-alive is still warm once "Playing audio" drops,
    // and does not resume if the user already unpaused it.
    let chrome_targets = mac_playing_targets(std::slice::from_ref(&playing_chrome), self_pid);
    assert!(mac_should_resume_targets(
        &chrome_targets,
        &[paused_chrome],
        self_pid,
    ));
    assert!(!mac_should_resume_targets(
        &chrome_targets,
        &[playing_chrome],
        self_pid,
    ));
}
