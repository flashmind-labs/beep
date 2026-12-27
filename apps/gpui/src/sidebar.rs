//! Original Beep left navigation sidebar (`246px`) with macOS traffic-light drag spacer,
//! subtle warm top haze, `Search` (`⌘K`) + primary nav (`Home`, `Terminals`, `Timeline`),
//! `PINNED`, collapsible `PROJECTS` tree, `MACHINES`, `BEEP` (`Settings` `⌘,`), and mesh footer.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use beep_controller::state::MeshBanner;
use beep_controller::{MachineSummary, ProjectSummary, RowStatus, SessionRow};
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    WindowControlArea, div, px,
};

use crate::icons;
use crate::painted_art::{self, RailScene};
use crate::project_menu::ProjectMenus;
use crate::theme::{BeepPalette, RADIUS_SM, chrome_font, label, label_size, sans_font};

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

/// Height of the still Monet backdrop behind the brand and navigation.
pub const TOP_HAZE_HEIGHT_PX: f32 = painted_art::RAIL_BACKDROP_HEIGHT_PX;

/// Fixed height of primary navigation rows (`Search`, `Home`, `Terminals`, `Timeline`, `Settings`).
pub const NAV_ROW_HEIGHT_PX: f32 = 28.0;

/// Fixed height of project and machine rows (`26px`).
pub const ITEM_ROW_HEIGHT_PX: f32 = 26.0;

/// Fixed height of collapsible group heading rows (`> org/`).
pub const GROUP_ROW_HEIGHT_PX: f32 = 25.0;

/// Fixed height of session rows in scoped session lists.
pub const SESSION_ROW_HEIGHT_PX: f32 = 34.0;

/// Fixed height of the bordered bottom mesh status footer bar (`36px`).
pub const STATUS_BAR_HEIGHT_PX: f32 = 36.0;

/// Keyboard shortcut hint shown on the `Search` row.
pub const SHORTCUT_SEARCH: &str = "⌘K";

/// Shortcut chip label for `New conversation`.
pub const SHORTCUT_NEW: &str = "⌘N";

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
    /// The right-click menus of the project rows.
    pub project_menus: Option<ProjectMenus>,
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
            project_menus: None,
        }
    }
}

/// Snapshot props needed to render the Beep sidebar for the current frame.
pub struct SidebarProps<'a> {
    pub active_screen: MainScreen,
    pub width_px: Option<f32>,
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
/// prefix before `'/'` when `group` is `None`), or `(None, label)` for ungrouped names.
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
            project_short_repo_name(project.label()),
        );
    }

    if let Some((org, repo)) = project.label().trim().split_once('/') {
        let org = org.trim();
        let repo = repo.trim();
        if !org.is_empty() && !repo.is_empty() {
            return (Some(org.to_owned()), repo);
        }
    }

    (None, project.label().trim())
}

fn has_custom_group(project: &ProjectSummary) -> bool {
    project
        .group
        .as_deref()
        .is_some_and(|g| !g.trim().trim_matches('/').is_empty())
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
                    if has_custom_group(project) {
                        group.label.clone_from(&key);
                    }
                    group.total_active_count += project.active_count;
                    group.items.push(SidebarGroupedProject {
                        project,
                        short_name,
                    });
                }
            } else {
                let node_idx = nodes.len();
                let label = if has_custom_group(project) {
                    key.clone()
                } else {
                    format!("{key}/")
                };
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
    mesh_status_summary_counts(banner, total, online_from_list, palette)
}

fn mesh_status_summary_counts(
    banner: &MeshBanner,
    total: usize,
    online_from_list: usize,
    palette: &BeepPalette,
) -> (String, Hsla) {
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

struct DualSidebarHasher {
    lo: u64,
    hi: u64,
}

impl DualSidebarHasher {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
    const FX_SEED: u64 = 0x9e37_79b9_7f4a_7c15;
    const FX_MUL: u64 = 0x517c_c1b7_2722_0a95;

    const fn new() -> Self {
        Self {
            lo: Self::FNV_OFFSET,
            hi: Self::FX_SEED,
        }
    }

    fn write_u8(&mut self, byte: u8) {
        self.lo ^= byte as u64;
        self.lo = self.lo.wrapping_mul(Self::FNV_PRIME);
        self.hi = (self.hi.rotate_left(5) ^ (byte as u64)).wrapping_mul(Self::FX_MUL);
    }

    fn write_bool(&mut self, flag: bool) {
        self.write_u8(u8::from(flag));
    }

    fn write_u64(&mut self, val: u64) {
        for b in val.to_le_bytes() {
            self.write_u8(b);
        }
        self.hi = (self.hi.rotate_left(13) ^ val).wrapping_mul(Self::FX_MUL);
    }

    fn write_usize(&mut self, val: usize) {
        self.write_u64(val as u64);
    }

    fn write_str(&mut self, s: &str) {
        self.write_usize(s.len());
        for &b in s.as_bytes() {
            self.write_u8(b);
        }
    }

    fn write_opt_str(&mut self, opt: Option<&str>) {
        match opt {
            Some(s) => {
                self.write_u8(1);
                self.write_str(s);
            }
            None => self.write_u8(0),
        }
    }

    const fn finish(self) -> (u64, u64) {
        (self.lo, self.hi)
    }
}

fn sidebar_status_tag(status: RowStatus) -> u8 {
    match status {
        RowStatus::NeedsYou => 1,
        RowStatus::Failed => 2,
        RowStatus::Working => 3,
        RowStatus::Unread => 4,
        RowStatus::Idle => 5,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SidebarFingerprint {
    projects_len: usize,
    sessions_len: usize,
    machines_len: usize,
    hash_lo: u64,
    hash_hi: u64,
}

impl SidebarFingerprint {
    fn compute(
        projects: &[ProjectSummary],
        sessions: &[SessionRow],
        machines: &[MachineSummary],
    ) -> Self {
        let mut h = DualSidebarHasher::new();
        h.write_usize(projects.len());
        h.write_usize(sessions.len());
        h.write_usize(machines.len());

        if let Some(first) = projects.first() {
            h.write_str(&first.id);
        }
        if let Some(last) = projects.last() {
            h.write_str(&last.id);
        }
        if let Some(first) = sessions.first() {
            h.write_str(&first.id);
        }
        if let Some(mid) = sessions.get(sessions.len() / 2) {
            h.write_str(&mid.id);
        }
        if let Some(last) = sessions.last() {
            h.write_str(&last.id);
        }
        if let Some(first) = machines.first() {
            h.write_str(&first.id);
        }
        if let Some(last) = machines.last() {
            h.write_str(&last.id);
        }

        for p in projects {
            h.write_str(&p.id);
            h.write_str(p.label());
            h.write_bool(p.pinned);
            h.write_opt_str(p.group.as_deref());
            h.write_usize(p.active_count);
            h.write_usize(p.needs_you_count);
            h.write_u8(p.color_index);
            h.write_usize(p.machine_count);
        }

        for s in sessions {
            h.write_str(&s.id);
            h.write_opt_str(s.project_id.as_deref());
            h.write_str(&s.machine_id);
            h.write_bool(s.is_running);
            h.write_u8(sidebar_status_tag(s.status));
        }

        for m in machines {
            h.write_str(&m.id);
            h.write_str(&m.name);
            h.write_bool(m.online);
            h.write_usize(m.running_sessions);
            h.write_u8(m.color_index);
        }

        let (hash_lo, hash_hi) = h.finish();
        Self {
            projects_len: projects.len(),
            sessions_len: sessions.len(),
            machines_len: machines.len(),
            hash_lo,
            hash_hi,
        }
    }
}

struct CachedSidebarProject {
    id: String,
    display_label: SharedString,
    element_id: ElementId,
    color_index: u8,
    active_count_label: Option<SharedString>,
}

struct CachedSidebarGroup {
    key: String,
    key_with_slash: String,
    label: SharedString,
    is_custom_group: bool,
    element_id: ElementId,
    items: Vec<CachedSidebarProject>,
    total_active_count: usize,
    total_active_label: Option<SharedString>,
}

enum CachedProjectTreeNode {
    Group(CachedSidebarGroup),
    Ungrouped(CachedSidebarProject),
}

struct CachedSidebarMachine {
    id: String,
    name: SharedString,
    element_id: ElementId,
    online: bool,
    color_index: u8,
    running_label: Option<SharedString>,
}

struct CachedSidebarModel {
    fingerprint: SidebarFingerprint,
    generation: u64,
    no_projects_at_all: bool,
    pinned: Vec<CachedSidebarProject>,
    project_tree: Vec<CachedProjectTreeNode>,
    machines: Vec<CachedSidebarMachine>,
    online_machines_count: usize,
    project_name_by_id: HashMap<String, String>,
    #[allow(dead_code)]
    project_session_counts: HashMap<String, usize>,
    #[allow(dead_code)]
    machine_session_counts: HashMap<String, usize>,
}

impl CachedSidebarModel {
    fn build(
        fingerprint: SidebarFingerprint,
        generation: u64,
        projects: &[ProjectSummary],
        sessions: &[SessionRow],
        machines: &[MachineSummary],
    ) -> Self {
        let mut pinned = Vec::new();
        let mut project_tree: Vec<CachedProjectTreeNode> = Vec::new();
        let mut group_indices: HashMap<String, usize> = HashMap::new();
        let mut project_name_by_id: HashMap<String, String> =
            HashMap::with_capacity(projects.len());

        for project in projects {
            project_name_by_id
                .entry(project.id.clone())
                .or_insert_with(|| project.name.clone());

            let active_count_label = (project.active_count > 0)
                .then(|| SharedString::from(project.active_count.to_string()));

            if project.pinned {
                pinned.push(CachedSidebarProject {
                    id: project.id.clone(),
                    display_label: SharedString::from(project.label().to_owned()),
                    element_id: ElementId::Name(SharedString::from(format!(
                        "sidebar-pinned-{}",
                        project.id
                    ))),
                    color_index: project.color_index,
                    active_count_label,
                });
                continue;
            }

            let has_explicit_group = has_custom_group(project);
            let (group_key, short_name) = project_group_key_and_repo(project);
            if let Some(key) = group_key {
                let item = CachedSidebarProject {
                    id: project.id.clone(),
                    display_label: SharedString::from(short_name.to_owned()),
                    element_id: ElementId::Name(SharedString::from(format!(
                        "sidebar-project-{}",
                        project.id
                    ))),
                    color_index: project.color_index,
                    active_count_label,
                };

                if let Some(&node_idx) = group_indices.get(&key) {
                    if let CachedProjectTreeNode::Group(ref mut group) = project_tree[node_idx] {
                        group.total_active_count += project.active_count;
                        group.is_custom_group |= has_explicit_group;
                        group.items.push(item);
                    }
                } else {
                    let node_idx = project_tree.len();
                    let key_with_slash = format!("{key}/");
                    let label = SharedString::from(key_with_slash.clone());
                    let element_id =
                        ElementId::Name(SharedString::from(format!("sidebar-group-{key}")));
                    group_indices.insert(key.clone(), node_idx);
                    project_tree.push(CachedProjectTreeNode::Group(CachedSidebarGroup {
                        key,
                        key_with_slash,
                        label,
                        is_custom_group: has_explicit_group,
                        element_id,
                        items: vec![item],
                        total_active_count: project.active_count,
                        total_active_label: None,
                    }));
                }
            } else {
                project_tree.push(CachedProjectTreeNode::Ungrouped(CachedSidebarProject {
                    id: project.id.clone(),
                    display_label: SharedString::from(project.label().to_owned()),
                    element_id: ElementId::Name(SharedString::from(format!(
                        "sidebar-project-{}",
                        project.id
                    ))),
                    color_index: project.color_index,
                    active_count_label,
                }));
            }
        }

        for node in &mut project_tree {
            if let CachedProjectTreeNode::Group(group) = node {
                // Orgs read `org/`; a user-made group has no trailing slash.
                if group.is_custom_group {
                    group.label = SharedString::from(group.key.clone());
                }
                if group.total_active_count > 0 {
                    group.total_active_label =
                        Some(SharedString::from(group.total_active_count.to_string()));
                }
            }
        }

        let mut project_session_counts: HashMap<String, usize> =
            HashMap::with_capacity(projects.len());
        let mut machine_session_counts: HashMap<String, usize> =
            HashMap::with_capacity(machines.len());

        for session in sessions {
            if let Some(ref pid) = session.project_id {
                *project_session_counts.entry(pid.clone()).or_insert(0) += 1;
            }
            if session.is_running || session.status == RowStatus::Working {
                *machine_session_counts
                    .entry(session.machine_id.clone())
                    .or_insert(0) += 1;
            }
        }

        let mut online_machines_count = 0usize;
        let mut cached_machines = Vec::with_capacity(machines.len());
        for machine in machines {
            if machine.online {
                online_machines_count += 1;
            }
            let running_label = (machine.running_sessions > 0)
                .then(|| SharedString::from(machine.running_sessions.to_string()));
            cached_machines.push(CachedSidebarMachine {
                id: machine.id.clone(),
                name: SharedString::from(machine.name.clone()),
                element_id: ElementId::Name(SharedString::from(format!(
                    "sidebar-machine-{}",
                    machine.id
                ))),
                online: machine.online,
                color_index: machine.color_index,
                running_label,
            });
        }

        Self {
            fingerprint,
            generation,
            no_projects_at_all: projects.is_empty(),
            pinned,
            project_tree,
            machines: cached_machines,
            online_machines_count,
            project_name_by_id,
            project_session_counts,
            machine_session_counts,
        }
    }

    fn resolve_rail_scene(
        &self,
        active_screen: MainScreen,
        selected_project: Option<&str>,
    ) -> RailScene {
        match selected_project
            .map(str::trim)
            .filter(|id| !id.is_empty() && active_screen != MainScreen::Home)
        {
            Some(sel) => {
                let key = self.project_name_by_id.get(sel).map_or(sel, String::as_str);
                RailScene::for_key(key)
            }
            None => RailScene::daily(),
        }
    }
}

thread_local! {
    static SIDEBAR_MODEL_CACHE: RefCell<Option<CachedSidebarModel>> = const { RefCell::new(None) };
}

fn with_cached_sidebar_model<R>(
    projects: &[ProjectSummary],
    sessions: &[SessionRow],
    machines: &[MachineSummary],
    f: impl FnOnce(&CachedSidebarModel) -> R,
) -> R {
    let fp = SidebarFingerprint::compute(projects, sessions, machines);
    SIDEBAR_MODEL_CACHE.with(|cell| {
        let hit = cell
            .borrow()
            .as_ref()
            .is_some_and(|cached| cached.fingerprint == fp);
        if !hit {
            let next_gen = cell
                .borrow()
                .as_ref()
                .map_or(1, |cached| cached.generation.wrapping_add(1));
            let built = CachedSidebarModel::build(fp, next_gen, projects, sessions, machines);
            *cell.borrow_mut() = Some(built);
        }
        let borrow = cell.borrow();
        let model = borrow
            .as_ref()
            .expect("sidebar model cache populated before borrow");
        f(model)
    })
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

/// Renders the left navigation sidebar (`246px` by default, or `props.width_px` when resized).
pub fn render_sidebar(props: SidebarProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let sidebar_width_px = props.width_px.unwrap_or(SIDEBAR_WIDTH_PX);
    let attention_count = props.attention_count.unwrap_or(0);

    with_cached_sidebar_model(props.projects, props.sessions, props.machines, |model| {
        let _rail_scene = model.resolve_rail_scene(props.active_screen, props.selected_project);
        let haze_backdrop = palette
            .paints()
            .then(|| painted_art::render_haze_backdrop(palette.dark));

        let titlebar_spacer = div()
            .id("sidebar-macos-titlebar-spacer")
            .w_full()
            .h(px(TITLEBAR_SPACER_HEIGHT_PX))
            .flex_shrink_0()
            .window_control_area(WindowControlArea::Drag);

        let brand_row = render_brand_row(&palette, Rc::clone(&props.handlers.on_toggle_sidebar));

        let primary_nav = render_primary_nav(
            props.active_screen,
            attention_count,
            props.terminals_count,
            &palette,
            Rc::clone(&props.handlers.on_new_session),
            Rc::clone(&props.handlers.on_open_palette),
            Rc::clone(&props.handlers.on_navigate),
        );

        let mut scroll_content = div()
            .w_full()
            .px(px(8.0))
            .pb(px(10.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(primary_nav);

        if !model.pinned.is_empty() {
            scroll_content = scroll_content.child(render_pinned_section(
                &model.pinned,
                props.active_screen,
                props.selected_project,
                &palette,
                &props.handlers,
            ));
        }

        scroll_content = scroll_content
            .child(render_projects_section(
                model.no_projects_at_all,
                &model.project_tree,
                props.active_screen,
                props.selected_project,
                props.collapsed_groups,
                &palette,
                &props.handlers,
            ))
            .child(render_machines_section(
                &model.machines,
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
            model.machines.len(),
            model.online_machines_count,
            &palette,
            Rc::clone(&props.handlers.on_add_machine),
        );

        div()
            .id("beep-sidebar")
            .relative()
            .w(px(sidebar_width_px))
            .flex_shrink_0()
            .h_full()
            .bg(palette.bg_sidebar)
            .overflow_hidden()
            .flex()
            .flex_col()
            .children(haze_backdrop)
            .child(titlebar_spacer)
            .child(brand_row)
            .child(scroll_area)
            .child(footer)
            .into_any_element()
    })
}

/// Resolves the green/muted connectivity dot color for a machine in the sidebar (`palette.ok` when
/// online, `palette.dim` when offline).
pub fn sidebar_machine_dot_color(online: bool, palette: &BeepPalette) -> Hsla {
    if online { palette.ok } else { palette.dim }
}

fn sidebar_active_fill(palette: &BeepPalette) -> Hsla {
    palette.fg.opacity(0.10)
}

/// The edge of the current row. Calm marks it by its fill alone.
fn sidebar_mark(palette: &BeepPalette) -> Hsla {
    if palette.paints() {
        palette.accent
    } else {
        palette.accent.opacity(0.)
    }
}

fn sidebar_hover_fill(palette: &BeepPalette) -> Hsla {
    palette.fg.opacity(0.06)
}

fn sidebar_ctl_fill(palette: &BeepPalette) -> Hsla {
    palette.fg.opacity(0.07)
}

fn sidebar_kbd_fill(palette: &BeepPalette) -> Hsla {
    palette.fg.opacity(0.09)
}

fn sidebar_item_color(active: bool, palette: &BeepPalette) -> Hsla {
    if active {
        palette.fg
    } else {
        palette.fg.opacity(0.86)
    }
}

fn render_project_dot(color: Hsla) -> AnyElement {
    div()
        .w(px(6.0))
        .h(px(6.0))
        .flex_shrink_0()
        .rounded(px(RADIUS_SM))
        .bg(color)
        .into_any_element()
}

fn render_status_dot(color: Hsla) -> AnyElement {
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
    let hover_bg = sidebar_ctl_fill(&palette);

    let collapse_btn = div()
        .id("sidebar-collapse-btn")
        .w(px(32.0))
        .h(px(32.0))
        .flex_shrink_0()
        .rounded(px(RADIUS_SM))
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
            16.0,
            palette.muted,
        ));

    div()
        .w_full()
        .flex_shrink_0()
        .px(px(14.0))
        .pb(px(10.0))
        .window_control_area(WindowControlArea::Drag)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .font_family(chrome_font())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(16.0))
                .text_color(palette.fg)
                .child("Beep"),
        )
        .child(collapse_btn)
        .into_any_element()
}

fn render_primary_nav(
    active_screen: MainScreen,
    attention_count: usize,
    terminals_count: usize,
    palette: &BeepPalette,
    on_new_session: SidebarAction,
    on_open_palette: SidebarAction,
    on_navigate: NavigateAction,
) -> AnyElement {
    let palette = *palette;

    let home_trailing = (attention_count > 0).then(|| render_hot_count(attention_count, &palette));
    let terms_trailing =
        (terminals_count > 0).then(|| render_muted_count(terminals_count, &palette));

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(1.0))
        .child(render_action_nav_row(
            "sidebar-nav-new",
            icons::render_glyph(icons::UiGlyph::Write, 14.0, palette.muted),
            "New conversation",
            SHORTCUT_NEW,
            &palette,
            on_new_session,
        ))
        .child(render_action_nav_row(
            "sidebar-nav-search",
            icons::search(palette.muted),
            "Search",
            SHORTCUT_SEARCH,
            &palette,
            on_open_palette,
        ))
        .child(render_screen_nav_row(
            "sidebar-nav-home",
            MainScreen::Home,
            active_screen == MainScreen::Home,
            icons::home(nav_icon_color(active_screen == MainScreen::Home, &palette)),
            home_trailing,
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

/// A link that acts at once instead of opening a page.
fn render_action_nav_row(
    id: &'static str,
    icon: AnyElement,
    name: &'static str,
    shortcut: &'static str,
    palette: &BeepPalette,
    on_click: SidebarAction,
) -> AnyElement {
    let hover_bg = sidebar_hover_fill(palette);

    div()
        .id(id)
        .w_full()
        .h(px(NAV_ROW_HEIGHT_PX))
        .px(px(8.0))
        .rounded(px(RADIUS_SM))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(icon)
                .child(
                    div()
                        .truncate()
                        .font_family(sans_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(13.0))
                        .text_color(sidebar_item_color(false, palette))
                        .child(name),
                ),
        )
        .child(render_shortcut_chip(shortcut, palette))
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
    let text_color = sidebar_item_color(is_active, &palette);

    let mut row = div()
        .id(id)
        .w_full()
        .h(px(NAV_ROW_HEIGHT_PX))
        .rounded(px(RADIUS_SM))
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
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(13.0))
                        .text_color(text_color)
                        .child(target.label()),
                ),
        );

    if is_active {
        row = row
            .pl(px(6.0))
            .pr(px(8.0))
            .border_l_2()
            .border_color(sidebar_mark(&palette))
            .bg(active_bg);
    } else {
        row = row.px(px(8.0)).hover(move |s| s.bg(hover_bg));
    }

    if let Some(badge) = trailing {
        row = row.child(badge);
    }

    row.into_any_element()
}

fn render_pinned_section(
    pinned: &[CachedSidebarProject],
    active_screen: MainScreen,
    selected_project: Option<&str>,
    palette: &BeepPalette,
    handlers: &SidebarHandlers,
) -> AnyElement {
    let mut section = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(1.0))
        .child(render_section_header("Pinned", None, None, palette));

    for project in pinned {
        let is_selected = is_project_selected(active_screen, selected_project, &project.id);
        section = section.child(render_project_row(
            project,
            false,
            is_selected,
            palette,
            handlers,
        ));
    }

    section.into_any_element()
}

fn render_projects_section(
    no_projects_at_all: bool,
    tree: &[CachedProjectTreeNode],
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
        .flex()
        .flex_col()
        .gap(px(1.0))
        .child(render_section_header(
            "Projects",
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
            CachedProjectTreeNode::Group(group) => {
                let collapsed = collapsed_groups.contains(&group.key)
                    || collapsed_groups.contains(&group.key_with_slash);
                let holds_selected = collapsed
                    && selected_project
                        .is_some_and(|sel| group.items.iter().any(|item| item.id == sel))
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
                            is_project_selected(active_screen, selected_project, &item.id);
                        section = section.child(render_project_row(
                            item,
                            true,
                            is_selected,
                            palette,
                            handlers,
                        ));
                    }
                }
            }
            CachedProjectTreeNode::Ungrouped(project) => {
                let is_selected = is_project_selected(active_screen, selected_project, &project.id);
                section = section.child(render_project_row(
                    project,
                    false,
                    is_selected,
                    palette,
                    handlers,
                ));
            }
        }
    }

    section.into_any_element()
}

fn render_group_heading_row(
    group: &CachedSidebarGroup,
    collapsed: bool,
    holds_selected: bool,
    palette: &BeepPalette,
    on_toggle_group: ToggleGroupAction,
) -> AnyElement {
    let palette = *palette;
    let group_key = group.key.clone();
    let row_id = group.element_id.clone();
    let label_color = if holds_selected {
        palette.fg
    } else {
        palette.muted
    };

    let active_bg = sidebar_active_fill(&palette);

    let mut left = div()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(icons::chevron(!collapsed, palette.dim));

    if group.is_custom_group {
        left = left.child(icons::render_glyph(
            icons::UiGlyph::Folder,
            12.0,
            palette.dim,
        ));
    }

    left = left.child(
        div()
            .min_w_0()
            .truncate()
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(11.5))
            .child(group.label.clone()),
    );

    let mut row = div()
        .id(row_id)
        .w_full()
        .mt(px(2.0))
        .h(px(GROUP_ROW_HEIGHT_PX))
        .rounded(px(RADIUS_SM))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .text_color(label_color)
        .on_click(move |_, window, cx| on_toggle_group(group_key.clone(), window, cx))
        .child(left);

    if holds_selected {
        row = row
            .pl(px(6.0))
            .pr(px(8.0))
            .border_l_2()
            .border_color(sidebar_mark(&palette))
            .bg(active_bg);
    } else {
        row = row.px(px(8.0)).hover(move |s| s.text_color(palette.fg));
    }

    if collapsed && let Some(ref count_label) = group.total_active_label {
        row = row.child(render_muted_count_label(count_label.clone(), &palette));
    }

    row.into_any_element()
}

fn render_project_row(
    project: &CachedSidebarProject,
    indented: bool,
    is_selected: bool,
    palette: &BeepPalette,
    handlers: &SidebarHandlers,
) -> AnyElement {
    let palette = *palette;
    let active_bg = sidebar_active_fill(&palette);
    let hover_bg = sidebar_hover_fill(&palette);
    let project_id = project.id.clone();
    let on_select_project = Rc::clone(&handlers.on_select_project);
    let row_id = project.element_id.clone();
    let base_left_pad = if indented { 18.0 } else { 8.0 };
    let text_color = sidebar_item_color(is_selected, &palette);

    let mut row = div()
        .id(row_id)
        .w_full()
        .h(px(ITEM_ROW_HEIGHT_PX))
        .rounded(px(RADIUS_SM))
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
                .child(render_project_dot(BeepPalette::swatch(project.color_index)))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(sans_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(12.5))
                        .text_color(text_color)
                        .child(project.display_label.clone()),
                ),
        );

    if is_selected {
        row = row
            .pl(px(base_left_pad - 2.0))
            .pr(px(8.0))
            .border_l_2()
            .border_color(sidebar_mark(&palette))
            .bg(active_bg);
    } else {
        row = row
            .pl(px(base_left_pad))
            .pr(px(8.0))
            .hover(move |s| s.bg(hover_bg));
    }

    if let Some(ref count_label) = project.active_count_label {
        row = row.child(render_muted_count_label(count_label.clone(), &palette));
    }

    match handlers.project_menus.clone() {
        Some(menus) => {
            let id = project.id.clone();
            row.context_menu(move |menu, _, _| menus.row(menu, &id))
                .into_any_element()
        }
        None => row.into_any_element(),
    }
}

fn render_machines_section(
    machines: &[CachedSidebarMachine],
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
        .flex()
        .flex_col()
        .gap(px(1.0))
        .child(render_section_header(
            "Machines",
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
    machine: &CachedSidebarMachine,
    is_selected: bool,
    palette: &BeepPalette,
    on_select_machine: MachineSelectAction,
) -> AnyElement {
    let palette = *palette;
    let active_bg = sidebar_active_fill(&palette);
    let hover_bg = sidebar_hover_fill(&palette);
    let machine_id = machine.id.clone();
    let row_id = machine.element_id.clone();
    let text_color = sidebar_item_color(is_selected, &palette);
    let _ = machine.color_index;

    let mut row = div()
        .id(row_id)
        .w_full()
        .h(px(ITEM_ROW_HEIGHT_PX))
        .rounded(px(RADIUS_SM))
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
                .child(render_status_dot(sidebar_machine_dot_color(
                    machine.online,
                    &palette,
                )))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(sans_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(12.5))
                        .text_color(text_color)
                        .child(machine.name.clone()),
                ),
        );

    if is_selected {
        row = row
            .pl(px(6.0))
            .pr(px(8.0))
            .border_l_2()
            .border_color(sidebar_mark(&palette))
            .bg(active_bg);
    } else {
        row = row.px(px(8.0)).hover(move |s| s.bg(hover_bg));
    }

    if let Some(ref count_label) = machine.running_label {
        row = row.child(render_muted_count_label(count_label.clone(), &palette));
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
        .flex()
        .flex_col()
        .gap(px(1.0))
        .child(render_section_header("Beep", None, None, palette))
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
    let hover_bg = sidebar_ctl_fill(&palette);

    let title = div()
        .font_family(chrome_font())
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(label_size()))
        .text_color(palette.fg)
        .child(label(title));
    let title_el = if let Some((id, action)) = on_title {
        title
            .id(id)
            .cursor_pointer()
            .hover(|s| s.opacity(0.8))
            .on_click(move |_, window, cx| action(window, cx))
            .into_any_element()
    } else {
        title.into_any_element()
    };

    let mut header = div()
        .w_full()
        .min_h(px(18.0))
        .mb(px(3.0))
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
                .rounded(px(RADIUS_SM))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .flex()
                .items_center()
                .justify_center()
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    plus_action(window, cx);
                })
                .child(icons::render_glyph(
                    icons::UiGlyph::Plus,
                    12.0,
                    palette.muted,
                )),
        );
    }

    header.into_any_element()
}

fn render_footer_bar(
    banner: &MeshBanner,
    total_machines: usize,
    online_machines: usize,
    palette: &BeepPalette,
    on_add_machine: SidebarAction,
) -> AnyElement {
    let palette = *palette;
    let hover_bg = sidebar_ctl_fill(&palette);
    let (status_label, dot_color) =
        mesh_status_summary_counts(banner, total_machines, online_machines, &palette);
    let show_dot = status_label != "No machines linked";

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
        .on_click(move |_, window, cx| on_add_machine(window, cx))
        .child(icons::render_glyph(
            icons::UiGlyph::Plus,
            12.0,
            palette.muted,
        ));

    let status_text = if let Some((online_num, rest)) = status_label.split_once(" of ") {
        div()
            .min_w_0()
            .flex()
            .items_center()
            .font_family(chrome_font())
            .text_size(px(11.0))
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.fg)
                    .child(SharedString::from(online_num.to_owned())),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::NORMAL)
                    .text_color(palette.muted)
                    .child(SharedString::from(format!(" of {rest}"))),
            )
            .into_any_element()
    } else {
        div()
            .min_w_0()
            .truncate()
            .font_family(chrome_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(11.0))
            .text_color(palette.muted)
            .child(SharedString::from(status_label))
            .into_any_element()
    };

    let mut left = div().min_w_0().flex().items_center().gap(px(6.0));
    if show_dot {
        left = left.child(render_status_dot(dot_color));
    }
    left = left.child(status_text);

    div()
        .h(px(STATUS_BAR_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(16.0))
        .border_t_1()
        .border_color(palette.fg.opacity(0.07))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(left)
        .child(add_btn)
        .into_any_element()
}

fn render_shortcut_chip(label: &'static str, palette: &BeepPalette) -> AnyElement {
    div()
        .flex_shrink_0()
        .h(px(16.0))
        .px(px(4.5))
        .rounded(px(RADIUS_SM))
        .bg(sidebar_kbd_fill(palette))
        .flex()
        .items_center()
        .font_family(chrome_font())
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(10.5))
        .text_color(palette.muted)
        .child(label)
        .into_any_element()
}

fn render_hot_count(count: usize, palette: &BeepPalette) -> AnyElement {
    div()
        .flex_shrink_0()
        .h(px(17.0))
        .px(px(6.0))
        .rounded_full()
        .bg(palette.hot)
        .flex()
        .items_center()
        .justify_center()
        .font_family(chrome_font())
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(11.0))
        .text_color(palette.bg_sidebar)
        .child(SharedString::from(count.to_string()))
        .into_any_element()
}

fn render_muted_count(count: usize, palette: &BeepPalette) -> AnyElement {
    render_muted_count_label(SharedString::from(count.to_string()), palette)
}

fn render_muted_count_label(label: SharedString, palette: &BeepPalette) -> AnyElement {
    div()
        .flex_shrink_0()
        .font_family(chrome_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(11.0))
        .text_color(palette.dim)
        .child(label)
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
        let project_matches = q.is_empty()
            || project.label().to_ascii_lowercase().contains(&q)
            || project.name.to_ascii_lowercase().contains(&q);
        let raw_sessions = by_project
            .remove(&Some(project.id.as_str()))
            .unwrap_or_default();
        let ordered = order_with_subagents(&raw_sessions, &q, project_matches);

        if q.is_empty() || project_matches || !ordered.is_empty() {
            groups.push(SidebarProjectGroup {
                project_id: Some(project.id.as_str()),
                name: project.label().to_owned(),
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
        CachedProjectTreeNode, CachedSidebarModel, ITEM_ROW_HEIGHT_PX, MACOS_TITLEBAR_SPACER_PX,
        MainScreen, NAV_ROW_HEIGHT_PX, ProjectTreeNode, SIDEBAR_WIDTH_PX, STATUS_BAR_HEIGHT_PX,
        SidebarFingerprint, TOP_HAZE_HEIGHT_PX, build_sidebar_groups, group_project_refs_tree,
        is_group_collapsed, mesh_status_summary, project_group_key_and_repo,
        project_short_repo_name, resolve_sidebar_rail_scene, session_row_trailing_timestamp,
        sidebar_machine_dot_color, split_pinned_projects, with_cached_sidebar_model,
    };
    use crate::painted_art::RailScene;
    use crate::theme::BeepPalette;
    use beep_controller::state::MeshBanner;
    use beep_controller::{MachineSummary, ProjectSummary, RowStatus, SessionRow};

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
            primary_machine_name: None,
            synced: false,
            last_activity_ms: 0,
            display_name: None,
            url: None,
            harnesses: None,
        }
    }

    fn sample_row(id: &str, project_id: Option<&str>, parent_id: Option<&str>) -> SessionRow {
        SessionRow {
            is_idle: false,
            manager: false,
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
        assert_eq!(STATUS_BAR_HEIGHT_PX, 36.0);
        assert_eq!(TOP_HAZE_HEIGHT_PX, 140.0);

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
                assert_eq!(group.label, "platform");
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
                agents: None,
                node: None,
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
                agents: None,
                node: None,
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
                agents: None,
                node: None,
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
        assert_eq!(sidebar_machine_dot_color(true, &palette), palette.ok);
        assert_eq!(sidebar_machine_dot_color(false, &palette), palette.dim);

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

    #[test]
    fn cached_sidebar_model_matches_uncached_tree_and_invalidates_on_mutations() {
        let mut projects = vec![
            sample_project("p1", "acme/widget", Some("Core"), true, 2, 0),
            sample_project("p2", "platform/engine", Some("platform"), false, 3, 4),
            sample_project("p3", "platform/router", None, false, 1, 5),
            sample_project("p4", "scratchpad", None, false, 0, 7),
        ];

        let mut s1 = sample_row("s1", Some("p1"), None);
        s1.is_running = true;
        s1.status = RowStatus::Working;
        let mut s2 = sample_row("s2", Some("p2"), None);
        s2.is_running = true;
        s2.status = RowStatus::Working;
        let s3 = sample_row("s3", Some("p2"), None);
        let mut sessions = vec![s1, s2, s3];

        let mut machines = vec![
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
                agents: None,
                node: None,
            },
            MachineSummary {
                id: "m2".into(),
                name: "mac-studio".into(),
                online: false,
                is_local: false,
                running_sessions: 0,
                free_disk_bytes: None,
                total_disk_bytes: None,
                platform: Some("macos".into()),
                color_index: 1,
                agents: None,
                node: None,
            },
        ];

        let (uncached_pinned, uncached_unpinned) = split_pinned_projects(&projects);
        let uncached_tree = group_project_refs_tree(&uncached_unpinned);

        let initial_gen = with_cached_sidebar_model(&projects, &sessions, &machines, |model| {
            assert_eq!(model.pinned.len(), uncached_pinned.len());
            assert_eq!(model.pinned[0].id, uncached_pinned[0].id);
            assert_eq!(
                model.pinned[0].display_label.as_ref(),
                uncached_pinned[0].name
            );
            assert_eq!(model.pinned[0].active_count_label.as_deref(), Some("2"));

            assert_eq!(model.project_tree.len(), uncached_tree.len());
            match (&model.project_tree[0], &uncached_tree[0]) {
                (CachedProjectTreeNode::Group(cg), ProjectTreeNode::Group(ug)) => {
                    assert_eq!(cg.key, ug.key);
                    assert_eq!(cg.label.as_ref(), ug.label);
                    assert_eq!(cg.total_active_count, ug.total_active_count);
                    assert_eq!(cg.total_active_label.as_deref(), Some("4"));
                    let cached_short: Vec<&str> =
                        cg.items.iter().map(|i| i.display_label.as_ref()).collect();
                    let uncached_short: Vec<&str> = ug.items.iter().map(|i| i.short_name).collect();
                    assert_eq!(cached_short, uncached_short);
                }
                _ => panic!("expected matching platform group"),
            }
            match (&model.project_tree[1], &uncached_tree[1]) {
                (CachedProjectTreeNode::Ungrouped(cp), ProjectTreeNode::Ungrouped(up)) => {
                    assert_eq!(cp.id, up.id);
                    assert_eq!(cp.display_label.as_ref(), up.name);
                }
                _ => panic!("expected matching ungrouped project"),
            }

            assert_eq!(model.online_machines_count, 1);
            assert_eq!(model.project_session_counts.get("p1"), Some(&1));
            assert_eq!(model.project_session_counts.get("p2"), Some(&2));
            assert_eq!(model.machine_session_counts.get("m1"), Some(&2));
            assert_eq!(
                model.resolve_rail_scene(MainScreen::Projects, Some("p2")),
                resolve_sidebar_rail_scene(MainScreen::Projects, Some("p2"), &projects)
            );
            model.generation
        });

        // Fresh clones with identical content must hit the cache without rebuilding.
        let hit_gen = with_cached_sidebar_model(
            &projects.clone(),
            &sessions.clone(),
            &machines.clone(),
            |model| model.generation,
        );
        assert_eq!(hit_gen, initial_gen);

        // Mutating a session's running status invalidates and updates machine running counts.
        sessions[2].is_running = true;
        sessions[2].status = RowStatus::Working;
        let after_session_gen =
            with_cached_sidebar_model(&projects, &sessions, &machines, |model| {
                assert_eq!(model.machine_session_counts.get("m1"), Some(&3));
                model.generation
            });
        assert_ne!(after_session_gen, hit_gen);

        // Mutating a project's pin state invalidates and regroups pinned vs tree items.
        projects[3].pinned = true;
        let after_project_gen =
            with_cached_sidebar_model(&projects, &sessions, &machines, |model| {
                assert_eq!(model.pinned.len(), 2);
                assert_eq!(model.project_tree.len(), 1);
                model.generation
            });
        assert_ne!(after_project_gen, after_session_gen);

        // Mutating machine online status invalidates and updates online count.
        machines[1].online = true;
        let after_machine_gen =
            with_cached_sidebar_model(&projects, &sessions, &machines, |model| {
                assert_eq!(model.online_machines_count, 2);
                model.generation
            });
        assert_ne!(after_machine_gen, after_project_gen);
    }
    #[test]
    fn org_groups_keep_trailing_slash_and_custom_groups_do_not() {
        let projects = vec![
            sample_project("p1", "acme/widget", None, true, 2, 0),
            sample_project("p2", "platform/engine", None, false, 3, 1),
            sample_project("p3", "platform/router", None, false, 0, 2),
            sample_project("p4", "tools/lint", Some("Work"), false, 0, 3),
        ];
        let model = CachedSidebarModel::build(
            SidebarFingerprint::compute(&projects, &[], &[]),
            1,
            &projects,
            &[],
            &[],
        );

        assert_eq!(model.pinned[0].display_label.as_ref(), "acme/widget");
        assert_eq!(model.pinned[0].active_count_label.as_deref(), Some("2"));
        let labels: Vec<_> = model
            .project_tree
            .iter()
            .filter_map(|node| match node {
                CachedProjectTreeNode::Group(group) => Some(group.label.to_string()),
                CachedProjectTreeNode::Ungrouped(_) => None,
            })
            .collect();
        assert_eq!(labels, vec!["platform/", "Work"]);
    }
}
