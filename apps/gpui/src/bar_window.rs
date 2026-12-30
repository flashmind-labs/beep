//! Quick-access floating Beep Bar GPUI entity (`640x420` frameless popup window).
//!
//! Triggered by global hotkey or tray `Open Bar` with zero entrance animation.
//! Renders a sleek `#131416` Linear-dark floating bar with a `1px` `#2d2f36` hairline border,
//! crisp prompt input + subtle send control, bare 2x HiDPI SVG harness icons, and
//! `FontWeight::NORMAL` session rows with zero boxed text pills.

use beep_controller::{RowStatus, SessionRow};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, Context, ElementId, Entity, EventEmitter, FontWeight,
    Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    WindowBackgroundAppearance, WindowBounds, WindowDecorations, WindowKind, WindowOptions, div,
    px, size,
};

use crate::icons::{self, UiGlyph, render_harness_icon_sized};
use crate::palette_view::{
    clamp_selection_index, format_truncation_footer, score_text, step_selection_index,
};
use crate::status::render_status_indicator;
use crate::theme::{BeepPalette, RADIUS_LG, RADIUS_SM, chrome_font, sans_font};

/// Fixed width of the floating Quick Bar window (`640px`).
pub const QUICK_BAR_WIDTH_PX: f32 = 640.0;

/// Fixed height of the floating Quick Bar window (`420px`).
pub const QUICK_BAR_HEIGHT_PX: f32 = 420.0;

/// Maximum number of ranked rows returned by [`rank_quick_bar_entries`].
pub const QUICK_BAR_MAX_RESULTS: usize = 24;

/// Maximum number of result rows mounted and navigable in [`QuickBar`] (`30`).
pub const QUICK_BAR_VISIBLE_CAP: usize = 30;

/// Size of bare 2x HiDPI harness vector marks inside Quick Bar session rows (`18px`, `.dchat .dcoderav`).
const HARNESS_ROW_ICON_PX: f32 = 18.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum BarPage {
    Sessions,
    Waiting,
    Machines,
    Settings,
}

/// Events emitted by [`QuickBar`] to the window/workspace coordinator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuickBarEvent {
    Machine(String),
    Setting(crate::settings_view::SettingsSection),
    OpenSession {
        machine_id: String,
        session_id: String,
    },
    ReplyToSession {
        machine_id: String,
        session_id: String,
        text: String,
    },
    StartPrompt(String),
    OpenMainWindow,
    Dismiss,
}

/// Action carried by a single row in the Quick Bar results list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuickBarAction {
    Machine(String),
    Setting(crate::settings_view::SettingsSection),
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
            Self::Machine(id) => QuickBarEvent::Machine(id),
            Self::Setting(section) => QuickBarEvent::Setting(section),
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
    rank_quick_bar_catalog(query, sessions, QUICK_BAR_MAX_RESULTS).0
}

struct QuickBarRowMeta {
    row_id: ElementId,
    title: SharedString,
    subtitle: Option<SharedString>,
    agent: SharedString,
    doing: Option<SharedString>,
    updated_label: SharedString,
}

fn build_row_meta(
    idx: usize,
    entry: &QuickBarEntry,
    session: Option<&SessionRow>,
) -> QuickBarRowMeta {
    let agent = session
        .map(|s| s.agent.trim())
        .filter(|a| !a.is_empty())
        .map(|a| SharedString::from(a.to_owned()))
        .unwrap_or_else(|| SharedString::from("claude"));
    let doing = session
        .and_then(|s| s.doing.as_deref())
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(|d| SharedString::from(d.to_owned()));
    let updated_label = session
        .map(|s| s.updated_label.trim())
        .filter(|u| !u.is_empty())
        .map(|u| SharedString::from(u.to_owned()))
        .unwrap_or_else(|| SharedString::from(""));

    QuickBarRowMeta {
        row_id: ElementId::Name(SharedString::from(format!("quick-bar-row-{idx}"))),
        title: SharedString::from(entry.title.clone()),
        subtitle: entry
            .subtitle
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|s| SharedString::from(s.to_owned())),
        agent,
        doing,
        updated_label,
    }
}

fn rank_quick_bar_catalog(
    query: &str,
    sessions: &[SessionRow],
    max_results: usize,
) -> (Vec<QuickBarEntry>, Vec<QuickBarRowMeta>, usize) {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return default_quick_bar_catalog(sessions, max_results);
    }

    let needle = trimmed.to_ascii_lowercase();
    let mut scored: Vec<(i32, &SessionRow)> = Vec::new();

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
            scored.push((base_score + status_priority_bonus(session.status), session));
        }
    }

    let total_matches = scored.len() + 1;
    scored.sort_by(|(score_a, sess_a), (score_b, sess_b)| {
        score_b
            .cmp(score_a)
            .then_with(|| sess_a.title.cmp(&sess_b.title))
    });

    let session_limit = max_results.saturating_sub(1);
    let out_cap = scored.len().min(session_limit) + 1;
    let mut entries = Vec::with_capacity(out_cap);
    let mut metas = Vec::with_capacity(out_cap);

    for (idx, (score, session)) in scored.into_iter().take(session_limit).enumerate() {
        let entry = session_to_bar_entry(session, score);
        let meta = build_row_meta(idx, &entry, Some(session));
        entries.push(entry);
        metas.push(meta);
    }

    if entries.len() < max_results.max(1) {
        let prompt_idx = entries.len();
        let prompt_entry = QuickBarEntry {
            title: format!("Start new session: {trimmed}"),
            subtitle: Some("Dispatch as a new coding session prompt".to_owned()),
            badge: "Prompt",
            status: RowStatus::Idle,
            action: QuickBarAction::StartPrompt(trimmed.to_owned()),
            score: -1,
        };
        let prompt_meta = build_row_meta(prompt_idx, &prompt_entry, None);
        entries.push(prompt_entry);
        metas.push(prompt_meta);
    }

    (entries, metas, total_matches)
}

/// Resolves the event emitted when `Enter` is pressed in [`QuickBar`].
pub fn resolve_quick_bar_enter(
    query: &str,
    entries: &[QuickBarEntry],
    selected_index: usize,
) -> Option<QuickBarEvent> {
    if !entries.is_empty() {
        let clamped = clamp_selection_index(selected_index, entries.len());
        if let Some(entry) = entries.get(clamped) {
            return Some(entry.action.clone().into_event());
        }
    }

    let trimmed = query.trim();
    if !trimmed.is_empty() {
        return Some(QuickBarEvent::StartPrompt(trimmed.to_owned()));
    }

    None
}

fn default_quick_bar_catalog(
    sessions: &[SessionRow],
    max_results: usize,
) -> (Vec<QuickBarEntry>, Vec<QuickBarRowMeta>, usize) {
    let mut ordered: Vec<&SessionRow> = sessions.iter().collect();
    ordered.sort_by(|a, b| {
        status_priority_bonus(b.status)
            .cmp(&status_priority_bonus(a.status))
            .then_with(|| b.updated_ms.cmp(&a.updated_ms))
            .then_with(|| a.title.cmp(&b.title))
    });

    let total_matches = ordered.len() + 1;
    let limit = max_results.saturating_sub(1);
    let out_cap = ordered.len().min(limit) + 1;
    let mut entries = Vec::with_capacity(out_cap);
    let mut metas = Vec::with_capacity(out_cap);

    for (idx, session) in ordered.into_iter().take(limit).enumerate() {
        let score = 1_000 + status_priority_bonus(session.status) - (idx as i32);
        let entry = session_to_bar_entry(session, score);
        let meta = build_row_meta(idx, &entry, Some(session));
        entries.push(entry);
        metas.push(meta);
    }

    if entries.len() < max_results.max(1) {
        let open_idx = entries.len();
        let open_entry = QuickBarEntry {
            title: "Open main Beep window".to_owned(),
            subtitle: Some("Bring the primary workspace window to the front".to_owned()),
            badge: "Window",
            status: RowStatus::Idle,
            action: QuickBarAction::OpenMainWindow,
            score: 0,
        };
        let open_meta = build_row_meta(open_idx, &open_entry, None);
        entries.push(open_entry);
        metas.push(open_meta);
    }

    (entries, metas, total_matches)
}

fn session_to_bar_entry(session: &SessionRow, score: i32) -> QuickBarEntry {
    let badge = match session.status {
        RowStatus::NeedsYou => "Needs you",
        RowStatus::Failed => "Failed",
        RowStatus::Working => "Working",
        RowStatus::Unread => "Done",
        RowStatus::Idle => "Idle",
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
    if !session.machine_name.trim().is_empty() {
        parts.push(session.machine_name.clone());
    }
    if !session.updated_label.trim().is_empty() {
        parts.push(session.updated_label.clone());
    }
    parts.join(" · ")
}

const fn status_priority_bonus(status: RowStatus) -> i32 {
    match status {
        RowStatus::NeedsYou => 45,
        RowStatus::Failed => 38,
        RowStatus::Unread => 32,
        RowStatus::Working => 24,
        RowStatus::Idle => 0,
    }
}

fn bar_surface_colors(palette: &BeepPalette) -> (Hsla, Hsla, Hsla) {
    (palette.bg_surface, palette.border_strong, palette.border)
}

fn send_control_colors(has_text: bool, palette: &BeepPalette) -> (Hsla, Hsla, Hsla) {
    if has_text {
        let accent = palette.accent;
        (accent, accent.opacity(0.9), palette.on_accent)
    } else {
        let transparent = palette.bg_sidebar.opacity(0.0);
        (transparent, transparent, palette.dim.opacity(0.55))
    }
}

#[cfg(test)]
fn find_session<'a>(
    sessions: &'a [SessionRow],
    machine_id: &str,
    session_id: &str,
) -> Option<&'a SessionRow> {
    sessions
        .iter()
        .find(|s| s.id == session_id && s.machine_id == machine_id)
}

fn format_waiting_summary(sessions: &[SessionRow]) -> (SharedString, bool) {
    let mut asking_count = 0usize;
    let mut waiting_count = 0usize;
    for session in sessions {
        match session.status {
            RowStatus::NeedsYou | RowStatus::Failed => {
                asking_count += 1;
                waiting_count += 1;
            }
            RowStatus::Unread => {
                waiting_count += 1;
            }
            RowStatus::Working | RowStatus::Idle => {}
        }
    }

    if waiting_count > 0 {
        (
            SharedString::from(format!("{waiting_count} waiting for you")),
            asking_count > 0,
        )
    } else {
        (SharedString::from("Nothing waiting"), false)
    }
}

#[allow(clippy::too_many_arguments)]
fn sync_quick_bar_results_cache(
    cached_query: &mut String,
    cached_catalog_rev: &mut u64,
    cached_results: &mut Vec<QuickBarEntry>,
    cached_row_meta: &mut Vec<QuickBarRowMeta>,
    cached_total_matches: &mut usize,
    query: &str,
    catalog_rev: u64,
    sessions: &[SessionRow],
) -> bool {
    if *cached_catalog_rev == catalog_rev && cached_query == query {
        return false;
    }

    cached_query.clear();
    cached_query.push_str(query);
    *cached_catalog_rev = catalog_rev;
    let (results, metas, total) = rank_quick_bar_catalog(query, sessions, QUICK_BAR_VISIBLE_CAP);
    *cached_results = results;
    *cached_row_meta = metas;
    *cached_total_matches = total;
    true
}

/// Floating `640x420` Quick Bar GPUI entity for instant session switching and prompt dispatch.
pub struct QuickBar {
    page: BarPage,
    machines: Vec<beep_controller::MachineSummary>,
    input: Entity<InputState>,
    reply_input: Entity<InputState>,
    reply_target: Option<(String, String, String)>,
    sessions: Vec<SessionRow>,
    catalog_rev: u64,
    cached_query: String,
    cached_catalog_rev: u64,
    cached_results: Vec<QuickBarEntry>,
    cached_row_meta: Vec<QuickBarRowMeta>,
    cached_total_matches: usize,
    cached_truncation_note: Option<SharedString>,
    cached_waiting_summary: SharedString,
    cached_has_urgent_waiting: bool,
    selected_index: usize,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<QuickBarEvent> for QuickBar {}

impl QuickBar {
    /// Creates a focused `QuickBar` initialized with `sessions`.
    pub fn new(sessions: Vec<SessionRow>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Filter sessions or type a prompt to start...")
        });
        input.update(cx, |state, cx| state.focus(window, cx));

        let sub = cx.subscribe_in(
            &input,
            window,
            |this, state, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let q = state.read(cx).value().to_string();
                    if this.refresh_cache(&q, true) {
                        cx.notify();
                    }
                }
                InputEvent::PressEnter { .. } => {
                    let _ = this.confirm(window, cx);
                }
                InputEvent::Focus | InputEvent::Blur => {}
            },
        );

        let reply_input = cx.new(|cx| InputState::new(window, cx).placeholder("Reply to session…"));
        let reply_sub = cx.subscribe_in(
            &reply_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.send_inline_reply(window, cx);
                }
            },
        );

        let (cached_results, cached_row_meta, cached_total_matches) =
            rank_quick_bar_catalog("", &sessions, QUICK_BAR_VISIBLE_CAP);
        let visible_len = cached_results.len().min(QUICK_BAR_VISIBLE_CAP);
        let cached_truncation_note =
            format_truncation_footer(visible_len, cached_total_matches).map(SharedString::from);
        let (cached_waiting_summary, cached_has_urgent_waiting) = format_waiting_summary(&sessions);

        Self {
            input,
            reply_input,
            reply_target: None,
            page: BarPage::Sessions,
            machines: Vec::new(),
            sessions,
            catalog_rev: 1,
            cached_query: String::new(),
            cached_catalog_rev: 1,
            cached_results,
            cached_row_meta,
            cached_total_matches,
            cached_truncation_note,
            cached_waiting_summary,
            cached_has_urgent_waiting,
            selected_index: 0,
            _subscriptions: vec![sub, reply_sub],
        }
    }

    pub fn set_machines(
        &mut self,
        machines: Vec<beep_controller::MachineSummary>,
        cx: &mut Context<Self>,
    ) {
        self.machines = machines;
        self.catalog_rev = self.catalog_rev.wrapping_add(1);
        cx.notify();
    }

    fn set_page(&mut self, page: BarPage, window: &mut Window, cx: &mut Context<Self>) {
        self.page = page;
        self.catalog_rev = self.catalog_rev.wrapping_add(1);
        self.input.update(cx, |field, cx| {
            field.set_placeholder(
                match page {
                    BarPage::Sessions => "Filter sessions or type a prompt to start...",
                    BarPage::Waiting => "Filter waiting sessions",
                    BarPage::Machines => "Find a machine",
                    BarPage::Settings => "Find a settings section",
                },
                window,
                cx,
            );
            field.clean(window, cx);
            field.focus(window, cx);
        });
        self.refresh_cache("", true);
        cx.notify();
    }

    /// Creates an empty focused `QuickBar`.
    pub fn new_empty(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new(Vec::new(), window, cx)
    }

    /// Replaces the session snapshot and recomputes ranked entries for the active query.
    pub fn set_sessions(&mut self, sessions: Vec<SessionRow>, cx: &mut Context<Self>) {
        let (summary, urgent) = format_waiting_summary(&sessions);
        self.cached_waiting_summary = summary;
        self.cached_has_urgent_waiting = urgent;
        self.sessions = sessions;
        self.catalog_rev = self.catalog_rev.wrapping_add(1);
        let query = self.input.read(cx).value().to_string();
        let _ = self.refresh_cache(&query, false);
        cx.notify();
    }

    /// Synchronizes the session catalog and invalidates cached Quick Bar rankings.
    pub fn sync_sessions(&mut self, sessions: Vec<SessionRow>, cx: &mut Context<Self>) {
        self.set_sessions(sessions, cx);
    }

    /// Clears the input field, loads fresh `sessions`, resets selection to row 0, and focuses input.
    pub fn reset_and_focus(
        &mut self,
        sessions: Vec<SessionRow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (summary, urgent) = format_waiting_summary(&sessions);
        self.cached_waiting_summary = summary;
        self.cached_has_urgent_waiting = urgent;
        self.sessions = sessions;
        self.catalog_rev = self.catalog_rev.wrapping_add(1);
        self.selected_index = 0;
        self.input.update(cx, |state, cx| {
            state.clean(window, cx);
            state.focus(window, cx);
        });
        let _ = self.refresh_cache("", true);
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

    /// Current visible ranked list of Quick Bar rows (capped at `30`).
    pub fn entries(&self) -> &[QuickBarEntry] {
        &self.cached_results[..self.visible_len()]
    }

    /// Zero-based index of the currently highlighted row.
    pub const fn selected_index(&self) -> usize {
        self.selected_index
    }

    /// Moves selection down by one row with wraparound across the visible rows.
    pub fn select_next(&mut self, cx: &mut Context<Self>) {
        let len = self.visible_len();
        let clamped = clamp_selection_index(self.selected_index, len);
        self.selected_index = step_selection_index(clamped, len, true);
        cx.notify();
    }

    /// Moves selection up by one row with wraparound across the visible rows.
    pub fn select_prev(&mut self, cx: &mut Context<Self>) {
        let len = self.visible_len();
        let clamped = clamp_selection_index(self.selected_index, len);
        self.selected_index = step_selection_index(clamped, len, false);
        cx.notify();
    }

    /// Confirms the highlighted row (opening a session, starting a prompt, or opening the main window).
    pub fn confirm(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<QuickBarEvent> {
        if self.page != BarPage::Sessions && self.entries().is_empty() {
            return None;
        }
        let query = self.input.read(cx).value().to_string();
        let visible = self.entries();
        let idx = clamp_selection_index(self.selected_index, visible.len());
        let event = resolve_quick_bar_enter(&query, visible, idx)?;
        self.input.update(cx, |state, cx| state.clean(window, cx));
        let _ = self.refresh_cache("", true);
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
        if self.page != BarPage::Sessions {
            return self.confirm(window, cx);
        }
        let trimmed = self.input.read(cx).value().trim().to_owned();
        if trimmed.is_empty() {
            return None;
        }
        let event = QuickBarEvent::StartPrompt(trimmed);
        self.input.update(cx, |state, cx| state.clean(window, cx));
        let _ = self.refresh_cache("", true);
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

    fn visible_len(&self) -> usize {
        self.cached_results.len().min(QUICK_BAR_VISIBLE_CAP)
    }

    fn open_inline_reply(
        &mut self,
        machine_id: String,
        session_id: String,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reply_target = Some((machine_id, session_id, title));
        self.reply_input.update(cx, |state, cx| {
            state.clean(window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    fn send_inline_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((machine_id, session_id, _)) = self.reply_target.clone() else {
            return;
        };
        let text = self.reply_input.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.reply_target = None;
        self.reply_input
            .update(cx, |state, cx| state.clean(window, cx));
        cx.emit(QuickBarEvent::ReplyToSession {
            machine_id,
            session_id,
            text,
        });
        cx.notify();
    }

    fn execute_index(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx < self.visible_len() {
            self.selected_index = idx;
            let _ = self.confirm(window, cx);
        }
    }

    fn refresh_cache(&mut self, query: &str, reset_selection: bool) -> bool {
        let changed = sync_quick_bar_results_cache(
            &mut self.cached_query,
            &mut self.cached_catalog_rev,
            &mut self.cached_results,
            &mut self.cached_row_meta,
            &mut self.cached_total_matches,
            query,
            self.catalog_rev,
            &self.sessions,
        );
        if changed {
            if self.page != BarPage::Sessions {
                let query = query.trim().to_ascii_lowercase();
                let mut entries = Vec::new();
                match self.page {
                    BarPage::Sessions => unreachable!(),
                    BarPage::Waiting => {
                        for row in &self.sessions {
                            if !matches!(
                                row.status,
                                RowStatus::Failed | RowStatus::NeedsYou | RowStatus::Unread
                            ) {
                                continue;
                            }
                            if let Some(score) = score_text(&query, &row.title)
                                .or_else(|| score_text(&query, &format_session_context(row)))
                                .or_else(|| query.is_empty().then_some(0))
                            {
                                entries.push((session_to_bar_entry(row, score), Some(row)));
                            }
                        }
                    }
                    BarPage::Machines => {
                        for host in &self.machines {
                            if let Some(score) = score_text(&query, &host.name)
                                .or_else(|| query.is_empty().then_some(0))
                            {
                                let badge = if host.online { "Online" } else { "Offline" };
                                entries.push((
                                    QuickBarEntry {
                                        title: host.name.clone(),
                                        subtitle: Some(format!(
                                            "{badge} · {} running",
                                            host.running_sessions
                                        )),
                                        badge,
                                        status: RowStatus::Idle,
                                        action: QuickBarAction::Machine(host.id.clone()),
                                        score,
                                    },
                                    None,
                                ));
                            }
                        }
                    }
                    BarPage::Settings => {
                        for section in crate::settings_view::SettingsSection::ALL {
                            if let Some(score) = score_text(&query, section.label())
                                .or_else(|| query.is_empty().then_some(0))
                            {
                                entries.push((
                                    QuickBarEntry {
                                        title: section.label().to_owned(),
                                        subtitle: Some("Open settings".into()),
                                        badge: "Settings",
                                        status: RowStatus::Idle,
                                        action: QuickBarAction::Setting(section),
                                        score,
                                    },
                                    None,
                                ));
                            }
                        }
                    }
                }
                entries.sort_by_key(|(entry, _)| std::cmp::Reverse(entry.score));
                self.cached_total_matches = entries.len();
                entries.truncate(QUICK_BAR_VISIBLE_CAP);
                self.cached_row_meta = entries
                    .iter()
                    .enumerate()
                    .map(|(index, (entry, session))| build_row_meta(index, entry, *session))
                    .collect();
                self.cached_results = entries.into_iter().map(|(entry, _)| entry).collect();
            }
            let visible_len = self.visible_len();
            self.cached_truncation_note =
                format_truncation_footer(visible_len, self.cached_total_matches)
                    .map(SharedString::from);
            if reset_selection {
                self.selected_index = 0;
            } else {
                self.selected_index = clamp_selection_index(self.selected_index, visible_len);
            }
        }
        changed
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
            "n" if (ks.modifiers.platform || ks.modifiers.control) && !ks.modifiers.shift => {
                window.prevent_default();
                cx.stop_propagation();
                if !self.input.read(cx).value().trim().is_empty() {
                    let _ = self.submit_prompt(window, cx);
                } else {
                    self.focus_input(window, cx);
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
                if !self.input.read(cx).value().is_empty() {
                    self.input.update(cx, |state, cx| {
                        state.clean(window, cx);
                        state.focus(window, cx);
                    });
                    let _ = self.refresh_cache("", true);
                    cx.notify();
                } else {
                    self.dismiss(cx);
                }
            }
            _ => {}
        }
    }

    fn render_entry_row(
        &self,
        idx: usize,
        entry: &QuickBarEntry,
        meta: Option<&QuickBarRowMeta>,
        is_selected: bool,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let selected_bg = palette.fg.opacity(0.10);
        let hover_bg = palette.fg.opacity(0.05);
        let row_id = meta
            .map(|m| m.row_id.clone())
            .unwrap_or_else(|| ElementId::Name(SharedString::from(format!("quick-bar-row-{idx}"))));
        let title_text = meta
            .map(|m| m.title.clone())
            .unwrap_or_else(|| SharedString::from(entry.title.clone()));
        let subtitle_text = meta.and_then(|m| m.subtitle.clone()).or_else(|| {
            entry
                .subtitle
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|s| SharedString::from(s.to_owned()))
        });

        let leading = match &entry.action {
            QuickBarAction::OpenSession { .. } => {
                let agent = meta.map_or("claude", |m| m.agent.as_ref());
                render_harness_icon_sized(agent, HARNESS_ROW_ICON_PX, &palette)
            }
            QuickBarAction::StartPrompt(_) => div()
                .w(px(HARNESS_ROW_ICON_PX))
                .h(px(HARNESS_ROW_ICON_PX))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(icons::render_glyph(UiGlyph::Plus, 14.0, palette.accent))
                .into_any_element(),
            QuickBarAction::Machine(_) => {
                icons::render_glyph(UiGlyph::Subagents, 14., palette.muted).into_any_element()
            }
            QuickBarAction::Setting(_) => {
                icons::render_glyph(UiGlyph::Settings, 14., palette.muted).into_any_element()
            }
            QuickBarAction::OpenMainWindow => div()
                .w(px(HARNESS_ROW_ICON_PX))
                .h(px(HARNESS_ROW_ICON_PX))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(icons::render_glyph(
                    UiGlyph::ExternalLink,
                    13.5,
                    palette.muted,
                ))
                .into_any_element(),
        };

        let title_color = if is_selected {
            palette.fg
        } else {
            palette.fg.opacity(0.92)
        };

        let mut text_col = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(14.0))
                    .line_height(px(19.0))
                    .text_color(title_color)
                    .child(title_text),
            );

        if let Some(sub) = subtitle_text {
            text_col = text_col.child(
                div()
                    .truncate()
                    .font_family(chrome_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .line_height(px(15.0))
                    .text_color(palette.muted)
                    .child(sub),
            );
        }

        let doing_label = meta.and_then(|m| m.doing.clone());
        let updated_label = meta
            .map(|m| m.updated_label.clone())
            .unwrap_or_else(|| SharedString::from(""));
        let trailing = render_row_trailing(entry, doing_label, updated_label, &palette);
        let reply_btn = match &entry.action {
            QuickBarAction::OpenSession {
                machine_id,
                session_id,
            } => {
                let mid = machine_id.clone();
                let sid = session_id.clone();
                let title = entry.title.clone();
                let accent = palette.accent;
                let hover = palette.bg_hover;
                Some(
                    div()
                        .id(("quick-bar-reply-btn", idx))
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(RADIUS_SM))
                        .cursor_pointer()
                        .font_family(chrome_font())
                        .text_size(px(11.0))
                        .text_color(accent)
                        .hover(move |s| s.bg(hover))
                        .child("Reply")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.open_inline_reply(
                                mid.clone(),
                                sid.clone(),
                                title.clone(),
                                window,
                                cx,
                            );
                        })),
                )
            }
            _ => None,
        };

        let mut row = div()
            .id(row_id)
            .w_full()
            .py(px(8.0))
            .rounded(px(RADIUS_SM))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(12.0))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.execute_index(idx, window, cx);
            }))
            .child(leading)
            .child(text_col)
            .children(reply_btn)
            .child(trailing);

        if is_selected {
            row = row
                .pl(px(8.0))
                .pr(px(10.0))
                .border_l_2()
                .border_color(palette.accent)
                .bg(selected_bg);
        } else {
            row = row.px(px(10.0)).hover(move |s| s.bg(hover_bg));
        }

        row.into_any_element()
    }
}

impl Render for QuickBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let (bar_bg, outer_border, divider_border) = bar_surface_colors(&palette);
        let has_text = {
            let raw_query = self.input.read(cx).value();
            let non_empty = !raw_query.trim().is_empty();
            if self.cached_catalog_rev != self.catalog_rev
                || self.cached_query != raw_query.as_ref()
            {
                let owned_query = raw_query.to_string();
                let _ = self.refresh_cache(&owned_query, false);
            }
            non_empty
        };
        let (send_bg, send_hover_bg, send_fg) = send_control_colors(has_text, &palette);
        let ctl_fill = palette.fg.opacity(0.07);
        let ctl_fill_hi = palette.fg.opacity(0.13);

        let right_header_controls: AnyElement = if has_text && self.page == BarPage::Sessions {
            div()
                .id("quick-bar-send")
                .w(px(26.0))
                .h(px(26.0))
                .flex_shrink_0()
                .rounded(px(RADIUS_SM))
                .bg(send_bg)
                .cursor_pointer()
                .hover(move |s| s.bg(send_hover_bg))
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(|this, _, window, cx| {
                    let _ = this.submit_prompt(window, cx);
                }))
                .child(icons::render_glyph(UiGlyph::Send, 13.5, send_fg))
                .into_any_element()
        } else {
            let summary_color = if self.cached_has_urgent_waiting {
                palette.hot
            } else {
                palette.muted
            };
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .font_family(chrome_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(11.0))
                        .text_color(summary_color)
                        .child(self.cached_waiting_summary.clone()),
                )
                .child(
                    div()
                        .id("quick-bar-new-agent")
                        .h(px(26.0))
                        .px(px(8.0))
                        .rounded(px(RADIUS_SM))
                        .bg(ctl_fill)
                        .cursor_pointer()
                        .hover(move |s| s.bg(ctl_fill_hi))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.focus_input(window, cx);
                        }))
                        .child(
                            div()
                                .font_family(chrome_font())
                                .font_weight(FontWeight::MEDIUM)
                                .text_size(px(11.5))
                                .text_color(palette.fg)
                                .child("New"),
                        )
                        .child(render_kbd_tile("⌘N", &palette)),
                )
                .into_any_element()
        };

        let top_bar = div()
            .w_full()
            .px(px(16.0))
            .py(px(11.0))
            .bg(bar_bg)
            .border_b_1()
            .border_color(divider_border)
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(icons::search(palette.muted))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.input)
                        .appearance(false)
                        .xsmall()
                        .w_full()
                        .font_family(sans_font())
                        .text_size(px(15.0))
                        .text_color(palette.fg),
                ),
            )
            .child(right_header_controls);

        let visible_len = self.visible_len();
        let selected_idx = clamp_selection_index(self.selected_index, visible_len);
        let no_session_matches = has_text
            && visible_len == 1
            && matches!(
                self.cached_results.first().map(|e| &e.action),
                Some(QuickBarAction::StartPrompt(_))
            );

        let mut list = div()
            .w_full()
            .px(px(8.0))
            .pt(px(8.0))
            .pb(px(10.0))
            .flex()
            .flex_col()
            .gap(px(2.0));

        if no_session_matches || visible_len == 0 {
            list = list.child(
                div()
                    .w_full()
                    .px(px(10.0))
                    .py(px(4.0))
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .child("Nothing matches."),
            );
        }

        for idx in 0..visible_len {
            let entry = &self.cached_results[idx];
            let meta = self.cached_row_meta.get(idx);
            let is_selected = idx == selected_idx;
            list = list.child(self.render_entry_row(idx, entry, meta, is_selected, &palette, cx));
        }

        if let Some(note) = &self.cached_truncation_note {
            list = list.child(
                div()
                    .w_full()
                    .px(px(10.0))
                    .py(px(6.0))
                    .font_family(chrome_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child(note.clone()),
            );
        }

        let body = div()
            .id("quick-bar-list-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .child(list);

        let open_window_link = div()
            .id("quick-bar-open-main")
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_color(palette.muted)
            .hover(move |s| s.text_color(palette.fg))
            .on_click(cx.listener(|this, _, _, cx| this.open_main_window(cx)))
            .child(render_kbd_tile("⌘O", &palette))
            .child(
                div()
                    .font_family(chrome_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .child("open in window"),
            );

        let esc_label = if has_text { "clear" } else { "to hide" };
        let hints_bg = if palette.dark {
            palette.bg_surface.opacity(0.45)
        } else {
            bar_bg
        };

        let footer = div()
            .flex_shrink_0()
            .w_full()
            .px(px(16.0))
            .py(px(8.0))
            .bg(hints_bg)
            .border_t_1()
            .border_color(divider_border)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.0))
                    .child(render_hint_pair("↵", "open", &palette))
                    .child(render_hint_pair("↑↓", "move", &palette))
                    .child(render_hint_pair(
                        "⌘↵",
                        if self.page == BarPage::Sessions {
                            "new agent"
                        } else {
                            "open"
                        },
                        &palette,
                    ))
                    .child(render_hint_pair("esc", esc_label, &palette)),
            )
            .child(open_window_link);

        let mut pages = div()
            .flex()
            .flex_shrink_0()
            .gap(px(14.))
            .px(px(16.))
            .py(px(6.))
            .text_size(px(12.));
        for (page, label) in [
            (BarPage::Sessions, "Sessions"),
            (BarPage::Waiting, "Waiting"),
            (BarPage::Machines, "Machines"),
            (BarPage::Settings, "Settings"),
        ] {
            pages = pages.child(
                div()
                    .id(label)
                    .cursor_pointer()
                    .text_color(if page == self.page {
                        palette.accent
                    } else {
                        palette.muted
                    })
                    .child(label)
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.set_page(page, window, cx)),
                    ),
            );
        }
        let top_lit_edge = div()
            .w_full()
            .h(px(1.0))
            .flex_shrink_0()
            .bg(palette.fg.opacity(if palette.dark { 0.08 } else { 0.04 }));

        let inline_reply_bar = self.reply_target.as_ref().map(|(_, _, title)| {
            div()
                .flex_shrink_0()
                .w_full()
                .px(px(14.0))
                .py(px(8.0))
                .border_t_1()
                .border_color(divider_border)
                .bg(palette.bg_surface)
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .font_family(chrome_font())
                        .text_size(px(11.0))
                        .text_color(palette.accent)
                        .child(format!("Reply to {title}:")),
                )
                .child(
                    div().flex_1().min_w_0().child(
                        Input::new(&self.reply_input)
                            .xsmall()
                            .w_full()
                            .text_size(px(12.5)),
                    ),
                )
                .child(
                    div()
                        .id("quick-bar-reply-send")
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(RADIUS_SM))
                        .bg(palette.accent)
                        .text_size(px(11.5))
                        .text_color(palette.on_accent)
                        .cursor_pointer()
                        .child("Send")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.send_inline_reply(window, cx);
                        })),
                )
                .child(
                    div()
                        .id("quick-bar-reply-cancel")
                        .px(px(6.0))
                        .py(px(4.0))
                        .text_size(px(11.5))
                        .text_color(palette.muted)
                        .cursor_pointer()
                        .child("Cancel")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.reply_target = None;
                            this.input.update(cx, |state, cx| state.focus(window, cx));
                            cx.notify();
                        })),
                )
        });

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
            .child(top_lit_edge)
            .child(top_bar)
            .child(pages)
            .child(body)
            .children(inline_reply_bar)
            .child(footer)
    }
}

fn render_row_trailing(
    entry: &QuickBarEntry,
    doing: Option<SharedString>,
    updated_label: SharedString,
    palette: &BeepPalette,
) -> AnyElement {
    match &entry.action {
        QuickBarAction::OpenSession { .. } => match entry.status {
            RowStatus::NeedsYou => render_dstate_badge("NEEDS YOU", palette.hot),
            RowStatus::Unread => render_dstate_badge("DONE", palette.accent),
            RowStatus::Failed => render_dstate_badge("FAILED", palette.err),
            RowStatus::Working => {
                let run_text = doing.unwrap_or_else(|| SharedString::from("Working"));
                div()
                    .flex_shrink_0()
                    .max_w(px(230.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(render_status_indicator(RowStatus::Working, palette))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(chrome_font())
                            .font_weight(FontWeight::NORMAL)
                            .text_size(px(11.0))
                            .text_color(palette.accent)
                            .child(run_text),
                    )
                    .into_any_element()
            }
            RowStatus::Idle => {
                let _ = updated_label;
                div()
                    .flex_shrink_0()
                    .font_family(chrome_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .text_color(palette.muted)
                    .child("Idle")
                    .into_any_element()
            }
        },
        QuickBarAction::StartPrompt(_) => render_kbd_tile("↵", palette),
        QuickBarAction::Machine(_) | QuickBarAction::Setting(_) => {
            render_kbd_tile("Enter", palette)
        }
        QuickBarAction::OpenMainWindow => render_kbd_tile("⌘O", palette),
    }
}

fn render_dstate_badge(label: &'static str, color: Hsla) -> AnyElement {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .w(px(6.0))
                .h(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(color),
        )
        .child(
            div()
                .font_family(chrome_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(10.5))
                .text_color(color)
                .child(label),
        )
        .into_any_element()
}

fn render_kbd_tile(keys: &'static str, palette: &BeepPalette) -> AnyElement {
    div()
        .flex_shrink_0()
        .min_w(px(18.0))
        .h(px(16.0))
        .px(px(4.5))
        .rounded(px(RADIUS_SM))
        .bg(palette.fg.opacity(0.09))
        .flex()
        .items_center()
        .justify_center()
        .font_family(chrome_font())
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(10.5))
        .text_color(palette.muted)
        .child(keys)
        .into_any_element()
}

fn render_hint_pair(keys: &'static str, action: &'static str, palette: &BeepPalette) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(render_kbd_tile(keys, palette))
        .child(
            div()
                .font_family(chrome_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.0))
                .text_color(palette.muted)
                .child(action),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use beep_controller::{RowStatus, SessionRow};

    use super::{
        QUICK_BAR_HEIGHT_PX, QUICK_BAR_VISIBLE_CAP, QUICK_BAR_WIDTH_PX, QuickBarAction,
        QuickBarEntry, QuickBarEvent, QuickBarRowMeta, bar_surface_colors, find_session,
        format_session_context, format_waiting_summary, rank_quick_bar_entries,
        resolve_quick_bar_enter, send_control_colors, sync_quick_bar_results_cache,
    };
    use crate::palette_view::format_truncation_footer;
    use crate::theme::BeepPalette;

    fn sample_sessions() -> Vec<SessionRow> {
        vec![
            SessionRow {
                is_idle: false,
                manager: false,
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
                is_idle: false,
                manager: false,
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
                is_idle: false,
                manager: false,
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

    #[gpui_kit::test]
    fn quick_bar_filters_without_turning_machine_search_into_a_prompt(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use super::{BarPage, QuickBar};
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply_beep_theme(true, cx);
        });
        let (bar, cx) =
            cx.add_window_view(|window, cx| QuickBar::new(sample_sessions(), window, cx));
        bar.update_in(cx, |bar, window, cx| {
            bar.set_page(BarPage::Waiting, window, cx);
            assert!(!bar.entries().is_empty());
            assert!(bar.entries().iter().all(|e| matches!(
                e.status,
                RowStatus::Failed | RowStatus::Unread | RowStatus::NeedsYou
            )));
            bar.set_page(BarPage::Machines, window, cx);
            bar.input
                .update(cx, |field, cx| field.set_value("unmatched", window, cx));
            bar.refresh_cache("unmatched", true);
            assert!(bar.submit_prompt(window, cx).is_none());
            bar.set_page(BarPage::Settings, window, cx);
            assert!(matches!(
                bar.confirm(window, cx),
                Some(QuickBarEvent::Setting(_))
            ));
        });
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

        let mut with_done = sessions;
        with_done.push(SessionRow {
            is_idle: false,
            manager: false,
            id: "s-done".into(),
            machine_id: "m-1".into(),
            machine_name: "build-box".into(),
            project_id: Some("p-1".into()),
            project_name: Some("acme/core".into()),
            parent_id: None,
            title: "Finished UI audit".into(),
            agent: "claude".into(),
            model: None,
            status: RowStatus::Unread,
            doing: None,
            updated_label: "2m".into(),
            updated_ms: 100,
            changed_files: 2,
            cwd: None,
            branch: None,
            last_message_preview: None,
            last_command: None,
            is_running: false,
        });
        let (summary, urgent) = format_waiting_summary(&with_done);
        assert_eq!(summary.as_ref(), "2 waiting for you");
        assert!(urgent);
        assert_eq!(format_waiting_summary(&[]).0.as_ref(), "Nothing waiting");

        let ranked_done = rank_quick_bar_entries("", &with_done);
        assert_eq!(
            ranked_done[0].action,
            QuickBarAction::OpenSession {
                machine_id: "m-2".into(),
                session_id: "s-needs-you".into(),
            }
        );
        assert_eq!(
            ranked_done[1].action,
            QuickBarAction::OpenSession {
                machine_id: "m-1".into(),
                session_id: "s-done".into(),
            }
        );
        assert_eq!(
            ranked_done[2].action,
            QuickBarAction::OpenSession {
                machine_id: "m-1".into(),
                session_id: "s-working".into(),
            }
        );
        assert_eq!(
            format_session_context(&with_done[2]),
            "acme/core · build-box · now"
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
        assert_eq!(bar_bg, dark.bg_surface);
        assert_eq!(outer_border, dark.border_strong);
        assert_eq!(divider_border, dark.border);

        let (empty_bg, _, _) = send_control_colors(false, &dark);
        assert_eq!(empty_bg.a, 0.0);

        let (active_bg, _, active_fg) = send_control_colors(true, &dark);
        assert_eq!(active_bg, dark.accent);
        assert_eq!(active_fg, dark.on_accent);

        let sessions = sample_sessions();
        let idle = find_session(&sessions, "m-1", "s-idle").expect("idle session");
        assert_eq!(idle.agent, "codex");
        let needs_you = find_session(&sessions, "m-2", "s-needs-you").expect("needs_you session");
        assert_eq!(needs_you.agent, "claude");
    }

    #[test]
    fn caches_quick_bar_results_caps_at_30_rows_and_clamps_enter_selection() {
        assert_eq!(QUICK_BAR_VISIBLE_CAP, 30);

        let many_sessions: Vec<SessionRow> = (0..90)
            .map(|idx| SessionRow {
                is_idle: false,
                manager: false,
                id: format!("qb-{idx}"),
                machine_id: "m-1".into(),
                machine_name: "build-box".into(),
                project_id: Some("p-1".into()),
                project_name: Some("acme/core".into()),
                parent_id: None,
                title: format!("Deploy worker shard {idx}"),
                agent: "codex".into(),
                model: None,
                status: if idx == 0 {
                    RowStatus::NeedsYou
                } else {
                    RowStatus::Idle
                },
                doing: None,
                updated_label: "5m".into(),
                updated_ms: 5_000 - i64::from(idx),
                changed_files: 0,
                cwd: None,
                branch: None,
                last_message_preview: None,
                last_command: None,
                is_running: false,
            })
            .collect();

        let mut cached_query = String::new();
        let mut cached_rev = 0u64;
        let mut cached_results: Vec<QuickBarEntry> = Vec::new();
        let mut cached_meta: Vec<QuickBarRowMeta> = Vec::new();
        let mut cached_total = 0usize;

        // Empty query computes once, caps at 30 rows (29 sessions + Open main window), and records 91 total.
        assert!(sync_quick_bar_results_cache(
            &mut cached_query,
            &mut cached_rev,
            &mut cached_results,
            &mut cached_meta,
            &mut cached_total,
            "",
            1,
            &many_sessions,
        ));
        assert_eq!(cached_results.len(), QUICK_BAR_VISIBLE_CAP);
        assert_eq!(cached_meta.len(), QUICK_BAR_VISIBLE_CAP);
        assert_eq!(cached_total, 91);
        assert_eq!(cached_results[29].action, QuickBarAction::OpenMainWindow);
        assert_eq!(
            format_truncation_footer(cached_results.len(), cached_total),
            Some("Showing top 30 of 91 matches, type to filter".to_owned())
        );

        // Repeated render frames with unchanged query and catalog_rev skip recomputation.
        assert!(!sync_quick_bar_results_cache(
            &mut cached_query,
            &mut cached_rev,
            &mut cached_results,
            &mut cached_meta,
            &mut cached_total,
            "",
            1,
            &many_sessions,
        ));

        // Out-of-bounds selection index clamps to the last visible row (index 29).
        assert_eq!(
            resolve_quick_bar_enter("", &cached_results, 75),
            Some(QuickBarEvent::OpenMainWindow)
        );

        // Query change invalidates cache and caps at 30 rows (29 matched sessions + StartPrompt).
        assert!(sync_quick_bar_results_cache(
            &mut cached_query,
            &mut cached_rev,
            &mut cached_results,
            &mut cached_meta,
            &mut cached_total,
            "worker shard",
            1,
            &many_sessions,
        ));
        assert_eq!(cached_results.len(), QUICK_BAR_VISIBLE_CAP);
        assert_eq!(cached_total, 91);
        assert_eq!(
            cached_results[29].action,
            QuickBarAction::StartPrompt("worker shard".into())
        );

        // Catalog rev bump (sync_sessions / set_sessions) invalidates even with same query.
        assert!(sync_quick_bar_results_cache(
            &mut cached_query,
            &mut cached_rev,
            &mut cached_results,
            &mut cached_meta,
            &mut cached_total,
            "worker shard",
            2,
            &many_sessions[..4],
        ));
        assert_eq!(cached_results.len(), 5);
        assert_eq!(cached_total, 5);
        assert_eq!(
            format_truncation_footer(cached_results.len(), cached_total),
            None
        );
    }
}
