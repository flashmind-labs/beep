//! Instant `Cmd+K` Command Palette modal entity ported from Beep's `.cc-pal`
//! (`apps/desktop/src/shell/center/palette.tsx` and `apps/desktop/dist/center.css`).
//!
//! Searches across built-in actions, projects, and coding-agent sessions with
//! deterministic fuzzy/substring ranking, contiguous section grouping (`SESSIONS`,
//! `PROJECTS`, `ACTIONS`), bare 2x SVG marks, and `Up` / `Down` / `Enter` / `Esc`
//! keyboard navigation. Renders with zero entrance animation per `AGENTS.md`.

use std::borrow::Cow;

use beep_app::{ProjectSummary, RowStatus, SessionRow};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, AppContext as _, BoxShadow, Context, ElementId, Entity, EventEmitter, FontWeight,
    Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseMoveEvent,
    ParentElement as _, Pixels, Point, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, point, px, rgb,
};

use crate::icons::{self, UiGlyph};
use crate::theme::{BeepPalette, RADIUS_SM, RADIUS_XS, mono_font, sans_font};

/// Fixed width of the centered `.cc-pal` Command Palette dialog (`560px`).
pub const PALETTE_WIDTH_PX: f32 = 560.0;

/// Fixed height of the clean top search input row (`.cc-pal .q`, `40px`).
pub const PALETTE_SEARCH_HEIGHT_PX: f32 = 40.0;

/// Fixed height of each normal-weight result row (`.cc-pal .it`, `32px`).
pub const PALETTE_ROW_HEIGHT_PX: f32 = 32.0;

/// Width of the left accent indicator bar on the selected row (`2px`).
pub const PALETTE_ACCENT_BAR_WIDTH_PX: f32 = 2.0;

/// Maximum height of the scrollable results list inside the palette (`340px`).
pub const PALETTE_MAX_LIST_HEIGHT_PX: f32 = 340.0;

/// Maximum number of ranked entries returned for a single query by [`rank_palette_items`].
pub const PALETTE_MAX_RESULTS: usize = 32;

/// Maximum number of result rows mounted and navigable in [`CommandPalette`] (`30`).
pub const PALETTE_VISIBLE_CAP: usize = 30;

const PALETTE_SCRIM_TOP_OFFSET_PX: f32 = 70.0;
const PALETTE_ICON_SLOT_PX: f32 = 16.0;
const PALETTE_GLYPH_SIZE_PX: f32 = 14.0;
const PALETTE_LIST_PAD_PX: f32 = 6.0;
const PALETTE_LIST_GAP_PX: f32 = 1.0;
const PALETTE_FIRST_SECTION_HEIGHT_PX: f32 = 20.0;
const PALETTE_NEXT_SECTION_HEIGHT_PX: f32 = 26.0;
const PALETTE_STATUS_DOT_PX: f32 = 6.0;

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
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PaletteEntryKind {
    Action,
    Project,
    Session,
}

impl PaletteEntryKind {
    /// Uppercase `11.5px` medium section heading label for this group.
    pub const fn section_label(self) -> &'static str {
        match self {
            Self::Session => "SESSIONS",
            Self::Project => "PROJECTS",
            Self::Action => "ACTIONS",
        }
    }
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
    pub agent: Option<String>,
    pub color_index: u8,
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
        agent: None,
        color_index: 0,
        command,
        score: 0,
    }
}

/// Maps a [`PaletteCommand`] action to its bare 2x vector [`UiGlyph`].
pub const fn action_glyph(command: &PaletteCommand) -> UiGlyph {
    match command {
        PaletteCommand::NewSession => UiGlyph::Plus,
        PaletteCommand::OpenHome => UiGlyph::Home,
        PaletteCommand::OpenTerminals | PaletteCommand::ToggleTerminal => UiGlyph::Terminals,
        PaletteCommand::OpenTimeline => UiGlyph::Timeline,
        PaletteCommand::OpenProjects | PaletteCommand::SelectProject { .. } => UiGlyph::Folder,
        PaletteCommand::OpenMachines => UiGlyph::Subagents,
        PaletteCommand::OpenSettings => UiGlyph::Settings,
        PaletteCommand::ToggleChanges => UiGlyph::Changes,
        PaletteCommand::ToggleFiles => UiGlyph::File,
        PaletteCommand::ToggleDevices => UiGlyph::Artifacts,
        PaletteCommand::ToggleTheme => UiGlyph::Refresh,
        PaletteCommand::SelectSession { .. } => UiGlyph::Terminals,
    }
}

/// Panel fill for `.cc-pal` (`#151617` in Linear dark).
pub fn palette_panel_bg(palette: &BeepPalette) -> Hsla {
    palette.bg_surface
}

/// Hairline `1px` outer border color for `.cc-pal` (`#2d2f36` in Linear dark).
pub fn palette_panel_border(palette: &BeepPalette) -> Hsla {
    palette.border_strong
}

/// Active/selected `32px` row background fill (`#1f2127` in Linear dark).
pub fn palette_row_selected_bg(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        Hsla::from(rgb(0x1F2127))
    } else {
        palette.bg_selected
    }
}

/// Unselected row hover fill.
pub fn palette_row_hover_bg(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        Hsla::from(rgb(0x1A1C21))
    } else {
        palette.bg_hover
    }
}

/// Keycap fill for subtle `11px` monospace shortcut keys (`#1b1c1f` in Linear dark).
pub fn palette_kbd_bg(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        Hsla::from(rgb(0x1B1C1F))
    } else {
        palette.bg_elevated
    }
}

/// Keycap border for subtle `11px` monospace shortcut keys (`#27292e` in Linear dark).
pub fn palette_kbd_border(palette: &BeepPalette, selected: bool) -> Hsla {
    if palette.dark {
        if selected {
            palette.border_strong
        } else {
            Hsla::from(rgb(0x27292E))
        }
    } else if selected {
        palette.border_strong
    } else {
        palette.border
    }
}

/// Splits a shortcut chord like `"Cmd+N"` or `"Cmd+,"` into individual keycap labels.
pub fn split_shortcut_keys(shortcut: &str) -> Vec<&str> {
    shortcut
        .split('+')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect()
}

/// Ranks built-in actions, projects, and sessions against `query`.
///
/// An empty query returns the default built-in actions first, followed by
/// attention/active sessions and projects. Non-empty queries keep the top
/// matches grouped into contiguous `SESSIONS`, `PROJECTS`, and `ACTIONS`
/// sections ordered by each section's strongest match.
pub fn rank_palette_items(
    query: &str,
    projects: &[ProjectSummary],
    sessions: &[SessionRow],
) -> Vec<PaletteEntry> {
    rank_palette_catalog(query, projects, sessions, PALETTE_MAX_RESULTS).0
}

enum ScoredPaletteSource<'a> {
    Action(PaletteEntry),
    Project {
        project: &'a ProjectSummary,
        status: RowStatus,
    },
    Session(&'a SessionRow),
}

struct ScoredPaletteCandidate<'a> {
    kind: PaletteEntryKind,
    score: i32,
    source: ScoredPaletteSource<'a>,
}

impl<'a> ScoredPaletteCandidate<'a> {
    fn title(&self) -> &str {
        match &self.source {
            ScoredPaletteSource::Action(entry) => &entry.title,
            ScoredPaletteSource::Project { project, .. } => &project.name,
            ScoredPaletteSource::Session(session) => &session.title,
        }
    }

    fn into_entry(self) -> PaletteEntry {
        match self.source {
            ScoredPaletteSource::Action(mut entry) => {
                entry.score = self.score;
                entry
            }
            ScoredPaletteSource::Project { project, status } => PaletteEntry {
                kind: PaletteEntryKind::Project,
                title: project.name.clone(),
                subtitle: project
                    .local_path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .or_else(|| project.group.clone()),
                subtitle_is_path: project.local_path.is_some(),
                shortcut: None,
                status,
                agent: None,
                color_index: project.color_index,
                command: PaletteCommand::SelectProject {
                    project_id: project.id.clone(),
                },
                score: self.score,
            },
            ScoredPaletteSource::Session(session) => PaletteEntry {
                kind: PaletteEntryKind::Session,
                title: session.title.clone(),
                subtitle: Some(format_session_subtitle(session)),
                subtitle_is_path: false,
                shortcut: None,
                status: session.status,
                agent: Some(session.agent.clone()),
                color_index: 0,
                command: PaletteCommand::SelectSession {
                    machine_id: session.machine_id.clone(),
                    session_id: session.id.clone(),
                },
                score: self.score,
            },
        }
    }
}

/// Ranks the catalog up to `limit` items while also returning the full uncapped match count.
fn rank_palette_catalog(
    query: &str,
    projects: &[ProjectSummary],
    sessions: &[SessionRow],
    limit: usize,
) -> (Vec<PaletteEntry>, usize) {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return default_empty_query_entries(projects, sessions, limit);
    }

    let needle = trimmed.to_ascii_lowercase();
    let builtins = builtin_palette_entries();
    let mut matched: Vec<ScoredPaletteCandidate<'_>> = Vec::with_capacity(builtins.len() + 32);

    for (idx, entry) in builtins.into_iter().enumerate() {
        let title_score = score_text(&needle, &entry.title);
        let sub_score = entry
            .subtitle
            .as_deref()
            .and_then(|s| score_text(&needle, s))
            .map(|s| s - 140);

        if let Some(best) = max_opt(title_score, sub_score) {
            matched.push(ScoredPaletteCandidate {
                kind: PaletteEntryKind::Action,
                score: best + 25 - (idx as i32),
                source: ScoredPaletteSource::Action(entry),
            });
        }
    }

    for project in projects {
        let path_cow: Option<Cow<'_, str>> = project.local_path.as_deref().map(|p| {
            p.to_str()
                .map(Cow::Borrowed)
                .unwrap_or_else(|| p.to_string_lossy())
        });
        let title_score = score_text(&needle, &project.name);
        let group_score = project
            .group
            .as_deref()
            .and_then(|g| score_text(&needle, g))
            .map(|s| s - 120);
        let path_score = path_cow
            .as_deref()
            .and_then(|p| score_text(&needle, p))
            .map(|s| s - 150);

        if let Some(best) = max_opt(max_opt(title_score, group_score), path_score) {
            let (activity_boost, status) = if project.needs_you_count > 0 {
                (18, RowStatus::NeedsYou)
            } else if project.active_count > 0 {
                (10, RowStatus::Working)
            } else {
                (0, RowStatus::Idle)
            };
            matched.push(ScoredPaletteCandidate {
                kind: PaletteEntryKind::Project,
                score: best + activity_boost,
                source: ScoredPaletteSource::Project { project, status },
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
            matched.push(ScoredPaletteCandidate {
                kind: PaletteEntryKind::Session,
                score: best + status_priority_bonus(session.status),
                source: ScoredPaletteSource::Session(session),
            });
        }
    }

    let total_matches = matched.len();
    matched.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.title().cmp(b.title()))
    });
    matched.truncate(limit);

    let materialized: Vec<PaletteEntry> = matched
        .into_iter()
        .map(ScoredPaletteCandidate::into_entry)
        .collect();
    (group_entries_by_top_kind(materialized), total_matches)
}

fn group_entries_by_top_kind(sorted_entries: Vec<PaletteEntry>) -> Vec<PaletteEntry> {
    let cap = sorted_entries.len();
    let mut actions = Vec::new();
    let mut projects = Vec::new();
    let mut sessions = Vec::new();

    for entry in sorted_entries {
        match entry.kind {
            PaletteEntryKind::Action => actions.push(entry),
            PaletteEntryKind::Project => projects.push(entry),
            PaletteEntryKind::Session => sessions.push(entry),
        }
    }

    let mut groups: Vec<(PaletteEntryKind, i32, Vec<PaletteEntry>)> = Vec::with_capacity(3);
    for (kind, group) in [
        (PaletteEntryKind::Action, actions),
        (PaletteEntryKind::Project, projects),
        (PaletteEntryKind::Session, sessions),
    ] {
        if let Some(first) = group.first() {
            groups.push((kind, first.score, group));
        }
    }

    groups.sort_by(|(kind_a, score_a, _), (kind_b, score_b, _)| {
        score_b.cmp(score_a).then_with(|| kind_a.cmp(kind_b))
    });

    let mut out = Vec::with_capacity(cap);
    for (_, _, group) in groups {
        out.extend(group);
    }
    out
}

fn default_empty_query_entries(
    projects: &[ProjectSummary],
    sessions: &[SessionRow],
    limit: usize,
) -> (Vec<PaletteEntry>, usize) {
    let builtins = builtin_palette_entries();
    let mut active_sessions: Vec<&SessionRow> = sessions
        .iter()
        .filter(|s| s.status != RowStatus::Idle)
        .collect();
    active_sessions.sort_by(|a, b| {
        status_priority_bonus(b.status)
            .cmp(&status_priority_bonus(a.status))
            .then_with(|| b.updated_ms.cmp(&a.updated_ms))
    });

    let total_matches = builtins.len() + active_sessions.len() + projects.len();
    let mut out = Vec::with_capacity(total_matches.min(limit));

    for (idx, mut item) in builtins.into_iter().enumerate() {
        if out.len() >= limit {
            return (out, total_matches);
        }
        item.score = 1_000 - (idx as i32);
        out.push(item);
    }

    for session in active_sessions {
        if out.len() >= limit {
            return (out, total_matches);
        }
        out.push(PaletteEntry {
            kind: PaletteEntryKind::Session,
            title: session.title.clone(),
            subtitle: Some(format_session_subtitle(session)),
            subtitle_is_path: false,
            shortcut: None,
            status: session.status,
            agent: Some(session.agent.clone()),
            color_index: 0,
            command: PaletteCommand::SelectSession {
                machine_id: session.machine_id.clone(),
                session_id: session.id.clone(),
            },
            score: 500 + status_priority_bonus(session.status),
        });
    }

    for project in projects {
        if out.len() >= limit {
            return (out, total_matches);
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
            agent: None,
            color_index: project.color_index,
            command: PaletteCommand::SelectProject {
                project_id: project.id.clone(),
            },
            score: 300,
        });
    }

    (out, total_matches)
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

    let mut stack_buf = [0u8; 256];
    let heap_buf: String;
    let cand_lower: &str = if candidate.is_ascii() && candidate.len() <= stack_buf.len() {
        let slice = &mut stack_buf[..candidate.len()];
        slice.copy_from_slice(candidate.as_bytes());
        slice.make_ascii_lowercase();
        std::str::from_utf8(slice).unwrap_or("")
    } else {
        heap_buf = candidate.to_ascii_lowercase();
        &heap_buf
    };

    if cand_lower == needle_lower {
        return Some(1_200);
    }

    let len_penalty = (cand_lower.len().min(80)) as i32;

    if cand_lower.starts_with(needle_lower) {
        return Some(1_000 - len_penalty);
    }

    if let Some(sub_score) = score_contiguous(cand_lower, needle_lower) {
        return Some(sub_score - len_penalty / 2);
    }

    // Multi-token check: if needle has whitespace-separated tokens, every token must match.
    if needle_lower.contains(' ') {
        let mut sum = 0;
        let mut count = 0;
        for part in needle_lower.split_whitespace() {
            let part_score = score_contiguous(cand_lower, part)
                .or_else(|| score_subsequence(part, cand_lower))?;
            sum += part_score;
            count += 1;
        }
        if count > 0 {
            return Some(140 + (sum / count) - len_penalty / 2);
        }
    }

    score_subsequence(needle_lower, cand_lower).map(|s| s - len_penalty / 2)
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

/// Clamps a selection index to `0..visible_len` (or `0` when `visible_len == 0`).
pub const fn clamp_selection_index(current: usize, visible_len: usize) -> usize {
    if visible_len == 0 {
        0
    } else if current >= visible_len {
        visible_len - 1
    } else {
        current
    }
}

/// Formats the subtle muted truncation footer shown when more than `shown` (`30`) rows match.
pub fn format_truncation_footer(shown: usize, total: usize) -> Option<String> {
    (shown > 0 && total > shown)
        .then(|| format!("Showing top {shown} of {total} matches, type to filter"))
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

fn entry_vertical_bounds(entries: &[PaletteEntry], target_idx: usize) -> Option<(f32, f32)> {
    if target_idx >= entries.len() {
        return None;
    }

    let mut y = PALETTE_LIST_PAD_PX;
    for (idx, entry) in entries.iter().enumerate() {
        if idx == 0 {
            y += PALETTE_FIRST_SECTION_HEIGHT_PX + PALETTE_LIST_GAP_PX;
        } else if entries[idx - 1].kind != entry.kind {
            y += PALETTE_NEXT_SECTION_HEIGHT_PX + PALETTE_LIST_GAP_PX;
        }

        if idx == target_idx {
            let top = if idx == 0 { 0.0 } else { y };
            return Some((top, y + PALETTE_ROW_HEIGHT_PX + PALETTE_LIST_PAD_PX));
        }

        y += PALETTE_ROW_HEIGHT_PX + PALETTE_LIST_GAP_PX;
    }

    None
}

struct PreparedPaletteRow {
    row_id: ElementId,
    title: SharedString,
    trailing_meta: Option<SharedString>,
}

fn prepare_palette_rows(entries: &[PaletteEntry]) -> Vec<PreparedPaletteRow> {
    entries
        .iter()
        .take(PALETTE_VISIBLE_CAP)
        .enumerate()
        .map(|(idx, entry)| PreparedPaletteRow {
            row_id: ElementId::Name(SharedString::from(format!("palette-entry-{idx}"))),
            title: SharedString::from(entry.title.clone()),
            trailing_meta: entry
                .subtitle
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| SharedString::from(s.to_owned())),
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn sync_palette_results_cache(
    cached_query: &mut String,
    cached_catalog_rev: &mut u64,
    cached_results: &mut Vec<PaletteEntry>,
    cached_total_matches: &mut usize,
    query: &str,
    catalog_rev: u64,
    projects: &[ProjectSummary],
    sessions: &[SessionRow],
) -> bool {
    if *cached_catalog_rev == catalog_rev && cached_query == query {
        return false;
    }

    cached_query.clear();
    cached_query.push_str(query);
    *cached_catalog_rev = catalog_rev;
    let (results, total) = rank_palette_catalog(query, projects, sessions, PALETTE_VISIBLE_CAP);
    *cached_results = results;
    *cached_total_matches = total;
    true
}

/// Instant `Cmd+K` Command Palette GPUI entity.
pub struct CommandPalette {
    input: Entity<InputState>,
    list_scroll: ScrollHandle,
    open: bool,
    projects: Vec<ProjectSummary>,
    sessions: Vec<SessionRow>,
    catalog_rev: u64,
    cached_query: String,
    cached_catalog_rev: u64,
    cached_results: Vec<PaletteEntry>,
    cached_total_matches: usize,
    cached_rows: Vec<PreparedPaletteRow>,
    cached_truncation_note: Option<SharedString>,
    selected_index: usize,
    last_mouse_position: Option<Point<Pixels>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PaletteEvent> for CommandPalette {}

impl CommandPalette {
    /// Creates a closed `CommandPalette` entity ready to be toggled on `Cmd+K`.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search commands, projects, or sessions...")
        });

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
                    this.confirm(window, cx);
                }
                InputEvent::Focus | InputEvent::Blur => {}
            },
        );

        let (cached_results, cached_total_matches) =
            rank_palette_catalog("", &[], &[], PALETTE_VISIBLE_CAP);
        let cached_rows = prepare_palette_rows(&cached_results);
        let visible_len = cached_results.len().min(PALETTE_VISIBLE_CAP);
        let cached_truncation_note =
            format_truncation_footer(visible_len, cached_total_matches).map(SharedString::from);

        Self {
            input,
            list_scroll: ScrollHandle::new(),
            open: false,
            projects: Vec::new(),
            sessions: Vec::new(),
            catalog_rev: 1,
            cached_query: String::new(),
            cached_catalog_rev: 1,
            cached_results,
            cached_total_matches,
            cached_rows,
            cached_truncation_note,
            selected_index: 0,
            last_mouse_position: None,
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
        self.catalog_rev = self.catalog_rev.wrapping_add(1);
        let query = self.input.read(cx).value().to_string();
        let _ = self.refresh_cache(&query, false);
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
        self.catalog_rev = self.catalog_rev.wrapping_add(1);
        self.open = true;
        self.selected_index = 0;
        self.last_mouse_position = None;
        self.list_scroll.set_offset(point(px(0.0), px(0.0)));
        self.input.update(cx, |state, cx| {
            state.clean(window, cx);
            state.focus(window, cx);
        });
        let _ = self.refresh_cache("", true);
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

    /// Moves the active highlight down by one row (wrapping at the end of the 30-item visible window).
    pub fn select_next(&mut self, cx: &mut Context<Self>) {
        let len = self.visible_len();
        let clamped = clamp_selection_index(self.selected_index, len);
        self.selected_index = step_selection_index(clamped, len, true);
        self.scroll_selected_into_view();
        cx.notify();
    }

    /// Moves the active highlight up by one row (wrapping at the top of the 30-item visible window).
    pub fn select_prev(&mut self, cx: &mut Context<Self>) {
        let len = self.visible_len();
        let clamped = clamp_selection_index(self.selected_index, len);
        self.selected_index = step_selection_index(clamped, len, false);
        self.scroll_selected_into_view();
        cx.notify();
    }

    /// Returns the currently highlighted command within the capped visible list, if any entry matches.
    pub fn selected_command(&self) -> Option<PaletteCommand> {
        let visible = self.visible_entries();
        if visible.is_empty() {
            return None;
        }
        let idx = clamp_selection_index(self.selected_index, visible.len());
        visible.get(idx).map(|e| e.command.clone())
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

    fn visible_len(&self) -> usize {
        self.cached_results.len().min(PALETTE_VISIBLE_CAP)
    }

    fn visible_entries(&self) -> &[PaletteEntry] {
        &self.cached_results[..self.visible_len()]
    }

    fn execute_index(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx < self.visible_len() {
            self.selected_index = idx;
            let _ = self.confirm(window, cx);
        }
    }

    fn refresh_cache(&mut self, query: &str, reset_selection: bool) -> bool {
        let changed = sync_palette_results_cache(
            &mut self.cached_query,
            &mut self.cached_catalog_rev,
            &mut self.cached_results,
            &mut self.cached_total_matches,
            query,
            self.catalog_rev,
            &self.projects,
            &self.sessions,
        );
        if changed {
            self.cached_rows = prepare_palette_rows(&self.cached_results);
            let visible_len = self.visible_len();
            self.cached_truncation_note =
                format_truncation_footer(visible_len, self.cached_total_matches)
                    .map(SharedString::from);
            if reset_selection {
                self.selected_index = 0;
                self.list_scroll.set_offset(point(px(0.0), px(0.0)));
            } else {
                self.selected_index = clamp_selection_index(self.selected_index, visible_len);
            }
        }
        changed
    }

    fn scroll_selected_into_view(&self) {
        let visible = self.visible_entries();
        let idx = clamp_selection_index(self.selected_index, visible.len());
        let Some((row_top, row_bottom)) = entry_vertical_bounds(visible, idx) else {
            return;
        };
        let viewport_h = f32::from(self.list_scroll.bounds().size.height);
        if viewport_h <= 1.0 {
            return;
        }
        let cur_top = (-f32::from(self.list_scroll.offset().y)).max(0.0);
        if row_top < cur_top {
            self.list_scroll.set_offset(point(px(0.0), px(-row_top)));
        } else if row_bottom > cur_top + viewport_h {
            let next_top = (row_bottom - viewport_h).max(0.0);
            self.list_scroll.set_offset(point(px(0.0), px(-next_top)));
        }
    }

    fn handle_key_capture(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let m = &event.keystroke.modifiers;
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
            "p" if m.control && !m.platform && !m.alt => {
                window.prevent_default();
                cx.stop_propagation();
                self.select_prev(cx);
            }
            "n" if m.control && !m.platform && !m.alt => {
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
            "tab" => {
                window.prevent_default();
                cx.stop_propagation();
                self.input.update(cx, |state, cx| state.focus(window, cx));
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
        {
            let raw_query = self.input.read(cx).value();
            if self.cached_catalog_rev != self.catalog_rev
                || self.cached_query != raw_query.as_ref()
            {
                let owned_query = raw_query.to_string();
                let _ = self.refresh_cache(&owned_query, false);
            }
        }

        let search_row = div()
            .w_full()
            .h(px(PALETTE_SEARCH_HEIGHT_PX))
            .px(px(14.0))
            .border_b_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(icons::render_glyph(
                UiGlyph::Search,
                PALETTE_GLYPH_SIZE_PX,
                palette.muted,
            ))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.input)
                        .appearance(false)
                        .bordered(false)
                        .focus_bordered(false)
                        .cleanable(true)
                        .w_full()
                        .font_family(sans_font())
                        .text_size(px(15.0))
                        .text_color(palette.fg),
                ),
            );

        let visible_len = self.visible_len();
        let selected_idx = clamp_selection_index(self.selected_index, visible_len);

        let results: AnyElement = if visible_len == 0 {
            let trimmed_query = self.cached_query.trim();
            let empty_message = if trimmed_query.is_empty() {
                SharedString::from("No matching commands, projects, or sessions.")
            } else {
                SharedString::from(format!("Nothing matches \"{trimmed_query}\"."))
            };
            div()
                .w_full()
                .px(px(14.0))
                .py(px(22.0))
                .flex()
                .items_center()
                .justify_center()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(13.0))
                .text_color(palette.muted)
                .child(empty_message)
                .into_any_element()
        } else {
            let mut list = div()
                .w_full()
                .p(px(PALETTE_LIST_PAD_PX))
                .flex()
                .flex_col()
                .gap(px(PALETTE_LIST_GAP_PX));

            for idx in 0..visible_len {
                let entry = &self.cached_results[idx];
                let show_header = idx == 0 || self.cached_results[idx - 1].kind != entry.kind;
                if show_header {
                    list = list.child(render_section_label(
                        entry.kind.section_label(),
                        idx == 0,
                        &palette,
                    ));
                }

                let is_selected = idx == selected_idx;
                list = list.child(self.render_entry_row(idx, entry, is_selected, &palette, cx));
            }

            if let Some(note) = &self.cached_truncation_note {
                list = list.child(
                    div()
                        .w_full()
                        .px(px(10.0))
                        .py(px(6.0))
                        .font_family(sans_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(11.5))
                        .text_color(palette.dim)
                        .child(note.clone()),
                );
            }

            let scroll_inner = div()
                .id("command-palette-list-scroll")
                .w_full()
                .max_h(px(PALETTE_MAX_LIST_HEIGHT_PX))
                .overflow_y_scroll()
                .track_scroll(&self.list_scroll)
                .child(list);

            div()
                .relative()
                .w_full()
                .child(scroll_inner)
                .vertical_scrollbar(&self.list_scroll)
                .into_any_element()
        };

        let footer = div()
            .w_full()
            .px(px(14.0))
            .py(px(6.0))
            .border_t_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .gap(px(14.0))
            .child(render_footer_pair(&["Up", "Down"], "move", &palette))
            .child(render_footer_pair(&["Enter"], "open", &palette))
            .child(render_footer_pair(&["Esc"], "close", &palette));

        let dialog = div()
            .id("command-palette-dialog")
            .w(px(PALETTE_WIDTH_PX))
            .rounded(px(RADIUS_SM))
            .bg(palette_panel_bg(&palette))
            .border_1()
            .border_color(palette_panel_border(&palette))
            .shadow(palette_panel_shadows(&palette))
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .capture_key_down(cx.listener(Self::handle_key_capture))
            .child(search_row)
            .child(results)
            .child(footer);

        let scrim_bg = if palette.dark {
            Hsla::from(rgb(0x000000)).opacity(0.50)
        } else {
            palette.fg.opacity(0.18)
        };

        // Instant centered `.cc-scrim` modal backdrop: zero animation or transition per AGENTS.md.
        div()
            .id("command-palette-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(scrim_bg)
            .flex()
            .items_start()
            .justify_center()
            .pt(px(PALETTE_SCRIM_TOP_OFFSET_PX))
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
        let prepared = self.cached_rows.get(idx);
        let row_id = prepared
            .map(|r| r.row_id.clone())
            .unwrap_or_else(|| ElementId::Name(SharedString::from(format!("palette-entry-{idx}"))));
        let title_text = prepared
            .map(|r| r.title.clone())
            .unwrap_or_else(|| SharedString::from(entry.title.clone()));
        let trailing_meta = prepared.and_then(|r| r.trailing_meta.clone());
        let hover_bg = palette_row_hover_bg(&palette);

        let leading_icon = render_entry_icon(entry, is_selected, &palette);

        let title_el = div()
            .min_w_0()
            .truncate()
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(13.0))
            .text_color(palette.fg)
            .child(title_text);

        let mut row = div()
            .id(row_id)
            .relative()
            .overflow_hidden()
            .w_full()
            .h(px(PALETTE_ROW_HEIGHT_PX))
            .px(px(10.0))
            .rounded(px(RADIUS_XS))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if this.last_mouse_position != Some(event.position) {
                    this.last_mouse_position = Some(event.position);
                    if this.selected_index != idx {
                        this.selected_index = idx;
                        cx.notify();
                    }
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.execute_index(idx, window, cx);
            }));

        if is_selected {
            row = row.bg(palette_row_selected_bg(&palette)).child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(PALETTE_ACCENT_BAR_WIDTH_PX))
                    .bg(palette.accent),
            );
        } else {
            row = row.hover(move |s| s.bg(hover_bg));
        }

        let left = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(leading_icon)
            .child(title_el);

        row = row.child(left);

        if let Some(trailing) = render_entry_trailing(entry, trailing_meta, is_selected, &palette) {
            row = row.child(trailing);
        }

        row.into_any_element()
    }
}

fn palette_panel_shadows(palette: &BeepPalette) -> Vec<BoxShadow> {
    let (drop_alpha, contact_alpha) = if palette.dark {
        (0.54, 0.28)
    } else {
        (0.16, 0.08)
    };
    let ink = Hsla::from(rgb(0x000000));

    vec![
        BoxShadow {
            color: ink.opacity(drop_alpha),
            offset: point(px(0.0), px(22.0)),
            blur_radius: px(54.0),
            spread_radius: px(-8.0),
            inset: false,
        },
        BoxShadow {
            color: ink.opacity(contact_alpha),
            offset: point(px(0.0), px(4.0)),
            blur_radius: px(12.0),
            spread_radius: px(-2.0),
            inset: false,
        },
    ]
}

fn render_section_label(label: &'static str, is_first: bool, palette: &BeepPalette) -> AnyElement {
    let mut header = div()
        .w_full()
        .px(px(10.0))
        .flex()
        .items_center()
        .font_family(mono_font())
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(11.5))
        .text_color(palette.dim)
        .child(label);

    if is_first {
        header = header.h(px(PALETTE_FIRST_SECTION_HEIGHT_PX));
    } else {
        header = header.h(px(PALETTE_NEXT_SECTION_HEIGHT_PX)).pt(px(6.0));
    }

    header.into_any_element()
}

fn render_entry_icon(entry: &PaletteEntry, is_selected: bool, palette: &BeepPalette) -> AnyElement {
    let glyph_color = if is_selected {
        palette.fg
    } else {
        palette.muted
    };

    let mark = match entry.kind {
        PaletteEntryKind::Session => match entry
            .agent
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty())
        {
            Some(agent) => icons::render_harness_icon_sized(agent, PALETTE_GLYPH_SIZE_PX, palette),
            None => icons::render_glyph(UiGlyph::Terminals, PALETTE_GLYPH_SIZE_PX, glyph_color),
        },
        PaletteEntryKind::Project => icons::render_project_swatch(entry.color_index, true),
        PaletteEntryKind::Action => icons::render_glyph(
            action_glyph(&entry.command),
            PALETTE_GLYPH_SIZE_PX,
            glyph_color,
        ),
    };

    div()
        .w(px(PALETTE_ICON_SLOT_PX))
        .h(px(PALETTE_ICON_SLOT_PX))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(mark)
        .into_any_element()
}

fn render_entry_trailing(
    entry: &PaletteEntry,
    prepared_meta: Option<SharedString>,
    is_selected: bool,
    palette: &BeepPalette,
) -> Option<AnyElement> {
    if let Some(shortcut) = entry.shortcut {
        let keys = split_shortcut_keys(shortcut);
        if !keys.is_empty() {
            return Some(render_shortcut_chord(&keys, is_selected, palette));
        }
    }

    if entry.kind == PaletteEntryKind::Action {
        return None;
    }

    let meta = prepared_meta.or_else(|| {
        entry
            .subtitle
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| SharedString::from(s.to_owned()))
    });
    let status_dot = session_status_dot_color(entry, palette);

    if meta.is_none() && status_dot.is_none() {
        return None;
    }

    let mut right = div().flex_shrink_0().flex().items_center().gap(px(6.0));

    if let Some(dot_color) = status_dot {
        right = right.child(
            div()
                .w(px(PALETTE_STATUS_DOT_PX))
                .h(px(PALETTE_STATUS_DOT_PX))
                .flex_shrink_0()
                .rounded_full()
                .bg(dot_color),
        );
    }

    if let Some(text) = meta {
        right = right.child(
            div()
                .max_w(px(230.0))
                .truncate()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(text),
        );
    }

    Some(right.into_any_element())
}

fn session_status_dot_color(entry: &PaletteEntry, palette: &BeepPalette) -> Option<Hsla> {
    if entry.kind != PaletteEntryKind::Session {
        return None;
    }
    match entry.status {
        RowStatus::NeedsYou => Some(palette.needs_you),
        RowStatus::Working | RowStatus::Unread => Some(palette.ok),
        RowStatus::Failed => Some(palette.err),
        RowStatus::Idle => None,
    }
}

fn render_shortcut_chord(keys: &[&str], selected: bool, palette: &BeepPalette) -> AnyElement {
    let mut row = div().flex_shrink_0().flex().items_center().gap(px(3.0));
    for key in keys {
        row = row.child(render_kbd_key(key, selected, palette));
    }
    row.into_any_element()
}

fn render_kbd_key(label: &str, selected: bool, palette: &BeepPalette) -> AnyElement {
    let fg = if selected { palette.fg } else { palette.muted };

    div()
        .flex_shrink_0()
        .px(px(4.5))
        .py(px(1.0))
        .rounded(px(3.5))
        .bg(palette_kbd_bg(palette))
        .border_1()
        .border_color(palette_kbd_border(palette, selected))
        .font_family(mono_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(11.0))
        .text_color(fg)
        .child(SharedString::from(label.to_owned()))
        .into_any_element()
}

fn render_footer_pair(
    keys: &[&'static str],
    desc: &'static str,
    palette: &BeepPalette,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .child(render_shortcut_chord(keys, false, palette))
        .child(
            div()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child(desc),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        PALETTE_ACCENT_BAR_WIDTH_PX, PALETTE_ROW_HEIGHT_PX, PALETTE_SEARCH_HEIGHT_PX,
        PALETTE_VISIBLE_CAP, PALETTE_WIDTH_PX, PaletteCommand, PaletteEntry, PaletteEntryKind,
        action_glyph, builtin_palette_entries, clamp_selection_index, entry_vertical_bounds,
        format_truncation_footer, palette_kbd_bg, palette_kbd_border, palette_panel_bg,
        palette_panel_border, palette_row_selected_bg, rank_palette_items, split_shortcut_keys,
        step_selection_index, sync_palette_results_cache,
    };
    use crate::icons::UiGlyph;
    use crate::theme::BeepPalette;
    use beep_app::{ProjectSummary, RowStatus, SessionRow};
    use gpui_kit::{Hsla, rgb};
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
                color_index: 3,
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

    #[test]
    fn cc_pal_surface_ladder_icons_and_sections_match_beep_spec() {
        let dark = BeepPalette::dark();
        assert_eq!(PALETTE_WIDTH_PX, 560.0);
        assert_eq!(PALETTE_SEARCH_HEIGHT_PX, 40.0);
        assert_eq!(PALETTE_ROW_HEIGHT_PX, 32.0);
        assert_eq!(PALETTE_ACCENT_BAR_WIDTH_PX, 2.0);

        assert_eq!(palette_panel_bg(&dark), Hsla::from(rgb(0x151617)));
        assert_eq!(palette_panel_border(&dark), Hsla::from(rgb(0x2D2F36)));
        assert_eq!(dark.fg, Hsla::from(rgb(0xE3E4E6)));
        assert_eq!(palette_row_selected_bg(&dark), Hsla::from(rgb(0x1F2127)));
        assert_eq!(dark.accent, Hsla::from(rgb(0x5E6AD2)));
        assert_eq!(palette_kbd_bg(&dark), Hsla::from(rgb(0x1B1C1F)));
        assert_eq!(palette_kbd_border(&dark, false), Hsla::from(rgb(0x27292E)));
        assert_eq!(palette_kbd_border(&dark, true), Hsla::from(rgb(0x2D2F36)));

        assert_eq!(PaletteEntryKind::Session.section_label(), "SESSIONS");
        assert_eq!(PaletteEntryKind::Project.section_label(), "PROJECTS");
        assert_eq!(PaletteEntryKind::Action.section_label(), "ACTIONS");

        assert_eq!(split_shortcut_keys("Cmd+N"), vec!["Cmd", "N"]);
        assert_eq!(split_shortcut_keys("Cmd+,"), vec!["Cmd", ","]);

        assert_eq!(action_glyph(&PaletteCommand::NewSession), UiGlyph::Plus);
        assert_eq!(action_glyph(&PaletteCommand::OpenHome), UiGlyph::Home);
        assert_eq!(
            action_glyph(&PaletteCommand::OpenSettings),
            UiGlyph::Settings
        );
        assert_eq!(
            action_glyph(&PaletteCommand::ToggleChanges),
            UiGlyph::Changes
        );

        let projects = sample_projects();
        let sessions = sample_sessions();
        let hits = rank_palette_items("acme", &projects, &sessions);
        // Contiguous sections: each PaletteEntryKind appears in at most one contiguous run.
        let mut transitions = 0usize;
        for pair in hits.windows(2) {
            if pair[0].kind != pair[1].kind {
                transitions += 1;
            }
        }
        assert!(transitions <= 2);

        // Session and project metadata carry bare-icon harness and swatch color index.
        let proj = hits
            .iter()
            .find(|e| e.kind == PaletteEntryKind::Project && e.title == "acme/widget")
            .expect("project hit");
        assert_eq!(proj.color_index, 3);

        let sess = hits
            .iter()
            .find(|e| e.kind == PaletteEntryKind::Session && e.title.contains("flaky"))
            .expect("session hit");
        assert_eq!(sess.agent.as_deref(), Some("claude"));

        let (top0, bottom0) = entry_vertical_bounds(&hits, 0).expect("row 0 bounds");
        let (top1, bottom1) = entry_vertical_bounds(&hits, 1).expect("row 1 bounds");
        assert_eq!(top0, 0.0);
        assert!(bottom0 > top0);
        assert!(top1 > top0);
        assert!(bottom1 > bottom0);
    }

    #[test]
    fn caches_palette_results_caps_at_30_rows_and_clamps_selection() {
        assert_eq!(PALETTE_VISIBLE_CAP, 30);

        let projects = sample_projects();
        let many_sessions: Vec<SessionRow> = (0..85)
            .map(|idx| SessionRow {
                id: format!("s-{idx}"),
                machine_id: "m-local".into(),
                machine_name: "build-box".into(),
                project_id: Some("p-widget".into()),
                project_name: Some("acme/widget".into()),
                parent_id: None,
                title: format!("Session task item {idx}"),
                agent: "claude".into(),
                model: None,
                status: RowStatus::Working,
                doing: None,
                updated_label: "1m".into(),
                updated_ms: 1_000 - i64::from(idx),
                changed_files: 0,
                cwd: None,
                branch: None,
                last_message_preview: None,
                last_command: None,
                is_running: true,
            })
            .collect();

        let mut cached_query = String::new();
        let mut cached_rev = 0u64;
        let mut cached_results: Vec<PaletteEntry> = Vec::new();
        let mut cached_total = 0usize;

        // Initial compute for empty query at catalog rev 1.
        assert!(sync_palette_results_cache(
            &mut cached_query,
            &mut cached_rev,
            &mut cached_results,
            &mut cached_total,
            "",
            1,
            &projects,
            &many_sessions,
        ));
        assert_eq!(cached_results.len(), PALETTE_VISIBLE_CAP);
        assert_eq!(
            cached_total,
            builtin_palette_entries().len() + many_sessions.len() + projects.len()
        );
        assert_eq!(
            format_truncation_footer(cached_results.len(), cached_total),
            Some(format!(
                "Showing top 30 of {cached_total} matches, type to filter"
            ))
        );

        // Repeated render frames with same query and catalog_rev do not recompute.
        assert!(!sync_palette_results_cache(
            &mut cached_query,
            &mut cached_rev,
            &mut cached_results,
            &mut cached_total,
            "",
            1,
            &projects,
            &many_sessions,
        ));

        // Query change invalidates cache and caps matching rows at 30 while tracking total matches.
        assert!(sync_palette_results_cache(
            &mut cached_query,
            &mut cached_rev,
            &mut cached_results,
            &mut cached_total,
            "Session task",
            1,
            &projects,
            &many_sessions,
        ));
        assert_eq!(cached_results.len(), PALETTE_VISIBLE_CAP);
        assert!(cached_total >= 85);

        // Same non-empty query on subsequent frames hits cache.
        assert!(!sync_palette_results_cache(
            &mut cached_query,
            &mut cached_rev,
            &mut cached_results,
            &mut cached_total,
            "Session task",
            1,
            &projects,
            &many_sessions,
        ));

        // Catalog revision bump (set_catalog) invalidates cache even when query text is unchanged.
        let fewer = &many_sessions[..5];
        assert!(sync_palette_results_cache(
            &mut cached_query,
            &mut cached_rev,
            &mut cached_results,
            &mut cached_total,
            "Session task",
            2,
            &projects,
            fewer,
        ));
        assert!(cached_results.len() < PALETTE_VISIBLE_CAP);
        assert_eq!(
            format_truncation_footer(cached_results.len(), cached_total),
            None
        );

        // Selection clamping stays bounded within 0..30 (and 0 when empty).
        assert_eq!(clamp_selection_index(0, 0), 0);
        assert_eq!(clamp_selection_index(45, PALETTE_VISIBLE_CAP), 29);
        assert_eq!(
            step_selection_index(
                clamp_selection_index(45, PALETTE_VISIBLE_CAP),
                PALETTE_VISIBLE_CAP,
                true
            ),
            0
        );
        assert_eq!(step_selection_index(0, PALETTE_VISIBLE_CAP, false), 29);
    }
}
