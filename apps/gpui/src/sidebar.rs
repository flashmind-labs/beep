//! Original Beep left navigation sidebar (`246px`) with macOS traffic-light drag spacer,
//! subtle warm top haze, `Search` (`⌘K`) + primary nav (`Home`, `Terminals`, `Timeline`),
//! `PINNED`, collapsible `PROJECTS` tree, `MACHINES`, `BEEP` (`Settings` `⌘,`), and mesh footer.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use beep_app::state::MeshBanner;
use beep_app::{MachineSummary, ProjectSummary, RowStatus, SessionRow};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    WindowControlArea, div, px, rgb,
};

use crate::icons;
use crate::painted_art::{self, RailScene};
use crate::theme::{BeepPalette, RADIUS_SM, RADIUS_XS, mono_font, sans_font};

/// Fixed width of the Beep left navigation sidebar.
pub const SIDEBAR_WIDTH_PX: f32 = 246.0;

/// Empty draggable titlebar clearance above `"Beep"` on macOS so traffic lights never overlap text.
pub const MACOS_TITLEBAR_SPACER_PX: f32 = 36.0;

/// Platform top drag strip height (`36px` on macOS for traffic lights, `10px` elsewhere).
pub const TITLEBAR_SPACER_HEIGHT_PX: f32 = if cfg!(target_os = "macos") {
    MACOS_TITLEBAR_SPACER_PX
} else {
    10.0
};

/// Height of the subtle warm dawn haze tint at the top of the sidebar (`~110px`).
pub const TOP_HAZE_HEIGHT_PX: f32 = 110.0;

/// Fixed height of primary navigation rows (`Search`, `Home`, `Terminals`, `Timeline`, `Settings`).
pub const NAV_ROW_HEIGHT_PX: f32 = 28.0;

/// Fixed height of project and machine rows (`26px`).
pub const ITEM_ROW_HEIGHT_PX: f32 = 26.0;

/// Fixed height of collapsible group heading rows (`> org/`).
pub const GROUP_ROW_HEIGHT_PX: f32 = 25.0;

/// Fixed height of session rows in scoped session lists.
pub const SESSION_ROW_HEIGHT_PX: f32 = 34.0;

/// Fixed height of the bordered bottom mesh status footer bar (`34px`).
pub const STATUS_BAR_HEIGHT_PX: f32 = 34.0;

/// Keyboard shortcut hint shown on the `Search` row.
pub const SHORTCUT_SEARCH: &str = "⌘K";

/// Keyboard shortcut hint shown on the `Settings` row.
pub const SHORTCUT_SETTINGS: &str = "⌘,";

/// Primary workspace screen displayed in the center column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MainScreen {
    #[default]
    Home,
    Terminals,
    Timeline,
    Projects,
    Machines,
    Settings,
    Session,
}

impl MainScreen {
    /// Human-readable display label for each workspace screen.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Terminals => "Terminals",
            Self::Timeline => "Timeline",
            Self::Projects => "Projects",
            Self::Machines => "Machines",
            Self::Settings => "Settings",
            Self::Session => "Session",
        }
    }
}

/// Primary navigation destinations shown directly beneath `Search` at the top of the sidebar.
pub const PRIMARY_NAV_SCREENS: [MainScreen; 3] = [
    MainScreen::Home,
    MainScreen::Terminals,
    MainScreen::Timeline,
];

/// Alias retained for callers enumerating top-level sidebar navigation screens.
pub const TOP_NAV_SCREENS: [MainScreen; 3] = PRIMARY_NAV_SCREENS;

/// One child project row nested under a collapsible `PROJECTS` group heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarGroupedProject<'a> {
    pub project: &'a ProjectSummary,
    pub short_name: &'a str,
}

/// A collapsible `org/` or custom `project.group` folder heading in the `PROJECTS` section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarProjectTreeGroup<'a> {
    pub key: String,
    pub label: String,
    pub items: Vec<SidebarGroupedProject<'a>>,
    pub total_active_count: usize,
}

/// Entry rendered inside the `PROJECTS` tree (either a collapsible group or a standalone repo).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectTreeNode<'a> {
    Group(SidebarProjectTreeGroup<'a>),
    Ungrouped(&'a ProjectSummary),
}

/// A single session entry ordered with subagent indentation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarSessionItem<'a> {
    pub row: &'a SessionRow,
    pub is_subagent: bool,
}

/// A project heading and the ordered sessions associated with it.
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

/// Callback invoked when a project row is selected (`Some(project.id)`) or cleared (`None`).
pub type ProjectSelectAction = Rc<dyn Fn(Option<String>, &mut Window, &mut App)>;

/// Callback invoked when toggling a collapsible project group key (`org` or `group`).
pub type ToggleGroupAction = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Callback invoked when selecting a machine row (`machine.id`).
pub type MachineSelectAction = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Callback invoked for a specific `(machine_id, session_id)` row.
pub type SessionAction = Rc<dyn Fn(String, String, &mut Window, &mut App)>;

/// Interactive callbacks emitted by the Beep sidebar.
pub struct SidebarHandlers {
    pub on_navigate: NavigateAction,
    pub on_open_palette: SidebarAction,
    pub on_toggle_sidebar: SidebarAction,
    pub on_new_session: SidebarAction,
    pub on_add_project: SidebarAction,
    pub on_add_machine: SidebarAction,
    pub on_select_project: ProjectSelectAction,
    pub on_toggle_group: ToggleGroupAction,
    pub on_select_machine: MachineSelectAction,
}

impl SidebarHandlers {
    /// No-op handler bundle for static previews and tests.
    pub fn noop() -> Self {
        Self {
            on_navigate: Rc::new(|_, _, _| {}),
            on_open_palette: Rc::new(|_, _| {}),
            on_toggle_sidebar: Rc::new(|_, _| {}),
            on_new_session: Rc::new(|_, _| {}),
            on_add_project: Rc::new(|_, _| {}),
            on_add_machine: Rc::new(|_, _| {}),
            on_select_project: Rc::new(|_, _, _| {}),
            on_toggle_group: Rc::new(|_, _, _| {}),
            on_select_machine: Rc::new(|_, _, _| {}),
        }
    }
}

/// Snapshot props needed to render the Beep sidebar for the current frame.
pub struct SidebarProps<'a> {
    pub active_screen: MainScreen,
    pub projects: &'a [ProjectSummary],
    pub sessions: &'a [SessionRow],
    pub machines: &'a [MachineSummary],
    pub banner: &'a MeshBanner,
    pub terminals_count: usize,
    pub attention_count: Option<usize>,
    pub selected_project: Option<&'a str>,
    pub selected_machine: Option<&'a str>,
    pub collapsed_groups: &'a HashSet<String>,
    pub palette: &'a BeepPalette,
    pub handlers: SidebarHandlers,
}

/// Splits `projects` into `(pinned, unpinned)` while preserving their input order.
pub fn split_pinned_projects(
    projects: &[ProjectSummary],
) -> (Vec<&ProjectSummary>, Vec<&ProjectSummary>) {
    let mut pinned = Vec::new();
    let mut unpinned = Vec::new();
    for project in projects {
        if project.pinned {
            pinned.push(project);
        } else {
            unpinned.push(project);
        }
    }
    (pinned, unpinned)
}

/// Extracts the short repository name after `'/'` (e.g. `"acme/widget"` -> `"widget"`),
/// or returns `name` unchanged when no `'/'` separator is present.
pub fn project_short_repo_name(name: &str) -> &str {
    let trimmed = name.trim();
    match trimmed.rsplit_once('/') {
        Some((prefix, repo)) if !prefix.is_empty() && !repo.is_empty() => repo,
        _ => trimmed,
    }
}

/// Resolves `(Some(group_key), short_repo_name)` from `project.group` (falling back to the org
/// prefix before `'/'` when `group` is `None`), or `(None, project.name)` for ungrouped names.
pub fn project_group_key_and_repo(project: &ProjectSummary) -> (Option<String>, &str) {
    if let Some(group) = project
        .group
        .as_deref()
        .map(str::trim)
        .map(|g| g.trim_end_matches('/'))
        .filter(|g| !g.is_empty())
    {
        return (
            Some(group.to_owned()),
            project_short_repo_name(&project.name),
        );
    }

    if let Some((org, repo)) = project.name.trim().split_once('/') {
        let org = org.trim();
        let repo = repo.trim();
        if !org.is_empty() && !repo.is_empty() {
            return (Some(org.to_owned()), repo);
        }
    }

    (None, project.name.trim())
}

/// Groups a slice of project references by `project.group` (or `org` prefix before `'/'`),
/// preserving group first-seen order and keeping ungrouped single-segment projects standalone.
pub fn group_project_refs_tree<'a>(projects: &[&'a ProjectSummary]) -> Vec<ProjectTreeNode<'a>> {
    let mut nodes: Vec<ProjectTreeNode<'a>> = Vec::new();
    let mut group_indices: HashMap<String, usize> = HashMap::new();

    for &project in projects {
        let (group_key, short_name) = project_group_key_and_repo(project);
        if let Some(key) = group_key {
            if let Some(&node_idx) = group_indices.get(&key) {
                if let ProjectTreeNode::Group(ref mut group) = nodes[node_idx] {
                    group.total_active_count += project.active_count;
                    group.items.push(SidebarGroupedProject {
                        project,
                        short_name,
                    });
                }
            } else {
                let node_idx = nodes.len();
                let label = format!("{key}/");
                group_indices.insert(key.clone(), node_idx);
                nodes.push(ProjectTreeNode::Group(SidebarProjectTreeGroup {
                    key,
                    label,
                    items: vec![SidebarGroupedProject {
                        project,
                        short_name,
                    }],
                    total_active_count: project.active_count,
                }));
            }
        } else {
            nodes.push(ProjectTreeNode::Ungrouped(project));
        }
    }

    nodes
}

/// Groups `projects` directly into collapsible [`ProjectTreeNode`] items.
pub fn group_projects_tree(projects: &[ProjectSummary]) -> Vec<ProjectTreeNode<'_>> {
    let refs: Vec<&ProjectSummary> = projects.iter().collect();
    group_project_refs_tree(&refs)
}

/// True when `collapsed_groups` marks `group_key` (with or without a trailing `'/'`) as folded.
pub fn is_group_collapsed(collapsed_groups: &HashSet<String>, group_key: &str) -> bool {
    if collapsed_groups.contains(group_key) {
        return true;
    }
    let with_slash = format!("{group_key}/");
    collapsed_groups.contains(&with_slash)
}

/// Formats the bottom footer mesh status text and indicator dot color:
/// `"{online} of {total} machines online"` when ready, or `"Mesh connecting..."` while opening.
pub fn mesh_status_summary(
    banner: &MeshBanner,
    machines: &[MachineSummary],
    palette: &BeepPalette,
) -> (String, Hsla) {
    let total = machines.len();
    let online_from_list = machines.iter().filter(|m| m.online).count();

    match banner {
        MeshBanner::Opening => ("Mesh connecting...".to_owned(), palette.warn),
        MeshBanner::Failed(_) => ("Mesh offline".to_owned(), palette.err),
        MeshBanner::Unpaired => {
            if total == 0 {
                ("No machines linked".to_owned(), palette.dim)
            } else {
                ("Unpaired".to_owned(), palette.warn)
            }
        }
        MeshBanner::Ready {
            online_machines, ..
        } => {
            if total == 0 {
                if *online_machines == 0 {
                    ("No machines linked".to_owned(), palette.dim)
                } else {
                    let n = *online_machines;
                    let noun = if n == 1 { "machine" } else { "machines" };
                    (format!("{n} of {n} {noun} online"), palette.ok)
                }
            } else {
                let online = if online_from_list > 0 {
                    online_from_list
                } else {
                    (*online_machines).min(total)
                };
                let noun = if total == 1 { "machine" } else { "machines" };
                let dot = if online > 0 { palette.ok } else { palette.dim };
                (format!("{online} of {total} {noun} online"), dot)
            }
        }
    }
}

/// Resolves the sidebar top rail pixel-art scene: deterministic per-project scene when a project
/// is active outside `Home`, or today's Monet daily painting otherwise.
pub fn resolve_sidebar_rail_scene(
    active_screen: MainScreen,
    selected_project: Option<&str>,
    projects: &[ProjectSummary],
) -> RailScene {
    match selected_project
        .map(str::trim)
        .filter(|id| !id.is_empty() && active_screen != MainScreen::Home)
    {
        Some(sel) => {
            let key = projects
                .iter()
                .find(|p| p.id == sel)
                .map_or(sel, |p| p.name.as_str());
            RailScene::for_key(key)
        }
        None => RailScene::daily(),
    }
}

/// Renders the complete `246px` original Beep left navigation sidebar.
pub fn render_sidebar(props: SidebarProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let _ = (props.sessions, props.attention_count);
    let (pinned, unpinned) = split_pinned_projects(props.projects);
    let project_tree = group_project_refs_tree(&unpinned);

    let rail_scene =
        resolve_sidebar_rail_scene(props.active_screen, props.selected_project, props.projects);
    let rail_backdrop = painted_art::render_rail_backdrop(rail_scene, palette.dark);

    let titlebar_spacer = div()
        .id("sidebar-macos-titlebar-spacer")
        .w_full()
        .h(px(TITLEBAR_SPACER_HEIGHT_PX))
        .flex_shrink_0()
        .window_control_area(WindowControlArea::Drag);

    let brand_row = render_brand_row(&palette, Rc::clone(&props.handlers.on_toggle_sidebar));

    let primary_nav = render_primary_nav(
        props.active_screen,
        props.terminals_count,
        &palette,
        Rc::clone(&props.handlers.on_open_palette),
        Rc::clone(&props.handlers.on_navigate),
    );

    let mut scroll_content = div()
        .w_full()
        .px(px(8.0))
        .pt(px(4.0))
        .pb(px(12.0))
        .flex()
        .flex_col()
        .child(primary_nav);

    if !pinned.is_empty() {
        scroll_content = scroll_content.child(render_pinned_section(
            &pinned,
            props.active_screen,
            props.selected_project,
            &palette,
            Rc::clone(&props.handlers.on_select_project),
        ));
    }

    scroll_content = scroll_content
        .child(render_projects_section(
            props.projects.is_empty(),
            &project_tree,
            props.active_screen,
            props.selected_project,
            props.collapsed_groups,
            &palette,
            &props.handlers,
        ))
        .child(render_machines_section(
            props.machines,
            props.active_screen,
            props.selected_machine,
            &palette,
            &props.handlers,
        ))
        .child(render_beep_section(
            props.active_screen,
            &palette,
            Rc::clone(&props.handlers.on_navigate),
        ));

    let scroll_area = div()
        .id("sidebar-scroll")
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .child(scroll_content);

    let footer = render_footer_bar(
        props.banner,
        props.machines,
        &palette,
        Rc::clone(&props.handlers.on_new_session),
    );

    div()
        .id("beep-sidebar")
        .relative()
        .w(px(SIDEBAR_WIDTH_PX))
        .flex_shrink_0()
        .h_full()
        .bg(palette.bg_sidebar)
        .border_r_1()
        .border_color(palette.border)
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(rail_backdrop)
        .child(titlebar_spacer)
        .child(brand_row)
        .child(scroll_area)
        .child(footer)
        .into_any_element()
}

fn sidebar_active_fill(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        Hsla::from(rgb(0xFFFFFF)).opacity(0.06)
    } else {
        palette.bg_selected
    }
}

fn sidebar_hover_fill(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        Hsla::from(rgb(0xFFFFFF)).opacity(0.04)
    } else {
        palette.bg_hover
    }
}

fn render_sidebar_dot(color: Hsla) -> AnyElement {
    div()
        .w(px(6.0))
        .h(px(6.0))
        .flex_shrink_0()
        .rounded_full()
        .bg(color)
        .into_any_element()
}

fn render_brand_row(palette: &BeepPalette, on_toggle_sidebar: SidebarAction) -> AnyElement {
    let palette = *palette;
    let hover_bg = sidebar_hover_fill(&palette);

    let collapse_btn = div()
        .id("sidebar-collapse-btn")
        .w(px(24.0))
        .h(px(24.0))
        .flex_shrink_0()
        .rounded(px(RADIUS_XS))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .flex()
        .items_center()
        .justify_center()
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_toggle_sidebar(window, cx);
        })
        .child(icons::render_glyph(
            icons::UiGlyph::SidebarToggle,
            14.0,
            palette.muted.opacity(0.75),
        ));

    div()
        .w_full()
        .flex_shrink_0()
        .px(px(14.0))
        .pt(px(2.0))
        .pb(px(6.0))
        .window_control_area(WindowControlArea::Drag)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(14.0))
                .text_color(palette.fg)
                .child("Beep"),
        )
        .child(collapse_btn)
        .into_any_element()
}

fn render_primary_nav(
    active_screen: MainScreen,
    terminals_count: usize,
    palette: &BeepPalette,
    on_open_palette: SidebarAction,
    on_navigate: NavigateAction,
) -> AnyElement {
    let palette = *palette;
    let hover_bg = sidebar_hover_fill(&palette);

    let search_row = div()
        .id("sidebar-nav-search")
        .w_full()
        .h(px(NAV_ROW_HEIGHT_PX))
        .px(px(8.0))
        .rounded(px(RADIUS_XS))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .on_click(move |_, window, cx| on_open_palette(window, cx))
        .child(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(icons::search(palette.muted))
                .child(
                    div()
                        .truncate()
                        .font_family(sans_font())
                        .font_weight(BeepPalette::sidebar_item_weight())
                        .text_size(px(12.5))
                        .text_color(palette.fg.opacity(0.86))
                        .child("Search"),
                ),
        )
        .child(render_shortcut_chip(SHORTCUT_SEARCH, &palette));

    let terms_trailing =
        (terminals_count > 0).then(|| render_muted_count(terminals_count, &palette));

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(1.0))
        .child(search_row)
        .child(render_screen_nav_row(
            "sidebar-nav-home",
            MainScreen::Home,
            active_screen == MainScreen::Home,
            icons::home(nav_icon_color(active_screen == MainScreen::Home, &palette)),
            None,
            &palette,
            Rc::clone(&on_navigate),
        ))
        .child(render_screen_nav_row(
            "sidebar-nav-terminals",
            MainScreen::Terminals,
            active_screen == MainScreen::Terminals,
            icons::terminals(nav_icon_color(
                active_screen == MainScreen::Terminals,
                &palette,
            )),
            terms_trailing,
            &palette,
            Rc::clone(&on_navigate),
        ))
        .child(render_screen_nav_row(
            "sidebar-nav-timeline",
            MainScreen::Timeline,
            active_screen == MainScreen::Timeline,
            icons::timeline(nav_icon_color(
                active_screen == MainScreen::Timeline,
                &palette,
            )),
            None,
            &palette,
            on_navigate,
        ))
        .into_any_element()
}

fn render_screen_nav_row(
    id: &'static str,
    target: MainScreen,
    is_active: bool,
    icon: AnyElement,
    trailing: Option<AnyElement>,
    palette: &BeepPalette,
    on_navigate: NavigateAction,
) -> AnyElement {
    let palette = *palette;
    let active_bg = sidebar_active_fill(&palette);
    let hover_bg = sidebar_hover_fill(&palette);
    let text_color = if is_active {
        palette.fg
    } else {
        palette.fg.opacity(0.86)
    };

    let mut row = div()
        .id(id)
        .w_full()
        .h(px(NAV_ROW_HEIGHT_PX))
        .px(px(8.0))
        .rounded(px(RADIUS_XS))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .on_click(move |_, window, cx| on_navigate(target, window, cx))
        .child(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(icon)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(sans_font())
                        .font_weight(BeepPalette::sidebar_item_weight())
                        .text_size(px(12.5))
                        .text_color(text_color)
                        .child(target.label()),
                ),
        );

    if is_active {
        row = row.bg(active_bg);
    } else {
        row = row.hover(move |s| s.bg(hover_bg));
    }

    if let Some(badge) = trailing {
        row = row.child(badge);
    }

    row.into_any_element()
}

fn render_pinned_section(
    pinned: &[&ProjectSummary],
    active_screen: MainScreen,
    selected_project: Option<&str>,
    palette: &BeepPalette,
    on_select_project: ProjectSelectAction,
) -> AnyElement {
    let mut section = div()
        .w_full()
        .mt(px(12.0))
        .flex()
        .flex_col()
        .gap(px(1.0))
        .child(render_section_header("PINNED", None, None, palette));

    for project in pinned {
        let is_selected = is_project_selected(active_screen, selected_project, &project.id);
        section = section.child(render_project_row(
            "sidebar-pinned",
            project,
            &project.name,
            false,
            is_selected,
            palette,
            Rc::clone(&on_select_project),
        ));
    }

    section.into_any_element()
}

fn render_projects_section(
    no_projects_at_all: bool,
    tree: &[ProjectTreeNode<'_>],
    active_screen: MainScreen,
    selected_project: Option<&str>,
    collapsed_groups: &HashSet<String>,
    palette: &BeepPalette,
    handlers: &SidebarHandlers,
) -> AnyElement {
    let on_nav = Rc::clone(&handlers.on_navigate);
    let title_action: SidebarAction = Rc::new(move |window, cx| {
        on_nav(MainScreen::Projects, window, cx);
    });
    let plus_action = Rc::clone(&handlers.on_add_project);

    let mut section = div()
        .w_full()
        .mt(px(12.0))
        .flex()
        .flex_col()
        .gap(px(1.0))
        .child(render_section_header(
            "PROJECTS",
            Some(("sidebar-section-projects", title_action)),
            Some(("sidebar-add-project-btn", plus_action)),
            palette,
        ));

    if no_projects_at_all {
        section = section.child(render_empty_hint("No projects yet", palette));
        return section.into_any_element();
    }

    for node in tree {
        match node {
            ProjectTreeNode::Group(group) => {
                let collapsed = is_group_collapsed(collapsed_groups, &group.key);
                let holds_selected = collapsed
                    && selected_project
                        .is_some_and(|sel| group.items.iter().any(|item| item.project.id == sel))
                    && matches!(active_screen, MainScreen::Projects | MainScreen::Session);

                section = section.child(render_group_heading_row(
                    group,
                    collapsed,
                    holds_selected,
                    palette,
                    Rc::clone(&handlers.on_toggle_group),
                ));

                if !collapsed {
                    for item in &group.items {
                        let is_selected =
                            is_project_selected(active_screen, selected_project, &item.project.id);
                        section = section.child(render_project_row(
                            "sidebar-project",
                            item.project,
                            item.short_name,
                            true,
                            is_selected,
                            palette,
                            Rc::clone(&handlers.on_select_project),
                        ));
                    }
                }
            }
            ProjectTreeNode::Ungrouped(project) => {
                let is_selected = is_project_selected(active_screen, selected_project, &project.id);
                section = section.child(render_project_row(
                    "sidebar-project",
                    project,
                    &project.name,
                    false,
                    is_selected,
                    palette,
                    Rc::clone(&handlers.on_select_project),
                ));
            }
        }
    }

    section.into_any_element()
}

fn render_group_heading_row(
    group: &SidebarProjectTreeGroup<'_>,
    collapsed: bool,
    holds_selected: bool,
    palette: &BeepPalette,
    on_toggle_group: ToggleGroupAction,
) -> AnyElement {
    let palette = *palette;
    let group_key = group.key.clone();
    let row_id = ElementId::Name(SharedString::from(format!("sidebar-group-{}", group.key)));
    let label_color = if holds_selected {
        palette.fg
    } else {
        palette.muted
    };

    let active_bg = sidebar_active_fill(&palette);
    let hover_bg = sidebar_hover_fill(&palette);

    let mut row = div()
        .id(row_id)
        .w_full()
        .h(px(GROUP_ROW_HEIGHT_PX))
        .px(px(8.0))
        .rounded(px(RADIUS_XS))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .on_click(move |_, window, cx| on_toggle_group(group_key.clone(), window, cx))
        .child(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(5.0))
                .child(icons::chevron(!collapsed, palette.dim))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(sans_font())
                        .font_weight(BeepPalette::sidebar_item_weight())
                        .text_size(px(12.0))
                        .text_color(label_color)
                        .child(SharedString::from(group.label.clone())),
                ),
        );

    if holds_selected {
        row = row.bg(active_bg);
    } else {
        row = row.hover(move |s| s.bg(hover_bg));
    }

    if collapsed && group.total_active_count > 0 {
        row = row.child(render_muted_count(group.total_active_count, &palette));
    }

    row.into_any_element()
}

fn render_project_row(
    id_prefix: &'static str,
    project: &ProjectSummary,
    label: &str,
    indented: bool,
    is_selected: bool,
    palette: &BeepPalette,
    on_select_project: ProjectSelectAction,
) -> AnyElement {
    let palette = *palette;
    let active_bg = sidebar_active_fill(&palette);
    let hover_bg = sidebar_hover_fill(&palette);
    let project_id = project.id.clone();
    let row_id = ElementId::Name(SharedString::from(format!("{id_prefix}-{}", project.id)));
    let left_pad = if indented { 20.0 } else { 8.0 };
    let text_color = if is_selected {
        palette.fg
    } else {
        palette.fg.opacity(0.86)
    };

    let mut row = div()
        .id(row_id)
        .w_full()
        .h(px(ITEM_ROW_HEIGHT_PX))
        .pl(px(left_pad))
        .pr(px(8.0))
        .rounded(px(RADIUS_XS))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .on_click(move |_, window, cx| on_select_project(Some(project_id.clone()), window, cx))
        .child(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(render_sidebar_dot(BeepPalette::swatch(project.color_index)))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(sans_font())
                        .font_weight(BeepPalette::sidebar_item_weight())
                        .text_size(px(12.5))
                        .text_color(text_color)
                        .child(SharedString::from(label.to_owned())),
                ),
        );

    if is_selected {
        row = row.bg(active_bg);
    } else {
        row = row.hover(move |s| s.bg(hover_bg));
    }

    if project.active_count > 0 {
        row = row.child(render_muted_count(project.active_count, &palette));
    }

    row.into_any_element()
}

fn render_machines_section(
    machines: &[MachineSummary],
    active_screen: MainScreen,
    selected_machine: Option<&str>,
    palette: &BeepPalette,
    handlers: &SidebarHandlers,
) -> AnyElement {
    let on_nav = Rc::clone(&handlers.on_navigate);
    let title_action: SidebarAction = Rc::new(move |window, cx| {
        on_nav(MainScreen::Machines, window, cx);
    });
    let plus_action = Rc::clone(&handlers.on_add_machine);

    let mut section = div()
        .w_full()
        .mt(px(12.0))
        .flex()
        .flex_col()
        .gap(px(1.0))
        .child(render_section_header(
            "MACHINES",
            Some(("sidebar-section-machines", title_action)),
            Some(("sidebar-add-machine-btn", plus_action)),
            palette,
        ));

    if machines.is_empty() {
        section = section.child(render_empty_hint("No machines yet", palette));
        return section.into_any_element();
    }

    for machine in machines {
        let is_selected =
            active_screen == MainScreen::Machines && selected_machine == Some(machine.id.as_str());
        section = section.child(render_machine_row(
            machine,
            is_selected,
            palette,
            Rc::clone(&handlers.on_select_machine),
        ));
    }

    section.into_any_element()
}

fn render_machine_row(
    machine: &MachineSummary,
    is_selected: bool,
    palette: &BeepPalette,
    on_select_machine: MachineSelectAction,
) -> AnyElement {
    let palette = *palette;
    let active_bg = sidebar_active_fill(&palette);
    let hover_bg = sidebar_hover_fill(&palette);
    let machine_id = machine.id.clone();
    let row_id = ElementId::Name(SharedString::from(format!(
        "sidebar-machine-{}",
        machine.id
    )));
    let text_color = if is_selected {
        palette.fg
    } else if machine.online {
        palette.fg.opacity(0.86)
    } else {
        palette.muted
    };

    let mut row = div()
        .id(row_id)
        .w_full()
        .h(px(ITEM_ROW_HEIGHT_PX))
        .px(px(8.0))
        .rounded(px(RADIUS_XS))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .on_click(move |_, window, cx| on_select_machine(machine_id.clone(), window, cx))
        .child(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(render_sidebar_dot(icons::machine_dot_color(
                    machine.online,
                    machine.color_index,
                    &palette,
                )))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(sans_font())
                        .font_weight(BeepPalette::sidebar_item_weight())
                        .text_size(px(12.5))
                        .text_color(text_color)
                        .child(SharedString::from(machine.name.clone())),
                ),
        );

    if is_selected {
        row = row.bg(active_bg);
    } else {
        row = row.hover(move |s| s.bg(hover_bg));
    }

    if machine.running_sessions > 0 {
        row = row.child(render_muted_count(machine.running_sessions, &palette));
    }

    row.into_any_element()
}

fn render_beep_section(
    active_screen: MainScreen,
    palette: &BeepPalette,
    on_navigate: NavigateAction,
) -> AnyElement {
    let is_active = active_screen == MainScreen::Settings;
    let chip = render_shortcut_chip(SHORTCUT_SETTINGS, palette);

    div()
        .w_full()
        .mt(px(12.0))
        .flex()
        .flex_col()
        .gap(px(1.0))
        .child(render_section_header("BEEP", None, None, palette))
        .child(render_screen_nav_row(
            "sidebar-nav-settings",
            MainScreen::Settings,
            is_active,
            icons::settings(nav_icon_color(is_active, palette)),
            Some(chip),
            palette,
            on_navigate,
        ))
        .into_any_element()
}

fn render_section_header(
    title: &'static str,
    on_title: Option<(&'static str, SidebarAction)>,
    on_plus: Option<(&'static str, SidebarAction)>,
    palette: &BeepPalette,
) -> AnyElement {
    let palette = *palette;
    let hover_bg = sidebar_hover_fill(&palette);

    let title_el = if let Some((id, action)) = on_title {
        div()
            .id(id)
            .cursor_pointer()
            .font_family(mono_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(10.0))
            .text_color(palette.dim)
            .hover(move |s| s.text_color(palette.fg))
            .on_click(move |_, window, cx| action(window, cx))
            .child(title)
            .into_any_element()
    } else {
        div()
            .font_family(mono_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(10.0))
            .text_color(palette.dim)
            .child(title)
            .into_any_element()
    };

    let mut header = div()
        .w_full()
        .h(px(20.0))
        .px(px(8.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(title_el);

    if let Some((plus_id, plus_action)) = on_plus {
        header = header.child(
            div()
                .id(plus_id)
                .w(px(18.0))
                .h(px(18.0))
                .flex_shrink_0()
                .rounded(px(RADIUS_XS))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .flex()
                .items_center()
                .justify_center()
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    plus_action(window, cx);
                })
                .child(icons::render_glyph(icons::UiGlyph::Plus, 11.0, palette.dim)),
        );
    }

    header.into_any_element()
}

fn render_footer_bar(
    banner: &MeshBanner,
    machines: &[MachineSummary],
    palette: &BeepPalette,
    on_new_session: SidebarAction,
) -> AnyElement {
    let palette = *palette;
    let hover_bg = sidebar_hover_fill(&palette);
    let (status_label, dot_color) = mesh_status_summary(banner, machines, &palette);

    let add_btn = div()
        .id("sidebar-footer-add-btn")
        .w(px(22.0))
        .h(px(22.0))
        .flex_shrink_0()
        .rounded(px(RADIUS_SM))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .flex()
        .items_center()
        .justify_center()
        .on_click(move |_, window, cx| on_new_session(window, cx))
        .child(icons::render_glyph(
            icons::UiGlyph::Plus,
            12.0,
            palette.muted,
        ));

    div()
        .h(px(STATUS_BAR_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(12.0))
        .bg(palette.bg_sidebar)
        .border_t_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(7.0))
                .child(render_sidebar_dot(dot_color))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(sans_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(11.0))
                        .text_color(palette.muted)
                        .child(SharedString::from(status_label)),
                ),
        )
        .child(add_btn)
        .into_any_element()
}

fn render_shortcut_chip(label: &'static str, palette: &BeepPalette) -> AnyElement {
    let chip_bg = if palette.dark {
        Hsla::from(rgb(0xFFFFFF)).opacity(0.02)
    } else {
        palette.bg_elevated
    };
    let chip_border = if palette.dark {
        Hsla::from(rgb(0x242529))
    } else {
        palette.border
    };

    div()
        .flex_shrink_0()
        .px(px(4.5))
        .py(px(0.5))
        .rounded(px(3.5))
        .bg(chip_bg)
        .border_1()
        .border_color(chip_border)
        .font_family(mono_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(10.0))
        .text_color(palette.muted.opacity(0.85))
        .child(label)
        .into_any_element()
}

fn render_muted_count(count: usize, palette: &BeepPalette) -> AnyElement {
    div()
        .flex_shrink_0()
        .font_family(mono_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(11.0))
        .text_color(palette.muted)
        .child(SharedString::from(count.to_string()))
        .into_any_element()
}

fn render_empty_hint(text: &'static str, palette: &BeepPalette) -> AnyElement {
    div()
        .px(px(8.0))
        .py(px(4.0))
        .font_family(sans_font())
        .text_size(px(12.0))
        .text_color(palette.dim)
        .child(text)
        .into_any_element()
}

fn nav_icon_color(is_active: bool, palette: &BeepPalette) -> Hsla {
    if is_active { palette.fg } else { palette.muted }
}

fn is_project_selected(
    active_screen: MainScreen,
    selected_project: Option<&str>,
    project_id: &str,
) -> bool {
    matches!(active_screen, MainScreen::Projects | MainScreen::Session)
        && selected_project == Some(project_id)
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
    use std::collections::HashSet;

    use super::{
        ITEM_ROW_HEIGHT_PX, MACOS_TITLEBAR_SPACER_PX, MainScreen, NAV_ROW_HEIGHT_PX,
        ProjectTreeNode, SIDEBAR_WIDTH_PX, STATUS_BAR_HEIGHT_PX, TOP_HAZE_HEIGHT_PX,
        build_sidebar_groups, group_project_refs_tree, is_group_collapsed, mesh_status_summary,
        project_group_key_and_repo, project_short_repo_name, resolve_sidebar_rail_scene,
        session_row_trailing_timestamp, split_pinned_projects,
    };
    use crate::painted_art::RailScene;
    use crate::theme::BeepPalette;
    use beep_app::state::MeshBanner;
    use beep_app::{MachineSummary, ProjectSummary, RowStatus, SessionRow};

    fn sample_project(
        id: &str,
        name: &str,
        group: Option<&str>,
        pinned: bool,
        active_count: usize,
        color_index: u8,
    ) -> ProjectSummary {
        ProjectSummary {
            id: id.to_owned(),
            name: name.to_owned(),
            local_path: None,
            group: group.map(str::to_owned),
            active_count,
            needs_you_count: 0,
            pinned,
            color_index,
            machine_count: 1,
        }
    }

    fn sample_row(id: &str, project_id: Option<&str>, parent_id: Option<&str>) -> SessionRow {
        SessionRow {
            id: id.to_owned(),
            machine_id: "m1".to_owned(),
            machine_name: "build-box".to_owned(),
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
            last_message_preview: None,
            last_command: None,
            is_running: false,
        }
    }

    #[test]
    fn splits_pinned_projects_and_groups_unpinned_by_group_or_org_prefix() {
        assert_eq!(SIDEBAR_WIDTH_PX, 246.0);
        assert_eq!(MACOS_TITLEBAR_SPACER_PX, 36.0);
        assert_eq!(NAV_ROW_HEIGHT_PX, 28.0);
        assert_eq!(ITEM_ROW_HEIGHT_PX, 26.0);
        assert_eq!(STATUS_BAR_HEIGHT_PX, 34.0);
        assert_eq!(TOP_HAZE_HEIGHT_PX, 110.0);

        let projects = vec![
            sample_project("p1", "acme/widget", Some("Core"), true, 2, 0),
            sample_project("p2", "platform/engine", Some("platform"), false, 3, 4),
            sample_project("p3", "platform/router", None, false, 1, 5),
            sample_project("p4", "research/lab", None, false, 0, 6),
            sample_project("p5", "scratchpad", None, false, 0, 7),
        ];

        let (pinned, unpinned) = split_pinned_projects(&projects);
        assert_eq!(pinned.len(), 1);
        assert_eq!(pinned[0].name, "acme/widget");
        assert_eq!(unpinned.len(), 4);

        let tree = group_project_refs_tree(&unpinned);
        assert_eq!(tree.len(), 3);

        match &tree[0] {
            ProjectTreeNode::Group(group) => {
                assert_eq!(group.key, "platform");
                assert_eq!(group.label, "platform/");
                assert_eq!(group.total_active_count, 4);
                let short_names: Vec<&str> = group.items.iter().map(|i| i.short_name).collect();
                assert_eq!(short_names, vec!["engine", "router"]);
            }
            ProjectTreeNode::Ungrouped(_) => panic!("expected platform group"),
        }

        match &tree[1] {
            ProjectTreeNode::Group(group) => {
                assert_eq!(group.key, "research");
                assert_eq!(group.label, "research/");
                assert_eq!(group.items.len(), 1);
                assert_eq!(group.items[0].short_name, "lab");
            }
            ProjectTreeNode::Ungrouped(_) => panic!("expected research org group"),
        }

        match &tree[2] {
            ProjectTreeNode::Ungrouped(proj) => assert_eq!(proj.name, "scratchpad"),
            ProjectTreeNode::Group(_) => panic!("expected ungrouped single-segment project"),
        }
    }

    #[test]
    fn handles_collapsed_group_keys_and_short_repo_names() {
        assert_eq!(project_short_repo_name("acme/widget"), "widget");
        assert_eq!(project_short_repo_name("standalone"), "standalone");

        let p = sample_project("p1", "org/service", Some("Work/"), false, 0, 1);
        assert_eq!(
            project_group_key_and_repo(&p),
            (Some("Work".to_owned()), "service")
        );

        let mut collapsed = HashSet::new();
        collapsed.insert("platform".to_owned());
        assert!(is_group_collapsed(&collapsed, "platform"));
        assert!(!is_group_collapsed(&collapsed, "research"));

        collapsed.insert("research/".to_owned());
        assert!(is_group_collapsed(&collapsed, "research"));
    }

    #[test]
    fn formats_footer_mesh_status_as_online_of_total_machines() {
        let palette = BeepPalette::dark();
        let machines = vec![
            MachineSummary {
                id: "m1".into(),
                name: "build-box".into(),
                online: true,
                is_local: true,
                running_sessions: 2,
                free_disk_bytes: None,
                total_disk_bytes: None,
                platform: Some("linux".into()),
                color_index: 0,
            },
            MachineSummary {
                id: "m2".into(),
                name: "mac-studio".into(),
                online: true,
                is_local: false,
                running_sessions: 0,
                free_disk_bytes: None,
                total_disk_bytes: None,
                platform: Some("macos".into()),
                color_index: 1,
            },
            MachineSummary {
                id: "m3".into(),
                name: "iphone".into(),
                online: false,
                is_local: false,
                running_sessions: 0,
                free_disk_bytes: None,
                total_disk_bytes: None,
                platform: Some("ios".into()),
                color_index: 2,
            },
        ];

        let (ready_label, ready_color) = mesh_status_summary(
            &MeshBanner::Ready {
                machine_name: "build-box".into(),
                online_machines: 2,
            },
            &machines,
            &palette,
        );
        assert_eq!(ready_label, "2 of 3 machines online");
        assert_eq!(ready_color, palette.ok);

        let (opening_label, opening_color) =
            mesh_status_summary(&MeshBanner::Opening, &machines, &palette);
        assert_eq!(opening_label, "Mesh connecting...");
        assert_eq!(opening_color, palette.warn);
    }

    #[test]
    fn main_screen_labels_and_subagent_ordering_match_spec() {
        assert_eq!(MainScreen::default(), MainScreen::Home);
        assert_eq!(MainScreen::Home.label(), "Home");
        assert_eq!(MainScreen::Terminals.label(), "Terminals");
        assert_eq!(MainScreen::Timeline.label(), "Timeline");
        assert_eq!(MainScreen::Projects.label(), "Projects");
        assert_eq!(MainScreen::Machines.label(), "Machines");
        assert_eq!(MainScreen::Settings.label(), "Settings");
        assert_eq!(MainScreen::Session.label(), "Session");

        let projects = vec![sample_project("p1", "acme/widget", None, false, 1, 0)];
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

        let mut row = sample_row("s1", Some("p1"), None);
        assert_eq!(session_row_trailing_timestamp(&row), Some("2m"));
        row.changed_files = 1;
        assert_eq!(session_row_trailing_timestamp(&row), None);

        assert_eq!(
            resolve_sidebar_rail_scene(MainScreen::Home, Some("p1"), &projects),
            RailScene::daily()
        );
        assert_eq!(
            resolve_sidebar_rail_scene(MainScreen::Projects, None, &projects),
            RailScene::daily()
        );
        assert_eq!(
            resolve_sidebar_rail_scene(MainScreen::Projects, Some("p1"), &projects),
            RailScene::for_key("acme/widget")
        );
        assert_eq!(
            resolve_sidebar_rail_scene(MainScreen::Session, Some("custom/repo"), &projects),
            RailScene::for_key("custom/repo")
        );
    }
}
