//! Instant `Cmd+K` Command Palette modal entity ported from Beep's `.cc-pal`
//! (`apps/desktop/src/shell/center/palette.tsx` and `apps/desktop/dist/center.css`).
//!
//! Searches across built-in actions, projects, and coding-agent sessions with
//! deterministic fuzzy/substring ranking, contiguous section grouping (`SESSIONS`,
//! `PROJECTS`, `ACTIONS`), bare 2x SVG marks, and `Up` / `Down` / `Enter` / `Esc`
//! keyboard navigation. Renders with zero entrance animation per `AGENTS.md`.

use std::borrow::Cow;

use beep_controller::{ProjectSummary, RowStatus, SessionRow};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, ElementId, Entity, EventEmitter, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseMoveEvent,
    ParentElement as _, Pixels, Point, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, point, px, rgb,
};

use crate::icons::{self, UiGlyph};
use crate::theme::{BeepPalette, RADIUS_MD, RADIUS_SM, RADIUS_XS, chrome_font, label, sans_font};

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
    Setting(crate::settings_view::SettingsSection),
    Machine(String),
    File(String),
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

/// Source category of a ranked palette row, ordered by original Beep's `TOP_ORDER`
/// (`Project` -> `Session` -> `Action`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PaletteEntryKind {
    Project,
    Session,
    Action,
}

impl PaletteEntryKind {
    /// Uppercase `11.5px` medium section heading label for this group.
    pub const fn section_label(self) -> &'static str {
        match self {
            Self::Session => "Sessions",
            Self::Project => "Projects",
            Self::Action => "Actions",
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
            None,
            PaletteCommand::OpenHome,
        ),
        action_entry(
            "Open Terminals",
            Some("Browse and open interactive terminals across machines"),
            None,
            PaletteCommand::OpenTerminals,
        ),
        action_entry(
            "Open Timeline",
            Some("Chronological stream of agent turns, sessions, and forge activity"),
            None,
            PaletteCommand::OpenTimeline,
        ),
        action_entry(
            "Open Projects",
            Some("Browse active and shared projects"),
            None,
            PaletteCommand::OpenProjects,
        ),
        action_entry(
            "Open Machines",
            Some("Inspect paired mesh machines and phone pairing QR"),
            None,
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
            Some("Cmd+3"),
            PaletteCommand::ToggleChanges,
        ),
        action_entry(
            "Toggle Files",
            Some("Show or hide the project file explorer dock"),
            Some("Cmd+2"),
            PaletteCommand::ToggleFiles,
        ),
        action_entry(
            "Toggle Devices",
            Some("Show or hide the simulator and emulator mirror dock"),
            None,
            PaletteCommand::ToggleDevices,
        ),
        action_entry(
            "New Terminal",
            Some("Open a terminal in this folder"),
            Some("Ctrl+`"),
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
        PaletteCommand::OpenMachines | PaletteCommand::Machine(_) => UiGlyph::Subagents,
        PaletteCommand::OpenSettings | PaletteCommand::Setting(_) => UiGlyph::Settings,
        PaletteCommand::ToggleChanges => UiGlyph::Changes,
        PaletteCommand::ToggleFiles | PaletteCommand::File(_) => UiGlyph::File,
        PaletteCommand::ToggleDevices => UiGlyph::Artifacts,
        PaletteCommand::ToggleTheme => UiGlyph::Refresh,
        PaletteCommand::SelectSession { .. } => UiGlyph::Terminals,
    }
}

/// Panel fill for the command palette and keyboard shortcuts.
pub fn palette_panel_bg(palette: &BeepPalette) -> Hsla {
    palette.bg_surface
}

/// Outer hairline for floating keyboard panels.
pub fn palette_panel_border(palette: &BeepPalette) -> Hsla {
    palette.border_strong
}

/// Selection wash behind the active command.
pub fn palette_row_selected_bg(palette: &BeepPalette) -> Hsla {
    palette.dark_tint(0.07, palette.bg_selected)
}

/// Unselected row hover fill.
pub fn palette_row_hover_bg(palette: &BeepPalette) -> Hsla {
    palette.bg_hover
}

/// Translucent keycap fill.
pub fn palette_kbd_bg(palette: &BeepPalette) -> Hsla {
    palette.dark_tint(0.055, palette.bg_elevated)
}

/// The selected command gets a slightly brighter keycap outline.
pub fn palette_kbd_border(palette: &BeepPalette, selected: bool) -> Hsla {
    if selected {
        palette.border_strong
    } else {
        palette.dark_tint(0.09, palette.border)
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
/// An empty query returns balanced per-group quotas ordered `PROJECTS`,
/// `SESSIONS`, and `ACTIONS` so projects and recent/active sessions are both
/// visible immediately above the fold. Non-empty queries score each group
/// independently with balanced quotas and keep contiguous sections ordered by
/// each group's strongest match (`Project` beating `Session` on equal tier).
pub fn rank_palette_items(
    query: &str,
    projects: &[ProjectSummary],
    sessions: &[SessionRow],
) -> Vec<PaletteEntry> {
    rank_palette_catalog(query, projects, sessions, PALETTE_MAX_RESULTS).0
}

/// Same-tier tie-break bonus for direct `Project` title matches, mirroring original
/// Beep's `TOP_ORDER` where `project` outranks `agent_session` and `action`.
const PROJECT_TITLE_TOP_ORDER_BONUS: i32 = 60;

enum ScoredPaletteSource<'a> {
    Action(PaletteEntry),
    Project {
        project: &'a ProjectSummary,
        status: RowStatus,
    },
    Session(&'a SessionRow),
}

struct ScoredPaletteCandidate<'a> {
    score: i32,
    source: ScoredPaletteSource<'a>,
}

impl<'a> ScoredPaletteCandidate<'a> {
    fn title(&self) -> &str {
        match &self.source {
            ScoredPaletteSource::Action(entry) => &entry.title,
            ScoredPaletteSource::Project { project, .. } => project.label(),
            ScoredPaletteSource::Session(session) => &session.title,
        }
    }

    fn into_entry(self) -> PaletteEntry {
        match self.source {
            ScoredPaletteSource::Action(mut entry) => {
                entry.score = self.score;
                entry
            }
            ScoredPaletteSource::Project { project, status } => {
                project_to_palette_entry(project, status, self.score)
            }
            ScoredPaletteSource::Session(session) => session_to_palette_entry(session, self.score),
        }
    }
}

fn project_row_status(project: &ProjectSummary) -> RowStatus {
    if project.needs_you_count > 0 {
        RowStatus::NeedsYou
    } else if project.active_count > 0 {
        RowStatus::Working
    } else {
        RowStatus::Idle
    }
}

fn project_to_palette_entry(
    project: &ProjectSummary,
    status: RowStatus,
    score: i32,
) -> PaletteEntry {
    PaletteEntry {
        kind: PaletteEntryKind::Project,
        title: project.label().to_owned(),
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
        score,
    }
}

fn session_to_palette_entry(session: &SessionRow, score: i32) -> PaletteEntry {
    PaletteEntry {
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
        score,
    }
}

/// Allocates reserved per-group quotas `[proj_base, sess_base, act_base]` first so no single
/// group can crowd out the others, then distributes any unused capacity up to `limit`
/// following `fill_priority`.
fn allocate_group_quotas(
    available: [usize; 3],
    base_quotas: [usize; 3],
    fill_priority: [usize; 3],
    limit: usize,
) -> [usize; 3] {
    if limit == 0 {
        return [0, 0, 0];
    }

    let base_sum = base_quotas[0] + base_quotas[1] + base_quotas[2];
    let scaled = if limit >= base_sum && base_sum > 0 {
        base_quotas
    } else {
        let p = (limit / 3).max(1);
        let rem = limit.saturating_sub(p);
        let s = rem / 2;
        let a = rem.saturating_sub(s);
        [p, s, a]
    };

    let mut takes = [0usize; 3];
    let mut used = 0usize;
    for idx in 0..3 {
        let room = limit.saturating_sub(used);
        let take = available[idx].min(scaled[idx]).min(room);
        takes[idx] = take;
        used += take;
    }

    let mut rem = limit.saturating_sub(used);
    for &idx in &fill_priority {
        if rem == 0 {
            break;
        }
        let extra = available[idx].saturating_sub(takes[idx]).min(rem);
        takes[idx] += extra;
        rem -= extra;
    }

    takes
}

/// Ranks the catalog up to `limit` items while also returning the full uncapped match count.
fn rank_palette_catalog(
    query: &str,
    projects: &[ProjectSummary],
    sessions: &[SessionRow],
    limit: usize,
) -> (Vec<PaletteEntry>, usize) {
    rank_with_actions(query, projects, sessions, limit, &[])
}

fn rank_with_actions(
    query: &str,
    projects: &[ProjectSummary],
    sessions: &[SessionRow],
    limit: usize,
    extra: &[PaletteEntry],
) -> (Vec<PaletteEntry>, usize) {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return default_empty_query_entries(projects, sessions, limit);
    }

    let needle = trimmed.to_ascii_lowercase();
    let builtins = builtin_palette_entries();
    let mut matched_projects: Vec<ScoredPaletteCandidate<'_>> =
        Vec::with_capacity(projects.len().min(32));
    let mut matched_sessions: Vec<ScoredPaletteCandidate<'_>> =
        Vec::with_capacity(sessions.len().min(64));
    let mut matched_actions: Vec<ScoredPaletteCandidate<'_>> = Vec::with_capacity(builtins.len());

    for project in projects {
        let path_cow: Option<Cow<'_, str>> = project.local_path.as_deref().map(|p| {
            p.to_str()
                .map(Cow::Borrowed)
                .unwrap_or_else(|| p.to_string_lossy())
        });
        let label = project.label();
        let full_title_score = max_opt(
            score_text(&needle, label),
            score_text(&needle, &project.name),
        );
        let basename_score = label
            .rsplit('/')
            .next()
            .filter(|base| !base.is_empty() && base.len() < label.len())
            .and_then(|base| score_text(&needle, base))
            .map(|s| s - 10);
        let title_score = max_opt(full_title_score, basename_score);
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
            let status = project_row_status(project);
            let activity_boost = match status {
                RowStatus::NeedsYou => 18,
                RowStatus::Working => 10,
                _ => 0,
            };
            let top_order_bonus = if title_score.is_some() {
                PROJECT_TITLE_TOP_ORDER_BONUS
            } else {
                0
            };
            matched_projects.push(ScoredPaletteCandidate {
                score: best + top_order_bonus + activity_boost,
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
            matched_sessions.push(ScoredPaletteCandidate {
                score: best + status_priority_bonus(session.status),
                source: ScoredPaletteSource::Session(session),
            });
        }
    }

    for entry in extra {
        if let Some(score) = score_text(&needle, &entry.title) {
            matched_actions.push(ScoredPaletteCandidate {
                score,
                source: ScoredPaletteSource::Action(entry.clone()),
            });
        }
    }

    for (idx, entry) in builtins.into_iter().enumerate() {
        let title_score = score_text(&needle, &entry.title);
        let sub_score = entry
            .subtitle
            .as_deref()
            .and_then(|s| score_text(&needle, s))
            .map(|s| s - 140);

        if let Some(best) = max_opt(title_score, sub_score) {
            matched_actions.push(ScoredPaletteCandidate {
                score: best + 25 - (idx as i32),
                source: ScoredPaletteSource::Action(entry),
            });
        }
    }

    let total_matches = matched_projects.len() + matched_sessions.len() + matched_actions.len();
    if limit == 0 || total_matches == 0 {
        return (Vec::new(), total_matches);
    }

    matched_projects.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| {
                let pin_a = matches!(
                    a.source,
                    ScoredPaletteSource::Project { project, .. } if project.pinned
                );
                let pin_b = matches!(
                    b.source,
                    ScoredPaletteSource::Project { project, .. } if project.pinned
                );
                pin_b.cmp(&pin_a)
            })
            .then_with(|| a.title().cmp(b.title()))
    });
    matched_sessions.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| {
                let ts_a = match a.source {
                    ScoredPaletteSource::Session(s) => s.updated_ms,
                    _ => 0,
                };
                let ts_b = match b.source {
                    ScoredPaletteSource::Session(s) => s.updated_ms,
                    _ => 0,
                };
                ts_b.cmp(&ts_a)
            })
            .then_with(|| a.title().cmp(b.title()))
    });
    matched_actions.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.title().cmp(b.title())));

    let [proj_take, sess_take, act_take] = allocate_group_quotas(
        [
            matched_projects.len(),
            matched_sessions.len(),
            matched_actions.len(),
        ],
        [10, 12, 8],
        [0, 1, 2],
        limit,
    );

    matched_projects.truncate(proj_take);
    matched_sessions.truncate(sess_take);
    matched_actions.truncate(act_take);

    let proj_entries: Vec<PaletteEntry> = matched_projects
        .into_iter()
        .map(ScoredPaletteCandidate::into_entry)
        .collect();
    let sess_entries: Vec<PaletteEntry> = matched_sessions
        .into_iter()
        .map(ScoredPaletteCandidate::into_entry)
        .collect();
    let act_entries: Vec<PaletteEntry> = matched_actions
        .into_iter()
        .map(ScoredPaletteCandidate::into_entry)
        .collect();

    (
        order_section_groups(proj_entries, sess_entries, act_entries),
        total_matches,
    )
}

fn order_section_groups(
    projects: Vec<PaletteEntry>,
    sessions: Vec<PaletteEntry>,
    actions: Vec<PaletteEntry>,
) -> Vec<PaletteEntry> {
    let cap = projects.len() + sessions.len() + actions.len();
    let mut groups: Vec<(PaletteEntryKind, i32, Vec<PaletteEntry>)> = Vec::with_capacity(3);
    for (kind, group) in [
        (PaletteEntryKind::Project, projects),
        (PaletteEntryKind::Session, sessions),
        (PaletteEntryKind::Action, actions),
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

    let mut sorted_projects: Vec<&ProjectSummary> = projects.iter().collect();
    sorted_projects.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut sorted_sessions: Vec<&SessionRow> = sessions.iter().collect();
    sorted_sessions.sort_by(|a, b| {
        status_priority_bonus(b.status)
            .cmp(&status_priority_bonus(a.status))
            .then_with(|| b.updated_ms.cmp(&a.updated_ms))
            .then_with(|| a.title.cmp(&b.title))
    });

    let total_matches = sorted_projects.len() + sorted_sessions.len() + builtins.len();
    if limit == 0 || total_matches == 0 {
        return (Vec::new(), total_matches);
    }

    // Reserve balanced per-group quotas (up to 8 Projects, 10 Sessions, 8 Actions) so
    // PROJECTS and SESSIONS are both immediately visible in the top 10 rows above the
    // fold, then fill any spare capacity up to `limit` (Actions -> Sessions -> Projects).
    let [proj_take, sess_take, act_take] = allocate_group_quotas(
        [sorted_projects.len(), sorted_sessions.len(), builtins.len()],
        [8, 10, 8],
        [2, 1, 0],
        limit,
    );

    let mut out = Vec::with_capacity(proj_take + sess_take + act_take);

    for (idx, project) in sorted_projects.into_iter().take(proj_take).enumerate() {
        let status = project_row_status(project);
        out.push(project_to_palette_entry(
            project,
            status,
            1_000 - (idx as i32),
        ));
    }

    for (idx, session) in sorted_sessions.into_iter().take(sess_take).enumerate() {
        out.push(session_to_palette_entry(
            session,
            600 + status_priority_bonus(session.status) - (idx as i32),
        ));
    }

    for (idx, mut item) in builtins.into_iter().take(act_take).enumerate() {
        item.score = 300 - (idx as i32);
        out.push(item);
    }

    (out, total_matches)
}

fn session_belongs_to_project(
    session: &SessionRow,
    project_id: &str,
    project_name: Option<&str>,
) -> bool {
    if session.project_id.as_deref() == Some(project_id) {
        return true;
    }
    if session.project_id.is_none()
        && let Some(expected_name) = project_name
    {
        return session
            .project_name
            .as_deref()
            .is_some_and(|name| name.eq_ignore_ascii_case(expected_name));
    }
    false
}

/// Resolves the human-readable project label for a `project_drilldown` ID.
pub fn resolve_drilldown_project_label(
    project_id: &str,
    projects: &[ProjectSummary],
    sessions: &[SessionRow],
) -> String {
    if let Some(proj) = projects.iter().find(|p| p.id == project_id) {
        return proj.label().to_owned();
    }
    if let Some(name) = sessions
        .iter()
        .find(|s| s.project_id.as_deref() == Some(project_id))
        .and_then(|s| s.project_name.as_deref())
        .filter(|n| !n.trim().is_empty())
    {
        return name.to_owned();
    }
    project_id.to_owned()
}

/// Formats the drilldown header chip (`"Sessions · <project>"`) shown when filtering by project.
pub fn format_drilldown_header_chip(project_label: &str) -> String {
    format!("Sessions · {project_label}")
}

/// Filters and orders all sessions belonging to `project_id` for `Right`-arrow project drilldown.
pub fn rank_project_drilldown_entries(
    project_id: &str,
    projects: &[ProjectSummary],
    sessions: &[SessionRow],
    limit: usize,
) -> (Vec<PaletteEntry>, usize) {
    let project_name = projects
        .iter()
        .find(|p| p.id == project_id)
        .map(|p| p.name.as_str());

    let mut matching: Vec<&SessionRow> = sessions
        .iter()
        .filter(|s| session_belongs_to_project(s, project_id, project_name))
        .collect();

    matching.sort_by(|a, b| {
        status_priority_bonus(b.status)
            .cmp(&status_priority_bonus(a.status))
            .then_with(|| b.updated_ms.cmp(&a.updated_ms))
            .then_with(|| a.title.cmp(&b.title))
    });

    let total = matching.len();
    let entries = matching
        .into_iter()
        .take(limit)
        .enumerate()
        .map(|(idx, session)| {
            session_to_palette_entry(
                session,
                1_000 + status_priority_bonus(session.status) - (idx as i32),
            )
        })
        .collect();

    (entries, total)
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

#[cfg(test)]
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
    let mut no_drilldown = None;
    sync_palette_results_cache_scoped(
        cached_query,
        cached_catalog_rev,
        &mut no_drilldown,
        cached_results,
        cached_total_matches,
        query,
        catalog_rev,
        None,
        projects,
        sessions,
        &[],
    )
}

#[allow(clippy::too_many_arguments)]
fn sync_palette_results_cache_scoped(
    cached_query: &mut String,
    cached_catalog_rev: &mut u64,
    cached_drilldown: &mut Option<String>,
    cached_results: &mut Vec<PaletteEntry>,
    cached_total_matches: &mut usize,
    query: &str,
    catalog_rev: u64,
    project_drilldown: Option<&str>,
    projects: &[ProjectSummary],
    sessions: &[SessionRow],
    extra: &[PaletteEntry],
) -> bool {
    if *cached_catalog_rev == catalog_rev
        && cached_query == query
        && cached_drilldown.as_deref() == project_drilldown
    {
        return false;
    }

    cached_query.clear();
    cached_query.push_str(query);
    *cached_catalog_rev = catalog_rev;
    *cached_drilldown = project_drilldown.map(str::to_owned);
    let (results, total) = match project_drilldown {
        Some(project_id) => {
            rank_project_drilldown_entries(project_id, projects, sessions, PALETTE_VISIBLE_CAP)
        }
        None => rank_with_actions(query, projects, sessions, PALETTE_VISIBLE_CAP, extra),
    };
    *cached_results = results;
    *cached_total_matches = total;
    true
}

/// Pure navigation state helper supporting `Right` drilldown into a project's sessions
/// and `Left` return to full search results.
#[derive(Debug, Clone)]
pub struct PaletteDrilldownNavigator {
    query: String,
    catalog_rev: u64,
    project_drilldown: Option<String>,
    cached_query: String,
    cached_catalog_rev: u64,
    cached_drilldown: Option<String>,
    results: Vec<PaletteEntry>,
    total_matches: usize,
    selected_index: usize,
}

impl PaletteDrilldownNavigator {
    pub fn new(query: &str, projects: &[ProjectSummary], sessions: &[SessionRow]) -> Self {
        let mut nav = Self {
            query: query.to_owned(),
            catalog_rev: 1,
            project_drilldown: None,
            cached_query: String::new(),
            cached_catalog_rev: 0,
            cached_drilldown: None,
            results: Vec::new(),
            total_matches: 0,
            selected_index: 0,
        };
        nav.sync(projects, sessions, true);
        nav
    }

    pub fn entries(&self) -> &[PaletteEntry] {
        &self.results
    }

    pub fn selected_index(&self) -> usize {
        self.selected_index
    }

    pub fn set_selected_index(&mut self, index: usize) {
        self.selected_index = clamp_selection_index(index, self.results.len());
    }

    pub fn project_drilldown(&self) -> Option<&str> {
        self.project_drilldown.as_deref()
    }

    pub fn header_chip(
        &self,
        projects: &[ProjectSummary],
        sessions: &[SessionRow],
    ) -> Option<String> {
        self.project_drilldown.as_deref().map(|pid| {
            let label = resolve_drilldown_project_label(pid, projects, sessions);
            format_drilldown_header_chip(&label)
        })
    }

    /// Handles `Right` arrow on a highlighted `Project` row, drilling into its sessions.
    pub fn press_right(&mut self, projects: &[ProjectSummary], sessions: &[SessionRow]) -> bool {
        if self.project_drilldown.is_some() || self.results.is_empty() {
            return false;
        }
        let idx = clamp_selection_index(self.selected_index, self.results.len());
        let Some(PaletteCommand::SelectProject { project_id }) =
            self.results.get(idx).map(|e| &e.command)
        else {
            return false;
        };
        self.project_drilldown = Some(project_id.clone());
        self.sync(projects, sessions, true);
        true
    }

    /// Handles `Left` arrow inside project drilldown, returning to full search results
    /// with the previously drilled project re-selected.
    pub fn press_left(&mut self, projects: &[ProjectSummary], sessions: &[SessionRow]) -> bool {
        let Some(prev_project_id) = self.project_drilldown.take() else {
            return false;
        };
        self.sync(projects, sessions, true);
        if let Some(pos) = self.results.iter().position(|e| {
            matches!(
                &e.command,
                PaletteCommand::SelectProject { project_id } if project_id == &prev_project_id
            )
        }) {
            self.selected_index = pos;
        }
        true
    }

    fn sync(&mut self, projects: &[ProjectSummary], sessions: &[SessionRow], reset_sel: bool) {
        let changed = sync_palette_results_cache_scoped(
            &mut self.cached_query,
            &mut self.cached_catalog_rev,
            &mut self.cached_drilldown,
            &mut self.results,
            &mut self.total_matches,
            &self.query,
            self.catalog_rev,
            self.project_drilldown.as_deref(),
            projects,
            sessions,
            &[],
        );
        if changed {
            if reset_sel {
                self.selected_index = 0;
            } else {
                self.selected_index =
                    clamp_selection_index(self.selected_index, self.results.len());
            }
        }
    }
}

/// Instant `Cmd+K` Command Palette GPUI entity.
pub struct CommandPalette {
    extra: Vec<PaletteEntry>,
    input: Entity<InputState>,
    list_scroll: ScrollHandle,
    open: bool,
    projects: Vec<ProjectSummary>,
    sessions: Vec<SessionRow>,
    project_drilldown: Option<String>,
    catalog_rev: u64,
    cached_query: String,
    cached_catalog_rev: u64,
    cached_drilldown: Option<String>,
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
            InputState::new(window, cx).placeholder("Search projects, sessions, or actions...")
        });

        let sub = cx.subscribe_in(
            &input,
            window,
            |this, state, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let q = state.read(cx).value().to_string();
                    if this.project_drilldown.is_some() && q != this.cached_query {
                        this.project_drilldown = None;
                    }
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
            extra: Vec::new(),
            list_scroll: ScrollHandle::new(),
            open: false,
            projects: Vec::new(),
            sessions: Vec::new(),
            project_drilldown: None,
            catalog_rev: 1,
            cached_query: String::new(),
            cached_catalog_rev: 1,
            cached_drilldown: None,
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

    /// Active project ID when drilled into a project's sessions via `Right` arrow.
    pub fn project_drilldown(&self) -> Option<&str> {
        self.project_drilldown.as_deref()
    }

    /// Formatted `"Sessions · <project>"` chip label when `project_drilldown` is active.
    pub fn drilldown_header_chip(&self) -> Option<String> {
        self.project_drilldown.as_deref().map(|project_id| {
            let label = resolve_drilldown_project_label(project_id, &self.projects, &self.sessions);
            format_drilldown_header_chip(&label)
        })
    }

    /// Drills into the highlighted `Project` row's sessions (`Right` arrow).
    pub fn drill_into_selected_project(&mut self, cx: &mut Context<Self>) -> bool {
        if self.project_drilldown.is_some() {
            return false;
        }
        let Some(PaletteCommand::SelectProject { project_id }) = self.selected_command() else {
            return false;
        };
        self.project_drilldown = Some(project_id);
        let query = self.input.read(cx).value().to_string();
        let _ = self.refresh_cache(&query, true);
        cx.notify();
        true
    }

    /// Exits project session drilldown (`Left` arrow), returning to full search results.
    pub fn exit_project_drilldown(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(prev_project_id) = self.project_drilldown.take() else {
            return false;
        };
        let query = self.input.read(cx).value().to_string();
        let _ = self.refresh_cache(&query, true);
        if let Some(pos) = self.visible_entries().iter().position(|e| {
            matches!(
                &e.command,
                PaletteCommand::SelectProject { project_id } if project_id == &prev_project_id
            )
        }) {
            self.selected_index = pos;
            self.scroll_selected_into_view();
        }
        cx.notify();
        true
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
        self.project_drilldown = None;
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

    pub(crate) fn set_targets(
        &mut self,
        machines: &[beep_controller::MachineSummary],
        files: impl Iterator<Item = String>,
    ) {
        use crate::settings_view::{SEARCHABLE_SETTING_ROWS, SettingsSection};
        self.extra = SettingsSection::ALL
            .into_iter()
            .map(|section| {
                action_entry(
                    section.label(),
                    Some("Settings"),
                    None,
                    PaletteCommand::Setting(section),
                )
            })
            .collect();
        self.extra
            .extend(SEARCHABLE_SETTING_ROWS.iter().map(|&(section, label)| {
                action_entry(
                    label,
                    Some(section.label()),
                    None,
                    PaletteCommand::Setting(section),
                )
            }));
        self.extra.extend(machines.iter().map(|m| {
            action_entry(
                &m.name,
                Some("Machine"),
                None,
                PaletteCommand::Machine(m.id.clone()),
            )
        }));
        self.extra.extend(files.map(|path| {
            action_entry(
                &path,
                Some("File"),
                None,
                PaletteCommand::File(path.clone()),
            )
        }));
        self.catalog_rev = self.catalog_rev.wrapping_add(1);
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
        let changed = sync_palette_results_cache_scoped(
            &mut self.cached_query,
            &mut self.cached_catalog_rev,
            &mut self.cached_drilldown,
            &mut self.cached_results,
            &mut self.cached_total_matches,
            query,
            self.catalog_rev,
            self.project_drilldown.as_deref(),
            &self.projects,
            &self.sessions,
            &self.extra,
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
            "right" | "arrowright"
                if !m.platform
                    && !m.control
                    && !m.alt
                    && !m.shift
                    && self.project_drilldown.is_none() =>
            {
                let caret_at_end = {
                    let state = self.input.read(cx);
                    let val = state.value();
                    let sel = state.selected_range();
                    sel.start == val.len() && sel.end == val.len()
                };
                if caret_at_end && self.drill_into_selected_project(cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }
            "left" | "arrowleft"
                if !m.platform
                    && !m.control
                    && !m.alt
                    && !m.shift
                    && self.project_drilldown.is_some() =>
            {
                window.prevent_default();
                cx.stop_propagation();
                let _ = self.exit_project_drilldown(cx);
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
                || self.cached_drilldown != self.project_drilldown
            {
                let owned_query = raw_query.to_string();
                let _ = self.refresh_cache(&owned_query, false);
            }
        }

        let drilldown_chip = self.drilldown_header_chip();

        let mut search_row = div()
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
            ));

        if let Some(ref chip_label) = drilldown_chip {
            let chip_bg = palette_kbd_bg(&palette);
            let chip_border = palette_kbd_border(&palette, true);
            let palette_copy = palette;
            search_row = search_row.child(
                div()
                    .id("command-palette-drilldown-chip")
                    .flex_shrink_0()
                    .max_w(px(236.0))
                    .h(px(22.0))
                    .px(px(7.0))
                    .rounded(px(RADIUS_XS))
                    .bg(chip_bg)
                    .border_1()
                    .border_color(chip_border)
                    .cursor_pointer()
                    .hover(move |s| {
                        s.bg(palette_copy.bg_selected)
                            .border_color(palette_copy.border_strong)
                    })
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let _ = this.exit_project_drilldown(cx);
                    }))
                    .child(
                        div()
                            .font_family(chrome_font())
                            .text_size(px(10.5))
                            .text_color(palette.muted)
                            .child("←"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(chrome_font())
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(11.0))
                            .text_color(palette.fg)
                            .child(SharedString::from(chip_label.clone())),
                    ),
            );
        }

        search_row = search_row.child(
            div().flex_1().min_w_0().child(
                Input::new(&self.input)
                    .appearance(false)
                    .bordered(false)
                    .focus_bordered(false)
                    .cleanable(true)
                    .w_full()
                    .font_family(sans_font())
                    .text_size(px(14.5))
                    .text_color(palette.fg),
            ),
        );

        let visible_len = self.visible_len();
        let selected_idx = clamp_selection_index(self.selected_index, visible_len);
        let selected_is_project = self
            .cached_results
            .get(selected_idx)
            .is_some_and(|entry| entry.kind == PaletteEntryKind::Project);

        let results: AnyElement = if visible_len == 0 {
            let trimmed_query = self.cached_query.trim();
            let empty_message = if let Some(ref chip_label) = drilldown_chip {
                SharedString::from(format!("No sessions in {chip_label}."))
            } else if trimmed_query.is_empty() {
                SharedString::from("No matching projects, sessions, or actions.")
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
                    let header_text = match &drilldown_chip {
                        Some(chip) => SharedString::from(chip.to_ascii_uppercase()),
                        None => label(entry.kind.section_label()),
                    };
                    list = list.child(render_section_label(header_text, idx == 0, &palette));
                }

                let is_selected = idx == selected_idx;
                let has_project_sessions = self.project_drilldown.is_none()
                    && matches!(
                        &entry.command,
                        PaletteCommand::SelectProject { project_id }
                            if self.sessions.iter().any(|s| s.project_id.as_deref() == Some(project_id.as_str()))
                    );
                list = list.child(self.render_entry_row(
                    idx,
                    entry,
                    is_selected,
                    has_project_sessions,
                    &palette,
                    cx,
                ));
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

        let mut footer = div()
            .w_full()
            .px(px(14.0))
            .py(px(6.5))
            .border_t_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(render_footer_pair("↑↓", "navigate", true, &palette))
            .child(render_footer_dot(&palette))
            .child(render_footer_pair("↵", "open", true, &palette))
            .child(render_footer_dot(&palette));

        if drilldown_chip.is_some() {
            footer = footer
                .child(render_footer_pair("←", "back", true, &palette))
                .child(render_footer_dot(&palette));
        } else {
            footer = footer
                .child(render_footer_pair(
                    "→",
                    "sessions",
                    selected_is_project,
                    &palette,
                ))
                .child(render_footer_dot(&palette));
        }

        footer = footer.child(render_footer_pair("esc", "close", true, &palette));

        let lit_top = div()
            .w_full()
            .h(px(1.0))
            .bg(palette.dark_tint(0.08, palette.border));

        let dialog = div()
            .id("command-palette-dialog")
            .w(px(PALETTE_WIDTH_PX))
            .rounded(px(RADIUS_MD))
            .bg(palette_panel_bg(&palette))
            .border_1()
            .border_color(palette_panel_border(&palette))
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .capture_key_down(cx.listener(Self::handle_key_capture))
            .child(lit_top)
            .child(search_row)
            .child(results)
            .child(footer);

        let scrim_bg = if palette.dark {
            Hsla::from(rgb(0x000000)).opacity(0.52)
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
        has_project_sessions: bool,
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
        let subtitle_text = prepared.and_then(|r| r.trailing_meta.clone()).or_else(|| {
            entry
                .subtitle
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| SharedString::from(s.to_owned()))
        });
        let hover_bg = palette_row_hover_bg(&palette);

        let leading_icon = render_entry_icon(entry, is_selected, &palette);

        let title_el = div()
            .flex_shrink_0()
            .max_w(px(290.0))
            .truncate()
            .font_family(sans_font())
            .font_weight(if is_selected {
                FontWeight::MEDIUM
            } else {
                FontWeight::NORMAL
            })
            .text_size(px(13.0))
            .text_color(palette.fg)
            .child(title_text);

        let mut text_group = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(title_el);

        if let Some(sub) = subtitle_text {
            text_group = text_group.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(if entry.subtitle_is_path {
                        chrome_font()
                    } else {
                        sans_font()
                    })
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .child(sub),
            );
        }

        let mut row = div()
            .id(row_id)
            .relative()
            .overflow_hidden()
            .w_full()
            .h(px(PALETTE_ROW_HEIGHT_PX))
            .px(px(10.0))
            .rounded(px(RADIUS_SM))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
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
            .child(text_group);

        row = row.child(left);

        if let Some(trailing) =
            render_entry_trailing(entry, is_selected, has_project_sessions, &palette)
        {
            row = row.child(trailing);
        }

        row.into_any_element()
    }
}

fn render_section_label(label: SharedString, is_first: bool, palette: &BeepPalette) -> AnyElement {
    let mut header = div()
        .w_full()
        .px(px(10.0))
        .flex()
        .items_center()
        .truncate()
        .font_family(chrome_font())
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(10.5))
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
    is_selected: bool,
    has_project_sessions: bool,
    palette: &BeepPalette,
) -> Option<AnyElement> {
    if let Some(shortcut) = entry.shortcut {
        let keys = split_shortcut_keys(shortcut);
        if !keys.is_empty() {
            return Some(render_shortcut_chord(&keys, is_selected, palette));
        }
    }

    if entry.kind == PaletteEntryKind::Project && has_project_sessions {
        return Some(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(4.5))
                .child(render_kbd_key("→", is_selected, palette))
                .child(
                    div()
                        .font_family(chrome_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(10.5))
                        .text_color(if is_selected {
                            palette.muted
                        } else {
                            palette.dim
                        })
                        .child("sessions"),
                )
                .into_any_element(),
        );
    }

    let status_dot = session_status_dot_color(entry, palette)?;
    Some(
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .child(
                div()
                    .w(px(PALETTE_STATUS_DOT_PX))
                    .h(px(PALETTE_STATUS_DOT_PX))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(status_dot),
            )
            .into_any_element(),
    )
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

fn display_keycap_label(label: &str) -> &str {
    if label == "Cmd" {
        if cfg!(target_os = "macos") {
            "⌘"
        } else {
            "Ctrl"
        }
    } else if label == "Alt" || label == "Opt" {
        if cfg!(target_os = "macos") {
            "⌥"
        } else {
            "Alt"
        }
    } else if label == "Shift" {
        if cfg!(target_os = "macos") {
            "⇧"
        } else {
            "Shift"
        }
    } else {
        label
    }
}

fn render_kbd_key(label: &str, selected: bool, palette: &BeepPalette) -> AnyElement {
    let fg = if selected { palette.fg } else { palette.muted };
    let display = display_keycap_label(label);

    div()
        .flex_shrink_0()
        .px(px(4.5))
        .py(px(1.0))
        .rounded(px(RADIUS_XS))
        .bg(palette_kbd_bg(palette))
        .border_1()
        .border_color(palette_kbd_border(palette, selected))
        .font_family(chrome_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(10.5))
        .text_color(fg)
        .child(SharedString::from(display.to_owned()))
        .into_any_element()
}

fn render_footer_dot(palette: &BeepPalette) -> AnyElement {
    div()
        .font_family(chrome_font())
        .text_size(px(10.5))
        .text_color(palette.dim.opacity(0.75))
        .child("·")
        .into_any_element()
}

fn render_footer_pair(
    key_cap: &'static str,
    desc: &'static str,
    active: bool,
    palette: &BeepPalette,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(4.5))
        .opacity(if active { 1.0 } else { 0.62 })
        .child(render_kbd_key(key_cap, false, palette))
        .child(
            div()
                .font_family(chrome_font())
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
        PALETTE_VISIBLE_CAP, PALETTE_WIDTH_PX, PaletteCommand, PaletteDrilldownNavigator,
        PaletteEntry, PaletteEntryKind, action_glyph, builtin_palette_entries,
        clamp_selection_index, entry_vertical_bounds, format_truncation_footer, palette_kbd_bg,
        palette_kbd_border, palette_panel_bg, palette_panel_border, palette_row_hover_bg,
        palette_row_selected_bg, rank_palette_catalog, rank_palette_items, split_shortcut_keys,
        step_selection_index, sync_palette_results_cache,
    };
    use crate::icons::UiGlyph;
    use crate::theme::BeepPalette;
    use beep_controller::{ProjectSummary, RowStatus, SessionRow};
    use gpui_kit::{Hsla, rgb};
    use std::path::PathBuf;

    fn sample_projects() -> Vec<ProjectSummary> {
        vec![
            ProjectSummary {
                last_activity_ms: 0,
                primary_machine_name: None,
                synced: false,
                id: "p-widget".into(),
                name: "acme/widget".into(),
                local_path: Some(PathBuf::from("/srv/work/widget")),
                group: Some("Core".into()),
                active_count: 1,
                needs_you_count: 1,
                pinned: true,
                color_index: 3,
                machine_count: 1,
                display_name: None,
                url: None,
                harnesses: None,
            },
            ProjectSummary {
                last_activity_ms: 0,
                primary_machine_name: None,
                synced: false,
                id: "p-docs".into(),
                name: "acme/docs-site".into(),
                local_path: Some(PathBuf::from("/srv/work/docs")),
                group: None,
                active_count: 0,
                needs_you_count: 0,
                pinned: false,
                color_index: 1,
                machine_count: 1,
                display_name: None,
                url: None,
                harnesses: None,
            },
        ]
    }

    fn sample_sessions() -> Vec<SessionRow> {
        vec![
            SessionRow {
                is_idle: false,
                manager: false,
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
                is_idle: false,
                manager: false,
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
    fn search_targets_preserve_the_selected_command_and_stay_out_of_recent_items() {
        let target = super::PaletteCommand::File("src/example.rs".into());
        let extra = [super::action_entry(
            "src/example.rs",
            Some("File"),
            None,
            target.clone(),
        )];
        let (rows, total) = super::rank_with_actions("EXAMPLE.RS", &[], &[], 30, &extra);
        assert_eq!(total, 1);
        assert_eq!(rows[0].command, target);
        assert_eq!(
            super::rank_with_actions("", &[], &[], 30, &extra),
            super::rank_palette_catalog("", &[], &[], 30)
        );
    }

    #[test]
    fn empty_query_orders_projects_sessions_and_builtin_actions_with_real_shortcut_hints() {
        let projects = sample_projects();
        let sessions = sample_sessions();
        let ranked = rank_palette_items("   ", &projects, &sessions);

        let builtins = builtin_palette_entries();
        assert_eq!(
            ranked.len(),
            projects.len() + sessions.len() + builtins.len()
        );

        // Projects come first (pinned `acme/widget` before unpinned `acme/docs-site`),
        // followed by Sessions (`NeedsYou` before `Idle`), then built-in Actions.
        assert_eq!(ranked[0].kind, PaletteEntryKind::Project);
        assert_eq!(
            ranked[0].command,
            PaletteCommand::SelectProject {
                project_id: "p-widget".into()
            }
        );
        assert_eq!(ranked[1].kind, PaletteEntryKind::Project);
        assert_eq!(
            ranked[1].command,
            PaletteCommand::SelectProject {
                project_id: "p-docs".into()
            }
        );

        assert_eq!(ranked[2].kind, PaletteEntryKind::Session);
        assert_eq!(
            ranked[2].command,
            PaletteCommand::SelectSession {
                machine_id: "m-local".into(),
                session_id: "s-1".into(),
            }
        );
        assert_eq!(ranked[3].kind, PaletteEntryKind::Session);
        assert_eq!(
            ranked[3].command,
            PaletteCommand::SelectSession {
                machine_id: "m-gpu".into(),
                session_id: "s-2".into(),
            }
        );

        let action_slice = &ranked[4..];
        assert!(
            action_slice
                .iter()
                .all(|e| e.kind == PaletteEntryKind::Action)
        );

        let commands: Vec<&PaletteCommand> = action_slice.iter().map(|e| &e.command).collect();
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

        // Verify built-in shortcut hints match real WorkspaceShortcut bindings.
        let find_shortcut = |cmd: PaletteCommand| -> Option<&'static str> {
            builtins
                .iter()
                .find(|entry| entry.command == cmd)
                .and_then(|entry| entry.shortcut)
        };
        assert_eq!(find_shortcut(PaletteCommand::NewSession), Some("Cmd+N"));
        assert_eq!(find_shortcut(PaletteCommand::OpenSettings), Some("Cmd+,"));
        assert_eq!(find_shortcut(PaletteCommand::ToggleFiles), Some("Cmd+2"));
        assert_eq!(find_shortcut(PaletteCommand::ToggleChanges), Some("Cmd+3"));
        assert_eq!(
            find_shortcut(PaletteCommand::ToggleTerminal),
            Some("Ctrl+`")
        );
        assert_eq!(find_shortcut(PaletteCommand::OpenHome), None);
        assert_eq!(find_shortcut(PaletteCommand::OpenProjects), None);
    }

    #[test]
    fn empty_query_with_50_active_sessions_and_10_projects_shows_projects_immediately() {
        let projects: Vec<ProjectSummary> = (0..10)
            .map(|idx| ProjectSummary {
                last_activity_ms: 0,
                primary_machine_name: None,
                synced: false,
                id: format!("p-{idx}"),
                name: format!("acme/repo-{:02}", 9 - idx),
                local_path: Some(PathBuf::from(format!("/srv/work/repo-{idx}"))),
                group: None,
                active_count: 2,
                needs_you_count: usize::from(idx == 3),
                pinned: idx == 7,
                color_index: (idx % 8) as u8,
                machine_count: 1,
                display_name: None,
                url: None,
                harnesses: None,
            })
            .collect();

        let active_sessions: Vec<SessionRow> = (0..50)
            .map(|idx| SessionRow {
                is_idle: false,
                manager: false,
                id: format!("s-{idx}"),
                machine_id: "m-local".into(),
                machine_name: "build-box".into(),
                project_id: Some(format!("p-{}", idx % 10)),
                project_name: Some(format!("acme/repo-{:02}", idx % 10)),
                parent_id: None,
                title: format!("Active coding session {idx}"),
                agent: "claude".into(),
                model: None,
                status: if idx % 5 == 0 {
                    RowStatus::NeedsYou
                } else {
                    RowStatus::Working
                },
                doing: Some("Running checks".into()),
                updated_label: "1m".into(),
                updated_ms: 5_000 - i64::from(idx),
                changed_files: 1,
                cwd: None,
                branch: None,
                last_message_preview: None,
                last_command: None,
                is_running: true,
            })
            .collect();

        let (visible, total) =
            rank_palette_catalog("", &projects, &active_sessions, PALETTE_VISIBLE_CAP);
        assert_eq!(visible.len(), PALETTE_VISIBLE_CAP);
        assert_eq!(
            total,
            projects.len() + active_sessions.len() + builtin_palette_entries().len()
        );

        // Projects appear immediately in the first 15 rows (and in the top 10 above the fold),
        // with pinned project first, alongside both Sessions and Actions in the 30-row cap.
        let first_15 = &visible[..15];
        let project_rows_in_first_15 = first_15
            .iter()
            .filter(|entry| entry.kind == PaletteEntryKind::Project)
            .count();
        assert!(
            project_rows_in_first_15 >= 8,
            "expected projects immediately in first 15 rows, got {project_rows_in_first_15}"
        );
        assert_eq!(
            visible[0].command,
            PaletteCommand::SelectProject {
                project_id: "p-7".into(),
            }
        );

        let first_10 = &visible[..10];
        assert!(first_10.iter().any(|e| e.kind == PaletteEntryKind::Project));
        assert!(first_10.iter().any(|e| e.kind == PaletteEntryKind::Session));
        assert!(visible.iter().any(|e| e.kind == PaletteEntryKind::Action));
    }

    #[test]
    fn searching_project_name_with_50_sessions_puts_project_row_at_top() {
        let mut projects = sample_projects();
        projects.push(ProjectSummary {
            last_activity_ms: 0,
            primary_machine_name: None,
            synced: false,
            id: "p-beep".into(),
            name: "flashmind-labs/beep".into(),
            local_path: Some(PathBuf::from("/srv/work/beep")),
            group: Some("Core".into()),
            active_count: 10,
            needs_you_count: 0,
            pinned: false,
            color_index: 2,
            machine_count: 2,
            display_name: None,
            url: None,
            harnesses: None,
        });

        let sessions: Vec<SessionRow> = (0..50)
            .map(|idx| SessionRow {
                is_idle: false,
                manager: false,
                id: format!("s-beep-{idx}"),
                machine_id: "m-local".into(),
                machine_name: "build-box".into(),
                project_id: Some("p-beep".into()),
                project_name: Some("flashmind-labs/beep".into()),
                parent_id: None,
                title: format!("Fix beep command palette issue {idx}"),
                agent: "claude".into(),
                model: None,
                status: if idx < 15 {
                    RowStatus::NeedsYou
                } else {
                    RowStatus::Working
                },
                doing: Some("Working".into()),
                updated_label: "1m".into(),
                updated_ms: 10_000 - i64::from(idx),
                changed_files: 3,
                cwd: None,
                branch: Some("fix/beep-palette".into()),
                last_message_preview: None,
                last_command: None,
                is_running: true,
            })
            .collect();

        let (hits, _total) =
            rank_palette_catalog("beep", &projects, &sessions, PALETTE_VISIBLE_CAP);
        assert!(!hits.is_empty());

        // `flashmind-labs/beep` Project row outranks all 50 matching sessions in that project.
        assert_eq!(hits[0].kind, PaletteEntryKind::Project);
        assert_eq!(
            hits[0].command,
            PaletteCommand::SelectProject {
                project_id: "p-beep".into(),
            }
        );
        assert!(hits.iter().any(|e| e.kind == PaletteEntryKind::Session));
    }

    #[test]
    fn right_arrow_drills_into_project_sessions_and_left_arrow_exits_drilldown() {
        let projects = sample_projects();
        let mut sessions = sample_sessions();
        sessions.push(SessionRow {
            is_idle: false,
            manager: false,
            id: "s-3".into(),
            machine_id: "m-local".into(),
            machine_name: "build-box".into(),
            project_id: Some("p-widget".into()),
            project_name: Some("acme/widget".into()),
            parent_id: None,
            title: "Optimize widget virtual list".into(),
            agent: "codex".into(),
            model: None,
            status: RowStatus::Working,
            doing: Some("Profiling".into()),
            updated_label: "3m".into(),
            updated_ms: 90,
            changed_files: 1,
            cwd: None,
            branch: None,
            last_message_preview: None,
            last_command: None,
            is_running: true,
        });

        let mut nav = PaletteDrilldownNavigator::new("", &projects, &sessions);
        assert_eq!(nav.project_drilldown(), None);
        assert_eq!(nav.header_chip(&projects, &sessions), None);

        // Select the second project (`p-docs`) or first project (`p-widget`).
        assert_eq!(
            nav.entries()[0].command,
            PaletteCommand::SelectProject {
                project_id: "p-widget".into(),
            }
        );

        // `Right` drills into `p-widget` and shows ONLY `p-widget` sessions (`s-1`, `s-3`), excluding `p-docs` (`s-2`).
        assert!(nav.press_right(&projects, &sessions));
        assert_eq!(nav.project_drilldown(), Some("p-widget"));
        assert_eq!(
            nav.header_chip(&projects, &sessions).as_deref(),
            Some("Sessions · acme/widget")
        );
        assert_eq!(nav.entries().len(), 2);
        assert!(
            nav.entries()
                .iter()
                .all(|e| e.kind == PaletteEntryKind::Session)
        );
        assert_eq!(
            nav.entries()[0].command,
            PaletteCommand::SelectSession {
                machine_id: "m-local".into(),
                session_id: "s-1".into(),
            }
        );
        assert_eq!(
            nav.entries()[1].command,
            PaletteCommand::SelectSession {
                machine_id: "m-local".into(),
                session_id: "s-3".into(),
            }
        );

        // `Left` exits drilldown back to full search results with `p-widget` still selected.
        assert!(nav.press_left(&projects, &sessions));
        assert_eq!(nav.project_drilldown(), None);
        assert_eq!(nav.header_chip(&projects, &sessions), None);
        assert!(
            nav.entries()
                .iter()
                .any(|e| e.kind == PaletteEntryKind::Project)
        );
        assert!(
            nav.entries()
                .iter()
                .any(|e| e.kind == PaletteEntryKind::Action)
        );
        assert_eq!(
            nav.entries()[nav.selected_index()].command,
            PaletteCommand::SelectProject {
                project_id: "p-widget".into(),
            }
        );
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

        let term_hits = rank_palette_items("new terminal", &projects, &sessions);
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
        let dark = BeepPalette::linear();
        assert_eq!(PALETTE_WIDTH_PX, 560.0);
        assert_eq!(PALETTE_SEARCH_HEIGHT_PX, 40.0);
        assert_eq!(PALETTE_ROW_HEIGHT_PX, 32.0);
        assert_eq!(PALETTE_ACCENT_BAR_WIDTH_PX, 2.0);

        assert_eq!(palette_panel_bg(&dark), dark.bg_surface);
        assert_eq!(
            palette_panel_bg(&BeepPalette::light()),
            BeepPalette::light().bg_surface
        );
        assert_eq!(palette_row_hover_bg(&dark), dark.bg_hover);
        assert_eq!(palette_panel_border(&dark), dark.border_strong);
        assert_eq!(dark.fg, Hsla::from(rgb(0xE3E4E6)));
        assert_eq!(
            palette_row_selected_bg(&dark),
            Hsla::from(rgb(0xFFFFFF)).opacity(0.07)
        );
        assert_eq!(dark.accent, Hsla::from(rgb(0x5E6AD2)));
        assert_eq!(
            palette_kbd_bg(&dark),
            Hsla::from(rgb(0xFFFFFF)).opacity(0.055)
        );
        assert_eq!(
            palette_kbd_border(&dark, false),
            Hsla::from(rgb(0xFFFFFF)).opacity(0.09)
        );
        assert_eq!(palette_kbd_border(&dark, true), dark.border_strong);

        assert_eq!(PaletteEntryKind::Session.section_label(), "Sessions");
        assert_eq!(PaletteEntryKind::Project.section_label(), "Projects");
        assert_eq!(PaletteEntryKind::Action.section_label(), "Actions");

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
                is_idle: false,
                manager: false,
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
