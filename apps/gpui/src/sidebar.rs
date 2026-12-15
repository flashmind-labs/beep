//! Pure achromatic left sidebar with project groups, single-slot status indicators,
//! subagent tree connectors, inline Changes chip, and mesh/theme status footer.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use beep_app::state::MeshBanner;
use beep_app::{MachineSummary, ProjectSummary, RowStatus, SessionRow};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, ElementId, Entity, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};

use crate::status::render_status_indicator;
use crate::theme::{BeepPalette, RADIUS_MD, RADIUS_SM, mono_font, sans_font};

/// Fixed width of the left navigation sidebar.
pub const SIDEBAR_WIDTH_PX: f32 = 268.0;

/// Fixed height of every session row capsule.
pub const SESSION_ROW_HEIGHT_PX: f32 = 34.0;

/// Fixed height of each top-level Calm navigation row (`Home`, `Projects`, `Machines`, `Settings`).
pub const NAV_ROW_HEIGHT_PX: f32 = 28.0;

/// Fixed height of the bottom mesh/theme status bar.
pub const STATUS_BAR_HEIGHT_PX: f32 = 28.0;

/// Primary workspace screen displayed in the center column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MainScreen {
    #[default]
    Home,
    Projects,
    Session,
    Machines,
    Settings,
}

impl MainScreen {
    /// Sidebar label for top-level Calm navigation rows.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Projects => "Projects",
            Self::Session => "Session",
            Self::Machines => "Machines",
            Self::Settings => "Settings",
        }
    }
}

/// Top-level Calm navigation destinations rendered at the top of the sidebar.
pub const TOP_NAV_SCREENS: [MainScreen; 4] = [
    MainScreen::Home,
    MainScreen::Projects,
    MainScreen::Machines,
    MainScreen::Settings,
];

/// A single session entry ordered for sidebar rendering, including subagent indentation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarSessionItem<'a> {
    pub row: &'a SessionRow,
    pub is_subagent: bool,
}

/// A project heading and the ordered sessions displayed underneath it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarProjectGroup<'a> {
    pub project_id: Option<&'a str>,
    pub name: String,
    pub sessions: Vec<SidebarSessionItem<'a>>,
}

/// Callback invoked by parameterless sidebar buttons.
pub type SidebarAction = Rc<dyn Fn(&mut Window, &mut App)>;

/// Callback invoked when switching top-level screens from the sidebar.
pub type NavigateAction = Rc<dyn Fn(MainScreen, &mut Window, &mut App)>;

/// Callback invoked when a project header is selected.
pub type ProjectSelectAction = Rc<dyn Fn(Option<String>, &mut Window, &mut App)>;

/// Callback invoked for a specific `(machine_id, session_id)` row.
pub type SessionAction = Rc<dyn Fn(String, String, &mut Window, &mut App)>;

/// Callbacks invoked by interactive sidebar controls.
pub struct SidebarHandlers {
    pub on_navigate: NavigateAction,
    pub on_new_session: SidebarAction,
    pub on_select_project: ProjectSelectAction,
    pub on_select_session: SessionAction,
    pub on_toggle_diff: SessionAction,
    pub on_toggle_files: SidebarAction,
    pub on_toggle_devices: SidebarAction,
    pub on_toggle_theme: SidebarAction,
}

/// Snapshot props needed to render the sidebar for the current frame.
pub struct SidebarProps<'a> {
    pub active_screen: MainScreen,
    pub search_input: &'a Entity<InputState>,
    pub search_query: &'a str,
    pub projects: &'a [ProjectSummary],
    pub sessions: &'a [SessionRow],
    pub banner: &'a MeshBanner,
    pub machines: &'a [MachineSummary],
    pub selected_session: Option<(&'a str, &'a str)>,
    pub selected_project: Option<&'a str>,
    pub new_session_mode: bool,
    pub diff_open: bool,
    pub files_open: bool,
    pub devices_open: bool,
    pub palette: &'a BeepPalette,
    pub handlers: SidebarHandlers,
}

/// Groups projects and sessions cleanly, filtering by `query` and placing subagent rows
/// directly underneath their parent session.
pub fn build_sidebar_groups<'a>(
    projects: &'a [ProjectSummary],
    sessions: &'a [SessionRow],
    query: &str,
) -> Vec<SidebarProjectGroup<'a>> {
    let q = query.trim().to_ascii_lowercase();
    let known_projects: HashSet<&str> = projects.iter().map(|p| p.id.as_str()).collect();
    let mut by_project: HashMap<Option<&'a str>, Vec<&'a SessionRow>> = HashMap::new();

    for session in sessions {
        let key = session
            .project_id
            .as_deref()
            .filter(|pid| known_projects.contains(pid));
        by_project.entry(key).or_default().push(session);
    }

    let mut groups = Vec::with_capacity(projects.len() + 1);

    for project in projects {
        let project_matches = q.is_empty() || project.name.to_ascii_lowercase().contains(&q);
        let raw_sessions = by_project
            .remove(&Some(project.id.as_str()))
            .unwrap_or_default();
        let ordered = order_with_subagents(&raw_sessions, &q, project_matches);

        if q.is_empty() || project_matches || !ordered.is_empty() {
            groups.push(SidebarProjectGroup {
                project_id: Some(project.id.as_str()),
                name: project.name.clone(),
                sessions: ordered,
            });
        }
    }

    if let Some(orphan_sessions) = by_project.remove(&None) {
        let ordered = order_with_subagents(&orphan_sessions, &q, false);
        if !ordered.is_empty() {
            groups.push(SidebarProjectGroup {
                project_id: None,
                name: "Sessions".to_owned(),
                sessions: ordered,
            });
        }
    }

    groups
}

fn order_with_subagents<'a>(
    rows: &[&'a SessionRow],
    query_lower: &str,
    include_all_for_project: bool,
) -> Vec<SidebarSessionItem<'a>> {
    let mut children_by_parent: HashMap<&str, Vec<&'a SessionRow>> = HashMap::new();
    let mut top_level = Vec::new();
    let mut present_ids: HashSet<&str> = HashSet::with_capacity(rows.len());

    for row in rows {
        present_ids.insert(row.id.as_str());
    }

    for row in rows {
        if let Some(parent_id) = row.parent_id.as_deref()
            && present_ids.contains(parent_id)
        {
            children_by_parent.entry(parent_id).or_default().push(*row);
            continue;
        }
        top_level.push(*row);
    }

    let mut ordered = Vec::with_capacity(rows.len());
    for parent in top_level {
        let children = children_by_parent
            .remove(parent.id.as_str())
            .unwrap_or_default();
        let parent_matches = include_all_for_project || session_matches(parent, query_lower);
        let matching_children: Vec<&'a SessionRow> = if parent_matches {
            children
        } else {
            children
                .into_iter()
                .filter(|child| session_matches(child, query_lower))
                .collect()
        };

        if parent_matches || !matching_children.is_empty() {
            ordered.push(SidebarSessionItem {
                row: parent,
                is_subagent: parent.parent_id.is_some(),
            });
            for child in matching_children {
                ordered.push(SidebarSessionItem {
                    row: child,
                    is_subagent: true,
                });
            }
        }
    }

    ordered
}

fn session_matches(row: &SessionRow, query_lower: &str) -> bool {
    if query_lower.is_empty() {
        return true;
    }
    row.title.to_ascii_lowercase().contains(query_lower)
        || row.agent.to_ascii_lowercase().contains(query_lower)
        || row.machine_name.to_ascii_lowercase().contains(query_lower)
        || row
            .branch
            .as_deref()
            .is_some_and(|b| b.to_ascii_lowercase().contains(query_lower))
}

/// Formats the bottom status bar label and dot color from the active mesh banner and machine list.
pub fn mesh_status_summary(
    banner: &MeshBanner,
    machines: &[MachineSummary],
    palette: &BeepPalette,
) -> (String, Hsla) {
    let online_from_list = machines.iter().filter(|m| m.online).count();
    match banner {
        MeshBanner::Opening => ("Connecting...".to_owned(), palette.needs_you),
        MeshBanner::Ready {
            online_machines, ..
        } => {
            let online = (*online_machines).max(online_from_list);
            let label = if online == 1 {
                "Mesh · 1 online".to_owned()
            } else {
                format!("Mesh · {online} online")
            };
            (label, palette.ok)
        }
        MeshBanner::Unpaired => ("Unpaired".to_owned(), palette.needs_you),
        MeshBanner::Failed(_) => ("Mesh offline".to_owned(), palette.err),
    }
}

/// Renders the complete 268px left sidebar.
pub fn render_sidebar(props: SidebarProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let groups = build_sidebar_groups(props.projects, props.sessions, props.search_query);
    let attention_count = props
        .sessions
        .iter()
        .filter(|s| matches!(s.status, RowStatus::NeedsYou | RowStatus::Failed))
        .count();
    let draft_active = props.active_screen == MainScreen::Session && props.new_session_mode;

    let top_bar = render_top_bar(
        props.active_screen,
        attention_count,
        props.search_input,
        draft_active,
        &palette,
        Rc::clone(&props.handlers.on_navigate),
        Rc::clone(&props.handlers.on_new_session),
    );

    let mut list = div()
        .flex()
        .flex_col()
        .w_full()
        .px(px(8.0))
        .py(px(8.0))
        .gap(px(12.0));

    if groups.is_empty() {
        list = list.child(
            div()
                .px(px(8.0))
                .py(px(16.0))
                .font_family(sans_font())
                .text_size(px(12.5))
                .text_color(palette.dim)
                .child(if props.search_query.trim().is_empty() {
                    "No projects yet"
                } else {
                    "No matching sessions"
                }),
        );
    } else {
        for (group_idx, group) in groups.into_iter().enumerate() {
            list = list.child(render_project_group(
                group_idx,
                group,
                props.active_screen,
                props.selected_session,
                props.selected_project,
                props.new_session_mode,
                props.diff_open,
                &palette,
                &props.handlers,
            ));
        }
    }

    let scroll_area = div()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .id("sidebar-sessions-scroll")
        .child(list);

    let status_bar = render_status_bar(
        props.banner,
        props.machines,
        props.files_open,
        props.devices_open,
        &palette,
        Rc::clone(&props.handlers.on_toggle_files),
        Rc::clone(&props.handlers.on_toggle_devices),
        Rc::clone(&props.handlers.on_toggle_theme),
    );

    div()
        .w(px(SIDEBAR_WIDTH_PX))
        .flex_shrink_0()
        .h_full()
        .bg(palette.frame)
        .border_r_1()
        .border_color(palette.border)
        .flex()
        .flex_col()
        .child(top_bar)
        .child(scroll_area)
        .child(status_bar)
        .into_any_element()
}

fn render_top_bar(
    active_screen: MainScreen,
    attention_count: usize,
    search_input: &Entity<InputState>,
    new_session_mode: bool,
    palette: &BeepPalette,
    on_navigate: NavigateAction,
    on_new_session: SidebarAction,
) -> AnyElement {
    let palette = *palette;

    let mut new_btn = div()
        .id("sidebar-new-session-btn")
        .h(px(26.0))
        .px(px(9.0))
        .rounded(px(RADIUS_SM))
        .bg(if new_session_mode {
            palette.active_pill
        } else {
            palette.elevated
        })
        .border_1()
        .border_color(if new_session_mode {
            palette.border_strong
        } else {
            palette.border
        })
        .cursor_pointer()
        .hover(move |s| s.bg(palette.active_pill))
        .flex()
        .items_center()
        .font_family(sans_font())
        .font_weight(BeepPalette::sidebar_item_weight())
        .text_size(px(12.0))
        .text_color(palette.fg)
        .on_click(move |_, window, cx| on_new_session(window, cx))
        .child("+ New");

    if new_session_mode {
        new_btn = new_btn.text_color(palette.fg);
    }

    let header_row = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .font_family(sans_font())
                .font_weight(BeepPalette::sidebar_item_weight())
                .text_size(px(13.0))
                .text_color(palette.fg)
                .child("Beep"),
        )
        .child(new_btn);

    let mut nav_list = div().w_full().flex().flex_col().gap(px(2.0));
    for target in TOP_NAV_SCREENS {
        let badge = if target == MainScreen::Home && attention_count > 0 {
            Some(attention_count)
        } else {
            None
        };
        nav_list = nav_list.child(render_nav_row(
            active_screen,
            target,
            badge,
            &palette,
            Rc::clone(&on_navigate),
        ));
    }

    let search_row = div().w_full().child(
        Input::new(search_input)
            .cleanable(true)
            .xsmall()
            .bg(palette.elevated)
            .border_color(palette.border),
    );

    div()
        .w_full()
        .flex_shrink_0()
        .px(px(10.0))
        .pt(px(10.0))
        .pb(px(9.0))
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(header_row)
        .child(nav_list)
        .child(search_row)
        .into_any_element()
}

fn render_nav_row(
    active_screen: MainScreen,
    target: MainScreen,
    attention_badge: Option<usize>,
    palette: &BeepPalette,
    on_navigate: NavigateAction,
) -> AnyElement {
    let palette = *palette;
    let is_active = active_screen == target;
    let text_color = if is_active { palette.fg } else { palette.muted };
    let id = match target {
        MainScreen::Home => "sidebar-nav-home",
        MainScreen::Projects => "sidebar-nav-projects",
        MainScreen::Machines => "sidebar-nav-machines",
        MainScreen::Settings => "sidebar-nav-settings",
        MainScreen::Session => "sidebar-nav-session",
    };

    let mut row = div()
        .id(id)
        .w_full()
        .h(px(NAV_ROW_HEIGHT_PX))
        .px(px(8.0))
        .rounded(px(RADIUS_MD))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .font_family(sans_font())
        .font_weight(BeepPalette::sidebar_item_weight())
        .text_size(px(12.5))
        .text_color(text_color)
        .on_click(move |_, window, cx| on_navigate(target, window, cx))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(text_color)
                .child(target.label()),
        );

    if is_active {
        row = row.bg(palette.active_pill);
    } else {
        row = row.hover(move |s| s.bg(palette.hover));
    }

    if let Some(count) = attention_badge {
        row = row.child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.needs_you)
                .child(SharedString::from(count.to_string())),
        );
    }

    row.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_project_group(
    group_idx: usize,
    group: SidebarProjectGroup<'_>,
    active_screen: MainScreen,
    selected_session: Option<(&str, &str)>,
    selected_project: Option<&str>,
    new_session_mode: bool,
    diff_open: bool,
    palette: &BeepPalette,
    handlers: &SidebarHandlers,
) -> AnyElement {
    let palette = *palette;
    let is_selected_project = active_screen == MainScreen::Session
        && new_session_mode
        && group.project_id == selected_project;
    let project_id_owned = group.project_id.map(str::to_owned);
    let on_select_project = Rc::clone(&handlers.on_select_project);

    let header = div()
        .id(ElementId::Name(SharedString::from(format!(
            "sidebar-proj-{group_idx}"
        ))))
        .w_full()
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(RADIUS_SM))
        .cursor_pointer()
        .hover(move |s| s.bg(palette.hover))
        .flex()
        .items_center()
        .justify_between()
        .on_click(move |_, window, cx| on_select_project(project_id_owned.clone(), window, cx))
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_family(sans_font())
                .font_weight(BeepPalette::sidebar_item_weight())
                .text_size(px(12.0))
                .text_color(if is_selected_project {
                    palette.fg
                } else {
                    palette.muted
                })
                .child(SharedString::from(group.name)),
        );

    let mut column = div().w_full().flex().flex_col().gap(px(2.0)).child(header);

    for item in group.sessions {
        let is_active = active_screen == MainScreen::Session
            && !new_session_mode
            && selected_session == Some((item.row.machine_id.as_str(), item.row.id.as_str()));
        column = column.child(render_session_row(
            item.row,
            item.is_subagent,
            is_active,
            diff_open,
            &palette,
            handlers,
        ));
    }

    column.into_any_element()
}

fn render_session_row(
    row: &SessionRow,
    is_subagent: bool,
    is_active: bool,
    diff_open: bool,
    palette: &BeepPalette,
    handlers: &SidebarHandlers,
) -> AnyElement {
    let palette = *palette;
    let machine_id = row.machine_id.clone();
    let session_id = row.id.clone();
    let on_select = Rc::clone(&handlers.on_select_session);

    let row_id = ElementId::Name(SharedString::from(format!(
        "sidebar-row-{}-{}",
        row.machine_id, row.id
    )));

    let title_color = if is_active || matches!(row.status, RowStatus::NeedsYou | RowStatus::Unread)
    {
        palette.fg
    } else {
        palette.fg.opacity(0.84)
    };

    let mut capsule = div()
        .id(row_id)
        .w_full()
        .h(px(SESSION_ROW_HEIGHT_PX))
        .px(px(8.0))
        .rounded(px(RADIUS_MD))
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(7.0))
        .font_family(sans_font())
        .font_weight(BeepPalette::sidebar_item_weight())
        .on_click(move |_, window, cx| {
            on_select(machine_id.clone(), session_id.clone(), window, cx);
        })
        .child(render_status_indicator(row.status, &palette))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(sans_font())
                .font_weight(BeepPalette::sidebar_item_weight())
                .text_size(px(13.0))
                .text_color(title_color)
                .child(SharedString::from(row.title.clone())),
        );

    if is_active {
        capsule = capsule.bg(palette.active_pill);
    } else {
        capsule = capsule.hover(move |s| s.bg(palette.hover));
    }

    if row.changed_files > 0 {
        let chip_machine_id = row.machine_id.clone();
        let chip_session_id = row.id.clone();
        let on_toggle_diff = Rc::clone(&handlers.on_toggle_diff);
        let chip_active = is_active && diff_open;
        let chip_id = ElementId::Name(SharedString::from(format!(
            "sidebar-changes-{}-{}",
            row.machine_id, row.id
        )));

        let chip = div()
            .id(chip_id)
            .flex_shrink_0()
            .px(px(5.0))
            .py(px(1.5))
            .rounded(px(RADIUS_SM))
            .bg(if chip_active {
                palette.border_strong
            } else {
                palette.elevated
            })
            .border_1()
            .border_color(if chip_active {
                palette.border_strong
            } else {
                palette.border
            })
            .cursor_pointer()
            .hover(move |s| s.bg(palette.border_strong))
            .font_family(mono_font())
            .font_weight(BeepPalette::sidebar_item_weight())
            .text_size(px(10.0))
            .text_color(if chip_active {
                palette.fg
            } else {
                palette.muted
            })
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                on_toggle_diff(chip_machine_id.clone(), chip_session_id.clone(), window, cx);
            })
            .child("Changes");

        capsule = capsule.child(chip);
    }

    if row.status == RowStatus::NeedsYou {
        capsule = capsule.child(
            div()
                .flex_shrink_0()
                .font_family(sans_font())
                .font_weight(BeepPalette::sidebar_item_weight())
                .text_size(px(11.0))
                .text_color(palette.needs_you)
                .child("Needs you"),
        );
    } else if let Some(timestamp) = session_row_trailing_timestamp(row) {
        capsule = capsule.child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .font_weight(BeepPalette::sidebar_item_weight())
                .text_size(px(10.5))
                .text_color(palette.dim)
                .child(SharedString::from(timestamp.to_owned())),
        );
    }

    if is_subagent {
        div()
            .w_full()
            .pl(px(14.0))
            .child(
                div()
                    .w_full()
                    .pl(px(8.0))
                    .border_l_1()
                    .border_color(palette.border)
                    .child(capsule),
            )
            .into_any_element()
    } else {
        capsule.into_any_element()
    }
}

#[allow(clippy::too_many_arguments)]
fn render_status_bar(
    banner: &MeshBanner,
    machines: &[MachineSummary],
    files_open: bool,
    devices_open: bool,
    palette: &BeepPalette,
    on_toggle_files: SidebarAction,
    on_toggle_devices: SidebarAction,
    on_toggle_theme: SidebarAction,
) -> AnyElement {
    let palette = *palette;
    let (status_label, dot_color) = mesh_status_summary(banner, machines, &palette);
    let theme_label = if palette.dark { "Light" } else { "Dark" };

    let right_actions = div()
        .flex()
        .items_center()
        .gap(px(2.0))
        .flex_shrink_0()
        .child(render_footer_toggle(
            "sidebar-files-toggle",
            "Files",
            files_open,
            &palette,
            on_toggle_files,
        ))
        .child(render_footer_toggle(
            "sidebar-devices-toggle",
            "Devices",
            devices_open,
            &palette,
            on_toggle_devices,
        ))
        .child(render_footer_toggle(
            "sidebar-theme-toggle",
            theme_label,
            false,
            &palette,
            on_toggle_theme,
        ));

    div()
        .h(px(STATUS_BAR_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(10.0))
        .bg(palette.frame)
        .border_t_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .min_w_0()
                .child(
                    div()
                        .w(px(6.0))
                        .h(px(6.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(dot_color),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(mono_font())
                        .text_size(px(11.0))
                        .text_color(palette.muted)
                        .child(SharedString::from(status_label)),
                ),
        )
        .child(right_actions)
        .into_any_element()
}

fn render_footer_toggle(
    id: &'static str,
    label: &'static str,
    active: bool,
    palette: &BeepPalette,
    on_click: SidebarAction,
) -> AnyElement {
    let palette = *palette;
    let mut btn = div()
        .id(id)
        .flex_shrink_0()
        .px(px(5.0))
        .py(px(2.0))
        .rounded(px(RADIUS_SM))
        .cursor_pointer()
        .hover(move |s| s.bg(palette.hover))
        .font_family(sans_font())
        .font_weight(BeepPalette::sidebar_item_weight())
        .text_size(px(11.0))
        .text_color(if active { palette.fg } else { palette.muted })
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(label);

    if active {
        btn = btn.bg(palette.active_pill);
    }

    btn.into_any_element()
}

/// Returns the relative timestamp to display on a session row, omitting it when a
/// `Needs you` or `Changes` badge is already shown so titles stay readable.
pub fn session_row_trailing_timestamp(row: &SessionRow) -> Option<&str> {
    if row.status == RowStatus::NeedsYou || row.changed_files > 0 {
        return None;
    }
    let trimmed = row.updated_label.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

#[cfg(test)]
mod tests {
    use super::{
        SIDEBAR_WIDTH_PX, build_sidebar_groups, mesh_status_summary, session_row_trailing_timestamp,
    };
    use crate::theme::BeepPalette;
    use beep_app::state::MeshBanner;
    use beep_app::{MachineSummary, ProjectSummary, RowStatus, SessionRow};

    fn sample_row(id: &str, project_id: Option<&str>, parent_id: Option<&str>) -> SessionRow {
        SessionRow {
            id: id.to_owned(),
            machine_id: "m1".to_owned(),
            machine_name: "local-box".to_owned(),
            project_id: project_id.map(str::to_owned),
            project_name: project_id.map(str::to_owned),
            parent_id: parent_id.map(str::to_owned),
            title: format!("Session {id}"),
            agent: "claude".to_owned(),
            model: None,
            status: RowStatus::Idle,
            doing: None,
            updated_label: "2m".to_owned(),
            updated_ms: 0,
            changed_files: 0,
            cwd: None,
            branch: None,
        }
    }

    #[test]
    fn groups_subagents_directly_under_parent_session() {
        let projects = vec![ProjectSummary {
            id: "p1".into(),
            name: "acme/widget".into(),
            local_path: None,
            group: None,
            active_count: 1,
            needs_you_count: 0,
        }];
        let sessions = vec![
            sample_row("parent-1", Some("p1"), None),
            sample_row("parent-2", Some("p1"), None),
            sample_row("child-1", Some("p1"), Some("parent-1")),
        ];

        let groups = build_sidebar_groups(&projects, &sessions, "");
        assert_eq!(groups.len(), 1);
        let ids: Vec<(&str, bool)> = groups[0]
            .sessions
            .iter()
            .map(|item| (item.row.id.as_str(), item.is_subagent))
            .collect();
        assert_eq!(
            ids,
            vec![("parent-1", false), ("child-1", true), ("parent-2", false)]
        );
    }

    #[test]
    fn formats_mesh_banner_and_machine_counts() {
        let palette = BeepPalette::dark();
        let machines = vec![
            MachineSummary {
                id: "m1".into(),
                name: "local".into(),
                online: true,
                is_local: true,
                running_sessions: 0,
            },
            MachineSummary {
                id: "m2".into(),
                name: "remote".into(),
                online: true,
                is_local: false,
                running_sessions: 1,
            },
        ];

        let (label, color) = mesh_status_summary(
            &MeshBanner::Ready {
                machine_name: "local".into(),
                online_machines: 2,
            },
            &machines,
            &palette,
        );
        assert_eq!(label, "Mesh · 2 online");
        assert_eq!(color, palette.ok);
    }

    #[test]
    fn hides_timestamp_when_changes_or_needs_you_badge_is_present() {
        assert_eq!(SIDEBAR_WIDTH_PX, 268.0);

        let mut row = sample_row("s1", Some("p1"), None);
        assert_eq!(session_row_trailing_timestamp(&row), Some("2m"));

        row.changed_files = 1;
        assert_eq!(session_row_trailing_timestamp(&row), None);

        row.changed_files = 0;
        row.status = RowStatus::NeedsYou;
        assert_eq!(session_row_trailing_timestamp(&row), None);
    }
}
