//! Quick-access floating Beep Bar GPUI entity (`640x420` frameless popup window).
//!
//! Triggered by global hotkey or tray `Open Bar` with zero entrance animation.
//! Renders a sleek `#131416` Linear-dark floating bar with a `1px` `#2d2f36` hairline border,
//! crisp prompt input + subtle send control, bare 2x HiDPI SVG harness icons, and
//! `FontWeight::NORMAL` session rows with zero boxed text pills.

use beep_app::{RowStatus, SessionRow};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, Context, ElementId, Entity, EventEmitter, FontWeight,
    Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    WindowBackgroundAppearance, WindowBounds, WindowDecorations, WindowKind, WindowOptions, div,
    px, rgb, size,
};

use crate::icons::{self, UiGlyph, render_harness_icon_sized};
use crate::palette_view::{score_text, step_selection_index};
use crate::status::render_status_indicator;
use crate::theme::{BeepPalette, RADIUS_LG, RADIUS_SM, RADIUS_XS, mono_font, sans_font};

/// Fixed width of the floating Quick Bar window (`640px`).
pub const QUICK_BAR_WIDTH_PX: f32 = 640.0;

/// Fixed height of the floating Quick Bar window (`420px`).
pub const QUICK_BAR_HEIGHT_PX: f32 = 420.0;

/// Maximum number of ranked rows displayed in the Quick Bar list.
pub const QUICK_BAR_MAX_RESULTS: usize = 24;

/// Size of bare 2x HiDPI harness vector marks inside Quick Bar session rows (`15px`).
const HARNESS_ROW_ICON_PX: f32 = 15.0;

/// Events emitted by [`QuickBar`] to the window/workspace coordinator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuickBarEvent {
    OpenSession {
        machine_id: String,
        session_id: String,
    },
    StartPrompt(String),
    OpenMainWindow,
    Dismiss,
}

/// Action carried by a single row in the Quick Bar results list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuickBarAction {
    OpenSession {
        machine_id: String,
        session_id: String,
    },
    StartPrompt(String),
    OpenMainWindow,
}

impl QuickBarAction {
    /// Converts a selected row action into the corresponding [`QuickBarEvent`].
    pub fn into_event(self) -> QuickBarEvent {
        match self {
            Self::OpenSession {
                machine_id,
                session_id,
            } => QuickBarEvent::OpenSession {
                machine_id,
                session_id,
            },
            Self::StartPrompt(prompt) => QuickBarEvent::StartPrompt(prompt),
            Self::OpenMainWindow => QuickBarEvent::OpenMainWindow,
        }
    }
}

/// One ranked row displayed inside [`QuickBar`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickBarEntry {
    pub title: String,
    pub subtitle: Option<String>,
    pub badge: &'static str,
    pub status: RowStatus,
    pub action: QuickBarAction,
    pub score: i32,
}

/// Builds centered `640x420` frameless popup [`WindowOptions`] for opening [`QuickBar`]
/// with zero entrance animation.
pub fn quick_bar_window_options(cx: &App) -> WindowOptions {
    let bounds = Bounds::centered(
        None,
        size(px(QUICK_BAR_WIDTH_PX), px(QUICK_BAR_HEIGHT_PX)),
        cx,
    );

    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        focus: true,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: true,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Opaque,
        window_decorations: Some(WindowDecorations::Client),
        ..WindowOptions::default()
    }
}

/// Ranks sessions and quick-prompt actions for the current Quick Bar `query`.
///
/// - Empty query: lists active and recent sessions ordered by status priority (`NeedsYou` first)
///   and `updated_ms`, followed by an `"Open main Beep window"` row.
/// - Non-empty query: ranks matching sessions via `score_text` and appends a `"Start new session"`
///   prompt row (which becomes index `0` whenever no existing session matches `query`).
pub fn rank_quick_bar_entries(query: &str, sessions: &[SessionRow]) -> Vec<QuickBarEntry> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return default_quick_bar_entries(sessions);
    }

    let needle = trimmed.to_ascii_lowercase();
    let mut matched = Vec::new();

    for session in sessions {
        let title_score = score_text(&needle, &session.title);
        let project_score = session
            .project_name
            .as_deref()
            .and_then(|p| score_text(&needle, p))
            .map(|s| s - 120);
        let branch_score = session
            .branch
            .as_deref()
            .and_then(|b| score_text(&needle, b))
            .map(|s| s - 135);
        let doing_score = session
            .doing
            .as_deref()
            .and_then(|d| score_text(&needle, d))
            .map(|s| s - 145);
        let machine_score = score_text(&needle, &session.machine_name).map(|s| s - 155);

        let best = [
            title_score,
            project_score,
            branch_score,
            doing_score,
            machine_score,
        ]
        .into_iter()
        .flatten()
        .max();

        if let Some(base_score) = best {
            matched.push(session_to_bar_entry(
                session,
                base_score + status_priority_bonus(session.status),
            ));
        }
    }

    matched.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.title.cmp(&b.title)));
    matched.truncate(QUICK_BAR_MAX_RESULTS.saturating_sub(1));

    matched.push(QuickBarEntry {
        title: format!("Start new session: {trimmed}"),
        subtitle: Some("Dispatch as a new coding session prompt".to_owned()),
        badge: "Prompt",
        status: RowStatus::Idle,
        action: QuickBarAction::StartPrompt(trimmed.to_owned()),
        score: -1,
    });

    matched
}

/// Resolves the event emitted when `Enter` is pressed in [`QuickBar`].
pub fn resolve_quick_bar_enter(
    query: &str,
    entries: &[QuickBarEntry],
    selected_index: usize,
) -> Option<QuickBarEvent> {
    if let Some(entry) = entries.get(selected_index) {
        return Some(entry.action.clone().into_event());
    }

    let trimmed = query.trim();
    if !trimmed.is_empty() {
        return Some(QuickBarEvent::StartPrompt(trimmed.to_owned()));
    }

    None
}

fn default_quick_bar_entries(sessions: &[SessionRow]) -> Vec<QuickBarEntry> {
    let mut ordered: Vec<&SessionRow> = sessions.iter().collect();
    ordered.sort_by(|a, b| {
        status_priority_bonus(b.status)
            .cmp(&status_priority_bonus(a.status))
            .then_with(|| b.updated_ms.cmp(&a.updated_ms))
            .then_with(|| a.title.cmp(&b.title))
    });

    let limit = QUICK_BAR_MAX_RESULTS.saturating_sub(1);
    let mut out = Vec::with_capacity(ordered.len().min(limit) + 1);

    for (idx, session) in ordered.into_iter().take(limit).enumerate() {
        let score = 1_000 + status_priority_bonus(session.status) - (idx as i32);
        out.push(session_to_bar_entry(session, score));
    }

    out.push(QuickBarEntry {
        title: "Open main Beep window".to_owned(),
        subtitle: Some("Bring the primary workspace window to the front".to_owned()),
        badge: "Window",
        status: RowStatus::Idle,
        action: QuickBarAction::OpenMainWindow,
        score: 0,
    });

    out
}

fn session_to_bar_entry(session: &SessionRow, score: i32) -> QuickBarEntry {
    let badge = match session.status {
        RowStatus::NeedsYou => "Needs you",
        RowStatus::Failed => "Failed",
        RowStatus::Working => "Working",
        RowStatus::Unread => "Unread",
        RowStatus::Idle => "Session",
    };

    QuickBarEntry {
        title: session.title.clone(),
        subtitle: Some(format_session_context(session)),
        badge,
        status: session.status,
        action: QuickBarAction::OpenSession {
            machine_id: session.machine_id.clone(),
            session_id: session.id.clone(),
        },
        score,
    }
}

fn format_session_context(session: &SessionRow) -> String {
    let mut parts = Vec::with_capacity(3);
    if let Some(project) = session
        .project_name
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        parts.push(project.to_owned());
    }
    parts.push(session.machine_name.clone());
    if let Some(doing) = session
        .doing
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
    {
        parts.push(doing.to_owned());
    } else if !session.updated_label.trim().is_empty() {
        parts.push(session.updated_label.clone());
    }
    parts.join(" · ")
}

const fn status_priority_bonus(status: RowStatus) -> i32 {
    match status {
        RowStatus::NeedsYou => 45,
        RowStatus::Failed => 34,
        RowStatus::Working => 26,
        RowStatus::Unread => 16,
        RowStatus::Idle => 0,
    }
}

fn bar_surface_colors(palette: &BeepPalette) -> (Hsla, Hsla, Hsla) {
    if palette.dark {
        (
            Hsla::from(rgb(0x131416)),
            Hsla::from(rgb(0x2D2F36)),
            Hsla::from(rgb(0x212226)),
        )
    } else {
        (palette.bg_surface, palette.border_strong, palette.border)
    }
}

fn send_control_colors(has_text: bool, palette: &BeepPalette) -> (Hsla, Hsla, Hsla) {
    if has_text {
        let accent = if palette.dark {
            Hsla::from(rgb(0x5E6AD2))
        } else {
            palette.accent
        };
        (accent, accent.opacity(0.9), Hsla::from(rgb(0xFFFFFF)))
    } else {
        let transparent = palette.bg_sidebar.opacity(0.0);
        (transparent, transparent, palette.dim.opacity(0.55))
    }
}

fn find_session<'a>(
    sessions: &'a [SessionRow],
    machine_id: &str,
    session_id: &str,
) -> Option<&'a SessionRow> {
    sessions
        .iter()
        .find(|s| s.id == session_id && s.machine_id == machine_id)
}

/// Floating `640x420` Quick Bar GPUI entity for instant session switching and prompt dispatch.
pub struct QuickBar {
    input: Entity<InputState>,
    sessions: Vec<SessionRow>,
    entries: Vec<QuickBarEntry>,
    selected_index: usize,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<QuickBarEvent> for QuickBar {}

impl QuickBar {
    /// Creates a focused `QuickBar` initialized with `sessions`.
    pub fn new(sessions: Vec<SessionRow>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search active sessions or type a prompt to start...")
        });
        input.update(cx, |state, cx| state.focus(window, cx));

        let sub = cx.subscribe_in(
            &input,
            window,
            |this, state, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let q = state.read(cx).value().to_string();
                    this.recompute_entries(&q);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    let _ = this.confirm(window, cx);
                }
                InputEvent::Focus | InputEvent::Blur => {}
            },
        );

        let entries = rank_quick_bar_entries("", &sessions);

        Self {
            input,
            sessions,
            entries,
            selected_index: 0,
            _subscriptions: vec![sub],
        }
    }

    /// Creates an empty focused `QuickBar`.
    pub fn new_empty(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new(Vec::new(), window, cx)
    }

    /// Replaces the session snapshot and recomputes ranked entries for the active query.
    pub fn set_sessions(&mut self, sessions: Vec<SessionRow>, cx: &mut Context<Self>) {
        self.sessions = sessions;
        let query = self.input.read(cx).value().to_string();
        self.entries = rank_quick_bar_entries(&query, &self.sessions);
        if self.selected_index >= self.entries.len() {
            self.selected_index = 0;
        }
        cx.notify();
    }

    /// Clears the input field, loads fresh `sessions`, resets selection to row 0, and focuses input.
    pub fn reset_and_focus(
        &mut self,
        sessions: Vec<SessionRow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sessions = sessions;
        self.selected_index = 0;
        self.input.update(cx, |state, cx| {
            state.clean(window, cx);
            state.focus(window, cx);
        });
        self.entries = rank_quick_bar_entries("", &self.sessions);
        cx.notify();
    }

    /// Focuses the Quick Bar text input.
    pub fn focus_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |state, cx| state.focus(window, cx));
    }

    /// Current raw search or prompt text inside the input field.
    pub fn query(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    /// Current ranked list of Quick Bar rows.
    pub fn entries(&self) -> &[QuickBarEntry] {
        &self.entries
    }

    /// Zero-based index of the currently highlighted row.
    pub const fn selected_index(&self) -> usize {
        self.selected_index
    }

    /// Moves selection down by one row with wraparound.
    pub fn select_next(&mut self, cx: &mut Context<Self>) {
        self.selected_index = step_selection_index(self.selected_index, self.entries.len(), true);
        cx.notify();
    }

    /// Moves selection up by one row with wraparound.
    pub fn select_prev(&mut self, cx: &mut Context<Self>) {
        self.selected_index = step_selection_index(self.selected_index, self.entries.len(), false);
        cx.notify();
    }

    /// Confirms the highlighted row (opening a session, starting a prompt, or opening the main window).
    pub fn confirm(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<QuickBarEvent> {
        let query = self.input.read(cx).value().to_string();
        let event = resolve_quick_bar_enter(&query, &self.entries, self.selected_index)?;
        self.input.update(cx, |state, cx| state.clean(window, cx));
        self.recompute_entries("");
        cx.emit(event.clone());
        cx.notify();
        Some(event)
    }

    /// Forces dispatch of the current non-empty input text as [`QuickBarEvent::StartPrompt`].
    pub fn submit_prompt(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<QuickBarEvent> {
        let trimmed = self.input.read(cx).value().trim().to_owned();
        if trimmed.is_empty() {
            return None;
        }
        let event = QuickBarEvent::StartPrompt(trimmed);
        self.input.update(cx, |state, cx| state.clean(window, cx));
        self.recompute_entries("");
        cx.emit(event.clone());
        cx.notify();
        Some(event)
    }

    /// Emits [`QuickBarEvent::OpenMainWindow`].
    pub fn open_main_window(&mut self, cx: &mut Context<Self>) {
        cx.emit(QuickBarEvent::OpenMainWindow);
        cx.notify();
    }

    /// Emits [`QuickBarEvent::Dismiss`] so the host hides or closes the Quick Bar window.
    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        cx.emit(QuickBarEvent::Dismiss);
        cx.notify();
    }

    fn execute_index(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx < self.entries.len() {
            self.selected_index = idx;
            let _ = self.confirm(window, cx);
        }
    }

    fn recompute_entries(&mut self, query: &str) {
        self.entries = rank_quick_bar_entries(query, &self.sessions);
        self.selected_index = 0;
    }

    fn handle_key_capture(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        match ks.key.as_str() {
            "up" => {
                window.prevent_default();
                cx.stop_propagation();
                self.select_prev(cx);
            }
            "down" => {
                window.prevent_default();
                cx.stop_propagation();
                self.select_next(cx);
            }
            "enter" => {
                window.prevent_default();
                cx.stop_propagation();
                if (ks.modifiers.platform || ks.modifiers.control)
                    && !self.input.read(cx).value().trim().is_empty()
                {
                    let _ = self.submit_prompt(window, cx);
                } else {
                    let _ = self.confirm(window, cx);
                }
            }
            "o" if (ks.modifiers.platform || ks.modifiers.control) && !ks.modifiers.shift => {
                window.prevent_default();
                cx.stop_propagation();
                self.open_main_window(cx);
            }
            "escape" => {
                window.prevent_default();
                cx.stop_propagation();
                self.dismiss(cx);
            }
            _ => {}
        }
    }

    fn render_entry_row(
        &self,
        idx: usize,
        entry: &QuickBarEntry,
        is_selected: bool,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let row_id = ElementId::Name(SharedString::from(format!("quick-bar-row-{idx}")));

        let matched_session = match &entry.action {
            QuickBarAction::OpenSession {
                machine_id,
                session_id,
            } => find_session(&self.sessions, machine_id, session_id),
            QuickBarAction::StartPrompt(_) | QuickBarAction::OpenMainWindow => None,
        };

        let leading = match &entry.action {
            QuickBarAction::OpenSession { .. } => {
                let agent = matched_session
                    .map(|s| s.agent.as_str())
                    .filter(|a| !a.trim().is_empty())
                    .unwrap_or("claude");
                render_harness_icon_sized(agent, HARNESS_ROW_ICON_PX, &palette)
            }
            QuickBarAction::StartPrompt(_) => div()
                .w(px(HARNESS_ROW_ICON_PX))
                .h(px(HARNESS_ROW_ICON_PX))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(icons::render_glyph(UiGlyph::Plus, 13.5, palette.accent))
                .into_any_element(),
            QuickBarAction::OpenMainWindow => div()
                .w(px(HARNESS_ROW_ICON_PX))
                .h(px(HARNESS_ROW_ICON_PX))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(icons::render_glyph(
                    UiGlyph::ExternalLink,
                    13.0,
                    palette.muted,
                ))
                .into_any_element(),
        };

        let mut text_col = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .child(
                div()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(palette.fg)
                    .child(SharedString::from(entry.title.clone())),
            );

        if let Some(sub) = entry.subtitle.as_deref().filter(|s| !s.is_empty()) {
            text_col = text_col.child(
                div()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.5))
                    .line_height(px(16.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(sub.to_owned())),
            );
        }

        let trailing = render_row_trailing(entry, matched_session, &palette);

        let mut row = div()
            .id(row_id)
            .w_full()
            .min_h(px(38.0))
            .px(px(10.0))
            .py(px(5.5))
            .rounded(px(RADIUS_SM))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(10.0))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.execute_index(idx, window, cx);
            }))
            .child(leading)
            .child(text_col)
            .child(trailing);

        if is_selected {
            row = row.bg(palette.bg_selected);
        } else {
            row = row.hover(move |s| s.bg(palette.bg_hover));
        }

        row.into_any_element()
    }
}

impl Render for QuickBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let (bar_bg, outer_border, divider_border) = bar_surface_colors(&palette);
        let has_text = !self.input.read(cx).value().trim().is_empty();
        let (send_bg, send_hover_bg, send_fg) = send_control_colors(has_text, &palette);

        let active_count = self
            .sessions
            .iter()
            .filter(|s| s.status != RowStatus::Idle)
            .count();

        let mut send_btn = div()
            .id("quick-bar-send")
            .w(px(24.0))
            .h(px(24.0))
            .flex_shrink_0()
            .rounded(px(RADIUS_XS))
            .bg(send_bg)
            .flex()
            .items_center()
            .justify_center()
            .child(icons::render_glyph(UiGlyph::Send, 13.5, send_fg));

        if has_text {
            send_btn = send_btn
                .cursor_pointer()
                .hover(move |s| s.bg(send_hover_bg))
                .on_click(cx.listener(|this, _, window, cx| {
                    let _ = this.submit_prompt(window, cx);
                }));
        }

        let top_bar = div()
            .w_full()
            .px(px(14.0))
            .py(px(10.0))
            .bg(bar_bg)
            .border_b_1()
            .border_color(divider_border)
            .flex()
            .items_center()
            .gap(px(9.0))
            .child(icons::search(palette.dim))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.input)
                        .appearance(false)
                        .xsmall()
                        .w_full()
                        .font_family(sans_font())
                        .text_size(px(14.0))
                        .text_color(palette.fg),
                ),
            )
            .child(send_btn);

        let mut list = div().w_full().p(px(6.0)).flex().flex_col().gap(px(2.0));
        for (idx, entry) in self.entries.iter().enumerate() {
            let is_selected = idx == self.selected_index;
            list = list.child(self.render_entry_row(idx, entry, is_selected, &palette, cx));
        }

        let body = div()
            .id("quick-bar-list-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .child(list);

        let count_label = format!("{active_count} active");

        let open_window_link = div()
            .id("quick-bar-open-main")
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(4.0))
            .text_color(palette.muted)
            .hover(move |s| s.text_color(palette.fg))
            .on_click(cx.listener(|this, _, _, cx| this.open_main_window(cx)))
            .child(
                div()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(10.5))
                    .child("⌘O"),
            )
            .child(
                div()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .child("window"),
            );

        let footer = div()
            .h(px(28.0))
            .flex_shrink_0()
            .w_full()
            .px(px(14.0))
            .bg(bar_bg)
            .border_t_1()
            .border_color(divider_border)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(render_hint_pair("↑↓", "move", &palette))
                    .child(render_hint_pair("↵", "open", &palette))
                    .child(render_hint_pair("⌘↵", "new session", &palette))
                    .child(render_hint_pair("esc", "hide", &palette)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(open_window_link)
                    .child(
                        div()
                            .font_family(mono_font())
                            .font_weight(FontWeight::NORMAL)
                            .text_size(px(10.5))
                            .text_color(palette.dim)
                            .child(SharedString::from(count_label)),
                    ),
            );

        // Sleek 640x420 Linear-dark #131416 surface with #2d2f36 hairline border and zero entrance animation.
        div()
            .id("quick-bar-root")
            .size_full()
            .max_w(px(QUICK_BAR_WIDTH_PX))
            .max_h(px(QUICK_BAR_HEIGHT_PX))
            .rounded(px(RADIUS_LG))
            .bg(bar_bg)
            .border_1()
            .border_color(outer_border)
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .capture_key_down(cx.listener(Self::handle_key_capture))
            .child(top_bar)
            .child(body)
            .child(footer)
    }
}

fn render_row_trailing(
    entry: &QuickBarEntry,
    matched_session: Option<&SessionRow>,
    palette: &BeepPalette,
) -> AnyElement {
    match &entry.action {
        QuickBarAction::OpenSession { .. } => match entry.status {
            RowStatus::NeedsYou => {
                render_bare_status(RowStatus::NeedsYou, "needs you", palette.needs_you, palette)
            }
            RowStatus::Failed => {
                render_bare_status(RowStatus::Failed, "failed", palette.err, palette)
            }
            RowStatus::Working => {
                render_bare_status(RowStatus::Working, "working", palette.ok, palette)
            }
            RowStatus::Unread => render_bare_status(RowStatus::Unread, "done", palette.ok, palette),
            RowStatus::Idle => {
                let updated = matched_session
                    .map(|s| s.updated_label.trim())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("");
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child(SharedString::from(updated.to_owned()))
                    .into_any_element()
            }
        },
        QuickBarAction::StartPrompt(_) => div()
            .flex_shrink_0()
            .font_family(mono_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(11.0))
            .text_color(palette.dim)
            .child("↵")
            .into_any_element(),
        QuickBarAction::OpenMainWindow => div()
            .flex_shrink_0()
            .font_family(mono_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(10.5))
            .text_color(palette.dim)
            .child("⌘O")
            .into_any_element(),
    }
}

fn render_bare_status(
    status: RowStatus,
    label: &'static str,
    color: Hsla,
    palette: &BeepPalette,
) -> AnyElement {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(4.0))
        .child(render_status_indicator(status, palette))
        .child(
            div()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(10.5))
                .text_color(color)
                .child(label),
        )
        .into_any_element()
}

fn render_hint_pair(keys: &str, action: &str, palette: &BeepPalette) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(4.5))
        .child(
            div()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(10.5))
                .text_color(palette.muted)
                .child(SharedString::from(keys.to_owned())),
        )
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child(SharedString::from(action.to_owned())),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use beep_app::{RowStatus, SessionRow};
    use gpui_kit::{Hsla, rgb};

    use super::{
        QUICK_BAR_HEIGHT_PX, QUICK_BAR_WIDTH_PX, QuickBarAction, QuickBarEvent, bar_surface_colors,
        find_session, rank_quick_bar_entries, resolve_quick_bar_enter, send_control_colors,
    };
    use crate::theme::BeepPalette;

    fn sample_sessions() -> Vec<SessionRow> {
        vec![
            SessionRow {
                id: "s-idle".into(),
                machine_id: "m-1".into(),
                machine_name: "build-box".into(),
                project_id: Some("p-1".into()),
                project_name: Some("acme/core".into()),
                parent_id: None,
                title: "Refactor config loader".into(),
                agent: "codex".into(),
                model: None,
                status: RowStatus::Idle,
                doing: None,
                updated_label: "3h".into(),
                updated_ms: 500,
                changed_files: 0,
                cwd: None,
                branch: Some("refactor/config".into()),
                last_message_preview: None,
                last_command: None,
                is_running: false,
            },
            SessionRow {
                id: "s-needs-you".into(),
                machine_id: "m-2".into(),
                machine_name: "gpu-box".into(),
                project_id: Some("p-2".into()),
                project_name: Some("acme/mobile".into()),
                parent_id: None,
                title: "Approve Android simulator permissions".into(),
                agent: "claude".into(),
                model: None,
                status: RowStatus::NeedsYou,
                doing: Some("Awaiting confirmation".into()),
                updated_label: "1m".into(),
                updated_ms: 200,
                changed_files: 3,
                cwd: None,
                branch: Some("feat/device-mirror".into()),
                last_message_preview: None,
                last_command: None,
                is_running: false,
            },
            SessionRow {
                id: "s-working".into(),
                machine_id: "m-1".into(),
                machine_name: "build-box".into(),
                project_id: Some("p-1".into()),
                project_name: Some("acme/core".into()),
                parent_id: None,
                title: "Run mesh integration suite".into(),
                agent: "claude".into(),
                model: None,
                status: RowStatus::Working,
                doing: Some("cargo test -p beep-mesh".into()),
                updated_label: "now".into(),
                updated_ms: 350,
                changed_files: 1,
                cwd: None,
                branch: Some("test/mesh".into()),
                last_message_preview: None,
                last_command: Some("cargo test -p beep-mesh".into()),
                is_running: true,
            },
        ]
    }

    #[test]
    fn dimensions_match_compact_640x420_spec() {
        assert_eq!(QUICK_BAR_WIDTH_PX, 640.0);
        assert_eq!(QUICK_BAR_HEIGHT_PX, 420.0);
    }

    #[test]
    fn empty_query_orders_attention_sessions_before_working_and_idle() {
        let sessions = sample_sessions();
        let ranked = rank_quick_bar_entries("", &sessions);

        assert_eq!(ranked.len(), 4);
        assert_eq!(
            ranked[0].action,
            QuickBarAction::OpenSession {
                machine_id: "m-2".into(),
                session_id: "s-needs-you".into(),
            }
        );
        assert_eq!(
            ranked[1].action,
            QuickBarAction::OpenSession {
                machine_id: "m-1".into(),
                session_id: "s-working".into(),
            }
        );
        assert_eq!(
            ranked[2].action,
            QuickBarAction::OpenSession {
                machine_id: "m-1".into(),
                session_id: "s-idle".into(),
            }
        );
        assert_eq!(ranked[3].action, QuickBarAction::OpenMainWindow);

        assert_eq!(
            resolve_quick_bar_enter("", &ranked, 0),
            Some(QuickBarEvent::OpenSession {
                machine_id: "m-2".into(),
                session_id: "s-needs-you".into(),
            })
        );
    }

    #[test]
    fn matching_query_opens_top_session_or_allows_selecting_prompt_dispatch() {
        let sessions = sample_sessions();
        let ranked = rank_quick_bar_entries("simulator", &sessions);

        assert_eq!(ranked.len(), 2);
        assert_eq!(
            resolve_quick_bar_enter("simulator", &ranked, 0),
            Some(QuickBarEvent::OpenSession {
                machine_id: "m-2".into(),
                session_id: "s-needs-you".into(),
            })
        );
        assert_eq!(
            resolve_quick_bar_enter("simulator", &ranked, 1),
            Some(QuickBarEvent::StartPrompt("simulator".into()))
        );
    }

    #[test]
    fn unmatched_query_dispatches_new_session_prompt_on_enter() {
        let sessions = sample_sessions();
        let prompt = "Investigate flaky iroh relay reconnect";
        let ranked = rank_quick_bar_entries(prompt, &sessions);

        assert_eq!(ranked.len(), 1);
        assert_eq!(
            resolve_quick_bar_enter(prompt, &ranked, 0),
            Some(QuickBarEvent::StartPrompt(prompt.into()))
        );
    }

    #[test]
    fn linear_dark_bar_tokens_and_harness_lookup_match_spec() {
        let dark = BeepPalette::dark();
        let (bar_bg, outer_border, divider_border) = bar_surface_colors(&dark);
        assert_eq!(bar_bg, Hsla::from(rgb(0x131416)));
        assert_eq!(outer_border, Hsla::from(rgb(0x2D2F36)));
        assert_eq!(divider_border, Hsla::from(rgb(0x212226)));

        let (empty_bg, _, _) = send_control_colors(false, &dark);
        assert_eq!(empty_bg.a, 0.0);

        let (active_bg, _, active_fg) = send_control_colors(true, &dark);
        assert_eq!(active_bg, Hsla::from(rgb(0x5E6AD2)));
        assert_eq!(active_fg, Hsla::from(rgb(0xFFFFFF)));

        let sessions = sample_sessions();
        let idle = find_session(&sessions, "m-1", "s-idle").expect("idle session");
        assert_eq!(idle.agent, "codex");
        let needs_you = find_session(&sessions, "m-2", "s-needs-you").expect("needs_you session");
        assert_eq!(needs_you.agent, "claude");
    }
}
