//! Instant `Cmd+K` Command Palette modal entity.
//!
//! Searches across built-in actions, projects, and sessions with deterministic
//! fuzzy/substring ranking and `Up` / `Down` / `Enter` / `Esc` keyboard navigation.
//! Renders with zero entrance animation per `AGENTS.md`.

use std::cmp::Ordering;

use beep_app::{ProjectSummary, RowStatus, SessionRow};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, ElementId, Entity, EventEmitter, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

use crate::status::render_status_indicator;
use crate::theme::{BeepPalette, RADIUS_LG, RADIUS_MD, RADIUS_SM, mono_font, sans_font};

/// Fixed width of the centered Command Palette dialog.
pub const PALETTE_WIDTH_PX: f32 = 580.0;

/// Maximum height of the scrollable results list inside the palette.
pub const PALETTE_MAX_LIST_HEIGHT_PX: f32 = 340.0;

/// Maximum number of ranked entries returned for a single query.
pub const PALETTE_MAX_RESULTS: usize = 32;

/// Typed command selected from the `Cmd+K` Command Palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteCommand {
    NewSession,
    ToggleTheme,
    OpenHome,
    OpenTerminals,
    OpenTimeline,
    OpenProjects,
    OpenMachines,
    OpenSettings,
    ToggleTerminal,
    ToggleChanges,
    ToggleFiles,
    ToggleDevices,
    SelectProject {
        project_id: String,
    },
    SelectSession {
        machine_id: String,
        session_id: String,
    },
}

/// Events emitted by [`CommandPalette`] to the parent workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteEvent {
    Execute(PaletteCommand),
    Dismissed,
}

/// Source category of a ranked palette row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PaletteEntryKind {
    Action,
    Project,
    Session,
}

/// One ranked item displayed in the Command Palette list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteEntry {
    pub kind: PaletteEntryKind,
    pub title: String,
    pub subtitle: Option<String>,
    pub subtitle_is_path: bool,
    pub shortcut: Option<&'static str>,
    pub status: RowStatus,
    pub command: PaletteCommand,
    pub score: i32,
}

/// Built-in global commands always searchable in the `Cmd+K` palette.
pub fn builtin_palette_entries() -> Vec<PaletteEntry> {
    vec![
        action_entry(
            "New session",
            Some("Start a new coding session"),
            Some("Cmd+N"),
            PaletteCommand::NewSession,
        ),
        action_entry(
            "Open Home",
            Some("Overview of sessions needing you and active work"),
            Some("Cmd+1"),
            PaletteCommand::OpenHome,
        ),
        action_entry(
            "Open Terminals",
            Some("Browse and open interactive terminals across machines"),
            Some("Cmd+2"),
            PaletteCommand::OpenTerminals,
        ),
        action_entry(
            "Open Timeline",
            Some("Chronological stream of agent turns, sessions, and forge activity"),
            Some("Cmd+3"),
            PaletteCommand::OpenTimeline,
        ),
        action_entry(
            "Open Projects",
            Some("Browse active and shared projects"),
            Some("Cmd+4"),
            PaletteCommand::OpenProjects,
        ),
        action_entry(
            "Open Machines",
            Some("Inspect paired mesh machines and phone pairing QR"),
            Some("Cmd+5"),
            PaletteCommand::OpenMachines,
        ),
        action_entry(
            "Open Settings",
            Some("Theme, notifications, data folder, and runtime"),
            Some("Cmd+,"),
            PaletteCommand::OpenSettings,
        ),
        action_entry(
            "Toggle Changes",
            Some("Show or hide the unified worktree diff dock"),
            Some("Cmd+D"),
            PaletteCommand::ToggleChanges,
        ),
        action_entry(
            "Toggle Files",
            Some("Show or hide the project file explorer dock"),
            None,
            PaletteCommand::ToggleFiles,
        ),
        action_entry(
            "Toggle Devices",
            Some("Show or hide the simulator and emulator mirror dock"),
            None,
            PaletteCommand::ToggleDevices,
        ),
        action_entry(
            "Toggle Terminal",
            Some("Show or hide the integrated terminal pane"),
            Some("Cmd+J"),
            PaletteCommand::ToggleTerminal,
        ),
        action_entry(
            "Toggle theme",
            Some("Switch between Dark and Light Calm palettes"),
            None,
            PaletteCommand::ToggleTheme,
        ),
    ]
}

fn action_entry(
    title: &str,
    subtitle: Option<&str>,
    shortcut: Option<&'static str>,
    command: PaletteCommand,
) -> PaletteEntry {
    PaletteEntry {
        kind: PaletteEntryKind::Action,
        title: title.to_owned(),
        subtitle: subtitle.map(str::to_owned),
        subtitle_is_path: false,
        shortcut,
        status: RowStatus::Idle,
        command,
        score: 0,
    }
}

/// Ranks built-in actions, projects, and sessions against `query`.
///
/// An empty query returns the default built-in actions first, followed by
/// attention/active sessions and projects.
pub fn rank_palette_items(
    query: &str,
    projects: &[ProjectSummary],
    sessions: &[SessionRow],
) -> Vec<PaletteEntry> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return default_empty_query_entries(projects, sessions);
    }

    let needle = trimmed.to_ascii_lowercase();
    let mut matched = Vec::new();

    for (idx, mut entry) in builtin_palette_entries().into_iter().enumerate() {
        let title_score = score_text(&needle, &entry.title);
        let sub_score = entry
            .subtitle
            .as_deref()
            .and_then(|s| score_text(&needle, s))
            .map(|s| s - 140);

        if let Some(best) = max_opt(title_score, sub_score) {
            entry.score = best + 25 - (idx as i32);
            matched.push(entry);
        }
    }

    for project in projects {
        let path_str = project.local_path.as_ref().map(|p| p.display().to_string());
        let title_score = score_text(&needle, &project.name);
        let group_score = project
            .group
            .as_deref()
            .and_then(|g| score_text(&needle, g))
            .map(|s| s - 120);
        let path_score = path_str
            .as_deref()
            .and_then(|p| score_text(&needle, p))
            .map(|s| s - 150);

        if let Some(best) = max_opt(max_opt(title_score, group_score), path_score) {
            let activity_boost = if project.needs_you_count > 0 {
                18
            } else if project.active_count > 0 {
                10
            } else {
                0
            };
            matched.push(PaletteEntry {
                kind: PaletteEntryKind::Project,
                title: project.name.clone(),
                subtitle: path_str.or_else(|| project.group.clone()),
                subtitle_is_path: project.local_path.is_some(),
                shortcut: None,
                status: if project.needs_you_count > 0 {
                    RowStatus::NeedsYou
                } else if project.active_count > 0 {
                    RowStatus::Working
                } else {
                    RowStatus::Idle
                },
                command: PaletteCommand::SelectProject {
                    project_id: project.id.clone(),
                },
                score: best + activity_boost,
            });
        }
    }

    for session in sessions {
        let title_score = score_text(&needle, &session.title);
        let proj_score = session
            .project_name
            .as_deref()
            .and_then(|p| score_text(&needle, p))
            .map(|s| s - 130);
        let branch_score = session
            .branch
            .as_deref()
            .and_then(|b| score_text(&needle, b))
            .map(|s| s - 140);
        let machine_score = score_text(&needle, &session.machine_name).map(|s| s - 160);

        let best_aux = max_opt(max_opt(proj_score, branch_score), machine_score);
        if let Some(best) = max_opt(title_score, best_aux) {
            matched.push(PaletteEntry {
                kind: PaletteEntryKind::Session,
                title: session.title.clone(),
                subtitle: Some(format_session_subtitle(session)),
                subtitle_is_path: false,
                shortcut: None,
                status: session.status,
                command: PaletteCommand::SelectSession {
                    machine_id: session.machine_id.clone(),
                    session_id: session.id.clone(),
                },
                score: best + status_priority_bonus(session.status),
            });
        }
    }

    matched.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.title.cmp(&b.title))
    });
    matched.truncate(PALETTE_MAX_RESULTS);
    matched
}

fn default_empty_query_entries(
    projects: &[ProjectSummary],
    sessions: &[SessionRow],
) -> Vec<PaletteEntry> {
    let builtins = builtin_palette_entries();
    let mut out = Vec::with_capacity(PALETTE_MAX_RESULTS);

    for (idx, mut item) in builtins.into_iter().enumerate() {
        item.score = 1_000 - (idx as i32);
        out.push(item);
    }

    let mut active_sessions: Vec<&SessionRow> = sessions
        .iter()
        .filter(|s| s.status != RowStatus::Idle)
        .collect();
    active_sessions.sort_by(|a, b| {
        status_priority_bonus(b.status)
            .cmp(&status_priority_bonus(a.status))
            .then_with(|| b.updated_ms.cmp(&a.updated_ms))
    });

    for session in active_sessions {
        if out.len() >= PALETTE_MAX_RESULTS {
            return out;
        }
        out.push(PaletteEntry {
            kind: PaletteEntryKind::Session,
            title: session.title.clone(),
            subtitle: Some(format_session_subtitle(session)),
            subtitle_is_path: false,
            shortcut: None,
            status: session.status,
            command: PaletteCommand::SelectSession {
                machine_id: session.machine_id.clone(),
                session_id: session.id.clone(),
            },
            score: 500 + status_priority_bonus(session.status),
        });
    }

    for project in projects {
        if out.len() >= PALETTE_MAX_RESULTS {
            return out;
        }
        out.push(PaletteEntry {
            kind: PaletteEntryKind::Project,
            title: project.name.clone(),
            subtitle: project
                .local_path
                .as_ref()
                .map(|p| p.display().to_string())
                .or_else(|| project.group.clone()),
            subtitle_is_path: project.local_path.is_some(),
            shortcut: None,
            status: if project.needs_you_count > 0 {
                RowStatus::NeedsYou
            } else if project.active_count > 0 {
                RowStatus::Working
            } else {
                RowStatus::Idle
            },
            command: PaletteCommand::SelectProject {
                project_id: project.id.clone(),
            },
            score: 300,
        });
    }

    out
}

fn format_session_subtitle(session: &SessionRow) -> String {
    match session
        .project_name
        .as_deref()
        .filter(|p| !p.trim().is_empty())
    {
        Some(project) => format!("{project} · {}", session.machine_name),
        None => session.machine_name.clone(),
    }
}

const fn status_priority_bonus(status: RowStatus) -> i32 {
    match status {
        RowStatus::NeedsYou => 30,
        RowStatus::Failed => 24,
        RowStatus::Working => 18,
        RowStatus::Unread => 12,
        RowStatus::Idle => 0,
    }
}

fn max_opt(a: Option<i32>, b: Option<i32>) -> Option<i32> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.max(y)),
        (Some(x), None) => Some(x),
        (None, Some(y)) => Some(y),
        (None, None) => None,
    }
}

/// Scores a lowercased `needle` against `candidate` using exact, prefix,
/// word-boundary substring, substring, and subsequence fuzzy matching.
pub fn score_text(needle_lower: &str, candidate: &str) -> Option<i32> {
    if needle_lower.is_empty() {
        return Some(0);
    }
    let cand_lower = candidate.to_ascii_lowercase();
    if cand_lower == needle_lower {
        return Some(1_200);
    }

    let len_penalty = (cand_lower.len().min(80)) as i32;

    if cand_lower.starts_with(needle_lower) {
        return Some(1_000 - len_penalty);
    }

    if let Some(sub_score) = score_contiguous(&cand_lower, needle_lower) {
        return Some(sub_score - len_penalty / 2);
    }

    // Multi-token check: if needle has whitespace-separated tokens, every token must match.
    if needle_lower.contains(' ') {
        let mut sum = 0;
        let mut count = 0;
        for part in needle_lower.split_whitespace() {
            let part_score = score_contiguous(&cand_lower, part)
                .or_else(|| score_subsequence(part, &cand_lower))?;
            sum += part_score;
            count += 1;
        }
        if count > 0 {
            return Some(140 + (sum / count) - len_penalty / 2);
        }
    }

    score_subsequence(needle_lower, &cand_lower).map(|s| s - len_penalty / 2)
}

fn score_contiguous(cand_lower: &str, token: &str) -> Option<i32> {
    let mut best: Option<i32> = None;
    for (pos, _) in cand_lower.match_indices(token) {
        let boundary = pos == 0
            || matches!(
                cand_lower.as_bytes().get(pos.wrapping_sub(1)),
                Some(b' ' | b'/' | b'-' | b'_' | b'.')
            );
        let base = if boundary { 860 } else { 700 };
        let candidate_score = base - (pos as i32 * 2);
        best = Some(best.map_or(candidate_score, |prev| prev.max(candidate_score)));
    }
    best
}

fn score_subsequence(needle: &str, haystack: &str) -> Option<i32> {
    let h_bytes = haystack.as_bytes();
    let mut h_idx = 0usize;
    let mut prev_match: Option<usize> = None;
    let mut score: i32 = 360;

    for n_byte in needle.bytes() {
        let mut found = None;
        while h_idx < h_bytes.len() {
            if h_bytes[h_idx] == n_byte {
                found = Some(h_idx);
                h_idx += 1;
                break;
            }
            h_idx += 1;
        }
        let pos = found?;

        let at_word_start = pos == 0
            || matches!(
                h_bytes.get(pos.wrapping_sub(1)),
                Some(b' ' | b'/' | b'-' | b'_' | b'.')
            );
        if at_word_start {
            score += 28;
        }

        if let Some(prev) = prev_match {
            if pos == prev + 1 {
                score += 24;
            } else {
                let gap = (pos - prev - 1).min(20) as i32;
                score -= gap * 4;
            }
        } else {
            score -= (pos.min(24) as i32) * 2;
        }

        prev_match = Some(pos);
    }

    (score > 120).then_some(score)
}

/// Steps a selection index up or down with wraparound across `len` items.
pub const fn step_selection_index(current: usize, len: usize, down: bool) -> usize {
    if len == 0 {
        return 0;
    }
    let clamped = if current >= len { 0 } else { current };
    if down {
        (clamped + 1) % len
    } else if clamped == 0 {
        len - 1
    } else {
        clamped - 1
    }
}

/// Instant `Cmd+K` Command Palette GPUI entity.
pub struct CommandPalette {
    input: Entity<InputState>,
    open: bool,
    projects: Vec<ProjectSummary>,
    sessions: Vec<SessionRow>,
    entries: Vec<PaletteEntry>,
    selected_index: usize,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PaletteEvent> for CommandPalette {}

impl CommandPalette {
    /// Creates a closed `CommandPalette` entity ready to be toggled on `Cmd+K`.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Type a command, project, or session...")
        });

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
                    this.confirm(window, cx);
                }
                InputEvent::Focus | InputEvent::Blur => {}
            },
        );

        let entries = rank_palette_items("", &[], &[]);

        Self {
            input,
            open: false,
            projects: Vec::new(),
            sessions: Vec::new(),
            entries,
            selected_index: 0,
            _subscriptions: vec![sub],
        }
    }

    /// Returns whether the modal palette is currently visible.
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// Updates the searchable projects and sessions snapshot while keeping current selection bounded.
    pub fn set_catalog(
        &mut self,
        projects: Vec<ProjectSummary>,
        sessions: Vec<SessionRow>,
        cx: &mut Context<Self>,
    ) {
        self.projects = projects;
        self.sessions = sessions;
        let query = self.input.read(cx).value().to_string();
        self.entries = rank_palette_items(&query, &self.projects, &self.sessions);
        if self.selected_index >= self.entries.len() {
            self.selected_index = 0;
        }
        if self.open {
            cx.notify();
        }
    }

    /// Opens the palette immediately with fresh catalog snapshots and focuses the search input.
    pub fn open(
        &mut self,
        projects: Vec<ProjectSummary>,
        sessions: Vec<SessionRow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.projects = projects;
        self.sessions = sessions;
        self.open = true;
        self.selected_index = 0;
        self.input.update(cx, |state, cx| {
            state.clean(window, cx);
            state.focus(window, cx);
        });
        self.entries = rank_palette_items("", &self.projects, &self.sessions);
        cx.notify();
    }

    /// Toggles the palette open or closed without any animation delay.
    pub fn toggle(
        &mut self,
        projects: Vec<ProjectSummary>,
        sessions: Vec<SessionRow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open {
            self.dismiss(cx);
        } else {
            self.open(projects, sessions, window, cx);
        }
    }

    /// Closes the palette immediately without emitting a command.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.open = false;
            cx.notify();
        }
    }

    /// Closes the palette and emits [`PaletteEvent::Dismissed`].
    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.open = false;
            cx.emit(PaletteEvent::Dismissed);
            cx.notify();
        }
    }

    /// Moves the active highlight down by one row (wrapping at the end).
    pub fn select_next(&mut self, cx: &mut Context<Self>) {
        self.selected_index = step_selection_index(self.selected_index, self.entries.len(), true);
        cx.notify();
    }

    /// Moves the active highlight up by one row (wrapping at the top).
    pub fn select_prev(&mut self, cx: &mut Context<Self>) {
        self.selected_index = step_selection_index(self.selected_index, self.entries.len(), false);
        cx.notify();
    }

    /// Returns the currently highlighted command, if any entry matches.
    pub fn selected_command(&self) -> Option<PaletteCommand> {
        self.entries
            .get(self.selected_index)
            .map(|e| e.command.clone())
    }

    /// Executes the currently highlighted entry, closes the palette, and emits [`PaletteEvent::Execute`].
    pub fn confirm(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PaletteCommand> {
        let command = self.selected_command()?;
        self.open = false;
        self.input.update(cx, |state, cx| state.clean(window, cx));
        cx.emit(PaletteEvent::Execute(command.clone()));
        cx.notify();
        Some(command)
    }

    fn execute_index(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx < self.entries.len() {
            self.selected_index = idx;
            let _ = self.confirm(window, cx);
        }
    }

    fn recompute_entries(&mut self, query: &str) {
        self.entries = rank_palette_items(query, &self.projects, &self.sessions);
        self.selected_index = match self.entries.len().cmp(&0) {
            Ordering::Greater => 0,
            _ => 0,
        };
    }

    fn handle_key_capture(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.keystroke.key.as_str() {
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
                let _ = self.confirm(window, cx);
            }
            "escape" => {
                window.prevent_default();
                cx.stop_propagation();
                self.dismiss(cx);
            }
            _ => {}
        }
    }
}

impl Render for CommandPalette {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }

        let palette = BeepPalette::current(cx);

        let input_bar = div()
            .w_full()
            .px(px(14.0))
            .py(px(10.0))
            .border_b_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.input).appearance(false).cleanable(true)),
            )
            .child(render_key_hint("Esc", &palette));

        let results: AnyElement = if self.entries.is_empty() {
            div()
                .w_full()
                .px(px(16.0))
                .py(px(22.0))
                .font_family(sans_font())
                .text_size(px(13.0))
                .text_color(palette.muted)
                .child("No matching commands, projects, or sessions")
                .into_any_element()
        } else {
            let mut list = div().w_full().p(px(6.0)).flex().flex_col().gap(px(2.0));

            for (idx, entry) in self.entries.iter().enumerate() {
                let is_selected = idx == self.selected_index;
                list = list.child(self.render_entry_row(idx, entry, is_selected, &palette, cx));
            }

            div()
                .w_full()
                .max_h(px(PALETTE_MAX_LIST_HEIGHT_PX))
                .overflow_y_scrollbar()
                .id("command-palette-list-scroll")
                .child(list)
                .into_any_element()
        };

        let footer = div()
            .w_full()
            .px(px(14.0))
            .py(px(7.0))
            .border_t_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(render_footer_pair("Up / Down", "Navigate", &palette))
                    .child(render_footer_pair("Enter", "Run", &palette)),
            )
            .child(
                div()
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child("Cmd+K"),
            );

        let dialog = div()
            .id("command-palette-dialog")
            .w(px(PALETTE_WIDTH_PX))
            .rounded(px(RADIUS_LG))
            .bg(palette.sheet)
            .border_1()
            .border_color(palette.border_strong)
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .capture_key_down(cx.listener(Self::handle_key_capture))
            .child(input_bar)
            .child(results)
            .child(footer);

        // Instant centered modal backdrop: zero animation or transition per AGENTS.md.
        div()
            .id("command-palette-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(palette.frame.opacity(0.72))
            .flex()
            .items_start()
            .justify_center()
            .pt(px(84.0))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.dismiss(cx);
                }),
            )
            .child(dialog)
            .into_any_element()
    }
}

impl CommandPalette {
    fn render_entry_row(
        &self,
        idx: usize,
        entry: &PaletteEntry,
        is_selected: bool,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let row_id = ElementId::Name(SharedString::from(format!("palette-entry-{idx}")));

        let kind_label = match entry.kind {
            PaletteEntryKind::Action => "Action",
            PaletteEntryKind::Project => "Project",
            PaletteEntryKind::Session => "Session",
        };

        let mut text_line = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(14.0))
                    .text_color(palette.fg)
                    .child(SharedString::from(entry.title.clone())),
            );

        if let Some(sub) = entry.subtitle.as_deref().filter(|s| !s.is_empty()) {
            text_line = text_line.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(if entry.subtitle_is_path {
                        mono_font()
                    } else {
                        sans_font()
                    })
                    .text_size(px(12.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(sub.to_owned())),
            );
        }

        let trailing = match entry.shortcut {
            Some(shortcut) => render_key_hint(shortcut, &palette),
            None => div()
                .flex_shrink_0()
                .font_family(sans_font())
                .text_size(px(11.5))
                .text_color(palette.dim)
                .child(kind_label)
                .into_any_element(),
        };

        let mut row = div()
            .id(row_id)
            .w_full()
            .min_h(px(36.0))
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(RADIUS_MD))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(8.0))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.execute_index(idx, window, cx);
            }))
            .child(render_status_indicator(entry.status, &palette))
            .child(text_line)
            .child(trailing);

        if is_selected {
            row = row.bg(palette.active_pill);
        } else {
            row = row.hover(move |s| s.bg(palette.hover));
        }

        row.into_any_element()
    }
}

fn render_key_hint(label: &str, palette: &BeepPalette) -> AnyElement {
    div()
        .flex_shrink_0()
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(RADIUS_SM))
        .border_1()
        .border_color(palette.border)
        .font_family(mono_font())
        .text_size(px(11.0))
        .text_color(palette.dim)
        .child(SharedString::from(label.to_owned()))
        .into_any_element()
}

fn render_footer_pair(keys: &str, desc: &str, palette: &BeepPalette) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .child(
            div()
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.muted)
                .child(SharedString::from(keys.to_owned())),
        )
        .child(
            div()
                .font_family(sans_font())
                .text_size(px(11.5))
                .text_color(palette.dim)
                .child(SharedString::from(desc.to_owned())),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        PaletteCommand, PaletteEntryKind, builtin_palette_entries, rank_palette_items,
        step_selection_index,
    };
    use beep_app::{ProjectSummary, RowStatus, SessionRow};
    use std::path::PathBuf;

    fn sample_projects() -> Vec<ProjectSummary> {
        vec![
            ProjectSummary {
                id: "p-widget".into(),
                name: "acme/widget".into(),
                local_path: Some(PathBuf::from("/srv/work/widget")),
                group: Some("Core".into()),
                active_count: 1,
                needs_you_count: 1,
                pinned: true,
                color_index: 0,
                machine_count: 1,
            },
            ProjectSummary {
                id: "p-docs".into(),
                name: "acme/docs-site".into(),
                local_path: Some(PathBuf::from("/srv/work/docs")),
                group: None,
                active_count: 0,
                needs_you_count: 0,
                pinned: false,
                color_index: 1,
                machine_count: 1,
            },
        ]
    }

    fn sample_sessions() -> Vec<SessionRow> {
        vec![
            SessionRow {
                id: "s-1".into(),
                machine_id: "m-local".into(),
                machine_name: "build-box".into(),
                project_id: Some("p-widget".into()),
                project_name: Some("acme/widget".into()),
                parent_id: None,
                title: "Fix flaky sync reconnect test".into(),
                agent: "claude".into(),
                model: None,
                status: RowStatus::NeedsYou,
                doing: Some("Waiting for approval".into()),
                updated_label: "1m".into(),
                updated_ms: 100,
                changed_files: 2,
                cwd: None,
                branch: Some("fix/sync-reconnect".into()),
                last_message_preview: None,
                last_command: None,
                is_running: false,
            },
            SessionRow {
                id: "s-2".into(),
                machine_id: "m-gpu".into(),
                machine_name: "gpu-box".into(),
                project_id: Some("p-docs".into()),
                project_name: Some("acme/docs-site".into()),
                parent_id: None,
                title: "Audit release changelog".into(),
                agent: "codex".into(),
                model: None,
                status: RowStatus::Idle,
                doing: None,
                updated_label: "2h".into(),
                updated_ms: 50,
                changed_files: 0,
                cwd: None,
                branch: None,
                last_message_preview: None,
                last_command: None,
                is_running: false,
            },
        ]
    }

    #[test]
    fn empty_query_returns_all_required_builtin_actions_first() {
        let projects = sample_projects();
        let sessions = sample_sessions();
        let ranked = rank_palette_items("   ", &projects, &sessions);

        let builtin_count = builtin_palette_entries().len();
        assert!(ranked.len() >= builtin_count);
        assert!(
            ranked[..builtin_count]
                .iter()
                .all(|e| e.kind == PaletteEntryKind::Action)
        );

        let commands: Vec<&PaletteCommand> =
            ranked[..builtin_count].iter().map(|e| &e.command).collect();
        assert!(commands.contains(&&PaletteCommand::NewSession));
        assert!(commands.contains(&&PaletteCommand::ToggleTheme));
        assert!(commands.contains(&&PaletteCommand::OpenHome));
        assert!(commands.contains(&&PaletteCommand::OpenTerminals));
        assert!(commands.contains(&&PaletteCommand::OpenTimeline));
        assert!(commands.contains(&&PaletteCommand::OpenProjects));
        assert!(commands.contains(&&PaletteCommand::OpenMachines));
        assert!(commands.contains(&&PaletteCommand::OpenSettings));
        assert!(commands.contains(&&PaletteCommand::ToggleTerminal));
        assert!(commands.contains(&&PaletteCommand::ToggleChanges));
        assert!(commands.contains(&&PaletteCommand::ToggleFiles));
        assert!(commands.contains(&&PaletteCommand::ToggleDevices));

        // Active NeedsYou session follows built-in actions while idle sessions are omitted from empty query.
        assert!(ranked[builtin_count..].iter().any(|e| {
            e.command
                == PaletteCommand::SelectSession {
                    machine_id: "m-local".into(),
                    session_id: "s-1".into(),
                }
        }));
        assert!(!ranked.iter().any(|e| {
            e.command
                == PaletteCommand::SelectSession {
                    machine_id: "m-gpu".into(),
                    session_id: "s-2".into(),
                }
        }));
    }

    #[test]
    fn ranks_exact_substring_and_fuzzy_matches_across_actions_projects_and_sessions() {
        let projects = sample_projects();
        let sessions = sample_sessions();

        let theme_hits = rank_palette_items("tog th", &projects, &sessions);
        assert_eq!(
            theme_hits.first().map(|e| &e.command),
            Some(&PaletteCommand::ToggleTheme)
        );

        let fuzzy_theme = rank_palette_items("tglthm", &projects, &sessions);
        assert_eq!(
            fuzzy_theme.first().map(|e| &e.command),
            Some(&PaletteCommand::ToggleTheme)
        );

        let terminals_hits = rank_palette_items("open terminals", &projects, &sessions);
        assert_eq!(
            terminals_hits.first().map(|e| &e.command),
            Some(&PaletteCommand::OpenTerminals)
        );

        let timeline_hits = rank_palette_items("timeline", &projects, &sessions);
        assert_eq!(
            timeline_hits.first().map(|e| &e.command),
            Some(&PaletteCommand::OpenTimeline)
        );

        let term_hits = rank_palette_items("toggle terminal", &projects, &sessions);
        assert_eq!(
            term_hits.first().map(|e| &e.command),
            Some(&PaletteCommand::ToggleTerminal)
        );

        let proj_hits = rank_palette_items("widget", &projects, &sessions);
        assert_eq!(
            proj_hits.first().map(|e| &e.command),
            Some(&PaletteCommand::SelectProject {
                project_id: "p-widget".into()
            })
        );

        // Fuzzy subsequence match on session title ("flaky reconnect" -> "Fix flaky sync reconnect test").
        let sess_hits = rank_palette_items("flaky reconnect", &projects, &sessions);
        assert_eq!(
            sess_hits.first().map(|e| &e.command),
            Some(&PaletteCommand::SelectSession {
                machine_id: "m-local".into(),
                session_id: "s-1".into(),
            })
        );

        assert!(rank_palette_items("zzzz-nonexistent-query", &projects, &sessions).is_empty());
    }

    #[test]
    fn steps_keyboard_selection_with_wraparound() {
        assert_eq!(step_selection_index(0, 0, true), 0);
        assert_eq!(step_selection_index(0, 5, true), 1);
        assert_eq!(step_selection_index(4, 5, true), 0);
        assert_eq!(step_selection_index(0, 5, false), 4);
        assert_eq!(step_selection_index(3, 5, false), 2);
    }
}
