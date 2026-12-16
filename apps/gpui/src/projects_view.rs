//! Native GPUI Projects index and single-project split workspace ported 1:1 from Beep's
//! `screens/project/{split.tsx,split-view.tsx,sessions-view.tsx,overview-card.tsx}` and `center.css`.
//!
//! - When `selected_project` is `None`: renders the Projects index with subtle top Monet
//!   `HazeArt`, grouped by `Pinned` and org/group folders into 3-column hairline `.pj-card` cards.
//! - When `selected_project` is `Some(project)`: renders the `40px` quiet single-project header,
//!   `.cc-mstrip.pj-strip` status strip, and full-width `.pj-split` two-column layout (`236px`
//!   left project nav rail + right detail pane with folded subagent counts, 5-row Overview cap,
//!   40-row paginated `Sessions`, and bottom `HorizonArt` floor).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use beep_app::{
    ForgeNotice, ForgeNoticeKind, MachineSummary, ProjectSummary, RowStatus, SessionRow,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement as _,
    ObjectFit, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Window, div, img, linear_color_stop, linear_gradient, px, rgb, svg,
};

use crate::icons::{self, UiGlyph};
use crate::painted_art;
use crate::theme::{BeepPalette, CTL_HEIGHT_PX, RADIUS_SM, RADIUS_XS, mono_font, sans_font};

/// Fixed height of the Projects index and single-project top header (`40px`).
pub const PROJECTS_HEADER_HEIGHT_PX: f32 = 40.0;

/// Fixed height of the `.cc-mstrip.pj-strip` status strip (`30px`).
pub const PROJECT_STATUS_STRIP_HEIGHT_PX: f32 = 30.0;

/// Fixed width of the `.pj-split` left project navigation rail (`236px`).
pub const PROJECT_NAV_RAIL_WIDTH_PX: f32 = 236.0;

/// Maximum visible past-session rows in `ProjectTab::Overview` (`5`, matching original `SessionList`).
pub const OVERVIEW_PAST_SESSIONS_CAP: usize = 5;

/// Default window size for paginated rows in `ProjectTab::Sessions` (`40`).
pub const DEFAULT_PROJECT_SESSIONS_LIMIT: usize = 40;

/// Height of the bottom `HorizonArt` pixel-art floor in `ProjectTab::Overview` (`168px`).
const OVERVIEW_HORIZON_FLOOR_HEIGHT_PX: f32 = 168.0;

/// Height of the feathered top `HazeArt` backdrop on the Projects index (`180px`).
pub const PROJECTS_INDEX_HAZE_HEIGHT_PX: f32 = 180.0;

/// Subtle dark-mode opacity for the Projects index `HazeArt` backdrop (`0.42`).
pub const PROJECTS_INDEX_HAZE_OPACITY_DARK: f32 = 0.42;

/// Subtle light-mode opacity for the Projects index `HazeArt` backdrop (`0.30`).
pub const PROJECTS_INDEX_HAZE_OPACITY_LIGHT: f32 = 0.30;

/// Exact issue vector glyph (`circle r=8.5` + center dot `r=1.6`) from `icons.tsx`.
const SVG_ISSUE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2"><circle cx="12" cy="12" r="8.5"/><circle cx="12" cy="12" r="1.8" fill="#000" stroke="none"/></svg>"##;

/// Exact pin vector glyph from `icons.tsx`.
const SVG_PIN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="#000"><path d="M15 3l6 6-3 1-4 4 1 5-2 2-4-4-5 5-1-1 5-5-4-4 2-2 5 1 4-4z"/></svg>"##;

/// Deterministic 8-slot swatch palette matching Beep's project and machine colors.
const SWATCH_HEX: [u32; 8] = [
    0x4CB782, 0xEB5757, 0xF2C94C, 0x5E6AD2, 0x56CCF2, 0xBB6BD9, 0xF2994A, 0x38B2AC,
];

/// Maps a `0..8` color slot index to its deterministic swatch [`Hsla`].
pub fn project_swatch_color(color_index: u8) -> Hsla {
    Hsla::from(rgb(SWATCH_HEX[(color_index as usize) % SWATCH_HEX.len()]))
}

/// Active view inside the single-project `.pj-split` workspace screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ProjectTab {
    #[default]
    Overview,
    Running,
    Sessions,
    PullRequests,
    Issues,
    PrsAndIssues,
    Machines,
}

impl ProjectTab {
    /// Primary left-rail navigation items in canonical `.pj-split` order.
    pub const NAV: [Self; 6] = [
        Self::Overview,
        Self::Running,
        Self::Sessions,
        Self::PullRequests,
        Self::Issues,
        Self::Machines,
    ];

    /// Base label for this tab without count suffix.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Running => "Running",
            Self::Sessions => "Sessions",
            Self::PullRequests => "Pull requests",
            Self::Issues => "Issues",
            Self::PrsAndIssues => "PRs & Issues",
            Self::Machines => "Machines",
        }
    }
}

/// Callback invoked when a project card is clicked (`project_id`).
pub type SelectProjectCallback = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Callback invoked when switching tabs in a single-project page.
pub type SelectProjectTabCallback = Rc<dyn Fn(ProjectTab, &mut Window, &mut App)>;

/// Callback invoked when toggling pin state on a `project_id`.
pub type ToggleProjectPinCallback = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Callback invoked for parameterless project actions (back to index, show more sessions, toggle subagents).
pub type ProjectsActionCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Callback invoked when opening a `(machine_id, session_id)` session inside a project.
pub type ProjectSessionCallback = Rc<dyn Fn(String, String, &mut Window, &mut App)>;

/// Callback invoked when starting a new session scoped to an optional `project_id`.
pub type ProjectNewSessionCallback = Rc<dyn Fn(Option<String>, &mut Window, &mut App)>;

/// Callback invoked when opening an external forge URL from Pull Requests or Issues.
pub type ProjectOpenUrlCallback = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Grouped project slices for activity-sorted project summaries.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjectOverviewGroups<'a> {
    pub active: Vec<&'a ProjectSummary>,
    pub all: Vec<&'a ProjectSummary>,
}

/// One org/group folder section in the Projects index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFolderGroup<'a> {
    pub name: String,
    pub projects: Vec<&'a ProjectSummary>,
}

/// Partitioned `Pinned` and org/group folder sections for the Projects index.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjectIndexSections<'a> {
    pub pinned: Vec<&'a ProjectSummary>,
    pub folders: Vec<ProjectFolderGroup<'a>>,
}

/// Partitioned sessions within a single project (`Needs you`, `Running`, `Idle`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjectSessionBuckets<'a> {
    pub needs_you: Vec<&'a SessionRow>,
    pub running: Vec<&'a SessionRow>,
    pub idle: Vec<&'a SessionRow>,
}

/// One session annotated with its folded child-subagent count and subagent lineage flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldedSessionRow<'a> {
    pub row: &'a SessionRow,
    pub subagent_count: usize,
    pub is_subagent: bool,
}

/// Project sessions separated into top-level parent rows and folded child subagents.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FoldedProjectSessions<'a> {
    pub top_level: Vec<FoldedSessionRow<'a>>,
    pub all: Vec<FoldedSessionRow<'a>>,
    pub folded_subagent_count: usize,
}

/// Partitioned top-level folded sessions (`Needs you`, `Running`, `Past/Idle`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FoldedSessionBuckets<'a> {
    pub needs_you: Vec<FoldedSessionRow<'a>>,
    pub running: Vec<FoldedSessionRow<'a>>,
    pub idle: Vec<FoldedSessionRow<'a>>,
}

/// Props for rendering the standalone `40px` single-project header bar.
pub struct SingleProjectHeaderProps<'a> {
    pub project: &'a ProjectSummary,
    pub palette: &'a BeepPalette,
    pub on_back_to_projects: Option<ProjectsActionCallback>,
    pub on_toggle_pin: Option<ToggleProjectPinCallback>,
    pub on_new_session: Option<ProjectNewSessionCallback>,
}

/// Props for rendering the Projects index (`selected_project: None`) or a full single-project
/// split workspace (`selected_project: Some(project)`).
pub struct ProjectsViewProps<'a> {
    pub projects: &'a [ProjectSummary],
    pub sessions: &'a [SessionRow],
    pub forge_notices: &'a [ForgeNotice],
    pub machines: &'a [MachineSummary],
    pub selected_project: Option<&'a ProjectSummary>,
    pub active_tab: ProjectTab,
    pub sessions_limit: usize,
    pub show_subagents: bool,
    pub palette: &'a BeepPalette,
    pub on_select_project: SelectProjectCallback,
    pub on_select_tab: Option<SelectProjectTabCallback>,
    pub on_toggle_pin: Option<ToggleProjectPinCallback>,
    pub on_back_to_projects: Option<ProjectsActionCallback>,
    pub on_new_session: Option<ProjectNewSessionCallback>,
    pub on_open_session: Option<ProjectSessionCallback>,
    pub on_open_forge_url: Option<ProjectOpenUrlCallback>,
    pub on_show_more_sessions: Option<ProjectsActionCallback>,
    pub on_toggle_subagents: Option<ProjectsActionCallback>,
}

/// Groups projects into `Active` (non-zero running or needs-you sessions, attention first)
/// and `All projects`.
pub fn group_projects(projects: &[ProjectSummary]) -> ProjectOverviewGroups<'_> {
    let mut needs_attention = Vec::new();
    let mut running = Vec::new();
    let mut all = Vec::with_capacity(projects.len());

    for project in projects {
        all.push(project);
        if project.needs_you_count > 0 {
            needs_attention.push(project);
        } else if project.active_count > 0 {
            running.push(project);
        }
    }

    needs_attention.extend(running);

    ProjectOverviewGroups {
        active: needs_attention,
        all,
    }
}

/// Resolves the org or group folder label for `project`.
pub fn resolve_project_folder(project: &ProjectSummary) -> String {
    if let Some(group) = project
        .group
        .as_deref()
        .map(str::trim)
        .filter(|g| !g.is_empty())
    {
        return group.to_owned();
    }

    if let Some((org, repo)) = project.name.trim().split_once('/') {
        let org = org.trim();
        if !org.is_empty() && !repo.trim().is_empty() {
            return org.to_owned();
        }
    }

    "Other projects".to_owned()
}

/// Resolves the short repository basename (e.g. `"beep"` from `"flashmind-labs/beep"`).
pub fn project_repo_basename(name: &str) -> &str {
    let trimmed = name.trim();
    trimmed
        .rsplit('/')
        .map(str::trim)
        .find(|seg| !seg.is_empty())
        .unwrap_or(trimmed)
}

/// Groups projects into `Pinned` and org/group folder sections for the Projects index.
pub fn group_projects_by_folder(projects: &[ProjectSummary]) -> ProjectIndexSections<'_> {
    let mut pinned = Vec::new();
    let mut folders: Vec<ProjectFolderGroup<'_>> = Vec::new();

    for project in projects {
        if project.pinned {
            pinned.push(project);
            continue;
        }

        let folder_name = resolve_project_folder(project);
        if let Some(existing) = folders
            .iter_mut()
            .find(|g| g.name.eq_ignore_ascii_case(&folder_name))
        {
            existing.projects.push(project);
        } else {
            folders.push(ProjectFolderGroup {
                name: folder_name,
                projects: vec![project],
            });
        }
    }

    ProjectIndexSections { pinned, folders }
}

/// Filters `sessions` down to those belonging to `project` by ID or project name.
pub fn filter_project_sessions<'a>(
    project: &ProjectSummary,
    sessions: &'a [SessionRow],
) -> Vec<&'a SessionRow> {
    sessions
        .iter()
        .filter(|s| {
            s.project_id.as_deref() == Some(project.id.as_str())
                || s.project_name
                    .as_deref()
                    .is_some_and(|name| project_names_match(&project.name, name))
        })
        .collect()
}

/// Separates top-level project sessions from child subagents (`parent_id` matching another
/// session in `sessions`), accumulating `subagent_count` onto each top-level ancestor.
pub fn fold_project_sessions<'a>(sessions: &[&'a SessionRow]) -> FoldedProjectSessions<'a> {
    if sessions.is_empty() {
        return FoldedProjectSessions::default();
    }

    let known_ids: HashSet<&'a str> = sessions.iter().map(|s| s.id.as_str()).collect();
    let mut parent_by_id: HashMap<&'a str, &'a str> = HashMap::new();
    for &row in sessions {
        if let Some(pid) = row
            .parent_id
            .as_deref()
            .map(str::trim)
            .filter(|pid| !pid.is_empty() && *pid != row.id && known_ids.contains(pid))
        {
            parent_by_id.insert(row.id.as_str(), pid);
        }
    }

    let resolve_root = |start_id: &'a str| -> Option<&'a str> {
        let mut cursor = *parent_by_id.get(start_id)?;
        let mut hops = 0usize;
        while let Some(&next) = parent_by_id.get(cursor) {
            if next == start_id || hops >= 32 {
                return None;
            }
            cursor = next;
            hops += 1;
        }
        Some(cursor)
    };

    let mut subagent_counts: HashMap<&'a str, usize> = HashMap::new();
    let mut is_subagent_map: HashSet<&'a str> = HashSet::new();
    for &row in sessions {
        if let Some(root_id) = resolve_root(row.id.as_str()) {
            *subagent_counts.entry(root_id).or_insert(0) += 1;
            is_subagent_map.insert(row.id.as_str());
        }
    }

    let mut top_level = Vec::with_capacity(sessions.len().saturating_sub(is_subagent_map.len()));
    let mut all = Vec::with_capacity(sessions.len());

    for &row in sessions {
        let is_subagent = is_subagent_map.contains(row.id.as_str());
        let subagent_count = subagent_counts.get(row.id.as_str()).copied().unwrap_or(0);
        let folded_row = FoldedSessionRow {
            row,
            subagent_count,
            is_subagent,
        };
        all.push(folded_row);
        if !is_subagent {
            top_level.push(folded_row);
        }
    }

    FoldedProjectSessions {
        top_level,
        all,
        folded_subagent_count: is_subagent_map.len(),
    }
}

/// Partitions a project's sessions into `Needs you`, `Running`, and `Idle` buckets.
pub fn partition_project_sessions<'a>(sessions: &[&'a SessionRow]) -> ProjectSessionBuckets<'a> {
    let mut needs_you = Vec::new();
    let mut running = Vec::new();
    let mut idle = Vec::new();

    for &row in sessions {
        match row.status {
            RowStatus::NeedsYou | RowStatus::Failed => needs_you.push(row),
            RowStatus::Working => running.push(row),
            RowStatus::Unread | RowStatus::Idle => {
                if row.is_running {
                    running.push(row);
                } else {
                    idle.push(row);
                }
            }
        }
    }

    ProjectSessionBuckets {
        needs_you,
        running,
        idle,
    }
}

/// Partitions folded top-level project sessions into `Needs you`, `Running`, and `Idle/Past`.
pub fn partition_folded_sessions<'a>(rows: &[FoldedSessionRow<'a>]) -> FoldedSessionBuckets<'a> {
    let mut needs_you = Vec::new();
    let mut running = Vec::new();
    let mut idle = Vec::new();

    for &entry in rows {
        match entry.row.status {
            RowStatus::NeedsYou | RowStatus::Failed => needs_you.push(entry),
            RowStatus::Working => running.push(entry),
            RowStatus::Unread | RowStatus::Idle => {
                if entry.row.is_running {
                    running.push(entry);
                } else {
                    idle.push(entry);
                }
            }
        }
    }

    FoldedSessionBuckets {
        needs_you,
        running,
        idle,
    }
}

/// Resolves the project status strip's primary branch from active sessions, falling back to
/// recent sessions or `"main"`.
pub fn resolve_project_branch(sessions: &[&SessionRow]) -> String {
    for &row in sessions {
        let active = row.is_running
            || matches!(
                row.status,
                RowStatus::Working | RowStatus::NeedsYou | RowStatus::Failed
            );
        if active
            && let Some(branch) = row
                .branch
                .as_deref()
                .map(str::trim)
                .filter(|b| !b.is_empty())
        {
            return branch.to_owned();
        }
    }

    for &row in sessions {
        if let Some(branch) = row
            .branch
            .as_deref()
            .map(str::trim)
            .filter(|b| !b.is_empty())
        {
            return branch.to_owned();
        }
    }

    "main".to_owned()
}

/// Filters `notices` down to PRs, Issues, and Approvals belonging to `project`.
pub fn filter_project_notices<'a>(
    project: &ProjectSummary,
    notices: &'a [ForgeNotice],
) -> Vec<&'a ForgeNotice> {
    notices
        .iter()
        .filter(|notice| project_names_match(&project.name, &notice.project_name))
        .collect()
}

/// Extracts a leading `#number` badge and remaining clean subtitle from a [`ForgeNotice`].
pub fn extract_forge_number_and_meta(notice: &ForgeNotice) -> (Option<String>, String) {
    let sub = notice.subtitle.trim();
    if let Some(after_hash) = sub.strip_prefix('#') {
        let digits_len = after_hash.chars().take_while(char::is_ascii_digit).count();
        if digits_len > 0 {
            let num = format!("#{}", &after_hash[..digits_len]);
            let rest = after_hash[digits_len..]
                .trim_start()
                .trim_start_matches('·')
                .trim_start_matches('-')
                .trim();
            return (Some(num), rest.to_owned());
        }
    }

    if let Some((_, tail)) = notice.id.rsplit_once('#')
        && !tail.is_empty()
        && tail.chars().all(|c| c.is_ascii_digit())
    {
        return (Some(format!("#{tail}")), sub.to_owned());
    }

    (None, sub.to_owned())
}

/// Resolves the machines hosting `project` using local checkout presence, active/historical
/// project sessions, and `project.machine_count`.
pub fn filter_project_machines<'a>(
    project: &ProjectSummary,
    project_sessions: &[&SessionRow],
    machines: &'a [MachineSummary],
) -> Vec<&'a MachineSummary> {
    if machines.is_empty() {
        return Vec::new();
    }

    let session_machine_ids: HashSet<&str> = project_sessions
        .iter()
        .map(|s| s.machine_id.as_str())
        .collect();

    let mut matched: Vec<&'a MachineSummary> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();

    for machine in machines {
        if (project.local_path.is_some() && machine.is_local)
            || session_machine_ids.contains(machine.id.as_str())
        {
            seen.insert(machine.id.as_str());
            matched.push(machine);
        }
    }

    let target = project.machine_count.min(machines.len());
    if matched.len() < target {
        for machine in machines
            .iter()
            .filter(|m| m.online)
            .chain(machines.iter().filter(|m| !m.online))
        {
            if matched.len() >= target {
                break;
            }
            if seen.insert(machine.id.as_str()) {
                matched.push(machine);
            }
        }
    }

    matched
}

fn project_names_match(a: &str, b: &str) -> bool {
    let a = a.trim();
    let b = b.trim();
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    match (a.contains('/'), b.contains('/')) {
        (true, false) => a
            .rsplit('/')
            .next()
            .is_some_and(|tail| tail.eq_ignore_ascii_case(b)),
        (false, true) => b
            .rsplit('/')
            .next()
            .is_some_and(|tail| tail.eq_ignore_ascii_case(a)),
        _ => false,
    }
}

/// Formats free and total disk capacity into a concise mono summary (e.g. `"54.0 GB free / 512.0 GB"`).
pub fn format_disk_space(free_bytes: Option<u64>, total_bytes: Option<u64>) -> Option<String> {
    fn human_bytes(bytes: u64) -> String {
        const GB: f64 = 1_000_000_000.0;
        const TB: f64 = 1_000_000_000_000.0;
        let b = bytes as f64;
        if b >= TB {
            format!("{:.1} TB", b / TB)
        } else {
            format!("{:.1} GB", b / GB)
        }
    }

    match (free_bytes, total_bytes) {
        (Some(free), Some(total)) if total > 0 => Some(format!(
            "{} free / {}",
            human_bytes(free),
            human_bytes(total)
        )),
        (Some(free), _) => Some(format!("{} free", human_bytes(free))),
        (None, Some(total)) if total > 0 => Some(format!("{} total", human_bytes(total))),
        _ => None,
    }
}

/// Resolves a project's single-slot status indicator from its attention and active counts.
pub fn project_row_status(project: &ProjectSummary) -> RowStatus {
    if project.needs_you_count > 0 {
        RowStatus::NeedsYou
    } else if project.active_count > 0 {
        RowStatus::Working
    } else {
        RowStatus::Idle
    }
}

/// Formats non-zero running and needs-you counts for a project row, returning `None` when quiet.
pub fn format_project_activity(project: &ProjectSummary) -> Option<String> {
    let needs = project.needs_you_count;
    let running = project.active_count.saturating_sub(needs);

    match (needs, running) {
        (0, 0) => None,
        (n, 0) => Some(format!("{n} needs you")),
        (0, r) => Some(format!("{r} running")),
        (n, r) => Some(format!("{n} needs you, {r} running")),
    }
}

fn plural_count(count: usize, singular: &str, plural: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{count} {plural}")
    }
}

fn render_issue_glyph(size_px: f32, color: Hsla) -> AnyElement {
    svg()
        .data(SVG_ISSUE)
        .size(px(size_px))
        .flex_shrink_0()
        .text_color(color)
        .into_any_element()
}

fn render_pin_glyph(size_px: f32, color: Hsla) -> AnyElement {
    svg()
        .data(SVG_PIN)
        .size(px(size_px))
        .flex_shrink_0()
        .text_color(color)
        .into_any_element()
}

/// Renders the crisp `40px` single-project top header (`#0f1011`, `border_b_1()` `#212226`) with
/// quiet breadcrumb, bare color swatch, `14px` semibold name, muted group/path, and quiet `26px`
/// hairline `Pin`/`Unpin` + `+ New session` buttons.
pub fn render_single_project_header(props: SingleProjectHeaderProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let project = props.project;

    let mut left = div().flex().items_center().gap(px(8.0)).min_w_0();

    if let Some(on_back) = props.on_back_to_projects {
        left = left
            .child(
                div()
                    .id("project-header-back")
                    .h(px(24.0))
                    .px(px(6.0))
                    .rounded(px(RADIUS_XS))
                    .cursor_pointer()
                    .hover(move |s| s.bg(palette.bg_hover).text_color(palette.fg))
                    .flex()
                    .items_center()
                    .font_family(sans_font())
                    .text_size(px(12.0))
                    .text_color(palette.muted)
                    .on_click(move |_, window, cx| on_back(window, cx))
                    .child("Projects"),
            )
            .child(
                div()
                    .font_family(mono_font())
                    .text_size(px(12.0))
                    .text_color(palette.dim)
                    .child("/"),
            );
    }

    left = left
        .child(icons::render_project_swatch(project.color_index, false))
        .child(
            div()
                .flex_shrink_0()
                .font_family(sans_font())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(14.0))
                .text_color(palette.fg)
                .child(SharedString::from(project.name.clone())),
        );

    let submeta = match (
        project
            .group
            .as_deref()
            .map(str::trim)
            .filter(|g| !g.is_empty()),
        project.local_path.as_ref(),
    ) {
        (Some(group), Some(path)) => Some(format!("{group} · {}", path.display())),
        (Some(group), None) => Some(group.to_owned()),
        (None, Some(path)) => Some(path.display().to_string()),
        (None, None) => None,
    };

    if let Some(meta) = submeta {
        left = left.child(
            div()
                .min_w_0()
                .truncate()
                .ml(px(2.0))
                .font_family(mono_font())
                .text_size(px(12.0))
                .text_color(palette.muted)
                .child(SharedString::from(meta)),
        );
    }

    let mut right = div().flex().items_center().gap(px(6.0)).flex_shrink_0();

    if let Some(on_pin) = props.on_toggle_pin {
        let project_id = project.id.clone();
        let pinned = project.pinned;
        right = right.child(
            div()
                .id("single-project-pin-toggle")
                .h(px(CTL_HEIGHT_PX))
                .px(px(9.0))
                .rounded(px(RADIUS_XS))
                .bg(palette.bg_elevated)
                .border_1()
                .border_color(palette.border_strong)
                .cursor_pointer()
                .hover(move |s| s.bg(palette.bg_hover))
                .flex()
                .items_center()
                .gap(px(5.0))
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(if pinned { palette.fg } else { palette.muted })
                .on_click(move |_, window, cx| on_pin(project_id.clone(), window, cx))
                .child(render_pin_glyph(
                    11.0,
                    if pinned { palette.hot } else { palette.dim },
                ))
                .child(if pinned { "Unpin" } else { "Pin" }),
        );
    }

    if let Some(on_new) = props.on_new_session {
        let project_id = project.id.clone();
        right = right.child(
            div()
                .id("single-project-new-session")
                .h(px(CTL_HEIGHT_PX))
                .px(px(10.0))
                .rounded(px(RADIUS_XS))
                .bg(palette.bg_elevated)
                .border_1()
                .border_color(palette.border_strong)
                .cursor_pointer()
                .hover(move |s| s.bg(palette.bg_hover))
                .flex()
                .items_center()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(palette.fg)
                .on_click(move |_, window, cx| on_new(Some(project_id.clone()), window, cx))
                .child("+ New session"),
        );
    }

    div()
        .h(px(PROJECTS_HEADER_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(16.0))
        .bg(palette.bg_base)
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(left)
        .child(right)
        .into_any_element()
}

/// Renders the Projects index (`selected_project: None`) or the single-project `.pj-split`
/// workspace (`selected_project: Some(project)`).
pub fn render_projects_view(props: ProjectsViewProps<'_>) -> AnyElement {
    let palette = *props.palette;

    if let Some(project) = props.selected_project {
        return render_single_project_screen(project, &props, &palette);
    }

    let header = render_overview_header(&palette, props.projects.len(), props.on_new_session);

    let body = if props.projects.is_empty() {
        div()
            .relative()
            .overflow_hidden()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .p(px(28.0))
            .child(painted_art::render_daily_backdrop(palette.dark))
            .child(
                div()
                    .px(px(22.0))
                    .py(px(18.0))
                    .rounded(px(RADIUS_SM))
                    .bg(palette.bg_surface)
                    .border_1()
                    .border_color(palette.border)
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .font_family(sans_font())
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(13.5))
                            .text_color(palette.fg)
                            .child("No projects yet"),
                    )
                    .child(
                        div()
                            .font_family(sans_font())
                            .text_size(px(12.0))
                            .text_color(palette.muted)
                            .child(
                                "Shared folders and Git repositories across your mesh appear here.",
                            ),
                    ),
            )
            .into_any_element()
    } else {
        let sections = group_projects_by_folder(props.projects);
        let mut column = div()
            .w_full()
            .px(px(20.0))
            .py(px(16.0))
            .flex()
            .flex_col()
            .gap(px(20.0));

        if !sections.pinned.is_empty() {
            column = column.child(render_project_card_section(
                "projects-pinned",
                "Pinned",
                &sections.pinned,
                props.sessions,
                props.machines,
                &palette,
                Rc::clone(&props.on_select_project),
                props.on_toggle_pin.clone(),
            ));
        }

        for (idx, folder) in sections.folders.iter().enumerate() {
            let prefix = format!("projects-folder-{idx}");
            column = column.child(render_project_card_section(
                &prefix,
                &folder.name,
                &folder.projects,
                props.sessions,
                props.machines,
                &palette,
                Rc::clone(&props.on_select_project),
                props.on_toggle_pin.clone(),
            ));
        }

        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .child(render_projects_index_haze_backdrop(&palette))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .id("projects-overview-scroll")
                    .child(column),
            )
            .into_any_element()
    };

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(palette.bg_base)
        .flex()
        .flex_col()
        .child(header)
        .child(body)
        .into_any_element()
}

/// Renders the `180px` feathered Monet `HazeArt` top backdrop behind the Projects index with
/// no opaque box or premature clip so it dissolves smoothly into `palette.bg_base` (`#0f1011`).
fn render_projects_index_haze_backdrop(palette: &BeepPalette) -> AnyElement {
    let mut layer = div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(PROJECTS_INDEX_HAZE_HEIGHT_PX))
        .overflow_hidden();

    if let Some(image) = painted_art::haze_art_image(palette.dark) {
        layer = layer
            .child(
                img(image)
                    .w_full()
                    .h(px(PROJECTS_INDEX_HAZE_HEIGHT_PX))
                    .object_fit(ObjectFit::Cover)
                    .opacity(if palette.dark {
                        PROJECTS_INDEX_HAZE_OPACITY_DARK
                    } else {
                        PROJECTS_INDEX_HAZE_OPACITY_LIGHT
                    }),
            )
            .child(div().absolute().inset_0().bg(linear_gradient(
                180.0,
                linear_color_stop(palette.bg_base.opacity(0.0), 0.0),
                linear_color_stop(palette.bg_base, 1.0),
            )));
    }

    layer.into_any_element()
}

fn render_overview_header(
    palette: &BeepPalette,
    total_projects: usize,
    on_new_session: Option<ProjectNewSessionCallback>,
) -> AnyElement {
    let palette = *palette;

    let mut title_row = div().flex().items_center().gap(px(8.0)).child(
        div()
            .font_family(sans_font())
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(14.0))
            .text_color(palette.fg)
            .child("Projects"),
    );

    if total_projects > 0 {
        title_row = title_row.child(
            div()
                .font_family(mono_font())
                .text_size(px(12.0))
                .text_color(palette.muted)
                .child(SharedString::from(total_projects.to_string())),
        );
    }

    let mut bar = div()
        .h(px(PROJECTS_HEADER_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(16.0))
        .bg(palette.bg_base)
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(title_row);

    if let Some(on_new) = on_new_session {
        bar = bar.child(
            div()
                .id("projects-header-new-session")
                .h(px(CTL_HEIGHT_PX))
                .px(px(10.0))
                .rounded(px(RADIUS_XS))
                .bg(palette.bg_elevated)
                .border_1()
                .border_color(palette.border_strong)
                .cursor_pointer()
                .hover(move |s| s.bg(palette.bg_hover))
                .flex()
                .items_center()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(palette.fg)
                .on_click(move |_, window, cx| on_new(None, window, cx))
                .child("+ New session"),
        );
    }

    bar.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_project_card_section(
    prefix: &str,
    title: &str,
    projects: &[&ProjectSummary],
    all_sessions: &[SessionRow],
    all_machines: &[MachineSummary],
    palette: &BeepPalette,
    on_select: SelectProjectCallback,
    on_toggle_pin: Option<ToggleProjectPinCallback>,
) -> AnyElement {
    let heading = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(palette.fg)
                .child(SharedString::from(title.to_owned())),
        )
        .child(
            div()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(SharedString::from(projects.len().to_string())),
        );

    let mut grid = div().w_full().flex().flex_col().gap(px(8.0));

    for chunk in projects.chunks(3) {
        let mut row = div().w_full().flex().flex_row().gap(px(8.0));
        for project in chunk {
            row = row.child(render_project_index_card(
                prefix,
                project,
                all_sessions,
                all_machines,
                palette,
                Rc::clone(&on_select),
                on_toggle_pin.clone(),
            ));
        }
        for _ in chunk.len()..3 {
            row = row.child(div().flex_1().min_w_0());
        }
        grid = grid.child(row);
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(heading)
        .child(grid)
        .into_any_element()
}

fn render_project_index_card(
    prefix: &str,
    project: &ProjectSummary,
    all_sessions: &[SessionRow],
    all_machines: &[MachineSummary],
    palette: &BeepPalette,
    on_select: SelectProjectCallback,
    on_toggle_pin: Option<ToggleProjectPinCallback>,
) -> AnyElement {
    let palette = *palette;
    let project_id = project.id.clone();
    let card_id = ElementId::Name(SharedString::from(format!("{prefix}-card-{}", project.id)));

    let project_sessions = filter_project_sessions(project, all_sessions);
    let project_machines = filter_project_machines(project, &project_sessions, all_machines);

    let latest_ago = project_sessions
        .iter()
        .max_by_key(|s| s.updated_ms)
        .map(|s| s.updated_label.as_str());

    let where_label = match project_machines.as_slice() {
        [] => None,
        [first] => Some(format!("on {}", first.name)),
        [first, rest @ ..] => Some(format!("on {} +{}", first.name, rest.len())),
    };

    let repo_label = project_repo_basename(&project.name).to_owned();
    let live = project.active_count > 0 || project.needs_you_count > 0;

    let mut head = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(7.0))
        .min_w_0()
        .child(icons::render_project_swatch(project.color_index, false))
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_family(sans_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(if live {
                    palette.fg
                } else {
                    palette.fg.opacity(0.86)
                })
                .child(SharedString::from(repo_label)),
        );

    if let Some(pin_cb) = on_toggle_pin {
        let pin_id = ElementId::Name(SharedString::from(format!("{prefix}-pin-{}", project.id)));
        let pid = project.id.clone();
        let pinned = project.pinned;
        head = head.child(
            div()
                .id(pin_id)
                .w(px(20.0))
                .h(px(20.0))
                .flex_shrink_0()
                .rounded(px(RADIUS_XS))
                .cursor_pointer()
                .hover(move |s| s.bg(palette.bg_hover))
                .flex()
                .items_center()
                .justify_center()
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    pin_cb(pid.clone(), window, cx);
                })
                .child(render_pin_glyph(
                    11.0,
                    if pinned {
                        palette.hot
                    } else {
                        palette.dim.opacity(0.65)
                    },
                )),
        );
    }

    head = head.child(div().flex_1());

    if live {
        let dot_color = if project.needs_you_count > 0 {
            palette.needs_you
        } else {
            palette.accent
        };
        let count = project.active_count.max(project.needs_you_count);
        let run_label = plural_count(count, "agent", "agents");
        head = head.child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(5.0))
                .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(dot_color))
                .child(
                    div()
                        .font_family(mono_font())
                        .text_size(px(11.5))
                        .text_color(if project.needs_you_count > 0 {
                            palette.needs_you
                        } else {
                            palette.fg
                        })
                        .child(SharedString::from(run_label)),
                ),
        );
    }

    let mut foot = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(10.0))
        .min_w_0()
        .child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(if latest_ago.is_some() {
                    palette.muted
                } else {
                    palette.dim
                })
                .child(SharedString::from(
                    latest_ago.unwrap_or("No activity").to_owned(),
                )),
        );

    if let Some(where_text) = where_label {
        foot = foot.child(
            div()
                .min_w_0()
                .truncate()
                .font_family(sans_font())
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(SharedString::from(where_text)),
        );
    }

    div()
        .id(card_id)
        .flex_1()
        .min_w_0()
        .px(px(12.0))
        .py(px(9.0))
        .rounded(px(RADIUS_SM))
        .bg(palette.bg_surface)
        .border_1()
        .border_color(palette.border)
        .cursor_pointer()
        .hover(move |s| {
            s.bg(palette.bg_elevated)
                .border_color(palette.border_strong)
        })
        .flex()
        .flex_col()
        .gap(px(5.0))
        .on_click(move |_, window, cx| on_select(project_id.clone(), window, cx))
        .child(head)
        .child(foot)
        .into_any_element()
}

fn render_single_project_screen(
    project: &ProjectSummary,
    props: &ProjectsViewProps<'_>,
    palette: &BeepPalette,
) -> AnyElement {
    let palette = *palette;
    let header = render_single_project_header(SingleProjectHeaderProps {
        project,
        palette: &palette,
        on_back_to_projects: props.on_back_to_projects.clone(),
        on_toggle_pin: props.on_toggle_pin.clone(),
        on_new_session: props.on_new_session.clone(),
    });

    let project_sessions = filter_project_sessions(project, props.sessions);
    let folded = fold_project_sessions(&project_sessions);
    let buckets = partition_folded_sessions(&folded.top_level);

    let project_notices = filter_project_notices(project, props.forge_notices);
    let prs: Vec<&ForgeNotice> = project_notices
        .iter()
        .copied()
        .filter(|n| n.kind == ForgeNoticeKind::PullRequest)
        .collect();
    let issues: Vec<&ForgeNotice> = project_notices
        .iter()
        .copied()
        .filter(|n| n.kind == ForgeNoticeKind::Issue)
        .collect();
    let project_machines = filter_project_machines(project, &project_sessions, props.machines);

    let branch = resolve_project_branch(&project_sessions);
    let running_count = buckets.needs_you.len() + buckets.running.len();
    let past_count = buckets.idle.len();

    let status_strip = render_project_status_strip(
        &branch,
        running_count,
        project_machines.len(),
        prs.len(),
        issues.len(),
        past_count,
        &palette,
        props.on_select_tab.clone(),
    );

    let mut active_rail_rows = Vec::with_capacity(running_count);
    active_rail_rows.extend_from_slice(&buckets.needs_you);
    active_rail_rows.extend_from_slice(&buckets.running);

    let nav_rail = render_project_nav_rail(
        props.active_tab,
        running_count,
        past_count,
        prs.len(),
        issues.len(),
        project_machines.len(),
        &active_rail_rows,
        &prs,
        &palette,
        props.on_select_tab.clone(),
        props.on_open_session.clone(),
        props.on_open_forge_url.clone(),
    );

    let detail_pane = match props.active_tab {
        ProjectTab::Overview => render_project_overview_detail(
            project,
            &buckets,
            &prs,
            &issues,
            &project_machines,
            &palette,
            props.on_select_tab.clone(),
            props.on_open_session.clone(),
            props.on_open_forge_url.clone(),
        ),
        ProjectTab::Running => render_project_running_detail(
            &buckets.needs_you,
            &buckets.running,
            &palette,
            props.on_open_session.clone(),
        ),
        ProjectTab::Sessions => render_project_sessions_detail(
            &folded,
            props.sessions_limit,
            props.show_subagents,
            &palette,
            props.on_open_session.clone(),
            props.on_show_more_sessions.clone(),
            props.on_toggle_subagents.clone(),
        ),
        ProjectTab::PullRequests => render_project_forge_list_detail(
            "PULL REQUESTS",
            &prs,
            "No open pull requests.",
            &palette,
            props.on_open_session.clone(),
            props.on_open_forge_url.clone(),
        ),
        ProjectTab::Issues => render_project_forge_list_detail(
            "ISSUES",
            &issues,
            "No open issues.",
            &palette,
            props.on_open_session.clone(),
            props.on_open_forge_url.clone(),
        ),
        ProjectTab::PrsAndIssues => render_project_combined_forge_detail(
            &prs,
            &issues,
            &palette,
            props.on_open_session.clone(),
            props.on_open_forge_url.clone(),
        ),
        ProjectTab::Machines => {
            render_project_machines_detail(project, &project_machines, &palette)
        }
    };

    let split = div()
        .flex_1()
        .min_h_0()
        .w_full()
        .border_t_1()
        .border_color(palette.border)
        .flex()
        .flex_row()
        .overflow_hidden()
        .child(nav_rail)
        .child(detail_pane);

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(palette.bg_base)
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(header)
        .child(status_strip)
        .child(split)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_project_status_strip(
    branch: &str,
    running_count: usize,
    machines_count: usize,
    prs_count: usize,
    issues_count: usize,
    past_count: usize,
    palette: &BeepPalette,
    on_select_tab: Option<SelectProjectTabCallback>,
) -> AnyElement {
    let palette = *palette;

    let cells: [(&str, String, String, ProjectTab); 6] = [
        (
            "pj-strip-branch",
            branch.to_owned(),
            "branch".to_owned(),
            ProjectTab::Overview,
        ),
        (
            "pj-strip-running",
            plural_count(running_count, "agent", "agents"),
            "running".to_owned(),
            ProjectTab::Running,
        ),
        (
            "pj-strip-machines",
            "Machines".to_owned(),
            machines_count.to_string(),
            ProjectTab::Machines,
        ),
        (
            "pj-strip-prs",
            plural_count(prs_count, "PR", "PRs"),
            "open".to_owned(),
            ProjectTab::PullRequests,
        ),
        (
            "pj-strip-issues",
            plural_count(issues_count, "issue", "issues"),
            "open".to_owned(),
            ProjectTab::Issues,
        ),
        (
            "pj-strip-sessions",
            "Sessions".to_owned(),
            format!("{past_count} past"),
            ProjectTab::Sessions,
        ),
    ];

    let mut strip = div()
        .mx(px(16.0))
        .mt(px(10.0))
        .mb(px(6.0))
        .h(px(PROJECT_STATUS_STRIP_HEIGHT_PX))
        .flex_shrink_0()
        .bg(palette.bg_surface)
        .border_1()
        .border_color(palette.border)
        .rounded(px(RADIUS_SM))
        .overflow_hidden()
        .flex()
        .items_center();

    for (id, bold_text, muted_text, target_tab) in cells {
        let cb = on_select_tab.clone();
        strip = strip.child(
            div()
                .id(id)
                .h_full()
                .px(px(12.0))
                .border_r_1()
                .border_color(palette.border)
                .cursor_pointer()
                .hover(move |s| s.bg(palette.bg_elevated))
                .flex()
                .items_center()
                .gap(px(6.0))
                .on_click(move |_, window, cx| {
                    if let Some(ref select) = cb {
                        select(target_tab, window, cx);
                    }
                })
                .child(
                    div()
                        .font_family(sans_font())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(12.0))
                        .text_color(palette.fg)
                        .child(SharedString::from(bold_text)),
                )
                .child(
                    div()
                        .font_family(sans_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(12.0))
                        .text_color(palette.muted)
                        .child(SharedString::from(muted_text)),
                ),
        );
    }

    strip.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_project_nav_rail(
    active_tab: ProjectTab,
    running_count: usize,
    past_count: usize,
    prs_count: usize,
    issues_count: usize,
    machines_count: usize,
    active_rows: &[FoldedSessionRow<'_>],
    prs: &[&ForgeNotice],
    palette: &BeepPalette,
    on_select_tab: Option<SelectProjectTabCallback>,
    on_open_session: Option<ProjectSessionCallback>,
    on_open_forge_url: Option<ProjectOpenUrlCallback>,
) -> AnyElement {
    let palette = *palette;

    let nav_entries: [(&str, ProjectTab, Option<String>); 6] = [
        ("pj-nav-overview", ProjectTab::Overview, None),
        (
            "pj-nav-running",
            ProjectTab::Running,
            Some(running_count.to_string()),
        ),
        (
            "pj-nav-sessions",
            ProjectTab::Sessions,
            Some(format!("{past_count} past")),
        ),
        (
            "pj-nav-prs",
            ProjectTab::PullRequests,
            Some(format!("{prs_count} open")),
        ),
        (
            "pj-nav-issues",
            ProjectTab::Issues,
            Some(format!("{issues_count} open")),
        ),
        (
            "pj-nav-machines",
            ProjectTab::Machines,
            Some(machines_count.to_string()),
        ),
    ];

    let mut rail = div().w_full().py(px(6.0)).flex().flex_col();

    for (id, tab, count_text) in nav_entries {
        let is_active = active_tab == tab
            || (tab == ProjectTab::PullRequests && active_tab == ProjectTab::PrsAndIssues);
        let cb = on_select_tab.clone();

        let mut row = div()
            .id(id)
            .w_full()
            .h(px(28.0))
            .px(px(12.0))
            .border_l_2()
            .border_color(if is_active {
                palette.accent
            } else {
                palette.bg_base.opacity(0.0)
            })
            .bg(if is_active {
                palette.bg_elevated
            } else {
                palette.bg_base.opacity(0.0)
            })
            .cursor_pointer()
            .hover(move |s| {
                if is_active {
                    s.bg(palette.bg_elevated)
                } else {
                    s.bg(palette.bg_hover)
                }
            })
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .on_click(move |_, window, cx| {
                if let Some(ref select) = cb {
                    select(tab, window, cx);
                }
            })
            .child(
                div()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(13.0))
                    .text_color(if is_active { palette.fg } else { palette.muted })
                    .child(tab.label()),
            );

        if let Some(sub) = count_text {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .child(SharedString::from(sub)),
            );
        }

        rail = rail.child(row);
    }

    if !active_rows.is_empty() {
        rail = rail
            .child(div().my(px(6.0)).mx(px(12.0)).h(px(1.0)).bg(palette.border))
            .child(render_rail_section_header(
                "RUNNING",
                active_rows.len(),
                &palette,
            ));

        for (idx, entry) in active_rows.iter().take(12).enumerate() {
            let row = entry.row;
            let item_id =
                ElementId::Name(SharedString::from(format!("pj-rail-run-{idx}-{}", row.id)));
            let m_id = row.machine_id.clone();
            let s_id = row.id.clone();
            let open_cb = on_open_session.clone();

            let doing_text = row
                .doing
                .as_deref()
                .map(str::trim)
                .filter(|d| !d.is_empty())
                .or_else(|| {
                    row.last_command
                        .as_deref()
                        .map(str::trim)
                        .filter(|c| !c.is_empty())
                });

            let mut text_col = div().flex_1().min_w_0().flex().flex_col().child(
                div()
                    .w_full()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(palette.fg)
                    .child(SharedString::from(row.title.clone())),
            );

            if let Some(doing) = doing_text {
                text_col = text_col.child(
                    div()
                        .w_full()
                        .truncate()
                        .font_family(mono_font())
                        .text_size(px(11.5))
                        .text_color(
                            if matches!(row.status, RowStatus::NeedsYou | RowStatus::Failed) {
                                palette.needs_you
                            } else {
                                palette.dim
                            },
                        )
                        .child(SharedString::from(doing.to_owned())),
                );
            }

            let mut right_badges = div().flex_shrink_0().flex().items_center().gap(px(5.0));
            if entry.subagent_count > 0 {
                right_badges = right_badges.child(
                    div()
                        .font_family(mono_font())
                        .text_size(px(11.5))
                        .text_color(palette.muted)
                        .child(SharedString::from(format!("+{}", entry.subagent_count))),
                );
            }
            if matches!(row.status, RowStatus::NeedsYou | RowStatus::Failed) {
                right_badges = right_badges.child(
                    div()
                        .w(px(6.0))
                        .h(px(6.0))
                        .rounded_full()
                        .bg(palette.needs_you),
                );
            }

            rail = rail.child(
                div()
                    .id(item_id)
                    .w_full()
                    .px(px(12.0))
                    .py(px(5.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(palette.bg_hover))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .on_click(move |_, window, cx| {
                        if let Some(ref cb) = open_cb {
                            cb(m_id.clone(), s_id.clone(), window, cx);
                        }
                    })
                    .child(icons::render_harness_icon_sized(&row.agent, 14.0, &palette))
                    .child(text_col)
                    .child(right_badges),
            );
        }
    }

    if !prs.is_empty() {
        rail = rail
            .child(div().my(px(6.0)).mx(px(12.0)).h(px(1.0)).bg(palette.border))
            .child(render_rail_section_header(
                "PULL REQUESTS",
                prs.len(),
                &palette,
            ));

        for (idx, pr) in prs.iter().take(8).enumerate() {
            let item_id = ElementId::Name(SharedString::from(format!("pj-rail-pr-{idx}")));
            let (num_opt, _) = extract_forge_number_and_meta(pr);
            let url_target = pr.url.clone().filter(|u| !u.trim().is_empty());
            let open_url_cb = on_open_forge_url.clone();
            let select_tab_cb = on_select_tab.clone();

            let mut pr_row = div()
                .id(item_id)
                .w_full()
                .min_h(px(26.0))
                .px(px(12.0))
                .py(px(3.0))
                .cursor_pointer()
                .hover(move |s| s.bg(palette.bg_hover))
                .flex()
                .items_center()
                .gap(px(7.0))
                .on_click(move |_, window, cx| {
                    if let (Some(url), Some(url_cb)) = (&url_target, &open_url_cb) {
                        url_cb(url.clone(), window, cx);
                    } else if let Some(ref tab_cb) = select_tab_cb {
                        tab_cb(ProjectTab::PullRequests, window, cx);
                    }
                });

            if let Some(num) = num_opt {
                pr_row = pr_row.child(
                    div()
                        .flex_shrink_0()
                        .font_family(mono_font())
                        .text_size(px(11.0))
                        .text_color(palette.muted)
                        .child(SharedString::from(num)),
                );
            }

            pr_row = pr_row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(palette.fg)
                    .child(SharedString::from(pr.title.clone())),
            );

            rail = rail.child(pr_row);
        }
    }

    div()
        .id("project-nav-rail-scroll")
        .w(px(PROJECT_NAV_RAIL_WIDTH_PX))
        .flex_shrink_0()
        .h_full()
        .bg(palette.bg_base)
        .border_r_1()
        .border_color(palette.border)
        .overflow_y_scrollbar()
        .child(rail)
        .into_any_element()
}

fn render_rail_section_header(
    title: &'static str,
    count: usize,
    palette: &BeepPalette,
) -> AnyElement {
    div()
        .w_full()
        .px(px(12.0))
        .pt(px(4.0))
        .pb(px(3.0))
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .font_family(mono_font())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(10.0))
                .text_color(palette.dim)
                .child(title),
        )
        .child(
            div()
                .font_family(mono_font())
                .text_size(px(10.0))
                .text_color(palette.dim)
                .child(SharedString::from(count.to_string())),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_project_overview_detail(
    project: &ProjectSummary,
    buckets: &FoldedSessionBuckets<'_>,
    prs: &[&ForgeNotice],
    issues: &[&ForgeNotice],
    machines: &[&MachineSummary],
    palette: &BeepPalette,
    on_select_tab: Option<SelectProjectTabCallback>,
    on_open_session: Option<ProjectSessionCallback>,
    on_open_forge_url: Option<ProjectOpenUrlCallback>,
) -> AnyElement {
    let palette = *palette;

    let mut left_col = div().flex_1().min_w_0().flex().flex_col().gap(px(18.0));

    if !buckets.needs_you.is_empty() {
        let mut panel = hairline_panel(&palette);
        for (idx, entry) in buckets.needs_you.iter().enumerate() {
            panel = panel.child(render_active_hairline_row(
                "ov-needs",
                idx,
                *entry,
                true,
                idx > 0,
                &palette,
                on_open_session.clone(),
            ));
        }
        left_col = left_col.child(render_overview_box(
            "ov-head-needs",
            "NEEDS YOU",
            Some(buckets.needs_you.len()),
            Some(ProjectTab::Running),
            panel.into_any_element(),
            None,
            &palette,
            on_select_tab.clone(),
        ));
    }

    if !buckets.running.is_empty() {
        let mut panel = hairline_panel(&palette);
        for (idx, entry) in buckets.running.iter().take(5).enumerate() {
            panel = panel.child(render_active_hairline_row(
                "ov-run",
                idx,
                *entry,
                false,
                idx > 0,
                &palette,
                on_open_session.clone(),
            ));
        }
        let footer = (buckets.running.len() > 5).then(|| {
            render_section_more_link(
                "ov-more-running",
                format!("All {} running", buckets.running.len()),
                ProjectTab::Running,
                &palette,
                on_select_tab.clone(),
            )
        });
        left_col = left_col.child(render_overview_box(
            "ov-head-running",
            "RUNNING",
            Some(buckets.running.len()),
            Some(ProjectTab::Running),
            panel.into_any_element(),
            footer,
            &palette,
            on_select_tab.clone(),
        ));
    }

    // PAST SESSIONS: strictly capped at 5 visible rows inside `#151617` hairline panel.
    if buckets.idle.is_empty() {
        left_col = left_col.child(render_overview_box(
            "ov-head-past",
            "PAST SESSIONS",
            None,
            Some(ProjectTab::Sessions),
            render_quiet_empty_panel("No past sessions yet.", &palette),
            None,
            &palette,
            on_select_tab.clone(),
        ));
    } else {
        let mut panel = hairline_panel(&palette);
        for (idx, entry) in buckets
            .idle
            .iter()
            .take(OVERVIEW_PAST_SESSIONS_CAP)
            .enumerate()
        {
            panel = panel.child(render_past_session_hairline_row(
                "ov-past",
                idx,
                *entry,
                false,
                idx > 0,
                &palette,
                on_open_session.clone(),
            ));
        }
        let all_sessions_btn = render_section_more_link(
            "ov-all-sessions",
            format!("All {} sessions", buckets.idle.len()),
            ProjectTab::Sessions,
            &palette,
            on_select_tab.clone(),
        );
        left_col = left_col.child(render_overview_box(
            "ov-head-past",
            "PAST SESSIONS",
            Some(buckets.idle.len()),
            Some(ProjectTab::Sessions),
            panel.into_any_element(),
            Some(all_sessions_btn),
            &palette,
            on_select_tab.clone(),
        ));
    }

    if !machines.is_empty() {
        let mut panel = hairline_panel(&palette);
        for (idx, machine) in machines.iter().enumerate() {
            panel = panel.child(render_overview_machine_row(
                idx,
                machine,
                idx > 0,
                &palette,
                on_select_tab.clone(),
            ));
        }
        left_col = left_col.child(render_overview_box(
            "ov-head-machines",
            "MACHINES",
            Some(machines.len()),
            Some(ProjectTab::Machines),
            panel.into_any_element(),
            None,
            &palette,
            on_select_tab.clone(),
        ));
    }

    let mut right_col = div().flex_1().min_w_0().flex().flex_col().gap(px(18.0));

    if prs.is_empty() {
        right_col = right_col.child(render_overview_box(
            "ov-head-prs",
            "PULL REQUESTS",
            None,
            Some(ProjectTab::PullRequests),
            render_quiet_empty_panel("No open pull requests.", &palette),
            None,
            &palette,
            on_select_tab.clone(),
        ));
    } else {
        let mut panel = hairline_panel(&palette);
        for (idx, pr) in prs.iter().take(5).enumerate() {
            panel = panel.child(render_forge_hairline_row(
                "ov-pr",
                idx,
                pr,
                idx > 0,
                &palette,
                on_open_session.clone(),
                on_open_forge_url.clone(),
            ));
        }
        let more_prs = (prs.len() > 5).then(|| {
            render_section_more_link(
                "ov-all-prs",
                format!("All {} pull requests", prs.len()),
                ProjectTab::PullRequests,
                &palette,
                on_select_tab.clone(),
            )
        });
        right_col = right_col.child(render_overview_box(
            "ov-head-prs",
            "PULL REQUESTS",
            Some(prs.len()),
            Some(ProjectTab::PullRequests),
            panel.into_any_element(),
            more_prs,
            &palette,
            on_select_tab.clone(),
        ));
    }

    if issues.is_empty() {
        right_col = right_col.child(render_overview_box(
            "ov-head-issues",
            "ISSUES",
            None,
            Some(ProjectTab::Issues),
            render_quiet_empty_panel("No open issues.", &palette),
            None,
            &palette,
            on_select_tab.clone(),
        ));
    } else {
        let mut panel = hairline_panel(&palette);
        for (idx, issue) in issues.iter().take(8).enumerate() {
            panel = panel.child(render_forge_hairline_row(
                "ov-issue",
                idx,
                issue,
                idx > 0,
                &palette,
                on_open_session.clone(),
                on_open_forge_url.clone(),
            ));
        }
        let more_issues = (issues.len() > 8).then(|| {
            render_section_more_link(
                "ov-all-issues",
                format!("All {} issues", issues.len()),
                ProjectTab::Issues,
                &palette,
                on_select_tab,
            )
        });
        right_col = right_col.child(render_overview_box(
            "ov-head-issues",
            "ISSUES",
            Some(issues.len()),
            Some(ProjectTab::Issues),
            panel.into_any_element(),
            more_issues,
            &palette,
            None,
        ));
    }

    let grid = div()
        .w_full()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(18.0))
        .child(left_col)
        .child(right_col);

    let horizon_floor = div()
        .relative()
        .mt(px(24.0))
        .w_full()
        .h(px(OVERVIEW_HORIZON_FLOOR_HEIGHT_PX))
        .flex_shrink_0()
        .rounded(px(RADIUS_SM))
        .overflow_hidden()
        .child(painted_art::render_horizon_banner(
            &project.name,
            palette.dark,
        ))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(52.0))
                .bg(linear_gradient(
                    180.0,
                    linear_color_stop(palette.bg_base, 0.0),
                    linear_color_stop(palette.bg_base.opacity(0.0), 1.0),
                )),
        );

    let content = div()
        .w_full()
        .px(px(18.0))
        .py(px(14.0))
        .flex()
        .flex_col()
        .child(grid)
        .child(horizon_floor);

    div()
        .id("project-detail-overview-scroll")
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scrollbar()
        .child(content)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_overview_box(
    header_id: &'static str,
    title: &'static str,
    count: Option<usize>,
    target_tab: Option<ProjectTab>,
    body: AnyElement,
    footer: Option<AnyElement>,
    palette: &BeepPalette,
    on_select_tab: Option<SelectProjectTabCallback>,
) -> AnyElement {
    let palette = *palette;

    let mut head_left = div().flex().items_center().gap(px(6.0)).child(
        div()
            .font_family(mono_font())
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(10.5))
            .text_color(palette.dim)
            .child(title),
    );

    if let Some(n) = count
        && n > 0
    {
        head_left = head_left.child(
            div()
                .font_family(mono_font())
                .text_size(px(10.5))
                .text_color(palette.muted)
                .child(SharedString::from(n.to_string())),
        );
    }

    let header = if let (Some(tab), Some(cb)) = (target_tab, on_select_tab) {
        div()
            .id(header_id)
            .cursor_pointer()
            .hover(move |s| s.opacity(0.85))
            .flex()
            .items_center()
            .on_click(move |_, window, cx| cb(tab, window, cx))
            .child(head_left)
            .into_any_element()
    } else {
        head_left.into_any_element()
    };

    let mut section = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(7.0))
        .child(header)
        .child(body);

    if let Some(foot) = footer {
        section = section.child(foot);
    }

    section.into_any_element()
}

fn render_section_more_link(
    id: &'static str,
    label: String,
    target_tab: ProjectTab,
    palette: &BeepPalette,
    on_select_tab: Option<SelectProjectTabCallback>,
) -> AnyElement {
    let palette = *palette;
    div()
        .id(id)
        .self_start()
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(RADIUS_XS))
        .cursor_pointer()
        .hover(move |s| s.bg(palette.bg_hover).text_color(palette.fg))
        .flex()
        .items_center()
        .font_family(sans_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(12.0))
        .text_color(palette.muted)
        .on_click(move |_, window, cx| {
            if let Some(ref cb) = on_select_tab {
                cb(target_tab, window, cx);
            }
        })
        .child(SharedString::from(label))
        .into_any_element()
}

fn hairline_panel(palette: &BeepPalette) -> gpui_kit::Div {
    div()
        .w_full()
        .rounded(px(RADIUS_SM))
        .bg(palette.bg_surface)
        .border_1()
        .border_color(palette.border)
        .overflow_hidden()
        .flex()
        .flex_col()
}

fn render_quiet_empty_panel(message: &str, palette: &BeepPalette) -> AnyElement {
    div()
        .w_full()
        .px(px(14.0))
        .py(px(12.0))
        .rounded(px(RADIUS_SM))
        .bg(palette.bg_surface)
        .border_1()
        .border_color(palette.border)
        .font_family(sans_font())
        .text_size(px(12.5))
        .text_color(palette.muted)
        .child(SharedString::from(message.to_owned()))
        .into_any_element()
}

fn render_active_hairline_row(
    prefix: &str,
    idx: usize,
    entry: FoldedSessionRow<'_>,
    attention: bool,
    top_border: bool,
    palette: &BeepPalette,
    on_open_session: Option<ProjectSessionCallback>,
) -> AnyElement {
    let palette = *palette;
    let row = entry.row;
    let row_id = ElementId::Name(SharedString::from(format!("{prefix}-{idx}-{}", row.id)));
    let m_id = row.machine_id.clone();
    let s_id = row.id.clone();

    let mut title_line = div().flex().items_center().gap(px(7.0)).min_w_0();

    if attention {
        title_line = title_line.child(
            div()
                .w(px(7.0))
                .h(px(7.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(palette.needs_you),
        );
    }

    title_line = title_line.child(
        div()
            .min_w_0()
            .truncate()
            .font_family(sans_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(13.0))
            .line_height(px(18.0))
            .text_color(palette.fg)
            .child(SharedString::from(row.title.clone())),
    );

    if entry.subagent_count > 0 {
        title_line = title_line.child(render_subagent_count_badge(entry.subagent_count, &palette));
    }

    let detail_text = row
        .doing
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .or_else(|| {
            row.last_command
                .as_deref()
                .map(str::trim)
                .filter(|c| !c.is_empty())
        })
        .map(str::to_owned)
        .unwrap_or_else(|| format_machine_branch_meta(row));

    let center = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(title_line)
        .child(
            div()
                .w_full()
                .truncate()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(if attention {
                    palette.needs_you
                } else {
                    palette.muted
                })
                .child(SharedString::from(detail_text)),
        );

    let mut container = div()
        .id(row_id)
        .w_full()
        .px(px(12.0))
        .py(px(8.0))
        .cursor_pointer()
        .hover(move |s| s.bg(palette.bg_hover))
        .flex()
        .items_center()
        .gap(px(10.0))
        .on_click(move |_, window, cx| {
            if let Some(ref cb) = on_open_session {
                cb(m_id.clone(), s_id.clone(), window, cx);
            }
        });

    if top_border {
        container = container.border_t_1().border_color(palette.border);
    }

    container
        .child(icons::render_harness_icon_sized(&row.agent, 14.0, &palette))
        .child(center)
        .child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(palette.dim)
                .child(SharedString::from(row.updated_label.clone())),
        )
        .into_any_element()
}

fn render_past_session_hairline_row(
    prefix: &str,
    idx: usize,
    entry: FoldedSessionRow<'_>,
    indent_subagent: bool,
    top_border: bool,
    palette: &BeepPalette,
    on_open_session: Option<ProjectSessionCallback>,
) -> AnyElement {
    let palette = *palette;
    let row = entry.row;
    let row_id = ElementId::Name(SharedString::from(format!("{prefix}-{idx}-{}", row.id)));
    let m_id = row.machine_id.clone();
    let s_id = row.id.clone();

    let meta = format_machine_branch_meta(row);
    let active_dot = match row.status {
        RowStatus::NeedsYou | RowStatus::Failed => Some(palette.needs_you),
        RowStatus::Working => Some(palette.ok),
        RowStatus::Unread => Some(palette.accent),
        RowStatus::Idle if row.is_running => Some(palette.ok),
        RowStatus::Idle => None,
    };

    let mut container = div()
        .id(row_id)
        .w_full()
        .h(px(34.0))
        .pl(px(if indent_subagent && entry.is_subagent {
            24.0
        } else {
            12.0
        }))
        .pr(px(12.0))
        .cursor_pointer()
        .hover(move |s| s.bg(palette.bg_hover))
        .flex()
        .items_center()
        .gap(px(9.0))
        .on_click(move |_, window, cx| {
            if let Some(ref cb) = on_open_session {
                cb(m_id.clone(), s_id.clone(), window, cx);
            }
        });

    if top_border {
        container = container.border_t_1().border_color(palette.border);
    }

    container = container.child(icons::render_harness_icon_sized(&row.agent, 14.0, &palette));

    if let Some(dot_color) = active_dot {
        container = container.child(
            div()
                .w(px(6.0))
                .h(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(dot_color),
        );
    }

    container = container.child(
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .font_family(sans_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(13.0))
            .line_height(px(18.0))
            .text_color(if indent_subagent && entry.is_subagent {
                palette.muted
            } else {
                palette.fg
            })
            .child(SharedString::from(row.title.clone())),
    );

    if !indent_subagent && entry.subagent_count > 0 {
        container = container.child(render_subagent_count_badge(entry.subagent_count, &palette));
    } else if indent_subagent && entry.is_subagent {
        container = container.child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(palette.dim)
                .child("sub"),
        );
    }

    container
        .child(
            div()
                .flex_shrink_0()
                .max_w(px(210.0))
                .truncate()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(SharedString::from(meta)),
        )
        .child(
            div()
                .flex_shrink_0()
                .min_w(px(52.0))
                .text_right()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(palette.dim)
                .child(SharedString::from(row.updated_label.clone())),
        )
        .into_any_element()
}

fn render_subagent_count_badge(count: usize, palette: &BeepPalette) -> AnyElement {
    div()
        .flex_shrink_0()
        .font_family(mono_font())
        .text_size(px(11.5))
        .text_color(palette.muted)
        .child(SharedString::from(format!("{count} sub")))
        .into_any_element()
}

fn format_machine_branch_meta(row: &SessionRow) -> String {
    match row
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty())
    {
        Some(branch) => format!("{} · {branch}", row.machine_name),
        None => row.machine_name.clone(),
    }
}

fn render_overview_machine_row(
    idx: usize,
    machine: &MachineSummary,
    top_border: bool,
    palette: &BeepPalette,
    on_select_tab: Option<SelectProjectTabCallback>,
) -> AnyElement {
    let palette = *palette;
    let row_id = ElementId::Name(SharedString::from(format!("ov-machine-{idx}")));

    let mut meta_parts: Vec<String> = Vec::new();
    if let Some(platform) = machine.platform.as_deref().filter(|p| !p.trim().is_empty()) {
        meta_parts.push(platform.to_owned());
    }
    if let Some(free) = machine.free_disk_bytes {
        meta_parts.push(format!("{} free", icons::format_bytes_compact(free)));
    }
    let meta_text = meta_parts.join(" · ");

    let right_text = if !machine.online {
        "offline".to_owned()
    } else if machine.running_sessions > 0 {
        format!("{} running", machine.running_sessions)
    } else {
        "online".to_owned()
    };

    let mut row = div()
        .id(row_id)
        .w_full()
        .h(px(34.0))
        .px(px(12.0))
        .cursor_pointer()
        .hover(move |s| s.bg(palette.bg_hover))
        .flex()
        .items_center()
        .gap(px(9.0))
        .on_click(move |_, window, cx| {
            if let Some(ref cb) = on_select_tab {
                cb(ProjectTab::Machines, window, cx);
            }
        })
        .child(icons::render_machine_dot(
            machine.online,
            machine.color_index,
            &palette,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(sans_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(if machine.online {
                    palette.fg
                } else {
                    palette.muted
                })
                .child(SharedString::from(machine.name.clone())),
        );

    if !meta_text.is_empty() {
        row = row.child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(SharedString::from(meta_text)),
        );
    }

    if top_border {
        row = row.border_t_1().border_color(palette.border);
    }

    row.child(
        div()
            .flex_shrink_0()
            .min_w(px(58.0))
            .text_right()
            .font_family(mono_font())
            .text_size(px(11.5))
            .text_color(if machine.online && machine.running_sessions > 0 {
                palette.fg
            } else {
                palette.dim
            })
            .child(SharedString::from(right_text)),
    )
    .into_any_element()
}

fn render_forge_hairline_row(
    prefix: &str,
    idx: usize,
    notice: &ForgeNotice,
    top_border: bool,
    palette: &BeepPalette,
    on_open_session: Option<ProjectSessionCallback>,
    on_open_forge_url: Option<ProjectOpenUrlCallback>,
) -> AnyElement {
    let palette = *palette;
    let row_id = ElementId::Name(SharedString::from(format!("{prefix}-{idx}")));
    let (num_opt, clean_meta) = extract_forge_number_and_meta(notice);

    let glyph = match notice.kind {
        ForgeNoticeKind::PullRequest => icons::render_glyph(
            UiGlyph::Pr,
            13.0,
            if notice.needs_you {
                palette.needs_you
            } else {
                palette.muted
            },
        ),
        ForgeNoticeKind::Issue => render_issue_glyph(13.0, palette.ok),
        ForgeNoticeKind::Approval => icons::render_glyph(UiGlyph::Bell, 13.0, palette.needs_you),
    };

    let session_pair = match (&notice.machine_id, &notice.session_id) {
        (Some(m), Some(s)) if !m.is_empty() && !s.is_empty() => Some((m.clone(), s.clone())),
        _ => None,
    };
    let url_target = notice.url.clone().filter(|u| !u.trim().is_empty());
    let clickable = (session_pair.is_some() && on_open_session.is_some())
        || (url_target.is_some() && on_open_forge_url.is_some());

    let mut title_line = div().flex().items_center().gap(px(6.0)).min_w_0();
    if let Some(num) = num_opt {
        title_line = title_line.child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.muted)
                .child(SharedString::from(num)),
        );
    }
    title_line = title_line.child(
        div()
            .min_w_0()
            .truncate()
            .font_family(sans_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(13.0))
            .line_height(px(18.0))
            .text_color(palette.fg)
            .child(SharedString::from(notice.title.clone())),
    );

    let mut center = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(title_line);
    if !clean_meta.is_empty() {
        center = center.child(
            div()
                .w_full()
                .truncate()
                .font_family(sans_font())
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(SharedString::from(clean_meta)),
        );
    }

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(notice.updated_ms);
    let age_label = icons::format_relative_time_compact(notice.updated_ms, now_ms);

    let mut row = div()
        .id(row_id)
        .w_full()
        .px(px(12.0))
        .py(px(8.0))
        .flex()
        .items_center()
        .gap(px(10.0));

    if top_border {
        row = row.border_t_1().border_color(palette.border);
    }

    if clickable {
        row = row
            .cursor_pointer()
            .hover(move |s| s.bg(palette.bg_hover))
            .on_click(move |_, window, cx| {
                if let (Some((m, s)), Some(cb)) = (&session_pair, &on_open_session) {
                    cb(m.clone(), s.clone(), window, cx);
                } else if let (Some(url), Some(cb)) = (&url_target, &on_open_forge_url) {
                    cb(url.clone(), window, cx);
                }
            });
    }

    row.child(glyph)
        .child(center)
        .child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(palette.dim)
                .child(SharedString::from(age_label)),
        )
        .into_any_element()
}

fn render_project_sessions_detail(
    folded: &FoldedProjectSessions<'_>,
    sessions_limit: usize,
    show_subagents: bool,
    palette: &BeepPalette,
    on_open_session: Option<ProjectSessionCallback>,
    on_show_more: Option<ProjectsActionCallback>,
    on_toggle_subagents: Option<ProjectsActionCallback>,
) -> AnyElement {
    let palette = *palette;
    let limit = sessions_limit.max(1);
    let active_list = if show_subagents {
        &folded.all
    } else {
        &folded.top_level
    };

    let top_level_count = folded.top_level.len();
    let folded_subagents = folded.folded_subagent_count;

    let summary_text = if folded_subagents == 0 {
        plural_count(top_level_count, "session", "sessions")
    } else if show_subagents {
        format!(
            "{} ({folded_subagents} subagents shown)",
            plural_count(folded.all.len(), "session", "sessions")
        )
    } else {
        format!(
            "{} ({folded_subagents} subagents folded)",
            plural_count(top_level_count, "session", "sessions")
        )
    };

    let mut header_bar = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(SharedString::from(summary_text)),
        );

    if folded_subagents > 0
        && let Some(toggle_cb) = on_toggle_subagents
    {
        header_bar = header_bar.child(
            div()
                .id("project-sessions-toggle-subagents")
                .h(px(CTL_HEIGHT_PX))
                .px(px(10.0))
                .rounded(px(RADIUS_XS))
                .bg(palette.bg_elevated)
                .border_1()
                .border_color(palette.border_strong)
                .cursor_pointer()
                .hover(move |s| s.bg(palette.bg_hover))
                .flex()
                .items_center()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(palette.fg)
                .on_click(move |_, window, cx| toggle_cb(window, cx))
                .child(if show_subagents {
                    "Fold subagents"
                } else {
                    "Show subagents"
                }),
        );
    }

    let mut column = div()
        .w_full()
        .px(px(18.0))
        .py(px(14.0))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(header_bar);

    if active_list.is_empty() {
        column = column.child(render_quiet_empty_panel(
            "No sessions in this project yet.",
            &palette,
        ));
    } else {
        let mut panel = hairline_panel(&palette);
        for (idx, entry) in active_list.iter().take(limit).enumerate() {
            panel = panel.child(render_past_session_hairline_row(
                "pj-sess",
                idx,
                *entry,
                show_subagents,
                idx > 0,
                &palette,
                on_open_session.clone(),
            ));
        }
        column = column.child(panel);

        if active_list.len() > limit {
            let remaining = active_list.len() - limit;
            let more_label = format!(
                "Show {} more ({remaining} remaining)",
                DEFAULT_PROJECT_SESSIONS_LIMIT
            );
            if let Some(more_cb) = on_show_more {
                column = column.child(
                    div()
                        .id("project-sessions-show-more")
                        .self_start()
                        .h(px(CTL_HEIGHT_PX))
                        .px(px(11.0))
                        .rounded(px(RADIUS_XS))
                        .bg(palette.bg_elevated)
                        .border_1()
                        .border_color(palette.border_strong)
                        .cursor_pointer()
                        .hover(move |s| s.bg(palette.bg_hover))
                        .flex()
                        .items_center()
                        .font_family(sans_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(12.0))
                        .text_color(palette.fg)
                        .on_click(move |_, window, cx| more_cb(window, cx))
                        .child(SharedString::from(more_label)),
                );
            }
        }
    }

    div()
        .id("project-detail-sessions-scroll")
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scrollbar()
        .child(column)
        .into_any_element()
}

fn render_project_running_detail(
    needs_you: &[FoldedSessionRow<'_>],
    running: &[FoldedSessionRow<'_>],
    palette: &BeepPalette,
    on_open_session: Option<ProjectSessionCallback>,
) -> AnyElement {
    let palette = *palette;
    let mut column = div()
        .w_full()
        .px(px(18.0))
        .py(px(14.0))
        .flex()
        .flex_col()
        .gap(px(18.0));

    if needs_you.is_empty() && running.is_empty() {
        column = column.child(render_overview_box(
            "run-tab-empty",
            "RUNNING",
            None,
            None,
            render_quiet_empty_panel("No agents running in this project.", &palette),
            None,
            &palette,
            None,
        ));
    } else {
        if !needs_you.is_empty() {
            let mut panel = hairline_panel(&palette);
            for (idx, entry) in needs_you.iter().enumerate() {
                panel = panel.child(render_active_hairline_row(
                    "run-needs",
                    idx,
                    *entry,
                    true,
                    idx > 0,
                    &palette,
                    on_open_session.clone(),
                ));
            }
            column = column.child(render_overview_box(
                "run-tab-needs",
                "NEEDS YOU",
                Some(needs_you.len()),
                None,
                panel.into_any_element(),
                None,
                &palette,
                None,
            ));
        }

        if !running.is_empty() {
            let mut panel = hairline_panel(&palette);
            for (idx, entry) in running.iter().enumerate() {
                panel = panel.child(render_active_hairline_row(
                    "run-live",
                    idx,
                    *entry,
                    false,
                    idx > 0,
                    &palette,
                    on_open_session.clone(),
                ));
            }
            column = column.child(render_overview_box(
                "run-tab-live",
                "RUNNING",
                Some(running.len()),
                None,
                panel.into_any_element(),
                None,
                &palette,
                None,
            ));
        }
    }

    div()
        .id("project-detail-running-scroll")
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scrollbar()
        .child(column)
        .into_any_element()
}

fn render_project_forge_list_detail(
    section_title: &'static str,
    notices: &[&ForgeNotice],
    empty_message: &str,
    palette: &BeepPalette,
    on_open_session: Option<ProjectSessionCallback>,
    on_open_forge_url: Option<ProjectOpenUrlCallback>,
) -> AnyElement {
    let palette = *palette;

    let body = if notices.is_empty() {
        render_quiet_empty_panel(empty_message, &palette)
    } else {
        let mut panel = hairline_panel(&palette);
        for (idx, notice) in notices.iter().enumerate() {
            panel = panel.child(render_forge_hairline_row(
                "pj-forge-row",
                idx,
                notice,
                idx > 0,
                &palette,
                on_open_session.clone(),
                on_open_forge_url.clone(),
            ));
        }
        panel.into_any_element()
    };

    let column = div()
        .w_full()
        .px(px(18.0))
        .py(px(14.0))
        .child(render_overview_box(
            "pj-forge-list-head",
            section_title,
            (!notices.is_empty()).then_some(notices.len()),
            None,
            body,
            None,
            &palette,
            None,
        ));

    div()
        .id("project-detail-forge-scroll")
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scrollbar()
        .child(column)
        .into_any_element()
}

fn render_project_combined_forge_detail(
    prs: &[&ForgeNotice],
    issues: &[&ForgeNotice],
    palette: &BeepPalette,
    on_open_session: Option<ProjectSessionCallback>,
    on_open_forge_url: Option<ProjectOpenUrlCallback>,
) -> AnyElement {
    let palette = *palette;

    let prs_body = if prs.is_empty() {
        render_quiet_empty_panel("No open pull requests.", &palette)
    } else {
        let mut panel = hairline_panel(&palette);
        for (idx, pr) in prs.iter().enumerate() {
            panel = panel.child(render_forge_hairline_row(
                "comb-pr",
                idx,
                pr,
                idx > 0,
                &palette,
                on_open_session.clone(),
                on_open_forge_url.clone(),
            ));
        }
        panel.into_any_element()
    };

    let issues_body = if issues.is_empty() {
        render_quiet_empty_panel("No open issues.", &palette)
    } else {
        let mut panel = hairline_panel(&palette);
        for (idx, issue) in issues.iter().enumerate() {
            panel = panel.child(render_forge_hairline_row(
                "comb-issue",
                idx,
                issue,
                idx > 0,
                &palette,
                on_open_session.clone(),
                on_open_forge_url.clone(),
            ));
        }
        panel.into_any_element()
    };

    let column = div()
        .w_full()
        .px(px(18.0))
        .py(px(14.0))
        .flex()
        .flex_col()
        .gap(px(18.0))
        .child(render_overview_box(
            "comb-prs-head",
            "PULL REQUESTS",
            (!prs.is_empty()).then_some(prs.len()),
            None,
            prs_body,
            None,
            &palette,
            None,
        ))
        .child(render_overview_box(
            "comb-issues-head",
            "ISSUES",
            (!issues.is_empty()).then_some(issues.len()),
            None,
            issues_body,
            None,
            &palette,
            None,
        ));

    div()
        .id("project-detail-combined-forge-scroll")
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scrollbar()
        .child(column)
        .into_any_element()
}

fn render_project_machines_detail(
    project: &ProjectSummary,
    machines: &[&MachineSummary],
    palette: &BeepPalette,
) -> AnyElement {
    let palette = *palette;

    let body = if machines.is_empty() {
        render_quiet_empty_panel("No paired machines currently host this project.", &palette)
    } else {
        let mut panel = hairline_panel(&palette);
        for (idx, machine) in machines.iter().enumerate() {
            let disk_text = format_disk_space(machine.free_disk_bytes, machine.total_disk_bytes)
                .unwrap_or_else(|| "Disk capacity unavailable".to_owned());

            let mut title_line = div().flex().items_center().gap(px(8.0)).min_w_0().child(
                div()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(if machine.online {
                        palette.fg
                    } else {
                        palette.muted
                    })
                    .child(SharedString::from(machine.name.clone())),
            );

            if machine.is_local {
                title_line = title_line.child(
                    div()
                        .font_family(mono_font())
                        .text_size(px(11.5))
                        .text_color(palette.dim)
                        .child("this computer"),
                );
            }

            if let Some(platform) = machine.platform.as_deref().filter(|p| !p.trim().is_empty()) {
                title_line = title_line.child(
                    div()
                        .font_family(mono_font())
                        .text_size(px(11.5))
                        .text_color(palette.muted)
                        .child(SharedString::from(platform.to_owned())),
                );
            }

            let mut left_col = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(title_line);

            if machine.is_local
                && let Some(path) = &project.local_path
            {
                left_col = left_col.child(
                    div()
                        .w_full()
                        .truncate()
                        .font_family(mono_font())
                        .text_size(px(11.5))
                        .text_color(palette.dim)
                        .child(SharedString::from(path.display().to_string())),
                );
            }

            let status_text = if !machine.online {
                "offline".to_owned()
            } else if machine.running_sessions > 0 {
                format!("online · {} running", machine.running_sessions)
            } else {
                "online".to_owned()
            };

            let right_col = div()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .items_end()
                .gap(px(2.0))
                .child(
                    div()
                        .font_family(mono_font())
                        .text_size(px(11.5))
                        .text_color(if machine.online {
                            palette.fg
                        } else {
                            palette.dim
                        })
                        .child(SharedString::from(status_text)),
                )
                .child(
                    div()
                        .font_family(mono_font())
                        .text_size(px(11.5))
                        .text_color(palette.muted)
                        .child(SharedString::from(disk_text)),
                );

            let mut row = div()
                .w_full()
                .px(px(12.0))
                .py(px(9.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(icons::render_machine_dot(
                    machine.online,
                    machine.color_index,
                    &palette,
                ))
                .child(left_col)
                .child(right_col);

            if idx > 0 {
                row = row.border_t_1().border_color(palette.border);
            }

            panel = panel.child(row);
        }
        panel.into_any_element()
    };

    let column = div()
        .w_full()
        .px(px(18.0))
        .py(px(14.0))
        .child(render_overview_box(
            "pj-machines-head",
            "MACHINES",
            (!machines.is_empty()).then_some(machines.len()),
            None,
            body,
            None,
            &palette,
            None,
        ));

    div()
        .id("project-detail-machines-scroll")
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scrollbar()
        .child(column)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_PROJECT_SESSIONS_LIMIT, OVERVIEW_PAST_SESSIONS_CAP, PROJECTS_INDEX_HAZE_HEIGHT_PX,
        PROJECTS_INDEX_HAZE_OPACITY_DARK, PROJECTS_INDEX_HAZE_OPACITY_LIGHT, ProjectTab, SVG_ISSUE,
        SVG_PIN, extract_forge_number_and_meta, filter_project_machines, filter_project_notices,
        filter_project_sessions, fold_project_sessions, format_disk_space, format_project_activity,
        group_projects, group_projects_by_folder, partition_folded_sessions,
        partition_project_sessions, project_repo_basename, project_row_status,
        resolve_project_branch,
    };
    use beep_app::{
        ForgeNotice, ForgeNoticeKind, MachineSummary, ProjectSummary, RowStatus, SessionRow,
    };
    use std::path::PathBuf;

    fn sample_project(id: &str, name: &str, active: usize, needs_you: usize) -> ProjectSummary {
        ProjectSummary {
            id: id.to_owned(),
            name: name.to_owned(),
            local_path: Some(PathBuf::from(format!("/srv/{id}"))),
            group: None,
            active_count: active,
            needs_you_count: needs_you,
            pinned: false,
            color_index: 0,
            machine_count: 1,
        }
    }

    fn sample_session(
        id: &str,
        project_id: &str,
        machine_id: &str,
        parent_id: Option<&str>,
        status: RowStatus,
        is_running: bool,
    ) -> SessionRow {
        let project_name = match project_id {
            "p1" => "acme/api",
            "p2" => "acme/web",
            _ => "infra/deploy",
        };

        SessionRow {
            id: id.to_owned(),
            machine_id: machine_id.to_owned(),
            machine_name: "build-box".to_owned(),
            project_id: Some(project_id.to_owned()),
            project_name: Some(project_name.to_owned()),
            parent_id: parent_id.map(str::to_owned),
            title: format!("Session {id}"),
            agent: "claude".to_owned(),
            model: None,
            status,
            doing: Some("cargo test".to_owned()),
            updated_label: "2m ago".to_owned(),
            updated_ms: 1_000,
            changed_files: 1,
            cwd: None,
            branch: Some("main".to_owned()),
            last_message_preview: None,
            last_command: Some("cargo test -p api".to_owned()),
            is_running,
        }
    }

    #[test]
    fn embedded_project_svgs_parse_cleanly() {
        let options = resvg::usvg::Options::default();
        assert!(resvg::usvg::Tree::from_data(SVG_ISSUE, &options).is_ok());
        assert!(resvg::usvg::Tree::from_data(SVG_PIN, &options).is_ok());
        assert_eq!(OVERVIEW_PAST_SESSIONS_CAP, 5);
        assert_eq!(DEFAULT_PROJECT_SESSIONS_LIMIT, 40);
        assert_eq!(PROJECTS_INDEX_HAZE_HEIGHT_PX, 180.0);
        assert_eq!(PROJECTS_INDEX_HAZE_OPACITY_DARK, 0.42);
        assert_eq!(PROJECTS_INDEX_HAZE_OPACITY_LIGHT, 0.30);
        assert_eq!(project_repo_basename("flashmind-labs/beep"), "beep");
        assert_eq!(project_repo_basename("standalone"), "standalone");
    }

    #[test]
    fn folds_child_and_nested_subagents_into_top_level_parent_counts() {
        let s_root = sample_session("root-1", "p1", "m1", None, RowStatus::Working, true);
        let s_sub1 = sample_session("sub-1", "p1", "m1", Some("root-1"), RowStatus::Idle, false);
        let s_sub2 = sample_session("sub-2", "p1", "m1", Some("root-1"), RowStatus::Idle, false);
        let s_grand = sample_session(
            "sub-2-grand",
            "p1",
            "m1",
            Some("sub-2"),
            RowStatus::Idle,
            false,
        );
        let s_orphan = sample_session(
            "orphan-parent",
            "p1",
            "m1",
            Some("external-missing"),
            RowStatus::Idle,
            false,
        );

        let refs = vec![&s_root, &s_sub1, &s_sub2, &s_grand, &s_orphan];
        let folded = fold_project_sessions(&refs);

        assert_eq!(folded.folded_subagent_count, 3);
        assert_eq!(folded.top_level.len(), 2);
        assert_eq!(folded.all.len(), 5);
        assert_eq!(folded.top_level[0].row.id, "root-1");
        assert_eq!(folded.top_level[0].subagent_count, 3);
        assert!(!folded.top_level[0].is_subagent);
        assert_eq!(folded.top_level[1].row.id, "orphan-parent");
        assert_eq!(folded.top_level[1].subagent_count, 0);

        let buckets = partition_folded_sessions(&folded.top_level);
        assert_eq!(buckets.running.len(), 1);
        assert_eq!(buckets.idle.len(), 1);
    }

    #[test]
    fn extracts_forge_number_without_duplicating_subtitle_prefix() {
        let notice = ForgeNotice {
            id: "git:github.com:flashmind-labs/beep#418".to_owned(),
            kind: ForgeNoticeKind::PullRequest,
            title: "Wire native GPUI command center".to_owned(),
            project_name: "flashmind-labs/beep".to_owned(),
            project_color_index: 1,
            subtitle: "#418 · Review requested · 3 comments".to_owned(),
            action_label: "Review PR".to_owned(),
            secondary_action: None,
            url: None,
            needs_you: true,
            machine_id: None,
            session_id: None,
            updated_ms: 500,
        };
        let (num, meta) = extract_forge_number_and_meta(&notice);
        assert_eq!(num.as_deref(), Some("#418"));
        assert_eq!(meta, "Review requested · 3 comments");
    }

    #[test]
    fn resolves_active_project_branch_before_idle_or_main() {
        let mut idle = sample_session("s-idle", "p1", "m1", None, RowStatus::Idle, false);
        idle.branch = Some("old/branch".to_owned());
        let mut active = sample_session("s-live", "p1", "m1", None, RowStatus::Working, true);
        active.branch = Some("feat/split".to_owned());

        assert_eq!(resolve_project_branch(&[&idle, &active]), "feat/split");
        assert_eq!(resolve_project_branch(&[&idle]), "old/branch");
        assert_eq!(resolve_project_branch(&[]), "main");
    }

    #[test]
    fn groups_active_projects_with_attention_first_and_omits_zero_counts() {
        let projects = vec![
            sample_project("quiet", "acme/docs", 0, 0),
            sample_project("work", "acme/runner", 2, 0),
            sample_project("need", "acme/api", 2, 1),
        ];

        let grouped = group_projects(&projects);
        let active_ids: Vec<&str> = grouped.active.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(active_ids, vec!["need", "work"]);
        assert_eq!(grouped.all.len(), 3);

        assert_eq!(format_project_activity(&projects[0]), None);
        assert_eq!(
            format_project_activity(&projects[1]).as_deref(),
            Some("2 running")
        );
        assert_eq!(
            format_project_activity(&projects[2]).as_deref(),
            Some("1 needs you, 1 running")
        );

        assert_eq!(project_row_status(&projects[0]), RowStatus::Idle);
        assert_eq!(project_row_status(&projects[1]), RowStatus::Working);
        assert_eq!(project_row_status(&projects[2]), RowStatus::NeedsYou);
    }

    #[test]
    fn groups_pinned_and_org_folders_and_filters_project_tabs() {
        let mut p1 = sample_project("p1", "acme/api", 2, 1);
        p1.pinned = true;
        p1.machine_count = 2;
        let mut p2 = sample_project("p2", "acme/web", 0, 0);
        p2.group = Some("Frontend".to_owned());
        let p3 = sample_project("p3", "infra/deploy", 1, 0);

        let projects = vec![p1.clone(), p2, p3.clone()];
        let sections = group_projects_by_folder(&projects);
        assert_eq!(sections.pinned.len(), 1);
        assert_eq!(sections.pinned[0].id, "p1");
        assert_eq!(sections.folders.len(), 2);
        assert_eq!(sections.folders[0].name, "Frontend");
        assert_eq!(sections.folders[1].name, "infra");

        assert_eq!(ProjectTab::default(), ProjectTab::Overview);
        assert_eq!(ProjectTab::NAV.len(), 6);
        assert_eq!(ProjectTab::Running.label(), "Running");
        assert_eq!(ProjectTab::PullRequests.label(), "Pull requests");
        assert_eq!(ProjectTab::Issues.label(), "Issues");
        assert_eq!(ProjectTab::PrsAndIssues.label(), "PRs & Issues");

        let sessions = vec![
            sample_session("s1", "p1", "m1", None, RowStatus::NeedsYou, false),
            sample_session("s2", "p1", "m2", None, RowStatus::Working, true),
            sample_session("s3", "p1", "m1", None, RowStatus::Idle, false),
            sample_session("s4", "p3", "m1", None, RowStatus::Working, true),
        ];
        let scoped = filter_project_sessions(&p1, &sessions);
        assert_eq!(scoped.len(), 3);
        assert_eq!(filter_project_sessions(&p3, &sessions).len(), 1);
        let buckets = partition_project_sessions(&scoped);
        assert_eq!(buckets.needs_you.len(), 1);
        assert_eq!(buckets.running.len(), 1);
        assert_eq!(buckets.idle.len(), 1);

        let notices = vec![
            ForgeNotice {
                id: "pr-1".to_owned(),
                kind: ForgeNoticeKind::PullRequest,
                title: "Add health endpoint".to_owned(),
                project_name: "acme/api".to_owned(),
                project_color_index: 0,
                subtitle: "#42 · review requested".to_owned(),
                action_label: "Review PR".to_owned(),
                secondary_action: None,
                url: Some("https://example.invalid/pr/42".to_owned()),
                needs_you: true,
                machine_id: None,
                session_id: None,
                updated_ms: 500,
            },
            ForgeNotice {
                id: "iss-9".to_owned(),
                kind: ForgeNoticeKind::Issue,
                title: "Other repo issue".to_owned(),
                project_name: "infra/deploy".to_owned(),
                project_color_index: 1,
                subtitle: "#9".to_owned(),
                action_label: "Open".to_owned(),
                secondary_action: None,
                url: None,
                needs_you: false,
                machine_id: None,
                session_id: None,
                updated_ms: 400,
            },
        ];
        let matched_notices = filter_project_notices(&p1, &notices);
        assert_eq!(matched_notices.len(), 1);
        assert_eq!(matched_notices[0].id, "pr-1");

        let machines = vec![
            MachineSummary {
                id: "m1".to_owned(),
                name: "build-box".to_owned(),
                online: true,
                is_local: true,
                running_sessions: 1,
                free_disk_bytes: Some(54_000_000_000),
                total_disk_bytes: Some(512_000_000_000),
                platform: Some("linux".to_owned()),
                color_index: 0,
            },
            MachineSummary {
                id: "m2".to_owned(),
                name: "gpu-box".to_owned(),
                online: true,
                is_local: false,
                running_sessions: 1,
                free_disk_bytes: Some(1_200_000_000_000),
                total_disk_bytes: Some(2_000_000_000_000),
                platform: Some("linux".to_owned()),
                color_index: 1,
            },
        ];
        let matched_machines = filter_project_machines(&p1, &scoped, &machines);
        assert_eq!(matched_machines.len(), 2);
        assert_eq!(
            format_disk_space(Some(54_000_000_000), Some(512_000_000_000)).as_deref(),
            Some("54.0 GB free / 512.0 GB")
        );
        assert_eq!(
            format_disk_space(Some(1_200_000_000_000), Some(2_000_000_000_000)).as_deref(),
            Some("1.2 TB free / 2.0 TB")
        );
    }
}
