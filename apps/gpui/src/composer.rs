//! Sleek compact Beep session composer bar (`#151619`, hairline `#25272d` border)
//! with inline attach button, single-row `Input`, interactive machine and model dropdown
//! popovers, bare quiet mic toggle, `26px` Send/Stop icon button, and `22px` bottom hints strip.

use std::path::PathBuf;

use beep_app::state::{MachineSummary, ModelChoice, SendPromptRequest, StartSessionRequest};
use beep_app::{ControllerHandle, RowStatus, VoiceState, VoiceStatus};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    deferred, div, px, rgb,
};

use crate::icons::{self, HarnessKind, classify_harness};
use crate::theme::{BeepPalette, RADIUS_MD, RADIUS_SM, RADIUS_XS, mono_font, sans_font};
use crate::voice_view::{VoiceControls, VoiceControlsEvent, VoiceUiState};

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

/// Floating dropdown menu currently open above the composer bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComposerMenu {
    Model,
    Machine,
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

/// Filters `(catalog_index, ModelChoice)` items for `agent_filter`, falling back to all `models`
/// when `agent_filter` is `None` or has no matching entries in `models`.
pub fn available_models_for_agent(
    models: &[ModelChoice],
    agent_filter: Option<&str>,
) -> Vec<(usize, ModelChoice)> {
    if let Some(agent) = agent_filter.map(str::trim).filter(|a| !a.is_empty()) {
        let target_kind = classify_harness(agent);
        let filtered: Vec<(usize, ModelChoice)> = models
            .iter()
            .enumerate()
            .filter(|(_, m)| {
                m.agent.trim().eq_ignore_ascii_case(agent)
                    || (target_kind != HarnessKind::Other
                        && classify_harness(&m.agent) == target_kind)
            })
            .map(|(idx, m)| (idx, m.clone()))
            .collect();
        if !filtered.is_empty() {
            return filtered;
        }
    }
    models
        .iter()
        .enumerate()
        .map(|(idx, m)| (idx, m.clone()))
        .collect()
}

#[derive(Debug, Clone)]
struct ComposerPickerState {
    target: ComposerTarget,
    selected_model_idx: usize,
    user_cycled_model: bool,
    selected_machine_id: Option<String>,
    open_menu: Option<ComposerMenu>,
}

impl ComposerPickerState {
    fn new(target: ComposerTarget, machines: &[MachineSummary]) -> Self {
        let default_machine = machines.iter().find(|m| m.is_local).map(|m| m.id.clone());
        Self {
            target,
            selected_model_idx: 0,
            user_cycled_model: false,
            selected_machine_id: default_machine,
            open_menu: None,
        }
    }

    fn toggle_menu(&mut self, menu: ComposerMenu) -> Option<ComposerMenu> {
        if self.open_menu == Some(menu) {
            self.open_menu = None;
        } else {
            self.open_menu = Some(menu);
        }
        self.open_menu
    }

    fn close_menu(&mut self) -> bool {
        self.open_menu.take().is_some()
    }

    fn handle_keystroke(&mut self, ks: &Keystroke) -> bool {
        if self.open_menu.is_some()
            && !ks.modifiers.platform
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && (ks.key.eq_ignore_ascii_case("escape") || ks.key.eq_ignore_ascii_case("esc"))
        {
            self.open_menu = None;
            true
        } else {
            false
        }
    }

    fn select_model(&mut self, model_idx: usize, models: &[ModelChoice]) -> bool {
        let updated = if model_idx < models.len() {
            self.selected_model_idx = model_idx;
            self.user_cycled_model = true;
            true
        } else {
            false
        };
        self.open_menu = None;
        updated
    }

    fn select_machine(&mut self, machine_id: String, machines: &[MachineSummary]) -> bool {
        let updated = if machines.iter().any(|m| m.id == machine_id) {
            self.selected_machine_id = Some(machine_id);
            true
        } else {
            false
        };
        self.open_menu = None;
        updated
    }

    fn set_target(&mut self, target: ComposerTarget) -> bool {
        if self.target == target {
            return false;
        }
        self.open_menu = None;
        self.user_cycled_model = false;
        self.target = target;
        true
    }

    fn cycle_model(&mut self, models: &[ModelChoice], visible: &[(usize, ModelChoice)]) {
        if models.is_empty() {
            return;
        }
        if let Some(pos) = visible
            .iter()
            .position(|(idx, _)| *idx == self.selected_model_idx % models.len())
        {
            self.selected_model_idx = visible[(pos + 1) % visible.len()].0;
        } else if let Some((first_idx, _)) = visible.first() {
            self.selected_model_idx = *first_idx;
        } else {
            self.selected_model_idx = (self.selected_model_idx + 1) % models.len();
        }
        self.user_cycled_model = true;
    }

    fn cycle_machine(&mut self, machines: &[MachineSummary]) {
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
    }

    fn current_model_choice(&self, models: &[ModelChoice]) -> Option<ModelChoice> {
        if models.is_empty() {
            return None;
        }
        Some(models[self.selected_model_idx % models.len()].clone())
    }

    fn resolved_agent_and_model(&self, models: &[ModelChoice]) -> (String, Option<String>) {
        match self.current_model_choice(models) {
            Some(choice) => (choice.agent, Some(choice.model_id)),
            None => ("claude".to_owned(), None),
        }
    }

    fn resolved_machine_id(&self, machines: &[MachineSummary]) -> String {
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

    fn resolved_machine_label(&self, machines: &[MachineSummary]) -> (String, bool) {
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

/// Compact bottom prompt composer entity.
pub struct Composer {
    controller: ControllerHandle,
    input: Entity<InputState>,
    placeholder: SharedString,
    voice_controls: Entity<VoiceControls>,
    picker: ComposerPickerState,
    menu_focus: FocusHandle,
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

        let picker = ComposerPickerState::new(target, &controller.machines());

        Self {
            controller,
            input,
            placeholder: initial_placeholder,
            voice_controls,
            picker,
            menu_focus: cx.focus_handle(),
            prewarmed: false,
            show_more_hints: false,
            _subscriptions: vec![sub, voice_sub],
        }
    }

    /// Returns whichever composer dropdown popover is currently open.
    pub fn open_menu(&self) -> Option<ComposerMenu> {
        self.picker.open_menu
    }

    /// Opens or closes `menu`, focusing the menu handle while open so `Escape` dismisses cleanly.
    pub fn toggle_menu(&mut self, menu: ComposerMenu, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.toggle_menu(menu).is_some() {
            self.menu_focus.focus(window, cx);
        } else {
            self.input.update(cx, |state, cx| state.focus(window, cx));
        }
        cx.notify();
    }

    /// Toggles the Linear-dark model picker dropdown above the composer (`⇧⌘M`).
    pub fn toggle_model_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_menu(ComposerMenu::Model, window, cx);
    }

    /// Focuses the composer's prompt text input.
    pub fn focus_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |state, cx| state.focus(window, cx));
    }

    /// Returns `true` when the composer's prompt text input currently holds window focus.
    pub fn is_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.input.read(cx).focus_handle(cx).is_focused(window)
    }

    /// Closes any open composer dropdown popover, returning `true` when one was open.
    pub fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        if self.picker.close_menu() {
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Selects a specific `ModelChoice` by its catalog index in `controller.models()` and closes the menu.
    pub fn select_model(&mut self, model_idx: usize, cx: &mut Context<Self>) {
        let models = self.controller.models();
        if self.picker.select_model(model_idx, &models) && self.prewarmed {
            self.controller.cancel_prewarm();
            self.prewarmed = false;
        }
        cx.notify();
    }

    /// Selects a specific mesh machine by `machine_id` for new draft sessions and closes the menu.
    pub fn select_machine(&mut self, machine_id: String, cx: &mut Context<Self>) {
        let machines = self.controller.machines();
        self.picker.select_machine(machine_id, &machines);
        cx.notify();
    }

    /// Updates where submitted prompts are sent (an open session or a new draft).
    pub fn set_target(&mut self, target: ComposerTarget, cx: &mut Context<Self>) {
        let is_new_draft = matches!(target, ComposerTarget::NewDraft { .. });
        if !self.picker.set_target(target) {
            return;
        }
        if self.prewarmed && !is_new_draft {
            self.controller.cancel_prewarm();
            self.prewarmed = false;
        }
        cx.notify();
    }

    /// Cycles to the next available agent/model choice from the controller.
    pub fn cycle_model(&mut self, cx: &mut Context<Self>) {
        let models = self.controller.models();
        let visible = self.visible_model_choices(&models);
        self.picker.cycle_model(&models, &visible);
        cx.notify();
    }

    /// Cycles to the next known machine in the mesh.
    pub fn cycle_machine(&mut self, cx: &mut Context<Self>) {
        let machines = self.controller.machines();
        if machines.is_empty() {
            return;
        }
        self.picker.cycle_machine(&machines);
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

        self.picker.close_menu();
        self.input.update(cx, |state, cx| state.clean(window, cx));
        self.prewarmed = false;

        match self.picker.target.clone() {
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
        if let ComposerTarget::NewDraft { cwd, .. } = &self.picker.target {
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

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        if self.picker.handle_keystroke(ks) {
            self.input.update(cx, |state, cx| state.focus(window, cx));
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }

        if self.picker.open_menu == Some(ComposerMenu::Model)
            && !ks.modifiers.platform
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && !ks.modifiers.shift
        {
            let key = ks.key.as_str();
            if key.eq_ignore_ascii_case("down") || key.eq_ignore_ascii_case("arrowdown") {
                self.step_open_model_selection(1, cx);
                window.prevent_default();
                cx.stop_propagation();
            } else if key.eq_ignore_ascii_case("up") || key.eq_ignore_ascii_case("arrowup") {
                self.step_open_model_selection(-1, cx);
                window.prevent_default();
                cx.stop_propagation();
            } else if key.eq_ignore_ascii_case("enter") || key.eq_ignore_ascii_case("return") {
                self.picker.close_menu();
                self.input.update(cx, |state, cx| state.focus(window, cx));
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }
        }
    }

    fn step_open_model_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let all_models = self.controller.models();
        if all_models.is_empty() {
            return;
        }
        let visible = self.visible_model_choices(&all_models);
        if visible.is_empty() {
            return;
        }
        let active_idx = self.active_model_catalog_index(&all_models, &visible);
        let cur_pos = active_idx
            .and_then(|idx| visible.iter().position(|(c_idx, _)| *c_idx == idx))
            .unwrap_or(0);
        let len = visible.len() as isize;
        let next_pos = (cur_pos as isize + delta).rem_euclid(len) as usize;
        self.picker.selected_model_idx = visible[next_pos].0;
        self.picker.user_cycled_model = true;
        if self.prewarmed {
            self.controller.cancel_prewarm();
            self.prewarmed = false;
        }
        cx.notify();
    }

    fn existing_session_agent_and_model(&self) -> Option<(String, Option<String>, bool)> {
        let ComposerTarget::Existing {
            machine_id,
            session_id,
        } = &self.picker.target
        else {
            return None;
        };

        if let Some(open) = self
            .controller
            .open_session()
            .filter(|d| &d.row.machine_id == machine_id && &d.row.id == session_id)
        {
            let running = open.row.is_running || open.row.status == RowStatus::Working;
            let model = open
                .row
                .model
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .map(str::to_owned);
            return Some((open.row.agent, model, running));
        }

        self.controller
            .sessions()
            .into_iter()
            .find(|row| &row.machine_id == machine_id && &row.id == session_id)
            .map(|row| {
                let running = row.is_running || row.status == RowStatus::Working;
                let model = row
                    .model
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .map(str::to_owned);
                (row.agent, model, running)
            })
    }

    fn visible_model_choices(&self, all_models: &[ModelChoice]) -> Vec<(usize, ModelChoice)> {
        let agent_filter = self
            .existing_session_agent_and_model()
            .map(|(agent, _, _)| agent);
        available_models_for_agent(all_models, agent_filter.as_deref())
    }

    fn active_model_catalog_index(
        &self,
        all_models: &[ModelChoice],
        visible: &[(usize, ModelChoice)],
    ) -> Option<usize> {
        if all_models.is_empty() {
            return None;
        }
        if self.picker.user_cycled_model
            || matches!(self.picker.target, ComposerTarget::NewDraft { .. })
        {
            return Some(self.picker.selected_model_idx % all_models.len());
        }
        if let Some((_, session_model, _)) = self.existing_session_agent_and_model() {
            if let Some(model_str) = session_model {
                if let Some((idx, _)) = visible.iter().find(|(_, choice)| {
                    choice.model_id.eq_ignore_ascii_case(&model_str)
                        || choice.label.eq_ignore_ascii_case(&model_str)
                }) {
                    return Some(*idx);
                }
                return None;
            }
            return visible.first().map(|(idx, _)| *idx);
        }
        Some(self.picker.selected_model_idx % all_models.len())
    }

    fn current_model_choice(&self) -> Option<ModelChoice> {
        self.picker.current_model_choice(&self.controller.models())
    }

    fn resolved_agent_and_model(&self) -> (String, Option<String>) {
        self.picker
            .resolved_agent_and_model(&self.controller.models())
    }

    /// Resolves `(agent_id, model_chip_label, is_running)` for the active session or new draft.
    fn active_session_meta(&self) -> (String, String, bool) {
        if let Some((session_agent, session_model, running)) =
            self.existing_session_agent_and_model()
        {
            if !self.picker.user_cycled_model {
                let model_text =
                    session_model.unwrap_or_else(|| display_agent_name(&session_agent));
                return (session_agent, model_text, running);
            }
            let (agent, label) = match self.current_model_choice() {
                Some(choice) => (choice.agent, choice.label),
                None => (session_agent.clone(), display_agent_name(&session_agent)),
            };
            return (agent, label, running);
        }

        match self.current_model_choice() {
            Some(choice) => (choice.agent, choice.label, false),
            None => ("claude".to_owned(), "Sonnet 4.6".to_owned(), false),
        }
    }

    fn resolved_machine_id(&self) -> String {
        self.picker.resolved_machine_id(&self.controller.machines())
    }

    fn resolved_machine_label(&self) -> (String, bool) {
        self.picker
            .resolved_machine_label(&self.controller.machines())
    }

    fn render_model_menu_popover(
        &self,
        fallback_agent: &str,
        fallback_label: &str,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let popover_bg = if palette.dark {
            Hsla::from(rgb(0x18191D))
        } else {
            palette.bg_surface
        };

        let all_models = self.controller.models();
        let visible = self.visible_model_choices(&all_models);
        let active_idx = self.active_model_catalog_index(&all_models, &visible);

        let mut list = div()
            .id("composer-model-menu-list")
            .w_full()
            .max_h(px(264.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.0));

        if visible.is_empty() {
            list = list.child(
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .h(px(28.0))
                    .px(px(8.0))
                    .rounded(px(RADIUS_XS))
                    .bg(palette.active_pill.opacity(0.65))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .flex_1()
                            .min_w_0()
                            .child(icons::render_harness_icon_sized(
                                fallback_agent,
                                14.0,
                                &palette,
                            ))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(sans_font())
                                    .text_size(px(12.5))
                                    .text_color(palette.fg)
                                    .child(SharedString::from(fallback_label.to_owned())),
                            ),
                    )
                    .child(icons::check(palette.accent)),
            );
        } else {
            for (catalog_idx, choice) in visible {
                let is_selected = active_idx == Some(catalog_idx);
                let show_model_id = !choice.model_id.trim().is_empty()
                    && !choice.model_id.eq_ignore_ascii_case(&choice.label);

                let mut left = div()
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .flex_1()
                    .min_w_0()
                    .child(icons::render_harness_icon_sized(
                        &choice.agent,
                        14.0,
                        &palette,
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(sans_font())
                            .text_size(px(12.5))
                            .text_color(palette.fg)
                            .child(SharedString::from(choice.label.clone())),
                    );

                if show_model_id {
                    left = left.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(mono_font())
                            .text_size(px(11.0))
                            .text_color(palette.dim)
                            .child(SharedString::from(choice.model_id.clone())),
                    );
                }

                let mut right_slot = div()
                    .w(px(14.0))
                    .h(px(14.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center();
                if is_selected {
                    right_slot = right_slot.child(icons::check(palette.accent));
                }

                list = list.child(
                    div()
                        .id(("composer-model-option", catalog_idx))
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .h(px(28.0))
                        .px(px(8.0))
                        .rounded(px(RADIUS_XS))
                        .cursor_pointer()
                        .when(is_selected, |s| s.bg(palette.active_pill.opacity(0.65)))
                        .hover(move |s| s.bg(palette.hover))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select_model(catalog_idx, cx);
                            this.input.update(cx, |state, cx| state.focus(window, cx));
                        }))
                        .child(left)
                        .child(right_slot),
                );
            }
        }

        div()
            .id("composer-model-menu")
            .absolute()
            .bottom(px(36.0))
            .right(px(0.0))
            .w(px(280.0))
            .p(px(4.0))
            .rounded(px(RADIUS_MD))
            .bg(popover_bg)
            .border_1()
            .border_color(palette.border_strong)
            .shadow_md()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.close_menu(cx);
            }))
            .child(list)
            .into_any_element()
    }

    fn render_machine_menu_popover(
        &self,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let popover_bg = if palette.dark {
            Hsla::from(rgb(0x18191D))
        } else {
            palette.bg_surface
        };

        let machines: Vec<MachineSummary> = self.controller.machines();
        let selected_id = self.resolved_machine_id();

        let mut list = div()
            .id("composer-machine-menu-list")
            .w_full()
            .max_h(px(240.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.0));

        if machines.is_empty() {
            list = list.child(
                div()
                    .w_full()
                    .h(px(28.0))
                    .px(px(8.0))
                    .rounded(px(RADIUS_XS))
                    .bg(palette.active_pill.opacity(0.65))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .min_w_0()
                            .child(
                                div()
                                    .w(px(6.5))
                                    .h(px(6.5))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(palette.ok),
                            )
                            .child(
                                div()
                                    .font_family(mono_font())
                                    .text_size(px(12.5))
                                    .text_color(palette.fg)
                                    .child("local"),
                            ),
                    )
                    .child(icons::check(palette.accent)),
            );
        } else {
            for (idx, machine) in machines.into_iter().enumerate() {
                let is_selected = machine.id == selected_id;
                let machine_id = machine.id.clone();
                let dot_color = if machine.online {
                    palette.ok
                } else {
                    palette.dim
                };
                let name_color = if machine.online {
                    palette.fg
                } else {
                    palette.muted
                };

                let mut left = div()
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .w(px(6.5))
                            .h(px(6.5))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(dot_color),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(mono_font())
                            .text_size(px(12.5))
                            .text_color(name_color)
                            .child(SharedString::from(machine.name)),
                    );

                if !machine.online {
                    left = left.child(
                        div()
                            .flex_shrink_0()
                            .font_family(mono_font())
                            .text_size(px(10.5))
                            .text_color(palette.dim)
                            .child("offline"),
                    );
                }

                let mut right_slot = div()
                    .w(px(14.0))
                    .h(px(14.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center();
                if is_selected {
                    right_slot = right_slot.child(icons::check(palette.accent));
                }

                list = list.child(
                    div()
                        .id(("composer-machine-option", idx))
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .h(px(28.0))
                        .px(px(8.0))
                        .rounded(px(RADIUS_XS))
                        .cursor_pointer()
                        .when(is_selected, |s| s.bg(palette.active_pill.opacity(0.65)))
                        .hover(move |s| s.bg(palette.hover))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select_machine(machine_id.clone(), cx);
                            this.input.update(cx, |state, cx| state.focus(window, cx));
                        }))
                        .child(left)
                        .child(right_slot),
                );
            }
        }

        div()
            .id("composer-machine-menu")
            .absolute()
            .bottom(px(36.0))
            .right(px(0.0))
            .w(px(224.0))
            .p(px(4.0))
            .rounded(px(RADIUS_MD))
            .bg(popover_bg)
            .border_1()
            .border_color(palette.border_strong)
            .shadow_md()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.close_menu(cx);
            }))
            .child(list)
            .into_any_element()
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
                .text_size(px(14.0))
                .text_color(palette.fg),
        );

        let mut right_controls = div().flex().items_center().gap(px(5.0)).flex_shrink_0();

        if matches!(self.picker.target, ComposerTarget::NewDraft { .. }) {
            let (machine_label, machine_online) = self.resolved_machine_label();
            let machine_menu_open = self.picker.open_menu == Some(ComposerMenu::Machine);

            let mut machine_btn = div()
                .id("composer-machine-cycle")
                .h(px(24.0))
                .px(px(6.0))
                .rounded(px(RADIUS_XS))
                .cursor_pointer()
                .when(machine_menu_open, |s| s.bg(palette.active_pill))
                .hover(move |s| s.bg(palette.hover))
                .flex()
                .items_center()
                .gap(px(5.0))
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
                        .max_w(px(120.0))
                        .min_w_0()
                        .truncate()
                        .font_family(mono_font())
                        .text_size(px(12.5))
                        .text_color(if machine_menu_open {
                            palette.fg
                        } else {
                            palette.muted
                        })
                        .child(SharedString::from(machine_label)),
                )
                .child(icons::chevron_down(palette.dim));

            if !machine_menu_open {
                machine_btn = machine_btn.on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_menu(ComposerMenu::Machine, window, cx);
                }));
            }

            let mut machine_anchor = div().relative().flex_shrink_0().child(machine_btn);
            if machine_menu_open {
                let popover = self.render_machine_menu_popover(&palette, cx);
                machine_anchor = machine_anchor.child(deferred(popover).with_priority(8));
            }
            right_controls = right_controls.child(machine_anchor);
        }

        let model_menu_open = self.picker.open_menu == Some(ComposerMenu::Model);
        let mut model_btn = div()
            .id("composer-model-cycle")
            .h(px(24.0))
            .px(px(6.0))
            .rounded(px(RADIUS_XS))
            .cursor_pointer()
            .when(model_menu_open, |s| s.bg(palette.active_pill))
            .hover(move |s| s.bg(palette.hover).text_color(palette.fg))
            .flex()
            .items_center()
            .gap(px(5.0))
            .flex_shrink_0()
            .child(icons::render_harness_icon_sized(&agent_id, 14.0, &palette))
            .child(
                div()
                    .max_w(px(150.0))
                    .min_w_0()
                    .truncate()
                    .font_family(sans_font())
                    .text_size(px(12.5))
                    .text_color(if model_menu_open {
                        palette.fg
                    } else {
                        palette.muted
                    })
                    .child(SharedString::from(model_name.clone())),
            )
            .child(icons::chevron_down(palette.dim));

        if !model_menu_open {
            model_btn = model_btn.on_click(cx.listener(|this, _, window, cx| {
                this.toggle_menu(ComposerMenu::Model, window, cx);
            }));
        }

        let mut model_anchor = div().relative().flex_shrink_0().child(model_btn);
        if model_menu_open {
            let popover = self.render_model_menu_popover(&agent_id, &model_name, &palette, cx);
            model_anchor = model_anchor.child(deferred(popover).with_priority(8));
        }
        right_controls = right_controls.child(model_anchor);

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
                .child(icons::mic(mic_color));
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
                .cursor_pointer()
                .hover(move |s| s.bg(palette.err.opacity(0.18)).border_color(palette.err))
                .flex()
                .items_center()
                .justify_center()
                .child(icons::stop(palette.fg))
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
                .child(icons::send(send_fg))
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
            .id("composer-root")
            .relative()
            .w_full()
            .track_focus(&self.menu_focus)
            .capture_key_down(cx.listener(Self::handle_key_down))
            .flex()
            .flex_col()
            .child(container)
            .child(hints_bar)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ComposerMenu, ComposerPickerState, ComposerTarget, available_models_for_agent,
        display_agent_name,
    };
    use beep_app::state::{MachineSummary, ModelChoice};
    use gpui_kit::{Keystroke, Modifiers};

    #[test]
    fn formats_agent_names_and_filters_models_with_fallback() {
        assert_eq!(display_agent_name("claude"), "Claude");
        assert_eq!(display_agent_name("codex"), "Codex");
        assert_eq!(display_agent_name("agy"), "Antigravity");
        assert_eq!(display_agent_name("flsh"), "flsh");

        let catalog = vec![
            ModelChoice {
                agent: "claude".to_owned(),
                model_id: "claude-sonnet-4-6".to_owned(),
                label: "Claude Sonnet 4.6".to_owned(),
            },
            ModelChoice {
                agent: "claude".to_owned(),
                model_id: "claude-opus-4-6".to_owned(),
                label: "Claude Opus 4.6".to_owned(),
            },
            ModelChoice {
                agent: "agy".to_owned(),
                model_id: "gemini-3.1-pro".to_owned(),
                label: "Gemini 3.1 Pro".to_owned(),
            },
        ];

        let claude_only = available_models_for_agent(&catalog, Some("claude"));
        assert_eq!(claude_only.len(), 2);
        assert_eq!(claude_only[0].0, 0);
        assert_eq!(claude_only[1].0, 1);

        let agy_alias = available_models_for_agent(&catalog, Some("antigravity"));
        assert_eq!(agy_alias.len(), 1);
        assert_eq!(agy_alias[0].0, 2);
        assert_eq!(agy_alias[0].1.model_id, "gemini-3.1-pro");

        let fallback_all = available_models_for_agent(&catalog, Some("pi"));
        assert_eq!(fallback_all.len(), 3);

        let unfiltered = available_models_for_agent(&catalog, None);
        assert_eq!(unfiltered.len(), 3);
    }

    #[test]
    fn composer_menu_opens_selects_model_and_machine_and_closes_on_escape() {
        let models = vec![
            ModelChoice {
                agent: "claude".to_owned(),
                model_id: "claude-sonnet-4-6".to_owned(),
                label: "Claude Sonnet 4.6".to_owned(),
            },
            ModelChoice {
                agent: "codex".to_owned(),
                model_id: "gpt-5.4".to_owned(),
                label: "GPT-5.4".to_owned(),
            },
            ModelChoice {
                agent: "agy".to_owned(),
                model_id: "gemini-3.1-pro".to_owned(),
                label: "Gemini 3.1 Pro".to_owned(),
            },
        ];
        let machines = vec![
            MachineSummary {
                id: "local-box".to_owned(),
                name: "local-box".to_owned(),
                online: true,
                is_local: true,
                running_sessions: 1,
                free_disk_bytes: None,
                total_disk_bytes: None,
                platform: None,
                color_index: 0,
            },
            MachineSummary {
                id: "gpu-box".to_owned(),
                name: "gpu-box".to_owned(),
                online: true,
                is_local: false,
                running_sessions: 0,
                free_disk_bytes: None,
                total_disk_bytes: None,
                platform: None,
                color_index: 1,
            },
        ];

        let mut picker = ComposerPickerState::new(
            ComposerTarget::NewDraft {
                project_id: None,
                cwd: None,
            },
            &machines,
        );
        assert_eq!(picker.open_menu, None);
        assert_eq!(picker.resolved_machine_id(&machines), "local-box");

        // Toggle Model menu open; modified Escape or non-Escape keys do not dismiss it,
        // while plain Escape closes it.
        assert_eq!(
            picker.toggle_menu(ComposerMenu::Model),
            Some(ComposerMenu::Model)
        );
        let cmd_esc = Keystroke {
            modifiers: Modifiers {
                platform: true,
                ..Modifiers::default()
            },
            key: "escape".to_owned(),
            key_char: None,
        };
        assert!(!picker.handle_keystroke(&cmd_esc));
        assert_eq!(picker.open_menu, Some(ComposerMenu::Model));

        let plain_enter = Keystroke {
            modifiers: Modifiers::default(),
            key: "enter".to_owned(),
            key_char: None,
        };
        assert!(!picker.handle_keystroke(&plain_enter));
        assert_eq!(picker.open_menu, Some(ComposerMenu::Model));

        let plain_esc = Keystroke {
            modifiers: Modifiers::default(),
            key: "escape".to_owned(),
            key_char: None,
        };
        assert!(picker.handle_keystroke(&plain_esc));
        assert_eq!(picker.open_menu, None);
        assert!(!picker.handle_keystroke(&plain_esc));

        // Re-open Model menu, select model index 2, and verify menu closes and selection updates.
        assert_eq!(
            picker.toggle_menu(ComposerMenu::Model),
            Some(ComposerMenu::Model)
        );
        assert!(picker.select_model(2, &models));
        assert_eq!(picker.open_menu, None);
        assert!(picker.user_cycled_model);
        let (agent, model_id) = picker.resolved_agent_and_model(&models);
        assert_eq!(agent, "agy");
        assert_eq!(model_id.as_deref(), Some("gemini-3.1-pro"));

        // Switch to Machine menu, select gpu-box, and verify menu closes and machine updates.
        assert_eq!(
            picker.toggle_menu(ComposerMenu::Machine),
            Some(ComposerMenu::Machine)
        );
        assert!(picker.select_machine("gpu-box".to_owned(), &machines));
        assert_eq!(picker.open_menu, None);
        assert_eq!(picker.resolved_machine_id(&machines), "gpu-box");
        assert_eq!(
            picker.resolved_machine_label(&machines),
            ("gpu-box".to_owned(), true)
        );

        // Changing target closes any open menu and resets manual model override.
        picker.toggle_menu(ComposerMenu::Model);
        assert!(picker.set_target(ComposerTarget::Existing {
            machine_id: "local-box".to_owned(),
            session_id: "sess-1".to_owned(),
        }));
        assert_eq!(picker.open_menu, None);
        assert!(!picker.user_cycled_model);
    }
}
