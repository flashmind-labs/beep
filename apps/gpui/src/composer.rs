//! Prompt composer with model and machine pickers.

use std::path::PathBuf;

use beep_app::state::{MachineSummary, ModelChoice, SendPromptRequest, StartSessionRequest};
use beep_app::{ControllerHandle, RowStatus, VoiceState, VoiceStatus};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, EventEmitter, FocusHandle,
    Focusable as _, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke,
    ParentElement as _, Render, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, deferred, div, px, rgb,
};

use crate::icons::{self, HarnessKind, classify_harness};
use crate::theme::{BeepPalette, RADIUS_XS, mono_font, sans_font};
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

fn model_index(models: &[ModelChoice], selected: &ModelChoice) -> Option<usize> {
    models
        .iter()
        .position(|m| m.agent == selected.agent && m.model_id == selected.model_id)
}

fn matches_agent(choice: &ModelChoice, agent: &str) -> bool {
    let kind = classify_harness(agent);
    choice.agent.trim().eq_ignore_ascii_case(agent.trim())
        || (kind != HarnessKind::Other && classify_harness(&choice.agent) == kind)
}

/// Filters `(catalog_index, ModelChoice)` items for `agent_filter`, falling back to all `models`
/// when `agent_filter` is `None` or has no matching entries in `models`.
pub fn available_models_for_agent(
    models: &[ModelChoice],
    agent_filter: Option<&str>,
) -> Vec<(usize, ModelChoice)> {
    if let Some(agent) = agent_filter.map(str::trim).filter(|a| !a.is_empty()) {
        let filtered: Vec<_> = models
            .iter()
            .enumerate()
            .filter(|(_, m)| matches_agent(m, agent))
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
    selected_model: Option<ModelChoice>,
    highlighted_model: Option<ModelChoice>,
    selected_machine_id: Option<String>,
    open_menu: Option<ComposerMenu>,
}

impl ComposerPickerState {
    fn new(target: ComposerTarget, machines: &[MachineSummary]) -> Self {
        let default_machine = machines.iter().find(|m| m.is_local).map(|m| m.id.clone());
        Self {
            target,
            selected_model: None,
            highlighted_model: None,
            selected_machine_id: default_machine,
            open_menu: None,
        }
    }

    fn toggle_menu(&mut self, menu: ComposerMenu) -> Option<ComposerMenu> {
        self.highlighted_model = None;
        if self.open_menu == Some(menu) {
            self.open_menu = None;
        } else {
            self.open_menu = Some(menu);
        }
        self.open_menu
    }

    fn close_menu(&mut self) -> bool {
        self.highlighted_model = None;
        self.open_menu.take().is_some()
    }

    fn handle_keystroke(&mut self, ks: &Keystroke) -> bool {
        if self.open_menu.is_some()
            && !ks.modifiers.platform
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && (ks.key.eq_ignore_ascii_case("escape") || ks.key.eq_ignore_ascii_case("esc"))
        {
            self.close_menu()
        } else {
            false
        }
    }

    fn select_model(&mut self, model_idx: usize, models: &[ModelChoice]) -> bool {
        self.close_menu();
        let Some(choice) = models.get(model_idx) else {
            return false;
        };
        if matches!(self.target, ComposerTarget::NewDraft { .. }) {
            self.selected_model = Some(choice.clone());
        }
        true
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
        self.close_menu();
        self.target = target;
        true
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

    fn draft_model_index(&self, models: &[ModelChoice]) -> Option<usize> {
        self.selected_model
            .as_ref()
            .and_then(|choice| model_index(models, choice))
            .or_else(|| (!models.is_empty()).then_some(0))
    }

    fn current_model_choice<'a>(&self, models: &'a [ModelChoice]) -> Option<&'a ModelChoice> {
        self.draft_model_index(models)
            .and_then(|idx| models.get(idx))
    }

    fn resolved_agent_and_model(&self, models: &[ModelChoice]) -> (String, Option<String>) {
        match self.current_model_choice(models) {
            Some(choice) => (choice.agent.clone(), Some(choice.model_id.clone())),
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
    menu_scroll: ScrollHandle,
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
                InputEvent::Focus | InputEvent::Blur => cx.notify(),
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

        let picker = ComposerPickerState::new(target, &controller.machines_arc());

        Self {
            controller,
            input,
            placeholder: initial_placeholder,
            voice_controls,
            picker,
            menu_focus: cx.focus_handle(),
            menu_scroll: ScrollHandle::new(),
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
            self.menu_scroll = ScrollHandle::new();
            if menu == ComposerMenu::Model {
                let (agent, _, _) = self.active_session_meta();
                if !self
                    .controller
                    .models_arc()
                    .iter()
                    .any(|m| matches_agent(m, &agent))
                {
                    let machine = match &self.picker.target {
                        ComposerTarget::Existing { machine_id, .. } => machine_id.clone(),
                        ComposerTarget::NewDraft { .. } => self.resolved_machine_id(),
                    };
                    self.controller.refresh_models_for_session(machine, agent);
                }
            }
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

    /// Selects a specific `ModelChoice` by its catalog index in `controller.models_arc()` and closes the menu.
    pub fn select_model(&mut self, model_idx: usize, cx: &mut Context<Self>) {
        let models = self.controller.models_arc();
        if self.picker.select_model(model_idx, &models) {
            if let ComposerTarget::Existing {
                machine_id,
                session_id,
            } = &self.picker.target
            {
                let choice = &models[model_idx];
                if self
                    .existing_session_agent_and_model()
                    .is_some_and(|(agent, _, _)| matches_agent(choice, &agent))
                {
                    self.controller.configure_session_model(
                        machine_id.clone(),
                        session_id.clone(),
                        choice.model_id.clone(),
                    );
                }
            }
            if self.prewarmed {
                self.controller.cancel_prewarm();
                self.prewarmed = false;
            }
        }
        cx.notify();
    }

    /// Selects a specific mesh machine by `machine_id` for new draft sessions and closes the menu.
    pub fn select_machine(&mut self, machine_id: String, cx: &mut Context<Self>) {
        let machines = self.controller.machines_arc();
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
        if let Some(idx) = self.next_model_index(&self.controller.models_arc(), 1) {
            self.select_model(idx, cx);
        }
    }

    /// Cycles to the next known machine in the mesh.
    pub fn cycle_machine(&mut self, cx: &mut Context<Self>) {
        let machines = self.controller.machines_arc();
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
                    .open_session_arc()
                    .filter(|open| open.row.machine_id == machine_id && open.row.id == session_id)
                    .and_then(|open| {
                        open.pending_question
                            .as_ref()
                            .filter(|q| q.allow_free_text)
                            .map(|q| q.id.clone())
                    });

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
                if let Some(choice) = &self.picker.highlighted_model
                    && let Some(idx) = model_index(&self.controller.models_arc(), choice)
                {
                    self.select_model(idx, cx);
                } else {
                    self.picker.close_menu();
                }
                self.input.update(cx, |state, cx| state.focus(window, cx));
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }
        }
    }

    fn step_open_model_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let models = self.controller.models_arc();
        self.picker.highlighted_model = self
            .next_model_index(&models, delta)
            .map(|idx| models[idx].clone());
        cx.notify();
    }

    fn next_model_index(&self, models: &[ModelChoice], delta: isize) -> Option<usize> {
        let (visible, active) = self.model_options(models);
        if visible.is_empty() {
            return None;
        }
        let position = visible.iter().position(|(idx, _)| Some(*idx) == active);
        let next = match position {
            Some(pos) => (pos as isize + delta).rem_euclid(visible.len() as isize) as usize,
            None if delta < 0 => visible.len() - 1,
            None => 0,
        };
        if visible.len() > MENU_ROWS {
            self.menu_scroll.scroll_to_item(next);
        }
        Some(visible[next].0)
    }

    fn existing_session_agent_and_model(&self) -> Option<(String, Option<String>, bool)> {
        let ComposerTarget::Existing {
            machine_id,
            session_id,
        } = &self.picker.target
        else {
            return None;
        };
        let open = self.controller.open_session_arc();
        let sessions = self.controller.sessions_arc();
        let matches =
            |row: &beep_app::SessionRow| &row.machine_id == machine_id && &row.id == session_id;
        let row = open
            .as_ref()
            .map(|detail| &detail.row)
            .filter(|row| matches(row))
            .or_else(|| sessions.iter().find(|row| matches(row)))?;
        let running = row.is_running || row.status == RowStatus::Working;
        let model = row
            .model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_owned);
        Some((row.agent.clone(), model, running))
    }

    fn model_options<'a>(
        &self,
        models: &'a [ModelChoice],
    ) -> (Vec<(usize, &'a ModelChoice)>, Option<usize>) {
        let session = self.existing_session_agent_and_model();
        let visible: Vec<_> = models
            .iter()
            .enumerate()
            .filter(|(_, choice)| match &self.picker.target {
                ComposerTarget::Existing { .. } => session
                    .as_ref()
                    .is_some_and(|(agent, _, _)| matches_agent(choice, agent)),
                ComposerTarget::NewDraft { .. } => true,
            })
            .collect();
        let active = self
            .picker
            .highlighted_model
            .as_ref()
            .and_then(|choice| model_index(models, choice))
            .or_else(|| match session {
                Some((_, Some(model), _)) => visible
                    .iter()
                    .find(|(_, m)| {
                        m.model_id.eq_ignore_ascii_case(&model)
                            || m.label.eq_ignore_ascii_case(&model)
                    })
                    .map(|(idx, _)| *idx),
                Some(_) => visible.first().map(|(idx, _)| *idx),
                None => self.picker.draft_model_index(models),
            });
        (visible, active)
    }

    fn resolved_agent_and_model(&self) -> (String, Option<String>) {
        self.picker
            .resolved_agent_and_model(&self.controller.models_arc())
    }

    fn active_session_meta(&self) -> (String, String, bool) {
        let models = self.controller.models_arc();
        if let Some((agent, model, running)) = self.existing_session_agent_and_model() {
            let label = model
                .map(|id| {
                    models
                        .iter()
                        .find(|m| matches_agent(m, &agent) && m.model_id.eq_ignore_ascii_case(&id))
                        .map(|m| m.label.clone())
                        .unwrap_or(id)
                })
                .unwrap_or_else(|| display_agent_name(&agent));
            return (agent, label, running);
        }
        match self.picker.current_model_choice(&models) {
            Some(choice) => (choice.agent.clone(), choice.label.clone(), false),
            None => ("claude".to_owned(), "Claude".to_owned(), false),
        }
    }

    fn resolved_machine_id(&self) -> String {
        self.picker
            .resolved_machine_id(&self.controller.machines_arc())
    }

    fn resolved_machine_label(&self) -> (String, bool) {
        self.picker
            .resolved_machine_label(&self.controller.machines_arc())
    }

    fn render_model_menu_popover(
        &self,
        fallback_agent: &str,
        fallback_label: &str,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let models = self.controller.models_arc();
        let (visible, active) = self.model_options(&models);
        let mut list = self.menu_list("composer-model-menu-list", visible.len());
        if visible.is_empty() {
            list = list.child(menu_row(
                icons::render_harness_icon_sized(fallback_agent, 14.0, palette),
                fallback_label,
                None,
                true,
                palette,
            ));
        }
        for (index, choice) in visible {
            let detail = (!choice.model_id.eq_ignore_ascii_case(&choice.label))
                .then_some(choice.model_id.as_str());
            let catalog = models.clone();
            list = list.child(
                menu_row(
                    icons::render_harness_icon_sized(&choice.agent, 14.0, palette),
                    &choice.label,
                    detail,
                    active == Some(index),
                    palette,
                )
                .id(("composer-model-option", index))
                .debug_selector(|| choice.model_id.clone())
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    // A background catalog refresh can move the clicked row.
                    if let Some(idx) = model_index(&this.controller.models_arc(), &catalog[index]) {
                        this.select_model(idx, cx);
                    }
                    this.focus_input(window, cx);
                })),
            );
        }
        self.menu_panel("composer-model-menu", "MODEL", 280.0, list, palette, cx)
    }

    fn render_machine_menu_popover(
        &self,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let machines = self.controller.machines_arc();
        let selected = self.picker.resolved_machine_id(&machines);
        let mut list = self.menu_list("composer-machine-menu-list", machines.len());
        let dot = |online| {
            div()
                .size(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(if online { palette.ok } else { palette.dim })
                .into_any_element()
        };
        if machines.is_empty() {
            list = list.child(menu_row(dot(true), "local", None, true, palette));
        }
        for (idx, machine) in machines.iter().enumerate() {
            let id = machine.id.clone();
            let detail = if !machine.online {
                Some("offline")
            } else {
                machine.is_local.then_some("local")
            };
            list = list.child(
                menu_row(
                    dot(machine.online),
                    &machine.name,
                    detail,
                    id == selected,
                    palette,
                )
                .id(("composer-machine-option", idx))
                .debug_selector(|| machine.id.clone())
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_machine(id.clone(), cx);
                    this.focus_input(window, cx);
                })),
            );
        }
        self.menu_panel("composer-machine-menu", "MACHINE", 224.0, list, palette, cx)
    }

    fn menu_list(&self, id: &'static str, count: usize) -> Stateful<Div> {
        // Deferred scroll masks need a definite viewport. Short menus size to their rows.
        div()
            .id(id)
            .w_full()
            .flex()
            .flex_col()
            .gap(px(MENU_GAP))
            .when(count > MENU_ROWS, |list| {
                let height = (ROW_HEIGHT + MENU_GAP) * MENU_ROWS as f32 - MENU_GAP;
                list.h(px(height))
                    .overflow_y_scroll()
                    .track_scroll(&self.menu_scroll)
            })
    }

    fn menu_panel(
        &self,
        id: &'static str,
        heading: &'static str,
        width: f32,
        list: Stateful<Div>,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (background, border, dim) = if palette.dark {
            (
                Hsla::from(rgb(0x18191E)).opacity(0.98),
                Hsla::from(rgb(0xffffff)).opacity(0.11),
                Hsla::from(rgb(0x666b76)),
            )
        } else {
            (palette.bg_surface, palette.border_strong, palette.dim)
        };
        div()
            .id(id)
            .absolute()
            .bottom(px(36.0))
            .right(px(0.0))
            .w(px(width))
            .p(px(5.0))
            .rounded(px(9.0))
            .bg(background)
            .border_1()
            .border_color(border)
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.close_menu(cx);
            }))
            .child(
                div()
                    .px(px(9.0))
                    .py(px(4.0))
                    .font_family(mono_font())
                    .text_size(px(10.0))
                    .text_color(dim)
                    .child(heading),
            )
            .child(list)
            .into_any_element()
    }
}

const MENU_ROWS: usize = 14;
const ROW_HEIGHT: f32 = 30.0;
const MENU_GAP: f32 = 2.0;

fn menu_row(
    icon: AnyElement,
    label: &str,
    detail: Option<&str>,
    selected: bool,
    palette: &BeepPalette,
) -> Div {
    let (fg, fill) = if palette.dark {
        (
            Hsla::from(rgb(0xe6e8ec)),
            Hsla::from(rgb(0xffffff)).opacity(0.065),
        )
    } else {
        (palette.fg, palette.hover)
    };
    div()
        .w_full()
        .min_w_0()
        .h(px(ROW_HEIGHT))
        .flex_shrink_0()
        .px(px(9.0))
        .rounded(px(6.0))
        .flex()
        .items_center()
        .gap(px(7.0))
        .when(selected, |row| row.bg(fill))
        .hover(move |row| row.bg(fill))
        .child(icon)
        .child(
            div()
                .debug_selector(|| format!("picker-label-{label}"))
                .min_w_0()
                .truncate()
                .font_family(sans_font())
                .text_size(px(12.5))
                .text_color(fg)
                .child(label.to_owned()),
        )
        .when_some(detail, |row, text| {
            row.child(
                div()
                    .min_w_0()
                    .max_w(px(95.0))
                    .truncate()
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child(text.to_owned()),
            )
        })
        .child(div().flex_1())
        .child(
            div()
                .size(px(14.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .when(selected, |slot| slot.child(icons::check(palette.accent))),
        )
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
            Hsla::from(rgb(0x141519)).opacity(0.96)
        } else {
            palette.elevated
        };
        let bar_border = if self.is_input_focused(window, cx) {
            palette.accent.opacity(0.50)
        } else if palette.dark {
            Hsla::from(rgb(0xffffff)).opacity(0.09)
        } else {
            palette.border
        };

        let muted = if palette.dark {
            Hsla::from(rgb(0x8a8f98))
        } else {
            palette.muted
        };
        let hint_color = if palette.dark {
            Hsla::from(rgb(0x5e636d))
        } else {
            palette.dim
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
            .child(icons::render_glyph(icons::UiGlyph::Plus, 15.0, muted));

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
                .debug_selector(|| "machine-picker".into())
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
                machine_anchor = machine_anchor.child(deferred(popover).with_priority(20));
            }
            right_controls = right_controls.child(machine_anchor);
        }

        let model_menu_open = self.picker.open_menu == Some(ComposerMenu::Model);
        let mut model_btn = div()
            .id("composer-model-cycle")
            .debug_selector(|| "model-picker".into())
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
            model_anchor = model_anchor.child(deferred(popover).with_priority(20));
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
                muted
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
        let enabled = has_text || show_stop;
        let (action_bg, action_fg) = if enabled {
            (Hsla::from(rgb(0xe6e8ec)), Hsla::from(rgb(0x141519)))
        } else if palette.dark {
            (Hsla::from(rgb(0xffffff)).opacity(0.06), palette.dim)
        } else {
            (palette.active_pill, palette.dim)
        };
        let send_or_stop_btn = div()
            .id("composer-send-btn")
            .debug_selector(|| "composer-action".into())
            .size(px(26.0))
            .flex_shrink_0()
            .rounded(px(6.0))
            .bg(action_bg)
            .flex()
            .items_center()
            .justify_center()
            .when(enabled, |button| {
                button
                    .cursor_pointer()
                    .hover(move |s| s.bg(action_bg.opacity(0.9)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if show_stop {
                            if let ComposerTarget::Existing {
                                machine_id,
                                session_id,
                            } = &this.picker.target
                            {
                                this.controller
                                    .stop_session(machine_id.clone(), session_id.clone());
                            }
                        } else {
                            this.submit(window, cx);
                        }
                    }))
            })
            .child(if show_stop {
                icons::stop(action_fg)
            } else {
                icons::send(action_fg)
            });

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
            .min_h(px(44.0))
            .flex()
            .items_center()
            .rounded(px(10.0))
            .shadow_sm()
            .bg(bar_bg)
            .border_1()
            .border_color(bar_border)
            .px(px(12.0))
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
            .pt(px(5.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(hint_color)
                    .child(hints_left_text),
            )
            .child(
                div()
                    .id("composer-hints-show-more")
                    .flex_shrink_0()
                    .cursor_pointer()
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(hint_color)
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

    #[cfg(debug_assertions)]
    #[gpui_kit::test]
    fn select_model_from_existing_session_menu_and_stop(cx: &mut gpui_kit::TestAppContext) {
        use super::Composer;
        use beep_app::{AppController, AppPaths, NullSink, RowStatus};
        use gpui_kit::{
            AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
            Window, div, px,
        };
        use std::sync::Arc;

        struct TestView(Entity<Composer>);
        impl Render for TestView {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .justify_end()
                    .child(self.0.clone())
            }
        }

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let dir = tempfile::tempdir().expect("preview directory");
        let controller = AppController::start_offline_preview(
            AppPaths::new(dir.path().to_path_buf()).expect("paths"),
            Arc::new(NullSink),
            runtime.handle().clone(),
        )
        .expect("preview controller");
        let sessions = controller.sessions_arc();
        let row = sessions
            .iter()
            .find(|row| {
                row.status == RowStatus::Working
                    && row.model.as_deref() == Some("claude-sonnet-4-6")
            })
            .expect("working session");
        controller.select_session(row.machine_id.clone(), row.id.clone());
        let target = ComposerTarget::Existing {
            machine_id: row.machine_id.clone(),
            session_id: row.id.clone(),
        };
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply_beep_theme(true, cx);
        });
        let handle = controller.clone();
        let (root, cx) = cx.add_window_view(move |window, cx| {
            TestView(cx.new(|cx| Composer::new(handle, target, window, cx)))
        });
        let composer = root.update(cx, |view, _| view.0.clone());
        let trigger = cx.debug_bounds("model-picker").expect("model chip");
        cx.simulate_click(trigger.center(), Modifiers::default());
        let current = cx.debug_bounds("claude-sonnet-4-6").expect("current model");
        let choice = cx.debug_bounds("claude-opus-4-6").expect("other model");
        let label = cx
            .debug_bounds("picker-label-Claude Opus 4.6")
            .expect("model text");
        assert!(label.size.width > px(0.0) && label.size.height > px(0.0));
        assert!(choice.contains(&label.center()));
        assert_eq!(choice.size.height, px(30.0));
        assert!(current.bottom() <= choice.top() && choice.bottom() < trigger.top());
        assert!(cx.debug_bounds("gpt-5.4").is_none());
        cx.simulate_click(choice.center(), Modifiers::default());
        assert_eq!(
            controller
                .open_session_arc()
                .expect("selected")
                .row
                .model
                .as_deref(),
            Some("claude-opus-4-6")
        );
        assert_eq!(
            composer.update(cx, |composer, _| composer.open_menu()),
            None
        );
        let trigger = cx.debug_bounds("model-picker").expect("model chip");
        cx.simulate_click(trigger.center(), Modifiers::default());
        cx.simulate_keystrokes("up enter");
        assert_eq!(
            controller.open_session_arc().expect("selected").row.model,
            row.model
        );
        let stop = cx.debug_bounds("composer-action").expect("stop button");
        cx.simulate_click(stop.center(), Modifiers::default());
        assert_eq!(
            controller.open_session_arc().expect("selected").row.status,
            RowStatus::Idle
        );

        composer.update(cx, |composer, cx| {
            composer.set_target(
                ComposerTarget::NewDraft {
                    project_id: None,
                    cwd: None,
                },
                cx,
            )
        });
        cx.run_until_parked();
        let machine = cx.debug_bounds("machine-picker").expect("machine chip");
        cx.simulate_click(machine.center(), Modifiers::default());
        let remote = cx.debug_bounds("gpu-box-preview").expect("remote machine");
        assert_eq!(remote.size.height, px(30.0));
        cx.simulate_click(remote.center(), Modifiers::default());
        assert_eq!(
            composer.update(cx, |composer, _| composer.resolved_machine_id()),
            "gpu-box-preview"
        );
    }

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
        assert_eq!(picker.selected_model.as_ref(), Some(&models[2]));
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

        // Changing target closes the menu and clears the keyboard highlight.
        picker.toggle_menu(ComposerMenu::Model);
        assert!(picker.set_target(ComposerTarget::Existing {
            machine_id: "local-box".to_owned(),
            session_id: "sess-1".to_owned(),
        }));
        assert_eq!(picker.open_menu, None);
        assert_eq!(picker.highlighted_model, None);
    }
}
