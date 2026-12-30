//! Linear-dark voice dictation controls (`VoiceControls` and `VoiceUiState`).
//!
//! Renders a microphone button and an inline pill for capture, transcripts, and notices.

use std::rc::Rc;
use std::time::Duration;

use beep_controller::{VoiceState, VoiceStatus};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, Context, EventEmitter, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};

use crate::icons::{self, UiGlyph};
use crate::status::still_animations_enabled;
use crate::theme::{BeepPalette, RADIUS_SM, RADIUS_XS, chrome_font, sans_font};

/// Compact control height matching inline composer controls (`24px`).
pub const VOICE_CONTROL_HEIGHT_PX: f32 = 24.0;

/// Linear-dark active listening dot (`#4cb782`).
const DARK_LISTENING_HEX: u32 = 0x4CB782;

/// Linear-dark active transcribing dot (`#f2c94c`).
const DARK_TRANSCRIBING_HEX: u32 = 0xF2C94C;

/// Linear-dark error dot (`#eb5757`).
const DARK_ERROR_HEX: u32 = 0xEB5757;

/// Linear-dark transcript preview pill fill (`#1b1c1f`).
const DARK_PILL_BG_HEX: u32 = 0x1B1C1F;

/// Linear-dark hairline border (`#212226`).
const DARK_HAIRLINE_HEX: u32 = 0x212226;

/// Current voice capture and transcription state pushed from the audio/STT owner.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum VoiceUiState {
    #[default]
    Idle,
    Listening,
    Transcribing,
    Unavailable(String),
    Error(String),
}

impl VoiceUiState {
    /// True while audio capture is actively recording.
    pub const fn is_listening(&self) -> bool {
        matches!(self, Self::Listening)
    }

    /// True while recorded audio is being transcribed.
    pub const fn is_transcribing(&self) -> bool {
        matches!(self, Self::Transcribing)
    }

    /// True when the microphone toggle button can be clicked.
    pub const fn can_toggle_mic(&self) -> bool {
        matches!(self, Self::Idle | Self::Listening | Self::Error(_))
    }
}

impl From<&VoiceStatus> for VoiceUiState {
    fn from(status: &VoiceStatus) -> Self {
        match status {
            VoiceStatus::Idle => Self::Idle,
            VoiceStatus::Listening => Self::Listening,
            VoiceStatus::Transcribing => Self::Transcribing,
            VoiceStatus::Unavailable(reason) => Self::Unavailable(reason.clone()),
            VoiceStatus::Error(message) => Self::Error(message.clone()),
        }
    }
}

impl From<VoiceStatus> for VoiceUiState {
    fn from(status: VoiceStatus) -> Self {
        Self::from(&status)
    }
}

/// Events emitted by [`VoiceControls`] to the parent composer or workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceControlsEvent {
    StartListening,
    StopListening,
    InsertTranscript(String),
    Cancel,
}

/// Convenience alias for [`VoiceControlsEvent`].
pub type VoiceEvent = VoiceControlsEvent;

/// Visual indicator kind drawn inside the voice preview pill.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VoiceStripIndicator {
    None,
    SolidDot(Hsla),
    StaticRing(Hsla),
}

/// Pure resolved visual tokens for a `(VoiceUiState, pending_transcript)` snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceVisualSpec {
    pub mic_label: &'static str,
    pub mic_enabled: bool,
    pub mic_active: bool,
    pub indicator: VoiceStripIndicator,
    pub strip_text: Option<String>,
    pub strip_is_error: bool,
    pub show_insert: bool,
    pub show_cancel: bool,
}

fn listening_color(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        Hsla::from(rgb(DARK_LISTENING_HEX))
    } else {
        palette.ok
    }
}

fn transcribing_color(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        Hsla::from(rgb(DARK_TRANSCRIBING_HEX))
    } else {
        palette.warn
    }
}

fn error_color(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        Hsla::from(rgb(DARK_ERROR_HEX))
    } else {
        palette.err
    }
}

fn pill_surface_color(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        Hsla::from(rgb(DARK_PILL_BG_HEX))
    } else {
        palette.bg_elevated
    }
}

fn hairline_border_color(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        Hsla::from(rgb(DARK_HAIRLINE_HEX))
    } else {
        palette.border
    }
}

/// Resolves the Linear-dark visual tokens for `state` and optional `ready_transcript`
/// (or live interim transcript while listening/transcribing).
pub fn voice_visual_spec(
    state: &VoiceUiState,
    ready_transcript: Option<&str>,
    palette: &BeepPalette,
) -> VoiceVisualSpec {
    let trimmed_transcript = ready_transcript.map(str::trim).filter(|t| !t.is_empty());

    match state {
        VoiceUiState::Listening => VoiceVisualSpec {
            mic_label: "Stop",
            mic_enabled: true,
            mic_active: true,
            indicator: VoiceStripIndicator::SolidDot(listening_color(palette)),
            strip_text: Some(
                trimmed_transcript
                    .map(str::to_owned)
                    .unwrap_or_else(|| "Listening…".to_owned()),
            ),
            strip_is_error: false,
            show_insert: false,
            show_cancel: true,
        },
        VoiceUiState::Transcribing => VoiceVisualSpec {
            mic_label: "Voice",
            mic_enabled: false,
            mic_active: false,
            indicator: VoiceStripIndicator::StaticRing(transcribing_color(palette)),
            strip_text: Some(
                trimmed_transcript
                    .map(str::to_owned)
                    .unwrap_or_else(|| "Transcribing".to_owned()),
            ),
            strip_is_error: false,
            show_insert: false,
            show_cancel: true,
        },
        VoiceUiState::Unavailable(reason) => {
            let note = reason.trim();
            VoiceVisualSpec {
                mic_label: "Voice",
                mic_enabled: false,
                mic_active: false,
                indicator: VoiceStripIndicator::SolidDot(palette.dim),
                strip_text: Some(if note.is_empty() {
                    "Voice input unavailable".to_owned()
                } else {
                    note.to_owned()
                }),
                strip_is_error: false,
                show_insert: false,
                show_cancel: true,
            }
        }
        VoiceUiState::Error(message) => {
            let err = message.trim();
            let display = if err.is_empty() {
                "Voice input failed".to_owned()
            } else {
                err.to_owned()
            };
            VoiceVisualSpec {
                mic_label: "Voice",
                mic_enabled: true,
                mic_active: false,
                indicator: VoiceStripIndicator::SolidDot(error_color(palette)),
                strip_text: Some(display),
                strip_is_error: true,
                show_insert: false,
                show_cancel: true,
            }
        }
        VoiceUiState::Idle => {
            if let Some(transcript) = trimmed_transcript {
                VoiceVisualSpec {
                    mic_label: "Voice",
                    mic_enabled: true,
                    mic_active: false,
                    indicator: VoiceStripIndicator::SolidDot(listening_color(palette)),
                    strip_text: Some(transcript.to_owned()),
                    strip_is_error: false,
                    show_insert: true,
                    show_cancel: true,
                }
            } else {
                VoiceVisualSpec {
                    mic_label: "Voice",
                    mic_enabled: true,
                    mic_active: false,
                    indicator: VoiceStripIndicator::None,
                    strip_text: None,
                    strip_is_error: false,
                    show_insert: false,
                    show_cancel: false,
                }
            }
        }
    }
}

/// Callback invoked by a voice control button inside stateless [`render_voice_controls`].
pub type VoiceActionCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Callback signatures for stateless [`render_voice_controls`] rendering.
pub struct VoiceControlsHandlers {
    pub on_toggle_mic: VoiceActionCallback,
    pub on_insert: VoiceActionCallback,
    pub on_cancel: VoiceActionCallback,
}

/// Props passed to stateless [`render_voice_controls`].
pub struct VoiceControlsProps<'a> {
    pub state: &'a VoiceUiState,
    pub ready_transcript: Option<&'a str>,
    pub elapsed_label: Option<&'a str>,
    pub palette: &'a BeepPalette,
    pub handlers: VoiceControlsHandlers,
}

/// Renders the bare Linear-dark voice toggle and subtle `#1b1c1f` hairline preview pill.
pub fn render_voice_controls(props: VoiceControlsProps<'_>) -> AnyElement {
    render_voice_controls_inner(props, true)
}

fn render_voice_controls_inner(props: VoiceControlsProps<'_>, show_strip: bool) -> AnyElement {
    let palette = *props.palette;
    let spec = voice_visual_spec(props.state, props.ready_transcript, &palette);
    let listening = props.state.is_listening();
    let has_transcript_text = props
        .ready_transcript
        .map(str::trim)
        .is_some_and(|t| !t.is_empty());

    let mut root = div()
        .id("voice-controls-root")
        .flex()
        .items_center()
        .gap(px(4.0))
        .min_w_0();

    if show_strip && let Some(strip_label) = spec.strip_text {
        let mut strip = div()
            .id("voice-controls-status-strip")
            .h(px(VOICE_CONTROL_HEIGHT_PX))
            .px(px(8.0))
            .rounded(px(RADIUS_XS))
            .bg(pill_surface_color(&palette))
            .border_1()
            .border_color(hairline_border_color(&palette))
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.0));

        if listening {
            let on_stop = Rc::clone(&props.handlers.on_toggle_mic);
            strip = strip
                .cursor_pointer()
                .hover(move |s| s.border_color(palette.border_strong))
                .tooltip(|window, cx| Tooltip::new("Stop and insert dictation").build(window, cx))
                .on_click(move |_, window, cx| on_stop(window, cx));
        }

        if let Some(mark) = render_strip_indicator(spec.indicator, listening) {
            strip = strip.child(mark);
        }

        let label_color = if spec.strip_is_error {
            error_color(&palette)
        } else if spec.show_insert || has_transcript_text {
            palette.fg
        } else {
            palette.muted
        };

        let label = SharedString::from(strip_label);
        let mut label_view = div()
            .id("voice-controls-status-label")
            .min_w_0()
            .max_w(px(220.0))
            .truncate()
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(11.5))
            .text_color(label_color);
        if matches!(
            props.state,
            VoiceUiState::Error(_) | VoiceUiState::Unavailable(_)
        ) {
            let message = label.clone();
            label_view = label_view
                .tooltip(move |window, cx| Tooltip::new(message.clone()).build(window, cx));
        }
        strip = strip.child(label_view.child(label));

        if listening
            && let Some(elapsed) = props.elapsed_label.map(str::trim).filter(|e| !e.is_empty())
        {
            strip = strip.child(
                div()
                    .flex_shrink_0()
                    .font_family(chrome_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(10.5))
                    .text_color(palette.dim)
                    .child(SharedString::from(elapsed.to_owned())),
            );
        }

        if spec.show_insert {
            let on_insert = Rc::clone(&props.handlers.on_insert);
            strip = strip.child(
                div()
                    .id("voice-controls-insert")
                    .h(px(18.0))
                    .px(px(6.0))
                    .rounded(px(RADIUS_SM))
                    .bg(palette.bg_selected)
                    .cursor_pointer()
                    .hover(move |s| s.bg(palette.bg_hover))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .text_color(palette.fg)
                    .on_click(move |_, window, cx| {
                        on_insert(window, cx);
                    })
                    .child("Insert"),
            );
        }

        if spec.show_cancel {
            let on_cancel = Rc::clone(&props.handlers.on_cancel);
            strip = strip.child(
                div()
                    .id("voice-controls-cancel")
                    .w(px(18.0))
                    .h(px(18.0))
                    .rounded(px(RADIUS_SM))
                    .cursor_pointer()
                    .hover(move |s| s.bg(palette.bg_hover))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        on_cancel(window, cx);
                    })
                    .child(icons::render_glyph(UiGlyph::Close, 10.0, palette.muted)),
            );
        }

        root = root.child(strip);
    }

    if listening || props.state.is_transcribing() {
        return root.into_any_element();
    }

    let mut mic_button = div()
        .id("voice-controls-mic-toggle")
        .size(px(VOICE_CONTROL_HEIGHT_PX))
        .rounded(px(RADIUS_XS))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(icons::render_glyph(
            UiGlyph::Mic,
            13.5,
            if spec.mic_enabled {
                palette.muted
            } else {
                palette.dim.opacity(0.45)
            },
        ));

    if spec.mic_enabled {
        let on_toggle = props.handlers.on_toggle_mic;
        mic_button = mic_button
            .cursor_pointer()
            .hover(move |s| s.bg(palette.bg_hover))
            .on_click(move |_, window, cx| on_toggle(window, cx));
    }

    root.child(mic_button).into_any_element()
}

fn render_strip_indicator(indicator: VoiceStripIndicator, listening: bool) -> Option<AnyElement> {
    match indicator {
        VoiceStripIndicator::None => None,
        VoiceStripIndicator::SolidDot(_) if listening => {
            let dot = div()
                .size(px(5.5))
                .rounded_full()
                .bg(rgb(DARK_LISTENING_HEX));
            let dot = if still_animations_enabled() {
                dot.into_any_element()
            } else {
                dot.with_animation(
                    "voice-controls-listening-pulse",
                    Animation::new(Duration::from_millis(1400)).repeat(),
                    |dot, phase| {
                        let pulse = 0.5 * (1.0 - (phase * std::f32::consts::TAU).cos());
                        dot.opacity(0.95 - 0.60 * pulse)
                            .size(px(5.5 * (1.0 - 0.18 * pulse)))
                    },
                )
                .into_any_element()
            };
            Some(
                div()
                    .size(px(6.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(dot)
                    .into_any_element(),
            )
        }
        VoiceStripIndicator::SolidDot(color) => Some(
            div()
                .w(px(6.0))
                .h(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(color)
                .into_any_element(),
        ),
        VoiceStripIndicator::StaticRing(color) => Some(
            div()
                .w(px(6.0))
                .h(px(6.0))
                .flex_shrink_0()
                .rounded(px(1.5))
                .bg(color)
                .into_any_element(),
        ),
    }
}

/// Stateful GPUI entity owning [`VoiceUiState`] and any pending ready or interim transcript.
pub struct VoiceControls {
    state: VoiceUiState,
    partial_transcript: Option<String>,
    ready_transcript: Option<String>,
    elapsed_label: Option<String>,
    committed_transcript: String,
    committed_seq: Option<u64>,
    commit_on_finish: bool,
    notice_dismissed: bool,
}

impl Default for VoiceControls {
    fn default() -> Self {
        Self::new()
    }
}

impl EventEmitter<VoiceControlsEvent> for VoiceControls {}

impl VoiceControls {
    /// Creates an idle `VoiceControls` widget with no pending transcript.
    pub fn new() -> Self {
        Self::with_state(VoiceUiState::Idle)
    }

    /// Creates `VoiceControls` initialized with `state`.
    pub fn with_state(state: VoiceUiState) -> Self {
        Self {
            state,
            partial_transcript: None,
            ready_transcript: None,
            elapsed_label: None,
            committed_transcript: String::new(),
            committed_seq: None,
            commit_on_finish: false,
            notice_dismissed: false,
        }
    }

    /// Current voice UI state.
    pub fn state(&self) -> &VoiceUiState {
        &self.state
    }

    /// Synchronizes widget state and any rolling or completed transcript from a controller [`VoiceState`].
    pub fn apply_voice_state(&mut self, voice: &VoiceState, cx: &mut Context<Self>) {
        let interim = voice.partial_transcript.trim();
        let was_active = self.state.is_listening() || self.state.is_transcribing();
        let new_chunk = self
            .committed_seq
            .replace(voice.committed_seq)
            .is_some_and(|seq| seq < voice.committed_seq);
        let chunk = voice.committed_text.trim();
        let received_chunk = new_chunk && !chunk.is_empty() && was_active;
        if received_chunk {
            if !self.committed_transcript.is_empty() {
                self.committed_transcript.push(' ');
            }
            self.committed_transcript.push_str(chunk);
        }

        match &voice.status {
            VoiceStatus::Idle => {
                let mut final_text = std::mem::take(&mut self.committed_transcript);
                if final_text.is_empty() {
                    final_text.push_str(interim);
                }
                let insert = std::mem::take(&mut self.commit_on_finish);
                if was_active || !final_text.is_empty() {
                    self.set_ready_transcript(Some(final_text), cx);
                    if insert {
                        self.insert_transcript(cx);
                    }
                }
                self.set_state(VoiceUiState::Idle, cx);
            }
            VoiceStatus::Listening | VoiceStatus::Transcribing => {
                self.set_state(VoiceUiState::from(&voice.status), cx);
                let partial = (!interim.is_empty()).then_some(interim);
                if self.partial_transcript.as_deref() != partial || received_chunk {
                    self.partial_transcript = partial.map(str::to_owned);
                    cx.notify();
                }
            }
            other => {
                self.committed_transcript.clear();
                self.commit_on_finish = false;
                self.set_state(VoiceUiState::from(other), cx);
            }
        }
    }

    /// Updates the voice UI state pushed from the audio/transcription backend.
    pub fn set_state(&mut self, state: VoiceUiState, cx: &mut Context<Self>) {
        let changed = self.state != state;
        if changed {
            self.notice_dismissed = false;
        }
        if matches!(state, VoiceUiState::Listening | VoiceUiState::Transcribing) {
            self.ready_transcript = None;
        } else {
            self.partial_transcript = None;
        }
        if !matches!(state, VoiceUiState::Listening) {
            self.elapsed_label = None;
        }
        self.state = state;
        if changed {
            cx.notify();
        }
    }

    /// Pending ready transcript waiting for `Insert` or `Cancel`, if any.
    pub fn ready_transcript(&self) -> Option<&str> {
        self.ready_transcript.as_deref()
    }

    /// True when a non-empty transcript is ready to insert into the composer.
    pub fn has_ready_transcript(&self) -> bool {
        self.ready_transcript.is_some() && matches!(self.state, VoiceUiState::Idle)
    }

    /// Stores a completed transcript (returning `state` to `VoiceUiState::Idle` so `Insert` / `Cancel`
    /// controls appear) or clears it when `transcript` is `None` or blank.
    pub fn set_ready_transcript(&mut self, transcript: Option<String>, cx: &mut Context<Self>) {
        let normalized = transcript
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty());
        self.ready_transcript = normalized;
        if self.ready_transcript.is_some() {
            self.state = VoiceUiState::Idle;
            self.partial_transcript = None;
            self.elapsed_label = None;
        }
        cx.notify();
    }

    /// Updates an optional pushed elapsed duration label (e.g. `"0:04"`) while listening.
    pub fn set_elapsed_label(&mut self, label: Option<String>, cx: &mut Context<Self>) {
        self.elapsed_label = label.filter(|l| !l.trim().is_empty());
        cx.notify();
    }

    /// Toggles microphone capture: starts listening from `Idle` / `Error`, or stops listening
    /// when `Listening`.
    pub fn toggle_microphone(&mut self, cx: &mut Context<Self>) {
        match &self.state {
            VoiceUiState::Listening => {
                self.commit_on_finish = true;
                cx.emit(VoiceControlsEvent::StopListening);
            }
            VoiceUiState::Idle | VoiceUiState::Error(_) => {
                self.ready_transcript = None;
                self.partial_transcript = None;
                cx.emit(VoiceControlsEvent::StartListening);
            }
            VoiceUiState::Transcribing | VoiceUiState::Unavailable(_) => {}
        }
        cx.notify();
    }

    /// Emits [`VoiceControlsEvent::InsertTranscript`] for the ready transcript and clears it.
    pub fn insert_transcript(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let text = self.ready_transcript.take()?;
        self.partial_transcript = None;
        self.state = VoiceUiState::Idle;
        self.elapsed_label = None;
        cx.emit(VoiceControlsEvent::InsertTranscript(text.clone()));
        cx.notify();
        Some(text)
    }

    /// Cancels active listening/transcribing or discards a ready transcript / error pill.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.ready_transcript = None;
        self.partial_transcript = None;
        self.elapsed_label = None;
        self.committed_transcript.clear();
        self.commit_on_finish = false;
        if matches!(self.state, VoiceUiState::Unavailable(_)) {
            self.notice_dismissed = true;
        } else {
            self.state = VoiceUiState::Idle;
        }
        cx.emit(VoiceControlsEvent::Cancel);
        cx.notify();
    }
}

impl Render for VoiceControls {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let entity = cx.entity().downgrade();

        let handlers = VoiceControlsHandlers {
            on_toggle_mic: Rc::new({
                let entity = entity.clone();
                move |_, cx| {
                    let _ = entity.update(cx, |this, cx| this.toggle_microphone(cx));
                }
            }),
            on_insert: Rc::new({
                let entity = entity.clone();
                move |_, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        let _ = this.insert_transcript(cx);
                    });
                }
            }),
            on_cancel: Rc::new({
                let entity = entity;
                move |_, cx| {
                    let _ = entity.update(cx, |this, cx| this.cancel(cx));
                }
            }),
        };

        let preview_text = if self.state.is_listening() || self.state.is_transcribing() {
            self.partial_transcript
                .as_deref()
                .or((!self.committed_transcript.is_empty())
                    .then_some(self.committed_transcript.as_str()))
        } else {
            self.ready_transcript.as_deref()
        };

        render_voice_controls_inner(
            VoiceControlsProps {
                state: &self.state,
                ready_transcript: preview_text,
                elapsed_label: self.elapsed_label.as_deref(),
                palette: &palette,
                handlers,
            },
            !self.notice_dismissed,
        )
    }
}

pub type VoiceCardAction = Rc<dyn Fn(&mut Window, &mut gpui_kit::App)>;

/// Floating live voice card shown at the bottom-right of the workspace while dictation
/// is actively listening or transcribing.
pub fn render_live_voice_card(
    voice: &VoiceState,
    palette: &BeepPalette,
    on_stop: VoiceCardAction,
    on_cancel: VoiceCardAction,
) -> Option<AnyElement> {
    let listening = matches!(voice.status, VoiceStatus::Listening);
    let transcribing = matches!(voice.status, VoiceStatus::Transcribing);
    if !listening && !transcribing {
        return None;
    }
    let dot_color = if listening {
        listening_color(palette)
    } else {
        Hsla::from(rgb(DARK_TRANSCRIBING_HEX))
    };
    let status_text = if listening {
        "Listening…"
    } else {
        "Transcribing…"
    };
    let partial = voice.partial_transcript.trim();
    let transcript = (!partial.is_empty()).then_some(partial);

    let card = div()
        .id("live-voice-card")
        .absolute()
        .right(px(20.0))
        .bottom(px(20.0))
        .w(px(300.0))
        .rounded(px(RADIUS_SM))
        .border_1()
        .border_color(palette.border)
        .bg(palette.sheet)
        .p(px(12.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(div().size(px(8.0)).rounded_full().bg(dot_color))
                        .child(
                            div()
                                .font_family(chrome_font())
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(palette.fg)
                                .child(status_text),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("live-voice-card-stop")
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(RADIUS_XS))
                                .bg(palette.accent)
                                .text_size(px(11.5))
                                .text_color(palette.on_accent)
                                .cursor_pointer()
                                .child("Stop")
                                .on_click(move |_, window, cx| on_stop(window, cx)),
                        )
                        .child(
                            div()
                                .id("live-voice-card-cancel")
                                .px(px(6.0))
                                .py(px(3.0))
                                .rounded(px(RADIUS_XS))
                                .text_size(px(11.5))
                                .text_color(palette.muted)
                                .cursor_pointer()
                                .child("Cancel")
                                .on_click(move |_, window, cx| on_cancel(window, cx)),
                        ),
                ),
        )
        .child(
            div()
                .font_family(sans_font())
                .text_size(px(12.5))
                .text_color(if transcript.is_some() {
                    palette.fg
                } else {
                    palette.dim
                })
                .child(transcript.unwrap_or("Speak now…").to_owned()),
        );

    Some(card.into_any_element())
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Hsla, rgb};

    use crate::theme::BeepPalette;

    use super::{
        DARK_ERROR_HEX, DARK_HAIRLINE_HEX, DARK_LISTENING_HEX, DARK_PILL_BG_HEX,
        DARK_TRANSCRIBING_HEX, VOICE_CONTROL_HEIGHT_PX, VoiceControls, VoiceStripIndicator,
        VoiceUiState, hairline_border_color, pill_surface_color, voice_visual_spec,
    };

    #[test]
    fn maps_idle_listening_transcribing_and_error_to_calm_palette_tokens() {
        let palette = BeepPalette::dark();
        assert_eq!(VOICE_CONTROL_HEIGHT_PX, 24.0);
        assert_eq!(
            pill_surface_color(&palette),
            Hsla::from(rgb(DARK_PILL_BG_HEX))
        );
        assert_eq!(
            hairline_border_color(&palette),
            Hsla::from(rgb(DARK_HAIRLINE_HEX))
        );

        let idle = voice_visual_spec(&VoiceUiState::Idle, None, &palette);
        assert!(idle.mic_enabled);
        assert!(!idle.mic_active);
        assert_eq!(idle.indicator, VoiceStripIndicator::None);
        assert!(idle.strip_text.is_none());
        assert!(!idle.show_insert);
        assert!(!idle.show_cancel);

        let listening = voice_visual_spec(&VoiceUiState::Listening, None, &palette);
        assert!(listening.mic_enabled);
        assert!(listening.mic_active);
        assert_eq!(listening.mic_label, "Stop");
        assert_eq!(
            listening.indicator,
            VoiceStripIndicator::SolidDot(Hsla::from(rgb(DARK_LISTENING_HEX)))
        );
        assert_eq!(listening.strip_text.as_deref(), Some("Listening…"));
        assert!(!listening.show_insert);
        assert!(listening.show_cancel);

        let live_listening = voice_visual_spec(
            &VoiceUiState::Listening,
            Some("  check git status "),
            &palette,
        );
        assert_eq!(
            live_listening.strip_text.as_deref(),
            Some("check git status")
        );
        assert!(!live_listening.show_insert);
        assert!(live_listening.show_cancel);

        let transcribing = voice_visual_spec(&VoiceUiState::Transcribing, None, &palette);
        assert!(!transcribing.mic_enabled);
        assert_eq!(
            transcribing.indicator,
            VoiceStripIndicator::StaticRing(Hsla::from(rgb(DARK_TRANSCRIBING_HEX)))
        );
        assert_eq!(transcribing.strip_text.as_deref(), Some("Transcribing"));
        assert!(!transcribing.show_insert);
        assert!(transcribing.show_cancel);

        let unavail = voice_visual_spec(
            &VoiceUiState::Unavailable("No microphone detected".into()),
            None,
            &palette,
        );
        assert!(!unavail.mic_enabled);
        assert_eq!(
            unavail.indicator,
            VoiceStripIndicator::SolidDot(palette.dim)
        );
        assert_eq!(
            unavail.strip_text.as_deref(),
            Some("No microphone detected")
        );
        assert!(unavail.show_cancel);

        let error = voice_visual_spec(
            &VoiceUiState::Error("Whisper model missing".into()),
            None,
            &palette,
        );
        assert!(error.mic_enabled);
        assert!(error.strip_is_error);
        assert_eq!(
            error.indicator,
            VoiceStripIndicator::SolidDot(Hsla::from(rgb(DARK_ERROR_HEX)))
        );
        assert_eq!(error.strip_text.as_deref(), Some("Whisper model missing"));
        assert!(error.show_cancel);
    }

    #[test]
    fn shows_insert_and_cancel_when_transcript_is_ready() {
        let palette = BeepPalette::light();
        let ready = voice_visual_spec(
            &VoiceUiState::Idle,
            Some("  Run the browser snapshot tests  "),
            &palette,
        );

        assert_eq!(ready.indicator, VoiceStripIndicator::SolidDot(palette.ok));
        assert_eq!(
            ready.strip_text.as_deref(),
            Some("Run the browser snapshot tests")
        );
        assert!(ready.show_insert);
        assert!(ready.show_cancel);

        // Blank transcript stays quiet in Idle.
        let blank = voice_visual_spec(&VoiceUiState::Idle, Some("   "), &palette);
        assert!(!blank.show_insert);
        assert!(!blank.show_cancel);
        assert!(blank.strip_text.is_none());

        let widget = VoiceControls::new();
        assert_eq!(widget.state(), &VoiceUiState::Idle);
        assert!(!widget.has_ready_transcript());
    }

    #[gpui_kit::test]
    fn stopping_inserts_committed_chunks_once_and_cancel_discards_them(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use super::VoiceControlsEvent;
        use beep_controller::{VoiceState, VoiceStatus};
        use gpui_kit::AppContext as _;
        use std::{cell::RefCell, rc::Rc};

        let inserted = Rc::new(RefCell::new(Vec::new()));
        let output = inserted.clone();
        let (controls, _subscription) = cx.update(|cx| {
            let controls = cx.new(|_| VoiceControls::new());
            let subscription = cx.subscribe(&controls, move |_, event, _| {
                if let VoiceControlsEvent::InsertTranscript(text) = event {
                    output.borrow_mut().push(text.clone());
                }
            });
            (controls, subscription)
        });

        controls.update(cx, |controls, cx| {
            let mut voice = VoiceState {
                status: VoiceStatus::Listening,
                ..VoiceState::default()
            };
            controls.apply_voice_state(&voice, cx);
            voice.committed_seq = 1;
            voice.committed_text = "first phrase".to_owned();
            controls.apply_voice_state(&voice, cx);
            controls.toggle_microphone(cx);

            voice.status = VoiceStatus::Transcribing;
            controls.apply_voice_state(&voice, cx);
            voice.finish_transcription("second phrase");
            controls.apply_voice_state(&voice, cx);
            controls.apply_voice_state(&voice, cx);
            assert!(!controls.has_ready_transcript());

            voice.toggle();
            controls.apply_voice_state(&voice, cx);
            voice.committed_seq += 1;
            voice.committed_text = "discard this".to_owned();
            controls.apply_voice_state(&voice, cx);
            controls.cancel(cx);
            voice.toggle();
            controls.apply_voice_state(&voice, cx);
            assert!(!controls.has_ready_transcript());
        });

        assert_eq!(&*inserted.borrow(), &["first phrase second phrase"]);
    }
}
