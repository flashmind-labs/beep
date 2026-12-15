//! Compact Calm + Diri voice input controls (`VoiceControls` and `VoiceUiState`).
//!
//! Renders a quiet microphone toggle pill, a static listening/transcribing status
//! strip (`palette.needs_you` / `palette.ok`, zero pulsing glows or timers), and
//! `Insert` / `Cancel` actions when a transcript is ready.

use std::rc::Rc;

use beep_app::{VoiceState, VoiceStatus};
use gpui_kit::{
    AnyElement, App, Context, EventEmitter, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, px,
};

use crate::theme::{BeepPalette, RADIUS_MD, RADIUS_SM, mono_font, sans_font};

/// Standard compact pill height matching composer footer controls (`26px`).
pub const VOICE_CONTROL_HEIGHT_PX: f32 = 26.0;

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

/// Visual indicator kind drawn inside the voice status strip (zero pulsing glows).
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

/// Resolves the Calm + Diri visual tokens for `state` and optional `ready_transcript`.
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
            indicator: VoiceStripIndicator::SolidDot(palette.needs_you),
            strip_text: Some("Listening".to_owned()),
            strip_is_error: false,
            show_insert: false,
            show_cancel: true,
        },
        VoiceUiState::Transcribing => VoiceVisualSpec {
            mic_label: "Voice",
            mic_enabled: false,
            mic_active: false,
            indicator: VoiceStripIndicator::StaticRing(palette.ok),
            strip_text: Some("Transcribing".to_owned()),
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
                indicator: if note.is_empty() {
                    VoiceStripIndicator::None
                } else {
                    VoiceStripIndicator::SolidDot(palette.dim)
                },
                strip_text: (!note.is_empty()).then(|| note.to_owned()),
                strip_is_error: false,
                show_insert: false,
                show_cancel: false,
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
                indicator: VoiceStripIndicator::SolidDot(palette.err),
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
                    indicator: VoiceStripIndicator::SolidDot(palette.ok),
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

/// Renders the compact Calm + Diri voice controls row from borrowed props.
pub fn render_voice_controls(props: VoiceControlsProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let spec = voice_visual_spec(props.state, props.ready_transcript, &palette);

    let mic_text_color = if !spec.mic_enabled {
        palette.dim
    } else if spec.mic_active {
        palette.fg
    } else {
        palette.muted
    };

    let on_toggle = Rc::clone(&props.handlers.on_toggle_mic);
    let mic_enabled = spec.mic_enabled;

    let mut mic_button = div()
        .id("voice-controls-mic-toggle")
        .h(px(VOICE_CONTROL_HEIGHT_PX))
        .px(px(8.0))
        .rounded(px(RADIUS_SM))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(5.0))
        .child(render_voice_button_indicator(props.state, &palette))
        .child(
            div()
                .font_family(sans_font())
                .text_size(px(12.0))
                .text_color(mic_text_color)
                .child(spec.mic_label),
        );

    if spec.mic_active {
        mic_button = mic_button
            .bg(palette.active_pill)
            .border_1()
            .border_color(palette.border_strong);
    }

    if mic_enabled {
        mic_button = mic_button
            .cursor_pointer()
            .hover(move |s| s.bg(palette.active_pill))
            .on_click(move |_, window, cx| {
                on_toggle(window, cx);
            });
    }

    let mut root = div()
        .id("voice-controls-root")
        .flex()
        .items_center()
        .gap(px(6.0))
        .min_w_0()
        .child(mic_button);

    if let Some(strip_label) = spec.strip_text {
        let mut strip = div()
            .id("voice-controls-status-strip")
            .min_h(px(VOICE_CONTROL_HEIGHT_PX))
            .px(px(8.0))
            .py(px(2.0))
            .rounded(px(RADIUS_MD))
            .bg(palette.elevated)
            .border_1()
            .border_color(if spec.strip_is_error {
                palette.err.opacity(0.35)
            } else {
                palette.border
            })
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.0));

        if let Some(mark) = render_strip_indicator(spec.indicator) {
            strip = strip.child(mark);
        }

        strip = strip.child(
            div()
                .min_w_0()
                .max_w(px(260.0))
                .truncate()
                .font_family(sans_font())
                .text_size(px(12.0))
                .text_color(if spec.strip_is_error {
                    palette.err
                } else if spec.show_insert {
                    palette.fg
                } else {
                    palette.muted
                })
                .child(SharedString::from(strip_label)),
        );

        if matches!(props.state, VoiceUiState::Listening)
            && let Some(elapsed) = props.elapsed_label.map(str::trim).filter(|e| !e.is_empty())
        {
            strip = strip.child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child(SharedString::from(elapsed.to_owned())),
            );
        }

        if spec.show_insert {
            let on_insert = Rc::clone(&props.handlers.on_insert);
            strip = strip.child(
                div()
                    .id("voice-controls-insert")
                    .h(px(20.0))
                    .px(px(7.0))
                    .rounded(px(RADIUS_SM))
                    .bg(palette.fg)
                    .cursor_pointer()
                    .hover(move |s| s.bg(palette.fg.opacity(0.9)))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .font_family(sans_font())
                    .text_size(px(11.5))
                    .text_color(palette.frame)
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
                    .h(px(20.0))
                    .px(px(6.0))
                    .rounded(px(RADIUS_SM))
                    .cursor_pointer()
                    .hover(move |s| s.bg(palette.active_pill))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .font_family(sans_font())
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .on_click(move |_, window, cx| {
                        on_cancel(window, cx);
                    })
                    .child("Cancel"),
            );
        }

        root = root.child(strip);
    }

    root.into_any_element()
}

fn render_voice_button_indicator(state: &VoiceUiState, palette: &BeepPalette) -> AnyElement {
    let slot = div()
        .w(px(12.0))
        .h(px(12.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center();

    match state {
        VoiceUiState::Listening => slot
            .child(
                div()
                    .w(px(11.0))
                    .h(px(11.0))
                    .rounded_full()
                    .bg(palette.ok.opacity(0.24))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(palette.ok)),
            )
            .into_any_element(),
        VoiceUiState::Transcribing => slot
            .child(
                div()
                    .w(px(7.0))
                    .h(px(7.0))
                    .rounded_full()
                    .bg(palette.needs_you),
            )
            .into_any_element(),
        VoiceUiState::Error(_) => slot
            .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(palette.err))
            .into_any_element(),
        VoiceUiState::Unavailable(_) => slot
            .child(
                div()
                    .w(px(7.0))
                    .h(px(7.0))
                    .rounded_full()
                    .bg(palette.dim.opacity(0.45)),
            )
            .into_any_element(),
        VoiceUiState::Idle => slot
            .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(palette.dim))
            .into_any_element(),
    }
}

fn render_strip_indicator(indicator: VoiceStripIndicator) -> Option<AnyElement> {
    match indicator {
        VoiceStripIndicator::None => None,
        VoiceStripIndicator::SolidDot(color) => Some(
            div()
                .w(px(7.0))
                .h(px(7.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(color)
                .into_any_element(),
        ),
        VoiceStripIndicator::StaticRing(color) => Some(
            div()
                .w(px(9.0))
                .h(px(9.0))
                .flex_shrink_0()
                .rounded_full()
                .border_1()
                .border_color(color)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .w(px(3.0))
                        .h(px(3.0))
                        .rounded_full()
                        .bg(color.opacity(0.85)),
                )
                .into_any_element(),
        ),
    }
}

/// Stateful GPUI entity owning [`VoiceUiState`] and any pending ready transcript.
pub struct VoiceControls {
    state: VoiceUiState,
    ready_transcript: Option<String>,
    elapsed_label: Option<String>,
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
        Self {
            state: VoiceUiState::Idle,
            ready_transcript: None,
            elapsed_label: None,
        }
    }

    /// Creates `VoiceControls` initialized with `state`.
    pub fn with_state(state: VoiceUiState) -> Self {
        Self {
            state,
            ready_transcript: None,
            elapsed_label: None,
        }
    }

    /// Current voice UI state.
    pub fn state(&self) -> &VoiceUiState {
        &self.state
    }

    /// Synchronizes widget state and any completed transcript from a controller [`VoiceState`].
    pub fn apply_voice_state(&mut self, voice: &VoiceState, cx: &mut Context<Self>) {
        match &voice.status {
            VoiceStatus::Idle => {
                if !voice.partial_transcript.trim().is_empty() {
                    self.set_ready_transcript(Some(voice.partial_transcript.clone()), cx);
                } else {
                    self.set_ready_transcript(None, cx);
                    self.set_state(VoiceUiState::Idle, cx);
                }
            }
            other => {
                self.set_state(VoiceUiState::from(other), cx);
            }
        }
    }

    /// Updates the voice UI state pushed from the audio/transcription backend.
    pub fn set_state(&mut self, state: VoiceUiState, cx: &mut Context<Self>) {
        if matches!(state, VoiceUiState::Listening | VoiceUiState::Transcribing) {
            self.ready_transcript = None;
        }
        if !matches!(state, VoiceUiState::Listening) {
            self.elapsed_label = None;
        }
        self.state = state;
        cx.notify();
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
                cx.emit(VoiceControlsEvent::StopListening);
            }
            VoiceUiState::Idle | VoiceUiState::Error(_) => {
                self.ready_transcript = None;
                cx.emit(VoiceControlsEvent::StartListening);
            }
            VoiceUiState::Transcribing | VoiceUiState::Unavailable(_) => {}
        }
        cx.notify();
    }

    /// Emits [`VoiceControlsEvent::InsertTranscript`] for the ready transcript and clears it.
    pub fn insert_transcript(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let text = self.ready_transcript.take()?;
        self.state = VoiceUiState::Idle;
        self.elapsed_label = None;
        cx.emit(VoiceControlsEvent::InsertTranscript(text.clone()));
        cx.notify();
        Some(text)
    }

    /// Cancels active listening/transcribing or discards a ready transcript / error strip.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.ready_transcript = None;
        self.elapsed_label = None;
        if !matches!(self.state, VoiceUiState::Unavailable(_)) {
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

        render_voice_controls(VoiceControlsProps {
            state: &self.state,
            ready_transcript: self.ready_transcript.as_deref(),
            elapsed_label: self.elapsed_label.as_deref(),
            palette: &palette,
            handlers,
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::theme::BeepPalette;

    use super::{VoiceControls, VoiceStripIndicator, VoiceUiState, voice_visual_spec};

    #[test]
    fn maps_idle_listening_transcribing_and_error_to_calm_palette_tokens() {
        let palette = BeepPalette::dark();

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
            VoiceStripIndicator::SolidDot(palette.needs_you)
        );
        assert_eq!(listening.strip_text.as_deref(), Some("Listening"));
        assert!(!listening.show_insert);
        assert!(listening.show_cancel);

        let transcribing = voice_visual_spec(&VoiceUiState::Transcribing, None, &palette);
        assert!(!transcribing.mic_enabled);
        assert_eq!(
            transcribing.indicator,
            VoiceStripIndicator::StaticRing(palette.ok)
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
        assert!(!unavail.show_cancel);

        let error = voice_visual_spec(
            &VoiceUiState::Error("Whisper model missing".into()),
            None,
            &palette,
        );
        assert!(error.mic_enabled);
        assert!(error.strip_is_error);
        assert_eq!(error.indicator, VoiceStripIndicator::SolidDot(palette.err));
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
}
