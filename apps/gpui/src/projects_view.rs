//! Calm Projects A overview and single-project scoped header.
//!
//! Renders `Active` projects (with non-zero running and needs-you counts) above
//! `All projects`, using a deterministic achromatic monogram badge derived from
//! each project's name and monospace local paths.

use std::rc::Rc;

use beep_app::{ProjectSummary, RowStatus, SessionRow};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, ElementId, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};

use crate::status::render_status_indicator;
use crate::theme::{BeepPalette, RADIUS_MD, RADIUS_SM, mono_font, sans_font};

/// Fixed height of the Projects top page header.
pub const PROJECTS_HEADER_HEIGHT_PX: f32 = 40.0;

/// Maximum width of the centered Projects column.
pub const PROJECTS_MAX_WIDTH_PX: f32 = 920.0;

/// Callback invoked when a project row is clicked (`project_id`).
pub type SelectProjectCallback = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Callback invoked when returning from a single project to all projects, or starting a session.
pub type ProjectsActionCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Callback invoked when opening a session inside the single-project view.
pub type ProjectSessionCallback = Rc<dyn Fn(String, String, &mut Window, &mut App)>;

/// Callback invoked when starting a new session scoped to an optional `project_id`.
pub type ProjectNewSessionCallback = Rc<dyn Fn(Option<String>, &mut Window, &mut App)>;

/// Grouped project slices for the Projects A overview.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjectOverviewGroups<'a> {
    pub active: Vec<&'a ProjectSummary>,
    pub all: Vec<&'a ProjectSummary>,
}

/// Props for rendering the standalone single-project header bar.
pub struct SingleProjectHeaderProps<'a> {
    pub project: &'a ProjectSummary,
    pub palette: &'a BeepPalette,
    pub on_back_to_projects: Option<ProjectsActionCallback>,
    pub on_new_session: Option<ProjectNewSessionCallback>,
}

/// Props for rendering the Projects A overview (or a single selected project when `selected_project` is `Some`).
pub struct ProjectsViewProps<'a> {
    pub projects: &'a [ProjectSummary],
    pub sessions: &'a [SessionRow],
    pub selected_project: Option<&'a ProjectSummary>,
    pub palette: &'a BeepPalette,
    pub on_select_project: SelectProjectCallback,
    pub on_back_to_projects: Option<ProjectsActionCallback>,
    pub on_new_session: Option<ProjectNewSessionCallback>,
    pub on_open_session: Option<ProjectSessionCallback>,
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

/// Deterministic subtle achromatic tone step (`0..=2`) from a project name (zero chroma).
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
///
/// Note: `AppController` counts `Working | NeedsYou` in `active_count` and `NeedsYou` in
/// `needs_you_count`, so pure running sessions are `active_count.saturating_sub(needs_you_count)`.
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

/// Renders the deterministic subtle achromatic monogram tile for `name`.
pub fn render_project_monogram(name: &str, palette: &BeepPalette) -> AnyElement {
    let monogram = project_monogram(name);
    let bg = match project_tone_step(name) {
        0 => palette.elevated,
        1 => palette.active_pill.opacity(0.75),
        _ => palette.active_pill,
    };

    div()
        .w(px(28.0))
        .h(px(28.0))
        .flex_shrink_0()
        .rounded(px(RADIUS_SM))
        .bg(bg)
        .border_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .justify_center()
        .font_family(sans_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(11.0))
        .text_color(palette.muted)
        .child(SharedString::from(monogram))
        .into_any_element()
}

/// Renders the Calm single-project scoped header with monogram, name, local path in mono,
/// non-zero activity summary, and optional back / new-session controls.
pub fn render_single_project_header(props: SingleProjectHeaderProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let project = props.project;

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

    left = left
        .child(render_project_monogram(&project.name, &palette))
        .child(
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .truncate()
                        .font_family(sans_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(14.5))
                        .text_color(palette.fg)
                        .child(SharedString::from(project.name.clone())),
                )
                .children(project.local_path.as_ref().map(|path| {
                    div()
                        .truncate()
                        .font_family(mono_font())
                        .text_size(px(11.5))
                        .text_color(palette.dim)
                        .child(SharedString::from(path.display().to_string()))
                })),
        );

    let mut right = div().flex().items_center().gap(px(12.0)).flex_shrink_0();

    if let Some(activity) = format_project_activity(project) {
        right = right.child(
            div()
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

    if let Some(on_new) = props.on_new_session {
        let project_id = project.id.clone();
        right = right.child(
            div()
                .id("single-project-new-session")
                .h(px(32.0))
                .px(px(12.0))
                .rounded(px(RADIUS_MD))
                .bg(palette.fg)
                .cursor_pointer()
                .hover(move |s| s.bg(palette.fg.opacity(0.9)))
                .flex()
                .items_center()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.5))
                .text_color(palette.frame)
                .on_click(move |_, window, cx| on_new(Some(project_id.clone()), window, cx))
                .child("+ New session"),
        );
    }

    div()
        .min_h(px(52.0))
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
        .child(left)
        .child(right)
        .into_any_element()
}

/// Renders the Projects A overview screen, or a single project's scoped session list when
/// `props.selected_project` is `Some`.
pub fn render_projects_view(props: ProjectsViewProps<'_>) -> AnyElement {
    let palette = *props.palette;

    if let Some(project) = props.selected_project {
        return render_single_project_screen(
            project,
            props.sessions,
            &palette,
            props.on_back_to_projects,
            props.on_new_session,
            props.on_open_session,
        );
    }

    let header = render_overview_header(&palette, props.projects.len(), props.on_new_session);

    let body = if props.projects.is_empty() {
        div()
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
                    .child("No projects shared in this mesh yet."),
            )
            .into_any_element()
    } else {
        let groups = group_projects(props.projects);
        let mut column = div()
            .w_full()
            .max_w(px(PROJECTS_MAX_WIDTH_PX))
            .mx_auto()
            .px(px(24.0))
            .py(px(22.0))
            .flex()
            .flex_col()
            .gap(px(28.0));

        if !groups.active.is_empty() {
            column = column.child(render_project_section(
                "projects-active",
                "Active",
                &groups.active,
                &palette,
                Rc::clone(&props.on_select_project),
            ));
        }

        column = column.child(render_project_section(
            "projects-all",
            "All projects",
            &groups.all,
            &palette,
            Rc::clone(&props.on_select_project),
        ));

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

    let mut title_row = div().flex().items_center().gap(px(8.0)).child(
        div()
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(14.5))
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
                .h(px(32.0))
                .px(px(12.0))
                .rounded(px(RADIUS_MD))
                .bg(palette.elevated)
                .border_1()
                .border_color(palette.border)
                .cursor_pointer()
                .hover(move |s| s.bg(palette.active_pill))
                .flex()
                .items_center()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.5))
                .text_color(palette.fg)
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
) -> AnyElement {
    let heading = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(13.5))
                .text_color(palette.fg)
                .child(SharedString::from(title.to_owned())),
        )
        .child(
            div()
                .font_family(mono_font())
                .text_size(px(12.0))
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
        ));
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(heading)
        .child(list)
        .into_any_element()
}

fn render_project_row(
    prefix: &str,
    project: &ProjectSummary,
    palette: &BeepPalette,
    on_select: SelectProjectCallback,
) -> AnyElement {
    let palette = *palette;
    let project_id = project.id.clone();
    let row_id = ElementId::Name(SharedString::from(format!("{prefix}-row-{}", project.id)));
    let status = project_row_status(project);

    let mut title_line = div().flex().items_center().gap(px(8.0)).min_w_0().child(
        div()
            .truncate()
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(14.5))
            .text_color(palette.fg)
            .child(SharedString::from(project.name.clone())),
    );

    if let Some(group) = project.group.as_deref().filter(|g| !g.trim().is_empty()) {
        title_line = title_line.child(
            div()
                .flex_shrink_0()
                .font_family(sans_font())
                .text_size(px(12.0))
                .text_color(palette.dim)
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
                .text_size(px(12.0))
                .text_color(palette.muted)
                .child(SharedString::from(path.display().to_string())),
        );
    }

    let mut row = div()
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
        .child(render_project_monogram(&project.name, &palette))
        .child(center);

    if let Some(activity) = format_project_activity(project) {
        row = row.child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(12.0))
                .text_color(if project.needs_you_count > 0 {
                    palette.needs_you
                } else {
                    palette.muted
                })
                .child(SharedString::from(activity)),
        );
    }

    row.into_any_element()
}

fn render_single_project_screen(
    project: &ProjectSummary,
    sessions: &[SessionRow],
    palette: &BeepPalette,
    on_back: Option<ProjectsActionCallback>,
    on_new_session: Option<ProjectNewSessionCallback>,
    on_open_session: Option<ProjectSessionCallback>,
) -> AnyElement {
    let palette = *palette;
    let header = render_single_project_header(SingleProjectHeaderProps {
        project,
        palette: &palette,
        on_back_to_projects: on_back,
        on_new_session: on_new_session.clone(),
    });

    let project_sessions: Vec<&SessionRow> = sessions
        .iter()
        .filter(|s| s.project_id.as_deref() == Some(project.id.as_str()))
        .collect();

    let body = if project_sessions.is_empty() {
        let mut empty = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .p(px(28.0))
            .child(
                div()
                    .font_family(sans_font())
                    .text_size(px(14.5))
                    .text_color(palette.fg)
                    .child("No sessions in this project"),
            );

        if let Some(on_new) = on_new_session {
            let pid = project.id.clone();
            empty = empty.child(
                div()
                    .id("project-empty-new-session")
                    .mt(px(4.0))
                    .h(px(32.0))
                    .px(px(14.0))
                    .rounded(px(RADIUS_MD))
                    .bg(palette.fg)
                    .cursor_pointer()
                    .hover(move |s| s.bg(palette.fg.opacity(0.9)))
                    .flex()
                    .items_center()
                    .font_family(sans_font())
                    .text_size(px(12.5))
                    .text_color(palette.frame)
                    .on_click(move |_, window, cx| on_new(Some(pid.clone()), window, cx))
                    .child("+ New session"),
            );
        }

        empty.into_any_element()
    } else {
        let mut list = div()
            .w_full()
            .border_t_1()
            .border_color(palette.border)
            .flex()
            .flex_col();

        for row in &project_sessions {
            let row_id = ElementId::Name(SharedString::from(format!(
                "proj-session-{}-{}",
                row.machine_id, row.id
            )));
            let open_cb = on_open_session.clone();
            let m_id = row.machine_id.clone();
            let s_id = row.id.clone();

            let mut item = div()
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
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = open_cb {
                        cb(m_id.clone(), s_id.clone(), window, cx);
                    }
                })
                .child(render_status_indicator(row.status, &palette))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(sans_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(14.5))
                        .text_color(palette.fg)
                        .child(SharedString::from(row.title.clone())),
                );

            if let Some(doing) = row.doing.as_deref().filter(|d| !d.trim().is_empty()) {
                item = item.child(
                    div()
                        .max_w(px(280.0))
                        .truncate()
                        .font_family(sans_font())
                        .text_size(px(12.5))
                        .text_color(palette.muted)
                        .child(SharedString::from(doing.to_owned())),
                );
            }

            item = item.child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .text_size(px(11.5))
                    .text_color(palette.dim)
                    .child(SharedString::from(row.updated_label.clone())),
            );

            list = list.child(item);
        }

        let container = div()
            .w_full()
            .max_w(px(PROJECTS_MAX_WIDTH_PX))
            .mx_auto()
            .px(px(24.0))
            .py(px(22.0))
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
                            .text_size(px(13.5))
                            .text_color(palette.fg)
                            .child("Sessions"),
                    )
                    .child(
                        div()
                            .font_family(mono_font())
                            .text_size(px(12.0))
                            .text_color(palette.muted)
                            .child(SharedString::from(project_sessions.len().to_string())),
                    ),
            )
            .child(list);

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .id("single-project-scroll")
            .child(container)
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

#[cfg(test)]
mod tests {
    use super::{
        format_project_activity, group_projects, project_monogram, project_row_status,
        project_tone_step,
    };
    use beep_app::{ProjectSummary, RowStatus};
    use std::path::PathBuf;

    fn sample_project(id: &str, name: &str, active: usize, needs_you: usize) -> ProjectSummary {
        ProjectSummary {
            id: id.to_owned(),
            name: name.to_owned(),
            local_path: Some(PathBuf::from(format!("/srv/{id}"))),
            group: None,
            active_count: active,
            needs_you_count: needs_you,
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
}
