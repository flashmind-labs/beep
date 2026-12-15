//! Floating rounded prompt composer with multi-line input, Enter-to-send,
//! draft prewarming, model/machine selectors, and primary Send button.

use std::path::PathBuf;

use beep_app::state::{ModelChoice, SendPromptRequest, StartSessionRequest};
use beep_app::{ControllerHandle, VoiceState, VoiceStatus};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px,
};

use crate::theme::{BeepPalette, RADIUS_LG, RADIUS_SM, mono_font, sans_font};
use crate::voice_view::{VoiceControls, VoiceControlsEvent};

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
}

/// Floating bottom prompt composer entity.
pub struct Composer {
    controller: ControllerHandle,
    input: Entity<TextareaState>,
    voice_controls: Entity<VoiceControls>,
    target: ComposerTarget,
    selected_model_idx: usize,
    selected_machine_id: Option<String>,
    prewarmed: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ComposerEvent> for Composer {}

impl Composer {
    /// Creates a new composer bound to `controller`.
    pub fn new(
        controller: ControllerHandle,
        target: ComposerTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 6)
                .submit_on_enter(true)
                .placeholder("Message agent... (Enter to send, Shift+Enter for newline)")
        });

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
            voice_controls,
            target,
            selected_model_idx: 0,
            selected_machine_id: default_machine,
            prewarmed: false,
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
        self.target = target;
        cx.notify();
    }

    /// Cycles to the next available agent/model choice from the controller.
    pub fn cycle_model(&mut self, cx: &mut Context<Self>) {
        let models = self.controller.models();
        if !models.is_empty() {
            self.selected_model_idx = (self.selected_model_idx + 1) % models.len();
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let has_text = !self.input.read(cx).value().trim().is_empty();

        let model_label = match self.current_model_choice() {
            Some(choice) => format!("{} · {}", choice.agent, choice.label),
            None => "claude".to_owned(),
        };
        let (machine_label, machine_online) = self.resolved_machine_label();

        let model_btn = div()
            .id("composer-model-cycle")
            .h(px(26.0))
            .px(px(8.0))
            .rounded(px(RADIUS_SM))
            .cursor_pointer()
            .hover(move |s| s.bg(palette.active_pill))
            .flex()
            .items_center()
            .font_family(mono_font())
            .text_size(px(11.5))
            .text_color(palette.muted)
            .on_click(cx.listener(|this, _, _, cx| this.cycle_model(cx)))
            .child(SharedString::from(model_label));

        let machine_btn = div()
            .id("composer-machine-cycle")
            .h(px(26.0))
            .px(px(8.0))
            .rounded(px(RADIUS_SM))
            .cursor_pointer()
            .hover(move |s| s.bg(palette.active_pill))
            .flex()
            .items_center()
            .gap(px(5.0))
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
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .child(SharedString::from(machine_label)),
            );

        let send_btn = div()
            .id("composer-send-btn")
            .h(px(28.0))
            .px(px(12.0))
            .rounded(px(RADIUS_SM))
            .bg(if has_text {
                palette.fg
            } else {
                palette.active_pill
            })
            .cursor_pointer()
            .hover(move |s| {
                s.bg(if has_text {
                    palette.fg.opacity(0.9)
                } else {
                    palette.border_strong
                })
            })
            .flex()
            .items_center()
            .font_family(sans_font())
            .text_size(px(12.5))
            .text_color(if has_text { palette.frame } else { palette.dim })
            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
            .child("Send");

        let footer = div()
            .w_full()
            .pt(px(6.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .min_w_0()
                    .child(model_btn)
                    .child(machine_btn)
                    .child(self.voice_controls.clone()),
            )
            .child(send_btn);

        div()
            .w_full()
            .rounded(px(RADIUS_LG))
            .bg(palette.elevated)
            .border_1()
            .border_color(palette.border)
            .px(px(12.0))
            .pt(px(8.0))
            .pb(px(8.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                Textarea::new(&self.input)
                    .appearance(false)
                    .bordered(false)
                    .w_full()
                    .font_family(sans_font())
                    .text_size(px(14.0))
                    .text_color(palette.fg),
            )
            .child(footer)
    }
}
