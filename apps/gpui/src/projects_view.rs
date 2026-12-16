//! Native GPUI Projects index and single-project workspace ported from Beep's
//! `screens/project/page-view.tsx`, `overview-view.tsx`, `sessions-view.tsx`, and `detailsections.tsx`.
//!
//! - When `selected_project` is `None`: renders the Projects index grouped by `Pinned` and
//!   org/group folders with deterministic 8-color project swatch squares, local paths,
//!   active/needs-you counts, machine count badges, and pin toggle controls.
//! - When `selected_project` is `Some(project)`: renders the single-project workspace header
//!   (colored square, name, group chip, Pin/Unpin toggle, Linear indigo `"+ New session"`),
//!   sub-tab bar (`Overview`, `Sessions ({n})`, `PRs & Issues ({n})`, `Machines ({n})`), and
//!   tab-specific cards/rows.

use std::collections::HashSet;
use std::rc::Rc;

use beep_app::{
    ForgeNotice, ForgeNoticeKind, MachineSummary, ProjectSummary, RowStatus, SessionRow,
    deterministic_color_index,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px, rgb,
};

use crate::painted_art;
use crate::status::render_status_indicator;
use crate::theme::{BeepPalette, RADIUS_LG, RADIUS_MD, RADIUS_SM, mono_font, sans_font};

/// Fixed height of the Projects top page header (`42px`).
pub const PROJECTS_HEADER_HEIGHT_PX: f32 = 42.0;

/// Fixed height of the single-project sub-tab strip (`38px`).
pub const PROJECT_TABS_HEIGHT_PX: f32 = 38.0;

/// Maximum width of the centered Projects column.
pub const PROJECTS_MAX_WIDTH_PX: f32 = 960.0;

/// Linear indigo primary action accent (`#5e6ad2`).
const INDIGO_ACCENT_HEX: u32 = 0x5E6AD2;
const INDIGO_HOVER_HEX: u32 = 0x6C77DF;
const BUTTON_FG_HEX: u32 = 0xFFFFFF;

/// Deterministic 8-slot swatch palette matching Beep's project and machine colors.
const SWATCH_HEX: [u32; 8] = [
    0x4CB782, 0xEB5757, 0xF2C94C, 0x5E6AD2, 0x56CCF2, 0xBB6BD9, 0xF2994A, 0x38B2AC,
];

/// Maps a `0..8` color slot index to its deterministic swatch [`Hsla`].
pub fn project_swatch_color(color_index: u8) -> Hsla {
    Hsla::from(rgb(SWATCH_HEX[(color_index as usize) % SWATCH_HEX.len()]))
}

/// Active sub-tab inside the single-project workspace screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ProjectTab {
    #[default]
    Overview,
    Sessions,
    PrsAndIssues,
    Machines,
}

impl ProjectTab {
    /// All single-project workspace tabs in display order.
    pub const ALL: [Self; 4] = [
        Self::Overview,
        Self::Sessions,
        Self::PrsAndIssues,
        Self::Machines,
    ];

    /// Base label for this tab without count suffix.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Sessions => "Sessions",
            Self::PrsAndIssues => "PRs & Issues",
            Self::Machines => "Machines",
        }
    }
}

/// Callback invoked when a project row is clicked (`project_id`).
pub type SelectProjectCallback = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Callback invoked when switching tabs in a single-project page.
pub type SelectProjectTabCallback = Rc<dyn Fn(ProjectTab, &mut Window, &mut App)>;

/// Callback invoked when toggling pin state on a `project_id`.
pub type ToggleProjectPinCallback = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Callback invoked when returning from a single project to all projects.
pub type ProjectsActionCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Callback invoked when opening a `(machine_id, session_id)` session inside a project.
pub type ProjectSessionCallback = Rc<dyn Fn(String, String, &mut Window, &mut App)>;

/// Callback invoked when starting a new session scoped to an optional `project_id`.
pub type ProjectNewSessionCallback = Rc<dyn Fn(Option<String>, &mut Window, &mut App)>;

/// Callback invoked when opening an external forge URL from `PRs & Issues`.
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

/// Props for rendering the standalone single-project header bar.
pub struct SingleProjectHeaderProps<'a> {
    pub project: &'a ProjectSummary,
    pub palette: &'a BeepPalette,
    pub on_back_to_projects: Option<ProjectsActionCallback>,
    pub on_toggle_pin: Option<ToggleProjectPinCallback>,
    pub on_new_session: Option<ProjectNewSessionCallback>,
}

/// Props for rendering the Projects index (`selected_project: None`) or a full single-project
/// workspace (`selected_project: Some(project)`).
pub struct ProjectsViewProps<'a> {
    pub projects: &'a [ProjectSummary],
    pub sessions: &'a [SessionRow],
    pub forge_notices: &'a [ForgeNotice],
    pub machines: &'a [MachineSummary],
    pub selected_project: Option<&'a ProjectSummary>,
    pub active_tab: ProjectTab,
    pub palette: &'a BeepPalette,
    pub on_select_project: SelectProjectCallback,
    pub on_select_tab: Option<SelectProjectTabCallback>,
    pub on_toggle_pin: Option<ToggleProjectPinCallback>,
    pub on_back_to_projects: Option<ProjectsActionCallback>,
    pub on_new_session: Option<ProjectNewSessionCallback>,
    pub on_open_session: Option<ProjectSessionCallback>,
    pub on_open_forge_url: Option<ProjectOpenUrlCallback>,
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

/// Derives a deterministic 1-2 character uppercase monogram from a project name.
pub fn project_monogram(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return "P".to_owned();
    }

    let base = trimmed
        .rsplit('/')
        .find(|seg| !seg.trim().is_empty())
        .unwrap_or(trimmed);

    let words: Vec<&str> = base
        .split(['-', '_', '.', ' '])
        .filter(|part| part.chars().any(char::is_alphanumeric))
        .collect();

    if words.len() >= 2 {
        let first = words[0].chars().find(|c| c.is_alphanumeric());
        let second = words[1].chars().find(|c| c.is_alphanumeric());
        if let (Some(a), Some(b)) = (first, second) {
            return format!("{}{}", a.to_ascii_uppercase(), b.to_ascii_uppercase());
        }
    }

    let alnum: String = base
        .chars()
        .filter(|c| c.is_alphanumeric())
        .take(2)
        .map(|c| c.to_ascii_uppercase())
        .collect();

    if alnum.is_empty() {
        "P".to_owned()
    } else {
        alnum
    }
}

/// Deterministic subtle tone step (`0..=2`) from a project name.
pub fn project_tone_step(name: &str) -> u8 {
    let mut hash: u32 = 2_166_136_261;
    for byte in name.trim().to_ascii_lowercase().bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(16_777_619);
    }
    (hash % 3) as u8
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

/// Renders a colored 8-slot project monogram square derived from `name`.
pub fn render_project_monogram(name: &str, palette: &BeepPalette) -> AnyElement {
    render_project_swatch(deterministic_color_index(name), name, palette)
}

/// Renders a colored 8-slot project swatch square using `color_index` and `name`'s monogram.
pub fn render_project_swatch(color_index: u8, name: &str, _palette: &BeepPalette) -> AnyElement {
    let monogram = project_monogram(name);
    let accent = project_swatch_color(color_index);

    div()
        .w(px(26.0))
        .h(px(26.0))
        .flex_shrink_0()
        .rounded(px(RADIUS_SM))
        .bg(accent.opacity(0.18))
        .border_1()
        .border_color(accent.opacity(0.45))
        .flex()
        .items_center()
        .justify_center()
        .font_family(sans_font())
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(10.5))
        .text_color(accent)
        .child(SharedString::from(monogram))
        .into_any_element()
}

/// Renders the rich single-project header with colored project square, `project.name`, group chip,
/// Pin/Unpin toggle button, and Linear indigo `"+ New session"` button (`#5e6ad2`).
pub fn render_single_project_header(props: SingleProjectHeaderProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let project = props.project;
    let indigo = Hsla::from(rgb(INDIGO_ACCENT_HEX));
    let indigo_hover = Hsla::from(rgb(INDIGO_HOVER_HEX));
    let btn_fg = Hsla::from(rgb(BUTTON_FG_HEX));

    let mut left = div().flex().items_center().gap(px(10.0)).min_w_0();

    if let Some(on_back) = props.on_back_to_projects {
        left = left.child(
            div()
                .id("project-header-back")
                .h(px(28.0))
                .px(px(8.0))
                .rounded(px(RADIUS_SM))
                .cursor_pointer()
                .hover(move |s| s.bg(palette.hover))
                .flex()
                .items_center()
                .font_family(sans_font())
                .text_size(px(12.5))
                .text_color(palette.muted)
                .on_click(move |_, window, cx| on_back(window, cx))
                .child("Projects"),
        );
        left = left.child(
            div()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(palette.dim)
                .child("/"),
        );
    }

    let mut title_line = div().flex().items_center().gap(px(8.0)).min_w_0().child(
        div()
            .truncate()
            .font_family(sans_font())
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(14.5))
            .text_color(palette.fg)
            .child(SharedString::from(project.name.clone())),
    );

    if let Some(group) = project
        .group
        .as_deref()
        .map(str::trim)
        .filter(|g| !g.is_empty())
    {
        title_line = title_line.child(
            div()
                .flex_shrink_0()
                .px(px(7.0))
                .py(px(1.0))
                .rounded(px(RADIUS_SM))
                .bg(palette.active_pill)
                .border_1()
                .border_color(palette.border)
                .font_family(sans_font())
                .text_size(px(11.0))
                .text_color(palette.muted)
                .child(SharedString::from(group.to_owned())),
        );
    }

    left = left
        .child(render_project_swatch(
            project.color_index,
            &project.name,
            &palette,
        ))
        .child(
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(1.0))
                .child(title_line)
                .children(project.local_path.as_ref().map(|path| {
                    div()
                        .truncate()
                        .font_family(mono_font())
                        .text_size(px(11.0))
                        .text_color(palette.dim)
                        .child(SharedString::from(path.display().to_string()))
                })),
        );

    let mut right = div().flex().items_center().gap(px(8.0)).flex_shrink_0();

    if let Some(activity) = format_project_activity(project) {
        right = right.child(
            div()
                .mr(px(4.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(render_status_indicator(
                    project_row_status(project),
                    &palette,
                ))
                .child(
                    div()
                        .font_family(mono_font())
                        .text_size(px(11.5))
                        .text_color(if project.needs_you_count > 0 {
                            palette.needs_you
                        } else {
                            palette.muted
                        })
                        .child(SharedString::from(activity)),
                ),
        );
    }

    if let Some(on_pin) = props.on_toggle_pin {
        let project_id = project.id.clone();
        let pinned = project.pinned;
        right = right.child(
            div()
                .id("single-project-pin-toggle")
                .h(px(30.0))
                .px(px(10.0))
                .rounded(px(RADIUS_SM))
                .bg(if pinned {
                    palette.active_pill
                } else {
                    palette.elevated
                })
                .border_1()
                .border_color(if pinned {
                    palette.border_strong
                } else {
                    palette.border
                })
                .cursor_pointer()
                .hover(move |s| {
                    s.bg(palette.active_pill)
                        .border_color(palette.border_strong)
                })
                .flex()
                .items_center()
                .font_family(sans_font())
                .text_size(px(12.0))
                .text_color(if pinned { palette.fg } else { palette.muted })
                .on_click(move |_, window, cx| on_pin(project_id.clone(), window, cx))
                .child(if pinned { "Unpin" } else { "Pin" }),
        );
    }

    if let Some(on_new) = props.on_new_session {
        let project_id = project.id.clone();
        right = right.child(
            div()
                .id("single-project-new-session")
                .h(px(30.0))
                .px(px(12.0))
                .rounded(px(RADIUS_SM))
                .bg(indigo)
                .cursor_pointer()
                .hover(move |s| s.bg(indigo_hover))
                .flex()
                .items_center()
                .font_family(sans_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(12.0))
                .text_color(btn_fg)
                .on_click(move |_, window, cx| on_new(Some(project_id.clone()), window, cx))
                .child("+ New session"),
        );
    }

    div()
        .relative()
        .overflow_hidden()
        .min_h(px(56.0))
        .flex_shrink_0()
        .w_full()
        .px(px(20.0))
        .py(px(8.0))
        .bg(palette.sheet)
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(painted_art::render_horizon_banner(
            &project.name,
            palette.dark,
        ))
        .child(left)
        .child(right)
        .into_any_element()
}

/// Renders the Projects index (`selected_project: None`) or the single-project workspace
/// (`selected_project: Some(project)`).
pub fn render_projects_view(props: ProjectsViewProps<'_>) -> AnyElement {
    let palette = *props.palette;

    if let Some(project) = props.selected_project {
        return render_single_project_screen(project, &props, &palette);
    }

    let header = render_overview_header(&palette, props.projects.len(), props.on_new_session);

    let body =
        if props.projects.is_empty() {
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
                    .px(px(24.0))
                    .py(px(20.0))
                    .rounded(px(RADIUS_LG))
                    .bg(palette.sheet.opacity(if palette.dark { 0.84 } else { 0.88 }))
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
                            .text_size(px(14.5))
                            .text_color(palette.fg)
                            .child("No projects yet"),
                    )
                    .child(
                        div()
                            .font_family(sans_font())
                            .text_size(px(12.5))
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
                .max_w(px(PROJECTS_MAX_WIDTH_PX))
                .mx_auto()
                .px(px(24.0))
                .py(px(22.0))
                .flex()
                .flex_col()
                .gap(px(26.0));

            if !sections.pinned.is_empty() {
                column = column.child(render_project_section(
                    "projects-pinned",
                    "Pinned",
                    &sections.pinned,
                    &palette,
                    Rc::clone(&props.on_select_project),
                    props.on_toggle_pin.clone(),
                ));
            }

            for (idx, folder) in sections.folders.iter().enumerate() {
                let prefix = format!("projects-folder-{idx}");
                column = column.child(render_project_section(
                    &prefix,
                    &folder.name,
                    &folder.projects,
                    &palette,
                    Rc::clone(&props.on_select_project),
                    props.on_toggle_pin.clone(),
                ));
            }

            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .id("projects-overview-scroll")
                .child(column)
                .into_any_element()
        };

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(palette.sheet)
        .flex()
        .flex_col()
        .child(header)
        .child(body)
        .into_any_element()
}

fn render_overview_header(
    palette: &BeepPalette,
    total_projects: usize,
    on_new_session: Option<ProjectNewSessionCallback>,
) -> AnyElement {
    let palette = *palette;
    let indigo = Hsla::from(rgb(INDIGO_ACCENT_HEX));
    let indigo_hover = Hsla::from(rgb(INDIGO_HOVER_HEX));
    let btn_fg = Hsla::from(rgb(BUTTON_FG_HEX));

    let mut title_row = div().flex().items_center().gap(px(8.0)).child(
        div()
            .font_family(sans_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(14.5))
            .text_color(palette.fg)
            .child("Projects"),
    );

    if total_projects > 0 {
        title_row = title_row.child(
            div()
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(RADIUS_SM))
                .bg(palette.active_pill)
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(SharedString::from(total_projects.to_string())),
        );
    }

    let mut bar = div()
        .h(px(PROJECTS_HEADER_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(20.0))
        .bg(palette.sheet)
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
                .h(px(28.0))
                .px(px(11.0))
                .rounded(px(RADIUS_SM))
                .bg(indigo)
                .cursor_pointer()
                .hover(move |s| s.bg(indigo_hover))
                .flex()
                .items_center()
                .font_family(sans_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(12.0))
                .text_color(btn_fg)
                .on_click(move |_, window, cx| on_new(None, window, cx))
                .child("+ New session"),
        );
    }

    bar.into_any_element()
}

fn render_project_section(
    prefix: &str,
    title: &str,
    projects: &[&ProjectSummary],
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
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(12.5))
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

    let mut list = div()
        .w_full()
        .border_t_1()
        .border_color(palette.border)
        .flex()
        .flex_col();

    for project in projects {
        list = list.child(render_project_row(
            prefix,
            project,
            palette,
            Rc::clone(&on_select),
            on_toggle_pin.clone(),
        ));
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(heading)
        .child(list)
        .into_any_element()
}

fn render_project_row(
    prefix: &str,
    project: &ProjectSummary,
    palette: &BeepPalette,
    on_select: SelectProjectCallback,
    on_toggle_pin: Option<ToggleProjectPinCallback>,
) -> AnyElement {
    let palette = *palette;
    let project_id = project.id.clone();
    let row_id = ElementId::Name(SharedString::from(format!("{prefix}-row-{}", project.id)));
    let status = project_row_status(project);

    let mut title_line = div().flex().items_center().gap(px(8.0)).min_w_0().child(
        div()
            .truncate()
            .font_family(sans_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(14.0))
            .text_color(palette.fg)
            .child(SharedString::from(project.name.clone())),
    );

    if let Some(group) = project
        .group
        .as_deref()
        .map(str::trim)
        .filter(|g| !g.is_empty())
    {
        title_line = title_line.child(
            div()
                .flex_shrink_0()
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(palette.active_pill)
                .font_family(sans_font())
                .text_size(px(11.0))
                .text_color(palette.muted)
                .child(SharedString::from(group.to_owned())),
        );
    }

    let mut center = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(title_line);

    if let Some(path) = &project.local_path {
        center = center.child(
            div()
                .w_full()
                .truncate()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(SharedString::from(path.display().to_string())),
        );
    }

    let mut trailing = div().flex().items_center().gap(px(8.0)).flex_shrink_0();

    if let Some(activity) = format_project_activity(project) {
        trailing = trailing.child(
            div()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(if project.needs_you_count > 0 {
                    palette.needs_you
                } else {
                    palette.ok
                })
                .child(SharedString::from(activity)),
        );
    }

    if project.machine_count > 0 {
        let machine_label = if project.machine_count == 1 {
            "1 machine".to_owned()
        } else {
            format!("{} machines", project.machine_count)
        };
        trailing = trailing.child(
            div()
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(RADIUS_SM))
                .bg(palette.elevated)
                .border_1()
                .border_color(palette.border)
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.muted)
                .child(SharedString::from(machine_label)),
        );
    }

    if let Some(pin_cb) = on_toggle_pin {
        let pin_id = ElementId::Name(SharedString::from(format!("{prefix}-pin-{}", project.id)));
        let pid = project.id.clone();
        let pinned = project.pinned;
        trailing = trailing.child(
            div()
                .id(pin_id)
                .h(px(24.0))
                .px(px(8.0))
                .rounded(px(4.0))
                .bg(if pinned {
                    palette.active_pill
                } else {
                    palette.elevated
                })
                .border_1()
                .border_color(if pinned {
                    palette.border_strong
                } else {
                    palette.border
                })
                .cursor_pointer()
                .hover(move |s| {
                    s.bg(palette.active_pill)
                        .border_color(palette.border_strong)
                })
                .flex()
                .items_center()
                .font_family(sans_font())
                .text_size(px(11.0))
                .text_color(if pinned { palette.fg } else { palette.muted })
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    pin_cb(pid.clone(), window, cx);
                })
                .child(if pinned { "Pinned" } else { "Pin" }),
        );
    }

    div()
        .id(row_id)
        .w_full()
        .px(px(8.0))
        .py(px(11.0))
        .border_b_1()
        .border_color(palette.border)
        .cursor_pointer()
        .hover(move |s| s.bg(palette.hover))
        .flex()
        .items_center()
        .gap(px(10.0))
        .on_click(move |_, window, cx| on_select(project_id.clone(), window, cx))
        .child(render_status_indicator(status, &palette))
        .child(render_project_swatch(
            project.color_index,
            &project.name,
            &palette,
        ))
        .child(center)
        .child(trailing)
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
    let project_notices = filter_project_notices(project, props.forge_notices);
    let project_machines = filter_project_machines(project, &project_sessions, props.machines);

    let tab_bar = render_project_tab_bar(
        props.active_tab,
        project_sessions.len(),
        project_notices.len(),
        project_machines.len(),
        &palette,
        props.on_select_tab.clone(),
    );

    let body = match props.active_tab {
        ProjectTab::Overview => render_project_sessions_body(
            project,
            &project_sessions,
            Some((&project_notices, &project_machines)),
            &palette,
            props.on_new_session.clone(),
            props.on_open_session.clone(),
            props.on_select_tab.clone(),
        ),
        ProjectTab::Sessions => render_project_sessions_body(
            project,
            &project_sessions,
            None,
            &palette,
            props.on_new_session.clone(),
            props.on_open_session.clone(),
            props.on_select_tab.clone(),
        ),
        ProjectTab::PrsAndIssues => render_project_notices_body(
            &project_notices,
            &palette,
            props.on_open_session.clone(),
            props.on_open_forge_url.clone(),
        ),
        ProjectTab::Machines => render_project_machines_body(project, &project_machines, &palette),
    };

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(palette.sheet)
        .flex()
        .flex_col()
        .child(header)
        .child(tab_bar)
        .child(body)
        .into_any_element()
}

fn render_project_tab_bar(
    active_tab: ProjectTab,
    sessions_count: usize,
    notices_count: usize,
    machines_count: usize,
    palette: &BeepPalette,
    on_select_tab: Option<SelectProjectTabCallback>,
) -> AnyElement {
    let palette = *palette;
    let indigo = Hsla::from(rgb(INDIGO_ACCENT_HEX));

    let tabs: [(ProjectTab, Option<usize>, &'static str); 4] = [
        (ProjectTab::Overview, None, "project-tab-overview"),
        (
            ProjectTab::Sessions,
            Some(sessions_count),
            "project-tab-sessions",
        ),
        (
            ProjectTab::PrsAndIssues,
            Some(notices_count),
            "project-tab-prs",
        ),
        (
            ProjectTab::Machines,
            Some(machines_count),
            "project-tab-machines",
        ),
    ];

    let mut strip = div().flex().items_center().gap(px(18.0)).h_full();

    for (tab, count, id) in tabs {
        let is_active = tab == active_tab;
        let select_cb = on_select_tab.clone();
        let text = match count {
            Some(n) => format!("{} ({n})", tab.label()),
            None => tab.label().to_owned(),
        };

        let item = div()
            .id(id)
            .h_full()
            .px(px(2.0))
            .cursor_pointer()
            .hover(move |s| s.bg(palette.hover))
            .flex()
            .flex_col()
            .justify_between()
            .on_click(move |_, window, cx| {
                if let Some(ref cb) = select_cb {
                    cb(tab, window, cx);
                }
            })
            .child(div().h(px(2.0)).w_full())
            .child(
                div()
                    .font_family(sans_font())
                    .font_weight(if is_active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_size(px(12.5))
                    .text_color(if is_active { palette.fg } else { palette.muted })
                    .child(SharedString::from(text)),
            )
            .child(div().h(px(2.0)).w_full().bg(if is_active {
                indigo
            } else {
                palette.sheet.opacity(0.0)
            }));

        strip = strip.child(item);
    }

    div()
        .h(px(PROJECT_TABS_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(20.0))
        .bg(palette.sheet)
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .child(strip)
        .into_any_element()
}

fn render_project_sessions_body(
    project: &ProjectSummary,
    project_sessions: &[&SessionRow],
    overview_extras: Option<(&[&ForgeNotice], &[&MachineSummary])>,
    palette: &BeepPalette,
    on_new_session: Option<ProjectNewSessionCallback>,
    on_open_session: Option<ProjectSessionCallback>,
    on_select_tab: Option<SelectProjectTabCallback>,
) -> AnyElement {
    let palette = *palette;
    let indigo = Hsla::from(rgb(INDIGO_ACCENT_HEX));
    let indigo_hover = Hsla::from(rgb(INDIGO_HOVER_HEX));
    let btn_fg = Hsla::from(rgb(BUTTON_FG_HEX));

    if project_sessions.is_empty() {
        let mut card = div()
            .px(px(24.0))
            .py(px(20.0))
            .rounded(px(RADIUS_LG))
            .bg(palette
                .sheet
                .opacity(if palette.dark { 0.84 } else { 0.88 }))
            .border_1()
            .border_color(palette.border)
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .font_family(sans_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(14.5))
                    .text_color(palette.fg)
                    .child("No sessions in this project"),
            )
            .child(
                div()
                    .font_family(sans_font())
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .child("Start a coding agent session scoped to this repository."),
            );

        if let Some(on_new) = on_new_session {
            let pid = project.id.clone();
            card = card.child(
                div()
                    .id("project-empty-new-session")
                    .mt(px(4.0))
                    .h(px(32.0))
                    .px(px(14.0))
                    .rounded(px(RADIUS_MD))
                    .bg(indigo)
                    .cursor_pointer()
                    .hover(move |s| s.bg(indigo_hover))
                    .flex()
                    .items_center()
                    .font_family(sans_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(12.5))
                    .text_color(btn_fg)
                    .on_click(move |_, window, cx| on_new(Some(pid.clone()), window, cx))
                    .child("+ New session"),
            );
        }

        return div()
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
            .child(card)
            .into_any_element();
    }

    let buckets = partition_project_sessions(project_sessions);
    let mut column = div()
        .w_full()
        .max_w(px(PROJECTS_MAX_WIDTH_PX))
        .mx_auto()
        .px(px(24.0))
        .py(px(22.0))
        .flex()
        .flex_col()
        .gap(px(24.0));

    if let Some((notices, machines)) = overview_extras
        && (!notices.is_empty() || !machines.is_empty())
    {
        column = column.child(render_overview_summary_strip(
            notices.len(),
            machines.len(),
            &palette,
            on_select_tab,
        ));
    }

    if !buckets.needs_you.is_empty() {
        let mut cards = div().w_full().flex().flex_col().gap(px(8.0));
        for row in &buckets.needs_you {
            cards = cards.child(render_active_session_card(
                row,
                true,
                &palette,
                on_open_session.clone(),
            ));
        }
        column = column.child(render_bucket_section(
            "Needs you",
            buckets.needs_you.len(),
            cards.into_any_element(),
            &palette,
        ));
    }

    if !buckets.running.is_empty() {
        let mut cards = div().w_full().flex().flex_col().gap(px(8.0));
        for row in &buckets.running {
            cards = cards.child(render_active_session_card(
                row,
                false,
                &palette,
                on_open_session.clone(),
            ));
        }
        column = column.child(render_bucket_section(
            "Running",
            buckets.running.len(),
            cards.into_any_element(),
            &palette,
        ));
    }

    if !buckets.idle.is_empty() {
        let mut list = div()
            .w_full()
            .border_t_1()
            .border_color(palette.border)
            .flex()
            .flex_col();
        for row in &buckets.idle {
            list = list.child(render_idle_session_row(
                row,
                &palette,
                on_open_session.clone(),
            ));
        }
        column = column.child(render_bucket_section(
            "Idle",
            buckets.idle.len(),
            list.into_any_element(),
            &palette,
        ));
    }

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .id("single-project-scroll")
        .child(column)
        .into_any_element()
}

fn render_overview_summary_strip(
    notices_count: usize,
    machines_count: usize,
    palette: &BeepPalette,
    on_select_tab: Option<SelectProjectTabCallback>,
) -> AnyElement {
    let palette = *palette;
    let prs_cb = on_select_tab.clone();
    let machines_cb = on_select_tab;

    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(
            div()
                .id("overview-jump-prs")
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(RADIUS_MD))
                .bg(palette.elevated)
                .border_1()
                .border_color(palette.border)
                .cursor_pointer()
                .hover(move |s| s.bg(palette.hover).border_color(palette.border_strong))
                .flex()
                .items_center()
                .gap(px(8.0))
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = prs_cb {
                        cb(ProjectTab::PrsAndIssues, window, cx);
                    }
                })
                .child(
                    div()
                        .font_family(sans_font())
                        .text_size(px(12.0))
                        .text_color(palette.muted)
                        .child("PRs & Issues"),
                )
                .child(
                    div()
                        .font_family(mono_font())
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(12.0))
                        .text_color(palette.fg)
                        .child(SharedString::from(notices_count.to_string())),
                ),
        )
        .child(
            div()
                .id("overview-jump-machines")
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(RADIUS_MD))
                .bg(palette.elevated)
                .border_1()
                .border_color(palette.border)
                .cursor_pointer()
                .hover(move |s| s.bg(palette.hover).border_color(palette.border_strong))
                .flex()
                .items_center()
                .gap(px(8.0))
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = machines_cb {
                        cb(ProjectTab::Machines, window, cx);
                    }
                })
                .child(
                    div()
                        .font_family(sans_font())
                        .text_size(px(12.0))
                        .text_color(palette.muted)
                        .child("Machines"),
                )
                .child(
                    div()
                        .font_family(mono_font())
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(12.0))
                        .text_color(palette.fg)
                        .child(SharedString::from(machines_count.to_string())),
                ),
        )
        .into_any_element()
}

fn render_bucket_section(
    title: &str,
    count: usize,
    content: AnyElement,
    palette: &BeepPalette,
) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .font_family(sans_font())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(13.0))
                        .text_color(palette.fg)
                        .child(SharedString::from(title.to_owned())),
                )
                .child(
                    div()
                        .font_family(mono_font())
                        .text_size(px(11.5))
                        .text_color(palette.muted)
                        .child(SharedString::from(count.to_string())),
                ),
        )
        .child(content)
        .into_any_element()
}

fn render_active_session_card(
    row: &SessionRow,
    attention: bool,
    palette: &BeepPalette,
    on_open_session: Option<ProjectSessionCallback>,
) -> AnyElement {
    let palette = *palette;
    let card_id = ElementId::Name(SharedString::from(format!(
        "proj-card-{}-{}",
        row.machine_id, row.id
    )));
    let m_id = row.machine_id.clone();
    let s_id = row.id.clone();

    let mut meta_row = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .min_w_0()
        .child(
            div()
                .flex_shrink_0()
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(palette.active_pill)
                .border_1()
                .border_color(palette.border)
                .font_family(mono_font())
                .text_size(px(10.5))
                .text_color(palette.fg)
                .child(SharedString::from(row.agent.clone())),
        )
        .child(
            div()
                .flex_shrink_0()
                .font_family(sans_font())
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(SharedString::from(row.machine_name.clone())),
        );

    if let Some(branch) = row
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty())
    {
        meta_row = meta_row.child(
            div()
                .truncate()
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child(SharedString::from(format!("git:{branch}"))),
        );
    }

    let command_or_doing = row
        .last_command
        .as_deref()
        .filter(|c| !c.trim().is_empty())
        .or_else(|| row.doing.as_deref().filter(|d| !d.trim().is_empty()))
        .or_else(|| {
            row.last_message_preview
                .as_deref()
                .filter(|m| !m.trim().is_empty())
        });

    let mut card = div()
        .id(card_id)
        .w_full()
        .px(px(14.0))
        .py(px(12.0))
        .rounded(px(RADIUS_LG))
        .bg(palette.elevated)
        .border_1()
        .border_color(if attention {
            palette.needs_you.opacity(0.55)
        } else {
            palette.border
        })
        .cursor_pointer()
        .hover(move |s| s.bg(palette.hover).border_color(palette.border_strong))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .on_click(move |_, window, cx| {
            if let Some(ref cb) = on_open_session {
                cb(m_id.clone(), s_id.clone(), window, cx);
            }
        })
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(render_status_indicator(row.status, &palette))
                        .child(
                            div()
                                .truncate()
                                .font_family(sans_font())
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(14.0))
                                .text_color(palette.fg)
                                .child(SharedString::from(row.title.clone())),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(mono_font())
                        .text_size(px(11.5))
                        .text_color(palette.dim)
                        .child(SharedString::from(row.updated_label.clone())),
                ),
        )
        .child(meta_row);

    if let Some(detail) = command_or_doing {
        card = card.child(
            div()
                .w_full()
                .truncate()
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(RADIUS_SM))
                .bg(palette.frame)
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(if attention {
                    palette.needs_you
                } else {
                    palette.muted
                })
                .child(SharedString::from(detail.to_owned())),
        );
    }

    card.into_any_element()
}

fn render_idle_session_row(
    row: &SessionRow,
    palette: &BeepPalette,
    on_open_session: Option<ProjectSessionCallback>,
) -> AnyElement {
    let palette = *palette;
    let row_id = ElementId::Name(SharedString::from(format!(
        "proj-idle-{}-{}",
        row.machine_id, row.id
    )));
    let m_id = row.machine_id.clone();
    let s_id = row.id.clone();

    div()
        .id(row_id)
        .w_full()
        .px(px(8.0))
        .py(px(10.0))
        .border_b_1()
        .border_color(palette.border)
        .cursor_pointer()
        .hover(move |s| s.bg(palette.hover))
        .flex()
        .items_center()
        .gap(px(10.0))
        .on_click(move |_, window, cx| {
            if let Some(ref cb) = on_open_session {
                cb(m_id.clone(), s_id.clone(), window, cx);
            }
        })
        .child(render_status_indicator(row.status, &palette))
        .child(
            div()
                .flex_shrink_0()
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(palette.active_pill)
                .font_family(mono_font())
                .text_size(px(10.5))
                .text_color(palette.muted)
                .child(SharedString::from(row.agent.clone())),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(sans_font())
                .text_size(px(13.5))
                .text_color(palette.fg)
                .child(SharedString::from(row.title.clone())),
        )
        .child(
            div()
                .flex_shrink_0()
                .font_family(sans_font())
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(SharedString::from(row.machine_name.clone())),
        )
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

fn render_project_notices_body(
    notices: &[&ForgeNotice],
    palette: &BeepPalette,
    on_open_session: Option<ProjectSessionCallback>,
    on_open_forge_url: Option<ProjectOpenUrlCallback>,
) -> AnyElement {
    let palette = *palette;

    if notices.is_empty() {
        return div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .p(px(28.0))
            .child(
                div()
                    .font_family(sans_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(14.5))
                    .text_color(palette.fg)
                    .child("No pull requests or issues"),
            )
            .child(
                div()
                    .font_family(sans_font())
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .child("Open PRs, review requests, and agent approvals appear here."),
            )
            .into_any_element();
    }

    let mut list = div()
        .w_full()
        .border_t_1()
        .border_color(palette.border)
        .flex()
        .flex_col();

    for notice in notices {
        let row_id = ElementId::Name(SharedString::from(format!("proj-notice-{}", notice.id)));
        let kind_label = match notice.kind {
            ForgeNoticeKind::PullRequest => "PR",
            ForgeNoticeKind::Issue => "Issue",
            ForgeNoticeKind::Approval => "Approval",
        };
        let dot_color = if notice.needs_you {
            palette.needs_you
        } else {
            palette.ok
        };

        let session_pair = match (&notice.machine_id, &notice.session_id) {
            (Some(m), Some(s)) if !m.is_empty() && !s.is_empty() => Some((m.clone(), s.clone())),
            _ => None,
        };
        let url_target = notice.url.clone().filter(|u| !u.is_empty());
        let open_session_cb = on_open_session.clone();
        let open_url_cb = on_open_forge_url.clone();
        let clickable = (session_pair.is_some() && open_session_cb.is_some())
            || (url_target.is_some() && open_url_cb.is_some());

        let mut row = div()
            .id(row_id)
            .w_full()
            .px(px(10.0))
            .py(px(12.0))
            .border_b_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .w(px(7.0))
                    .h(px(7.0))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(dot_color),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .bg(palette.active_pill)
                    .border_1()
                    .border_color(palette.border)
                    .font_family(mono_font())
                    .text_size(px(10.5))
                    .text_color(palette.fg)
                    .child(kind_label),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .truncate()
                            .font_family(sans_font())
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(13.5))
                            .text_color(palette.fg)
                            .child(SharedString::from(notice.title.clone())),
                    )
                    .child(
                        div()
                            .truncate()
                            .font_family(sans_font())
                            .text_size(px(12.0))
                            .text_color(palette.muted)
                            .child(SharedString::from(notice.subtitle.clone())),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(RADIUS_SM))
                    .bg(palette.elevated)
                    .border_1()
                    .border_color(palette.border)
                    .font_family(sans_font())
                    .text_size(px(11.5))
                    .text_color(palette.fg)
                    .child(SharedString::from(notice.action_label.clone())),
            );

        if clickable {
            row = row
                .cursor_pointer()
                .hover(move |s| s.bg(palette.hover))
                .on_click(move |_, window, cx| {
                    if let (Some((m, s)), Some(cb)) = (&session_pair, &open_session_cb) {
                        cb(m.clone(), s.clone(), window, cx);
                    } else if let (Some(url), Some(cb)) = (&url_target, &open_url_cb) {
                        cb(url.clone(), window, cx);
                    }
                });
        }

        list = list.child(row);
    }

    let column = div()
        .w_full()
        .max_w(px(PROJECTS_MAX_WIDTH_PX))
        .mx_auto()
        .px(px(24.0))
        .py(px(22.0))
        .child(render_bucket_section(
            "PRs & Issues",
            notices.len(),
            list.into_any_element(),
            &palette,
        ));

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .id("project-notices-scroll")
        .child(column)
        .into_any_element()
}

fn render_project_machines_body(
    project: &ProjectSummary,
    machines: &[&MachineSummary],
    palette: &BeepPalette,
) -> AnyElement {
    let palette = *palette;

    if machines.is_empty() {
        return div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(28.0))
            .child(
                div()
                    .font_family(sans_font())
                    .text_size(px(13.5))
                    .text_color(palette.muted)
                    .child("No paired machines currently host this project."),
            )
            .into_any_element();
    }

    let mut list = div()
        .w_full()
        .border_t_1()
        .border_color(palette.border)
        .flex()
        .flex_col();

    for machine in machines {
        let swatch = project_swatch_color(machine.color_index);
        let status_dot = if machine.online {
            palette.ok
        } else {
            palette.dim.opacity(0.6)
        };
        let status_text = if machine.online { "Online" } else { "Offline" };
        let disk_text = format_disk_space(machine.free_disk_bytes, machine.total_disk_bytes)
            .unwrap_or_else(|| "Disk capacity unavailable".to_owned());

        let mut name_row = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .min_w_0()
            .child(
                div()
                    .w(px(8.0))
                    .h(px(8.0))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(swatch),
            )
            .child(
                div()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(14.0))
                    .text_color(palette.fg)
                    .child(SharedString::from(machine.name.clone())),
            );

        if machine.is_local {
            name_row = name_row.child(
                div()
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .bg(palette.active_pill)
                    .font_family(sans_font())
                    .text_size(px(10.5))
                    .text_color(palette.muted)
                    .child("This computer"),
            );
        }

        if let Some(platform) = machine.platform.as_deref().filter(|p| !p.is_empty()) {
            name_row = name_row.child(
                div()
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child(SharedString::from(platform.to_owned())),
            );
        }

        let mut left_col = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(name_row);

        if machine.is_local
            && let Some(path) = &project.local_path
        {
            left_col = left_col.child(
                div()
                    .truncate()
                    .font_family(mono_font())
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .child(SharedString::from(path.display().to_string())),
            );
        }

        let right_col = div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(3.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(div().w(px(6.5)).h(px(6.5)).rounded_full().bg(status_dot))
                    .child(
                        div()
                            .font_family(sans_font())
                            .text_size(px(12.0))
                            .text_color(if machine.online {
                                palette.fg
                            } else {
                                palette.muted
                            })
                            .child(status_text),
                    ),
            )
            .child(
                div()
                    .font_family(mono_font())
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .child(SharedString::from(disk_text)),
            );

        list = list.child(
            div()
                .w_full()
                .px(px(10.0))
                .py(px(12.0))
                .border_b_1()
                .border_color(palette.border)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(16.0))
                .child(left_col)
                .child(right_col),
        );
    }

    let column = div()
        .w_full()
        .max_w(px(PROJECTS_MAX_WIDTH_PX))
        .mx_auto()
        .px(px(24.0))
        .py(px(22.0))
        .child(render_bucket_section(
            "Machines",
            machines.len(),
            list.into_any_element(),
            &palette,
        ));

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .id("project-machines-scroll")
        .child(column)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        ProjectTab, filter_project_machines, filter_project_notices, filter_project_sessions,
        format_disk_space, format_project_activity, group_projects, group_projects_by_folder,
        partition_project_sessions, project_monogram, project_row_status, project_tone_step,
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
            parent_id: None,
            title: format!("Session {id}"),
            agent: "claude".to_owned(),
            model: None,
            status,
            doing: Some("cargo test".to_owned()),
            updated_label: "2m".to_owned(),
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
    fn derives_deterministic_project_monograms() {
        assert_eq!(project_monogram("acme/core-api"), "CA");
        assert_eq!(project_monogram("acme/widget"), "WI");
        assert_eq!(project_monogram("native_gpui"), "NG");
        assert_eq!(project_monogram("x"), "X");
        assert_eq!(project_monogram("   "), "P");
        assert_eq!(
            project_tone_step("acme/widget"),
            project_tone_step("ACME/WIDGET")
        );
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
        assert_eq!(ProjectTab::PrsAndIssues.label(), "PRs & Issues");

        let sessions = vec![
            sample_session("s1", "p1", "m1", RowStatus::NeedsYou, false),
            sample_session("s2", "p1", "m2", RowStatus::Working, true),
            sample_session("s3", "p1", "m1", RowStatus::Idle, false),
            sample_session("s4", "p3", "m1", RowStatus::Working, true),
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
