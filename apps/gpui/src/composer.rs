//! Sleek compact Beep session composer bar (`#151619`, hairline `#25272d` border)
//! with inline `+` attach button, single-row `Input`, model chip, bare quiet mic toggle,
//! `26px` Send/Stop icon button, and `22px` bottom keyboard hints strip.

use std::path::PathBuf;

use beep_app::state::{ModelChoice, SendPromptRequest, StartSessionRequest};
use beep_app::{ControllerHandle, RowStatus, VoiceState, VoiceStatus};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px, rgb, svg,
};

use crate::icons::{self, HarnessKind, classify_harness};
use crate::theme::{BeepPalette, RADIUS_MD, RADIUS_SM, RADIUS_XS, mono_font, sans_font};
use crate::voice_view::{VoiceControls, VoiceControlsEvent, VoiceUiState};

const SVG_MIC: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0"/><path d="M12 18v3"/><path d="M9 21h6"/></svg>"##;

const SVG_SEND_UP: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round"><path d="M12 19V5"/><path d="M6 11l6-6 6 6"/></svg>"##;

/// Destination for submitted composer prompts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposerTarget {
    Existing {
        machine_id: String,
        session_id: String,
    },
    NewDraft {
        project_id: Option<String>,
        cwd: Option<PathBuf>,
    },
}

/// Events emitted by [`Composer`] to its parent workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposerEvent {
    Submitted,
    AttachFiles,
}

/// Human-friendly harness display name used in `"Message {agent}"` placeholders.
pub fn display_agent_name(agent: &str) -> String {
    match classify_harness(agent) {
        HarnessKind::Claude => "Claude".to_owned(),
        HarnessKind::Codex => "Codex".to_owned(),
        HarnessKind::Antigravity => "Antigravity".to_owned(),
        HarnessKind::Hermes => "Hermes".to_owned(),
        HarnessKind::Pi => "Pi".to_owned(),
        HarnessKind::Flsh => "flsh".to_owned(),
        HarnessKind::OpenCode => "OpenCode".to_owned(),
        HarnessKind::Other => {
            let trimmed = agent.trim();
            if trimmed.is_empty() {
                "agent".to_owned()
            } else {
                trimmed.to_owned()
            }
        }
    }
}

/// Compact bottom prompt composer entity.
pub struct Composer {
    controller: ControllerHandle,
    input: Entity<InputState>,
    placeholder: SharedString,
    voice_controls: Entity<VoiceControls>,
    target: ComposerTarget,
    selected_model_idx: usize,
    user_cycled_model: bool,
    selected_machine_id: Option<String>,
    prewarmed: bool,
    show_more_hints: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ComposerEvent> for Composer {}

impl Composer {
    /// Creates a new compact composer bound to `controller`.
    pub fn new(
        controller: ControllerHandle,
        target: ComposerTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_placeholder = SharedString::from("Message Claude");
        let placeholder_for_input = initial_placeholder.clone();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder_for_input));

        let sub = cx.subscribe_in(
            &input,
            window,
            |this, state, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let text = state.read(cx).value().to_string();
                    this.handle_draft_change(&text, cx);
                }
                InputEvent::PressEnter { shift, .. } => {
                    if !shift {
                        this.submit(window, cx);
                    }
                }
                InputEvent::Focus | InputEvent::Blur => {}
            },
        );

        let initial_voice = controller.voice_state();
        let voice_controls = cx.new(|cx| {
            let mut vc = VoiceControls::new();
            vc.apply_voice_state(&initial_voice, cx);
            vc
        });

        let voice_sub = cx.subscribe_in(
            &voice_controls,
            window,
            |this, _vc, event: &VoiceControlsEvent, window, cx| match event {
                VoiceControlsEvent::StartListening => {
                    if !matches!(
                        this.controller.voice_state().status,
                        VoiceStatus::Listening | VoiceStatus::Transcribing
                    ) {
                        this.controller.toggle_dictation();
                    }
                }
                VoiceControlsEvent::StopListening | VoiceControlsEvent::Cancel => {
                    if matches!(
                        this.controller.voice_state().status,
                        VoiceStatus::Listening | VoiceStatus::Transcribing
                    ) {
                        this.controller.toggle_dictation();
                    }
                }
                VoiceControlsEvent::InsertTranscript(text) => {
                    this.insert_transcript_text(text, window, cx);
                }
            },
        );

        let default_machine = controller
            .machines()
            .into_iter()
            .find(|m| m.is_local)
            .map(|m| m.id);

        Self {
            controller,
            input,
            placeholder: initial_placeholder,
            voice_controls,
            target,
            selected_model_idx: 0,
            user_cycled_model: false,
            selected_machine_id: default_machine,
            prewarmed: false,
            show_more_hints: false,
            _subscriptions: vec![sub, voice_sub],
        }
    }

    /// Updates where submitted prompts are sent (an open session or a new draft).
    pub fn set_target(&mut self, target: ComposerTarget, cx: &mut Context<Self>) {
        if self.target == target {
            return;
        }
        if self.prewarmed && !matches!(target, ComposerTarget::NewDraft { .. }) {
            self.controller.cancel_prewarm();
            self.prewarmed = false;
        }
        self.user_cycled_model = false;
        self.target = target;
        cx.notify();
    }

    /// Cycles to the next available agent/model choice from the controller.
    pub fn cycle_model(&mut self, cx: &mut Context<Self>) {
        let models = self.controller.models();
        if !models.is_empty() {
            self.selected_model_idx = (self.selected_model_idx + 1) % models.len();
            self.user_cycled_model = true;
        }
        cx.notify();
    }

    /// Cycles to the next known machine in the mesh.
    pub fn cycle_machine(&mut self, cx: &mut Context<Self>) {
        let machines = self.controller.machines();
        if machines.is_empty() {
            return;
        }
        let next_idx = self
            .selected_machine_id
            .as_deref()
            .and_then(|id| machines.iter().position(|m| m.id == id))
            .map(|idx| (idx + 1) % machines.len())
            .unwrap_or(0);
        self.selected_machine_id = Some(machines[next_idx].id.clone());
        cx.notify();
    }

    /// Synchronizes voice dictation controls with [`AppEvent::VoiceChanged`] updates.
    pub fn sync_voice_state(&mut self, voice: &VoiceState, cx: &mut Context<Self>) {
        self.voice_controls
            .update(cx, |vc, cx| vc.apply_voice_state(voice, cx));
        cx.notify();
    }

    /// Returns `(machine_id, agent, model)` currently selected in the composer for new sessions.
    pub fn new_session_defaults(&self) -> (String, String, Option<String>) {
        let (agent, model) = self.resolved_agent_and_model();
        (self.resolved_machine_id(), agent, model)
    }

    fn insert_transcript_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        self.input.update(cx, |state, cx| {
            let existing = state.value().to_string();
            let piece = if !existing.is_empty() && !existing.ends_with(char::is_whitespace) {
                format!(" {trimmed}")
            } else {
                trimmed.to_owned()
            };
            state.insert(piece, window, cx);
            state.focus(window, cx);
        });
        let updated = self.input.read(cx).value().to_string();
        self.handle_draft_change(&updated, cx);
    }

    /// Sends the current prompt text to either the active session or a new session.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.input.read(cx).value().to_string();
        let trimmed = raw.trim().to_owned();
        if trimmed.is_empty() {
            return;
        }

        self.input.update(cx, |state, cx| state.clean(window, cx));
        self.prewarmed = false;

        match self.target.clone() {
            ComposerTarget::Existing {
                machine_id,
                session_id,
            } => {
                let pending_free_text_id = self
                    .controller
                    .open_session()
                    .filter(|open| open.row.machine_id == machine_id && open.row.id == session_id)
                    .and_then(|open| open.pending_question)
                    .filter(|q| q.allow_free_text)
                    .map(|q| q.id);

                if let Some(question_id) = pending_free_text_id {
                    self.controller
                        .answer_question(machine_id, session_id, question_id, trimmed);
                } else {
                    self.controller.send_prompt(SendPromptRequest {
                        machine_id,
                        session_id,
                        text: trimmed,
                    });
                }
            }
            ComposerTarget::NewDraft { project_id, cwd } => {
                let (agent, model) = self.resolved_agent_and_model();
                let machine_id = self.resolved_machine_id();
                self.controller.start_session(StartSessionRequest {
                    machine_id,
                    project_id,
                    cwd,
                    agent,
                    model,
                    prompt: trimmed,
                });
            }
        }

        cx.emit(ComposerEvent::Submitted);
        cx.notify();
    }

    fn handle_draft_change(&mut self, text: &str, cx: &mut Context<Self>) {
        if let ComposerTarget::NewDraft { cwd, .. } = &self.target {
            if text.trim().is_empty() {
                if self.prewarmed {
                    self.prewarmed = false;
                    self.controller.cancel_prewarm();
                }
            } else if !self.prewarmed {
                self.prewarmed = true;
                let (agent, _) = self.resolved_agent_and_model();
                self.controller.prewarm_draft(cwd.clone(), agent);
            }
        }
        cx.notify();
    }

    fn current_model_choice(&self) -> Option<ModelChoice> {
        let models = self.controller.models();
        if models.is_empty() {
            return None;
        }
        Some(models[self.selected_model_idx % models.len()].clone())
    }

    fn resolved_agent_and_model(&self) -> (String, Option<String>) {
        match self.current_model_choice() {
            Some(choice) => (choice.agent, Some(choice.model_id)),
            None => ("claude".to_owned(), None),
        }
    }

    /// Resolves `(agent_id, model_chip_label, is_running)` for the active session or new draft.
    fn active_session_meta(&self) -> (String, String, bool) {
        if let ComposerTarget::Existing {
            machine_id,
            session_id,
        } = &self.target
            && let Some(open) = self
                .controller
                .open_session()
                .filter(|d| &d.row.machine_id == machine_id && &d.row.id == session_id)
        {
            let running = open.row.is_running || open.row.status == RowStatus::Working;
            if !self.user_cycled_model {
                let model_text = open
                    .row
                    .model
                    .as_deref()
                    .filter(|m| !m.trim().is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| display_agent_name(&open.row.agent));
                return (open.row.agent, model_text, running);
            }
            let (agent, label) = match self.current_model_choice() {
                Some(choice) => (choice.agent, choice.label),
                None => (open.row.agent.clone(), display_agent_name(&open.row.agent)),
            };
            return (agent, label, running);
        }

        match self.current_model_choice() {
            Some(choice) => (choice.agent, choice.label, false),
            None => ("claude".to_owned(), "Sonnet 4.6".to_owned(), false),
        }
    }

    fn resolved_machine_id(&self) -> String {
        let machines = self.controller.machines();
        if let Some(id) = self.selected_machine_id.as_deref()
            && machines.iter().any(|m| m.id == id)
        {
            return id.to_owned();
        }
        machines
            .iter()
            .find(|m| m.is_local)
            .or_else(|| machines.first())
            .map(|m| m.id.clone())
            .unwrap_or_default()
    }

    fn resolved_machine_label(&self) -> (String, bool) {
        let machines = self.controller.machines();
        let selected = self
            .selected_machine_id
            .as_deref()
            .and_then(|id| machines.iter().find(|m| m.id == id))
            .or_else(|| machines.iter().find(|m| m.is_local))
            .or_else(|| machines.first());

        match selected {
            Some(machine) => (machine.name.clone(), machine.online),
            None => ("local".to_owned(), true),
        }
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let has_text = !self.input.read(cx).value().trim().is_empty();
        let (agent_id, model_name, session_running) = self.active_session_meta();

        let desired_placeholder =
            SharedString::from(format!("Message {}", display_agent_name(&agent_id)));
        if self.placeholder != desired_placeholder {
            self.placeholder = desired_placeholder.clone();
            self.input.update(cx, |state, cx| {
                state.set_placeholder(desired_placeholder, window, cx);
            });
        }

        let bar_bg = if palette.dark {
            Hsla::from(rgb(0x151619))
        } else {
            palette.elevated
        };
        let bar_border = if palette.dark {
            Hsla::from(rgb(0x25272D))
        } else {
            palette.border
        };

        let attach_btn = div()
            .id("composer-attach-btn")
            .w(px(24.0))
            .h(px(24.0))
            .flex_shrink_0()
            .rounded(px(RADIUS_XS))
            .cursor_pointer()
            .hover(move |s| s.bg(palette.hover))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|_, _, _, cx| {
                cx.emit(ComposerEvent::AttachFiles);
            }))
            .child(icons::plus(palette.muted));

        let input_el = div().flex_1().min_w_0().child(
            Input::new(&self.input)
                .appearance(false)
                .xsmall()
                .w_full()
                .font_family(sans_font())
                .text_size(px(13.5))
                .text_color(palette.fg),
        );

        let model_chip_label = format!("{model_name} ⌄");
        let model_chip = div()
            .id("composer-model-cycle")
            .h(px(24.0))
            .px(px(6.0))
            .rounded(px(RADIUS_XS))
            .cursor_pointer()
            .hover(move |s| s.bg(palette.hover).text_color(palette.fg))
            .flex()
            .items_center()
            .gap(px(5.0))
            .flex_shrink_0()
            .on_click(cx.listener(|this, _, _, cx| this.cycle_model(cx)))
            .child(icons::render_harness_icon_sized(&agent_id, 14.0, &palette))
            .child(
                div()
                    .max_w(px(150.0))
                    .truncate()
                    .font_family(sans_font())
                    .text_size(px(12.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(model_chip_label)),
            );

        let mut right_controls = div().flex().items_center().gap(px(5.0)).flex_shrink_0();

        if matches!(self.target, ComposerTarget::NewDraft { .. }) {
            let (machine_label, machine_online) = self.resolved_machine_label();
            right_controls = right_controls.child(
                div()
                    .id("composer-machine-cycle")
                    .h(px(24.0))
                    .px(px(6.0))
                    .rounded(px(RADIUS_XS))
                    .cursor_pointer()
                    .hover(move |s| s.bg(palette.hover))
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .on_click(cx.listener(|this, _, _, cx| this.cycle_machine(cx)))
                    .child(
                        div()
                            .w(px(6.0))
                            .h(px(6.0))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(if machine_online {
                                palette.ok
                            } else {
                                palette.dim
                            }),
                    )
                    .child(
                        div()
                            .font_family(mono_font())
                            .text_size(px(12.0))
                            .text_color(palette.muted)
                            .child(SharedString::from(machine_label)),
                    ),
            );
        }

        right_controls = right_controls.child(model_chip);

        let (voice_is_quiet_idle, voice_unavailable) = {
            let vc = self.voice_controls.read(cx);
            let unavail = matches!(vc.state(), VoiceUiState::Unavailable(_));
            let quiet =
                (matches!(vc.state(), VoiceUiState::Idle) || unavail) && !vc.has_ready_transcript();
            (quiet, unavail)
        };

        if voice_is_quiet_idle {
            let mic_color = if voice_unavailable {
                palette.dim.opacity(0.45)
            } else {
                palette.muted
            };
            let mut mic_btn = div()
                .id("composer-mic-toggle")
                .w(px(24.0))
                .h(px(24.0))
                .flex_shrink_0()
                .rounded(px(RADIUS_XS))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    svg()
                        .data(SVG_MIC)
                        .size(px(13.5))
                        .flex_shrink_0()
                        .text_color(mic_color),
                );
            if !voice_unavailable {
                mic_btn = mic_btn
                    .cursor_pointer()
                    .hover(move |s| s.bg(palette.hover))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.voice_controls
                            .update(cx, |vc, cx| vc.toggle_microphone(cx));
                    }));
            }
            right_controls = right_controls.child(mic_btn);
        } else {
            right_controls = right_controls.child(self.voice_controls.clone());
        }

        let show_stop = !has_text && session_running;
        let send_or_stop_btn = if show_stop {
            div()
                .id("composer-send-btn")
                .w(px(26.0))
                .h(px(26.0))
                .flex_shrink_0()
                .rounded(px(RADIUS_SM))
                .bg(palette.active_pill)
                .border_1()
                .border_color(palette.border_strong)
                .text_size(px(12.0))
                .cursor_pointer()
                .hover(move |s| s.bg(palette.err.opacity(0.18)).border_color(palette.err))
                .flex()
                .items_center()
                .justify_center()
                .child(div().w(px(8.5)).h(px(8.5)).rounded(px(1.5)).bg(palette.fg))
        } else {
            let send_bg = if has_text {
                Hsla::from(rgb(0x5E6AD2))
            } else {
                palette.active_pill
            };
            let send_fg = if has_text {
                Hsla::from(rgb(0xFFFFFF))
            } else {
                palette.dim
            };
            div()
                .id("composer-send-btn")
                .w(px(26.0))
                .h(px(26.0))
                .flex_shrink_0()
                .rounded(px(RADIUS_SM))
                .bg(send_bg)
                .cursor_pointer()
                .hover(move |s| {
                    s.bg(if has_text {
                        Hsla::from(rgb(0x5E6AD2)).opacity(0.9)
                    } else {
                        palette.hover
                    })
                })
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
                .child(
                    svg()
                        .data(SVG_SEND_UP)
                        .size(px(13.5))
                        .flex_shrink_0()
                        .text_color(send_fg),
                )
        };

        right_controls = right_controls.child(send_or_stop_btn);

        let main_row = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(attach_btn)
            .child(input_el)
            .child(right_controls);

        let container = div()
            .w_full()
            .rounded(px(RADIUS_MD))
            .bg(bar_bg)
            .border_1()
            .border_color(bar_border)
            .px(px(10.0))
            .py(px(7.0))
            .child(main_row);

        let hints_left_text = if self.show_more_hints {
            "⇧Tab mode   ⌘. stop   esc back   ⌘2 files   ⌘3 changes   ⌘4 artifacts"
        } else {
            "⇧Tab mode   ⌘. stop   esc back"
        };
        let hints_right_text = if self.show_more_hints {
            "Show less"
        } else {
            "Show more"
        };

        let hints_bar = div()
            .w_full()
            .h(px(22.0))
            .px(px(4.0))
            .pt(px(4.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(mono_font())
                    .text_size(px(11.5))
                    .text_color(palette.dim)
                    .child(hints_left_text),
            )
            .child(
                div()
                    .id("composer-hints-show-more")
                    .flex_shrink_0()
                    .cursor_pointer()
                    .font_family(sans_font())
                    .text_size(px(11.5))
                    .text_color(palette.dim)
                    .hover(move |s| s.text_color(palette.muted))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_more_hints = !this.show_more_hints;
                        cx.notify();
                    }))
                    .child(hints_right_text),
            );

        div()
            .w_full()
            .flex()
            .flex_col()
            .child(container)
            .child(hints_bar)
    }
}

#[cfg(test)]
mod tests {
    use super::{SVG_MIC, SVG_SEND_UP, display_agent_name};

    #[test]
    fn formats_agent_names_and_parses_composer_svgs() {
        assert_eq!(display_agent_name("claude"), "Claude");
        assert_eq!(display_agent_name("codex"), "Codex");
        assert_eq!(display_agent_name("agy"), "Antigravity");
        assert_eq!(display_agent_name("flsh"), "flsh");

        let options = resvg::usvg::Options::default();
        assert!(resvg::usvg::Tree::from_data(SVG_MIC, &options).is_ok());
        assert!(resvg::usvg::Tree::from_data(SVG_SEND_UP, &options).is_ok());
    }
}
