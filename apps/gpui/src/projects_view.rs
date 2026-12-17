//! Native GPUI Projects index and single-project workspace ported 1:1 from Beep's
//! `screens/project/{split.tsx,split-view.tsx,lanes.tsx}`, `screens/center/lanes-view.tsx`,
//! `center.css`, and `native.css`.
//!
//! - When `selected_project` is `None`: renders the Projects index with subtle top Monet
//!   `HazeArt`, open sessions above a responsive grid of repositories grouped by folder and org.
//! - When `selected_project` is `Some(project)`: pairs with [`render_project_rail`] (`268px`
//!   left session + project-card rail replacing the global sidebar) to render the `38px` `.cc-top`
//!   window bar, `34px` `.cc-mstrip.pj-strip` status strip, atmospheric bottom-right `HorizonArt`
//!   board lanes (`NEEDS YOU`, `WORKING`, `READY TO REVIEW`, `DONE TODAY`) + floating `.cc-pjc`
//!   project composer, and full-width sub-tab detail lists (`PullRequests`, `Issues`, `Sessions`,
//!   `Machines`).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::rc::Rc;
use std::sync::{Arc, OnceLock, RwLock};

use beep_app::state::{UsagePill, UsageSnapshot, UsageTone};
use beep_app::{
    ForgeNotice, ForgeNoticeKind, MachineSummary, ProjectSummary, RowStatus, SessionRow,
};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, ElementId, Entity, Focusable as _, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ObjectFit, ParentElement as _, RenderImage, RenderOnce, Rgba, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, WindowControlArea, div,
    img, linear_color_stop, linear_gradient, px, rgb,
};

use crate::icons::{self, UiGlyph};
use crate::painted_art;
use crate::theme::{BeepPalette, CTL_HEIGHT_PX, RADIUS_SM, RADIUS_XS, mono_font, sans_font};

/// Fixed height of the Projects index header (`40px`).
pub const PROJECTS_HEADER_HEIGHT_PX: f32 = 40.0;

/// Fixed height of the single-project `.cc-top` top window bar (`38px`).
pub const SINGLE_PROJECT_TOP_BAR_HEIGHT_PX: f32 = 38.0;

/// Fixed height of the `.cc-mstrip.pj-strip` status strip (`34px`).
pub const PROJECT_STATUS_STRIP_HEIGHT_PX: f32 = 34.0;

/// Fixed width of the `.rail` left project session rail (`268px`).
pub const PROJECT_RAIL_WIDTH_PX: f32 = 268.0;

/// Legacy width constant preserved for external callers.
pub const PROJECT_NAV_RAIL_WIDTH_PX: f32 = 236.0;

/// Maximum visible past-session rows in `ProjectTab::Overview` legacy lists (`5`).
pub const OVERVIEW_PAST_SESSIONS_CAP: usize = 5;

/// Maximum visible past-session rows in the left Project Rail (`RAIL_PAST = 40` in `split-view.tsx`).
pub const RAIL_PAST_CAP: usize = 40;

/// Default window size for paginated rows in `ProjectTab::Sessions` (`40`).
pub const DEFAULT_PROJECT_SESSIONS_LIMIT: usize = 40;

/// Default initial and step size for paginated rows in `Pull requests` and `Issues` sub-tabs (`50`).
pub const DEFAULT_PROJECT_FORGE_PAGE_LIMIT: usize = 50;

/// Maximum cards rendered in the `READY TO REVIEW` board lane (`8`).
pub const BOARD_READY_TO_REVIEW_CAP: usize = 8;

/// Maximum cards rendered in the `DONE TODAY` board lane (`10`).
pub const BOARD_DONE_TODAY_CAP: usize = 10;

/// Target width of each populated lane column on the Project Board (`308px`, max `320px`).
pub const PROJECT_BOARD_LANE_WIDTH_PX: f32 = 308.0;

/// Maximum width of the floating bottom `.cc-pjc` project composer card (`580px`).
pub const PROJECT_COMPOSER_MAX_WIDTH_PX: f32 = 580.0;

/// Height of the feathered top `HazeArt` backdrop on the Projects index (`180px`).
pub const PROJECTS_INDEX_HAZE_HEIGHT_PX: f32 = 180.0;

/// Subtle dark-mode opacity for the Projects index `HazeArt` backdrop (`0.42`).
pub const PROJECTS_INDEX_HAZE_OPACITY_DARK: f32 = 0.42;

/// Subtle light-mode opacity for the Projects index `HazeArt` backdrop (`0.30`).
pub const PROJECTS_INDEX_HAZE_OPACITY_LIGHT: f32 = 0.30;

const ONE_DAY_MS: i64 = 86_400_000;
const RECENT_REVIEW_FALLBACK_WINDOW_MS: i64 = 3 * 3_600_000;
const BOARD_LIVE_NOW_QUANTUM_MS: i64 = 5_000;
const PROJECT_VIEW_CACHE_CAPACITY: usize = 32;

struct FastHasher {
    state: u64,
}

impl FastHasher {
    const SEED: u64 = 0x517c_c1b7_2722_0a95;
    const K: u64 = 0x517c_c1b7_2722_0a95;

    #[inline]
    fn new() -> Self {
        Self { state: Self::SEED }
    }

    #[inline]
    fn mix(&mut self, word: u64) {
        self.state = (self.state.rotate_left(5) ^ word).wrapping_mul(Self::K);
    }

    #[inline]
    fn write_u8(&mut self, v: u8) {
        self.mix(u64::from(v));
    }

    #[inline]
    fn write_bool(&mut self, v: bool) {
        self.mix(u64::from(v));
    }

    #[inline]
    fn write_usize(&mut self, v: usize) {
        self.mix(v as u64);
    }

    #[inline]
    fn write_i64(&mut self, v: i64) {
        self.mix(v as u64);
    }

    #[inline]
    fn write_u64(&mut self, v: u64) {
        self.mix(v);
    }

    #[inline]
    fn write_bytes(&mut self, bytes: &[u8]) {
        self.mix(bytes.len() as u64);
        let (chunks, rem) = bytes.as_chunks::<8>();
        for &chunk in chunks {
            self.mix(u64::from_le_bytes(chunk));
        }
        if !rem.is_empty() {
            let mut tail = 0u64;
            for (idx, &b) in rem.iter().enumerate() {
                tail |= u64::from(b) << (idx * 8);
            }
            self.mix(tail);
        }
    }

    #[inline]
    fn write_str(&mut self, s: &str) {
        self.write_bytes(s.as_bytes());
    }

    #[inline]
    fn write_opt_str(&mut self, opt: Option<&str>) {
        match opt {
            Some(s) => {
                self.write_u8(1);
                self.write_str(s);
            }
            None => self.write_u8(0),
        }
    }

    #[inline]
    fn write_ascii_lower_str(&mut self, s: &str) {
        let bytes = s.as_bytes();
        self.mix(bytes.len() as u64);
        for &b in bytes {
            self.write_u8(b.to_ascii_lowercase());
        }
    }

    #[inline]
    fn finish(self) -> u64 {
        self.state ^ (self.state >> 32)
    }
}

struct BoundedLruCache<K, V> {
    capacity: usize,
    clock: u64,
    entries: HashMap<K, (V, u64)>,
}

impl<K, V> BoundedLruCache<K, V>
where
    K: Copy + Eq + Hash,
    V: Clone,
{
    fn with_capacity(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            capacity: cap,
            clock: 0,
            entries: HashMap::with_capacity(cap),
        }
    }

    fn next_tick(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    fn get(&mut self, key: &K) -> Option<V> {
        let tick = self.next_tick();
        let (value, last_used) = self.entries.get_mut(key)?;
        *last_used = tick;
        Some(value.clone())
    }

    fn insert(&mut self, key: K, value: V) {
        let tick = self.next_tick();
        if let Some((slot, last_used)) = self.entries.get_mut(&key) {
            *slot = value;
            *last_used = tick;
            return;
        }

        if self.entries.len() >= self.capacity
            && let Some(evict_key) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, last_used))| *last_used)
                .map(|(k, _)| *k)
        {
            self.entries.remove(&evict_key);
        }

        self.entries.insert(key, (value, tick));
    }
}

#[inline]
fn contains_ascii_case_insensitive(haystack: &str, needle_lower: &str) -> bool {
    let needle = needle_lower.as_bytes();
    if needle.is_empty() {
        return true;
    }
    let hay = haystack.as_bytes();
    if needle.len() > hay.len() {
        return false;
    }
    hay.windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

#[inline]
fn row_status_tag(status: RowStatus) -> u8 {
    match status {
        RowStatus::NeedsYou => 0,
        RowStatus::Working => 1,
        RowStatus::Unread => 2,
        RowStatus::Failed => 3,
        RowStatus::Idle => 4,
    }
}

#[inline]
fn forge_kind_tag(kind: ForgeNoticeKind) -> u8 {
    match kind {
        ForgeNoticeKind::PullRequest => 0,
        ForgeNoticeKind::Issue => 1,
        ForgeNoticeKind::Approval => 2,
    }
}

fn fingerprint_project(project: &ProjectSummary) -> u64 {
    let mut h = FastHasher::new();
    h.write_str(&project.id);
    h.write_str(&project.name);
    h.write_opt_str(project.group.as_deref());
    h.write_bool(project.pinned);
    h.write_usize(project.active_count);
    h.write_usize(project.needs_you_count);
    h.write_u8(project.color_index);
    h.write_usize(project.machine_count);
    match &project.local_path {
        Some(path) => {
            h.write_u8(1);
            h.write_bytes(path.as_os_str().as_encoded_bytes());
        }
        None => h.write_u8(0),
    }
    h.finish()
}

fn fingerprint_projects_slice(projects: &[ProjectSummary]) -> u64 {
    let mut h = FastHasher::new();
    h.write_usize(projects.len());
    for project in projects {
        h.write_u64(fingerprint_project(project));
    }
    h.finish()
}

fn fingerprint_sessions_slice(sessions: &[SessionRow]) -> u64 {
    let mut h = FastHasher::new();
    h.write_usize(sessions.len());
    for row in sessions {
        h.write_str(&row.id);
        h.write_str(&row.machine_id);
        h.write_str(&row.machine_name);
        h.write_opt_str(row.project_id.as_deref());
        h.write_opt_str(row.project_name.as_deref());
        h.write_opt_str(row.parent_id.as_deref());
        h.write_u8(row_status_tag(row.status));
        h.write_bool(row.is_running);
        h.write_i64(row.updated_ms);
        h.write_str(&row.updated_label);
        h.write_str(&row.title);
        h.write_str(&row.agent);
        h.write_opt_str(row.branch.as_deref());
        h.write_opt_str(row.doing.as_deref());
        h.write_opt_str(row.last_command.as_deref());
        h.write_opt_str(row.last_message_preview.as_deref());
    }
    h.finish()
}

fn fingerprint_forge_notices_slice(notices: &[ForgeNotice]) -> u64 {
    let mut h = FastHasher::new();
    h.write_usize(notices.len());
    for notice in notices {
        h.write_str(&notice.id);
        h.write_u8(forge_kind_tag(notice.kind));
        h.write_str(&notice.title);
        h.write_str(&notice.project_name);
        h.write_str(&notice.subtitle);
        h.write_opt_str(notice.url.as_deref());
        h.write_bool(notice.needs_you);
        h.write_opt_str(notice.machine_id.as_deref());
        h.write_opt_str(notice.session_id.as_deref());
        h.write_i64(notice.updated_ms);
    }
    h.finish()
}

fn fingerprint_machines_slice(machines: &[MachineSummary]) -> u64 {
    let mut h = FastHasher::new();
    h.write_usize(machines.len());
    for machine in machines {
        h.write_str(&machine.id);
        h.write_str(&machine.name);
        h.write_bool(machine.online);
        h.write_bool(machine.is_local);
        h.write_usize(machine.running_sessions);
        h.write_u64(machine.free_disk_bytes.unwrap_or(u64::MAX));
        h.write_u64(machine.total_disk_bytes.unwrap_or(u64::MAX));
        h.write_opt_str(machine.platform.as_deref());
        h.write_u8(machine.color_index);
    }
    h.finish()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ProjectFoldedCacheKey {
    project_id_fp: u64,
    project_name_fp: u64,
    sessions_len: usize,
    sessions_fp: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ProjectRailCacheKey {
    project_id_fp: u64,
    project_name_fp: u64,
    filter_fp: u64,
    sessions_len: usize,
    sessions_fp: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ProjectBoardCacheKey {
    project_id_fp: u64,
    project_name_fp: u64,
    now_ms: i64,
    sessions_len: usize,
    sessions_fp: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ProjectIndexCacheKey {
    projects_len: usize,
    projects_fp: u64,
    sessions_len: usize,
    sessions_fp: u64,
    machines_len: usize,
    machines_fp: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ProjectWorkspaceCacheKey {
    project_fp: u64,
    sessions_len: usize,
    sessions_fp: u64,
    notices_len: usize,
    notices_fp: u64,
    machines_len: usize,
    machines_fp: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CachedFoldedIndexEntry {
    session_idx: usize,
    subagent_count: usize,
    is_subagent: bool,
}

struct CachedFoldedSessionsModel {
    project_session_indices: Vec<usize>,
    top_level: Vec<CachedFoldedIndexEntry>,
    all: Vec<CachedFoldedIndexEntry>,
    folded_subagent_count: usize,
    needs_you: Vec<CachedFoldedIndexEntry>,
    running: Vec<CachedFoldedIndexEntry>,
    idle_count: usize,
    branch: SharedString,
}

struct CachedRailRunningRow {
    session_idx: usize,
    subagent_count: usize,
    item_id: ElementId,
    title: SharedString,
    updated_label: SharedString,
    work_preview: SharedString,
    subagent_badge: Option<SharedString>,
}

struct CachedRailPastRow {
    session_idx: usize,
    subagent_count: usize,
    item_id: ElementId,
    title: SharedString,
}

struct CachedProjectRailModel {
    running: Vec<CachedRailRunningRow>,
    past_shown: Vec<CachedRailPastRow>,
    past_total: usize,
    running_count_label: SharedString,
    past_total_label: SharedString,
    all_past_button_label: Option<SharedString>,
    unfiltered_past_count: usize,
    folded_subagent_counts: Vec<(usize, usize)>,
}

struct CachedBoardCard {
    session_idx: usize,
    subagent_count: usize,
    card_id: ElementId,
    title: SharedString,
    subagent_badge: Option<SharedString>,
    branch_machine_meta: SharedString,
    footer_text: SharedString,
}

struct CachedProjectBoardModel {
    needs_you: Vec<CachedBoardCard>,
    working: Vec<CachedBoardCard>,
    ready_to_review: Vec<CachedBoardCard>,
    done_today: Vec<CachedBoardCard>,
    needs_you_count_label: SharedString,
    working_count_label: SharedString,
    ready_count_label: SharedString,
    done_count_label: SharedString,
}

impl CachedProjectBoardModel {
    fn populated_lanes(&self) -> Vec<(ProjectBoardLaneKind, &SharedString, &[CachedBoardCard])> {
        let mut out = Vec::with_capacity(4);
        if !self.needs_you.is_empty() {
            out.push((
                ProjectBoardLaneKind::NeedsYou,
                &self.needs_you_count_label,
                self.needs_you.as_slice(),
            ));
        }
        if !self.working.is_empty() {
            out.push((
                ProjectBoardLaneKind::Working,
                &self.working_count_label,
                self.working.as_slice(),
            ));
        }
        if !self.ready_to_review.is_empty() {
            out.push((
                ProjectBoardLaneKind::ReadyToReview,
                &self.ready_count_label,
                self.ready_to_review.as_slice(),
            ));
        }
        if !self.done_today.is_empty() {
            out.push((
                ProjectBoardLaneKind::DoneToday,
                &self.done_count_label,
                self.done_today.as_slice(),
            ));
        }
        out
    }
}

struct CachedProjectFolderGroup {
    key: SharedString,
    name: SharedString,
    custom: bool,
    project_indices: Vec<usize>,
}

struct CachedProjectIndexCard {
    project: ProjectSummary,
    session_count: usize,
    repo_label: SharedString,
    latest_ms: i64,
    latest_label: SharedString,
    where_label: Option<SharedString>,
    run_label: Option<SharedString>,
    open: Vec<SessionRow>,
}

struct CachedProjectIndexModel {
    summary: SharedString,
    active_indices: Vec<usize>,
    folders: Vec<CachedProjectFolderGroup>,
    cards: Vec<CachedProjectIndexCard>,
}

#[derive(Clone)]
struct CachedForgeNoticeRow {
    kind: ForgeNoticeKind,
    needs_you: bool,
    num_badge: Option<SharedString>,
    title: SharedString,
    clean_meta: SharedString,
    session_pair: Option<(String, String)>,
    url_target: Option<String>,
    updated_ms: i64,
}

struct CachedProjectWorkspaceModel {
    folded: Arc<CachedFoldedSessionsModel>,
    prs: Arc<[CachedForgeNoticeRow]>,
    issues: Arc<[CachedForgeNoticeRow]>,
    machine_indices: Vec<usize>,
    online_machines: usize,
    total_machines: usize,
    rail_prs_label: SharedString,
    rail_issues_label: SharedString,
    rail_sessions_label: SharedString,
    rail_machines_label: SharedString,
    strip_running_label: SharedString,
    strip_prs_label: SharedString,
    strip_issues_label: SharedString,
}

thread_local! {
    static PROJECT_FOLDED_CACHE: RefCell<
        BoundedLruCache<ProjectFoldedCacheKey, Arc<CachedFoldedSessionsModel>>,
    > = RefCell::new(BoundedLruCache::with_capacity(PROJECT_VIEW_CACHE_CAPACITY));
    static PROJECT_RAIL_CACHE: RefCell<
        BoundedLruCache<ProjectRailCacheKey, Arc<CachedProjectRailModel>>,
    > = RefCell::new(BoundedLruCache::with_capacity(PROJECT_VIEW_CACHE_CAPACITY));
    static PROJECT_BOARD_CACHE: RefCell<
        BoundedLruCache<ProjectBoardCacheKey, Arc<CachedProjectBoardModel>>,
    > = RefCell::new(BoundedLruCache::with_capacity(PROJECT_VIEW_CACHE_CAPACITY));
    static PROJECT_INDEX_CACHE: RefCell<
        BoundedLruCache<ProjectIndexCacheKey, Arc<CachedProjectIndexModel>>,
    > = RefCell::new(BoundedLruCache::with_capacity(16));
    static PROJECT_WORKSPACE_CACHE: RefCell<
        BoundedLruCache<ProjectWorkspaceCacheKey, Arc<CachedProjectWorkspaceModel>>,
    > = RefCell::new(BoundedLruCache::with_capacity(PROJECT_VIEW_CACHE_CAPACITY));
}

/// Exact issue vector glyph (`circle r=8.5` + center dot `r=1.8`) from `icons.tsx`.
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

/// Active view inside the single-project workspace screen.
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
    /// Primary navigation items in canonical order.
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

/// Mode toggle inside the floating bottom Project Composer (`Agent | Manager`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ProjectComposerMode {
    #[default]
    Agent,
    Manager,
}

impl ProjectComposerMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Agent => "Agent",
            Self::Manager => "Manager",
        }
    }
}

/// Canonical board lanes on `ProjectTab::Overview`, matching `LANES` in `lanes-state.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProjectBoardLaneKind {
    NeedsYou,
    Working,
    ReadyToReview,
    DoneToday,
}

impl ProjectBoardLaneKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::NeedsYou => "NEEDS YOU",
            Self::Working => "WORKING",
            Self::ReadyToReview => "READY TO REVIEW",
            Self::DoneToday => "DONE TODAY",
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

/// Callback invoked when switching `Agent | Manager` mode in the floating project composer.
pub type ProjectComposerModeCallback = Rc<dyn Fn(ProjectComposerMode, &mut Window, &mut App)>;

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

/// Partitioned board lanes for `ProjectTab::Overview` (`NEEDS YOU`, `WORKING`, `READY TO REVIEW`, `DONE TODAY`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjectBoardLanes<'a> {
    pub needs_you: Vec<FoldedSessionRow<'a>>,
    pub working: Vec<FoldedSessionRow<'a>>,
    pub ready_to_review: Vec<FoldedSessionRow<'a>>,
    pub done_today: Vec<FoldedSessionRow<'a>>,
}

impl<'a> ProjectBoardLanes<'a> {
    /// Returns only the lanes that contain at least 1 card, in canonical `LANES` order.
    pub fn populated_lanes(&self) -> Vec<(ProjectBoardLaneKind, &[FoldedSessionRow<'a>])> {
        let mut out = Vec::with_capacity(4);
        if !self.needs_you.is_empty() {
            out.push((ProjectBoardLaneKind::NeedsYou, self.needs_you.as_slice()));
        }
        if !self.working.is_empty() {
            out.push((ProjectBoardLaneKind::Working, self.working.as_slice()));
        }
        if !self.ready_to_review.is_empty() {
            out.push((
                ProjectBoardLaneKind::ReadyToReview,
                self.ready_to_review.as_slice(),
            ));
        }
        if !self.done_today.is_empty() {
            out.push((ProjectBoardLaneKind::DoneToday, self.done_today.as_slice()));
        }
        out
    }
}

/// Filtered and capped session buckets for the `268px` left Project Rail (`RUNNING` + `PAST` capped at 40).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjectRailBuckets<'a> {
    pub running: Vec<FoldedSessionRow<'a>>,
    pub past_shown: Vec<FoldedSessionRow<'a>>,
    pub past_total: usize,
}

/// Props for rendering the `268px` left Project Rail (`.rail`) when a project is open.
pub struct ProjectRailProps<'a> {
    pub project: &'a ProjectSummary,
    pub sessions: &'a [SessionRow],
    pub forge_notices: &'a [ForgeNotice],
    pub machines: &'a [MachineSummary],
    pub active_tab: ProjectTab,
    pub active_session: Option<(&'a str, &'a str)>,
    pub active_diff_stats: Option<(&'a str, &'a str, usize, usize)>,
    pub filter_query: &'a str,
    pub filter_input: Option<AnyElement>,
    pub palette: &'a BeepPalette,
    pub on_back_to_projects: Option<ProjectsActionCallback>,
    pub on_toggle_sidebar: Option<ProjectsActionCallback>,
    pub on_select_tab: Option<SelectProjectTabCallback>,
    pub on_open_session: Option<ProjectSessionCallback>,
}

/// Props for the floating `.cc-pjc` project composer anchored over the bottom of the Project Board.
pub struct ProjectFloatingComposerProps<'a> {
    pub input_element: Option<AnyElement>,
    pub has_text: bool,
    pub mode: ProjectComposerMode,
    pub machine_name: &'a str,
    pub machine_online: bool,
    pub machine_color_index: u8,
    pub agent_id: &'a str,
    pub model_label: &'a str,
    pub on_set_mode: Option<ProjectComposerModeCallback>,
    pub on_cycle_machine: Option<ProjectsActionCallback>,
    pub on_cycle_model: Option<ProjectsActionCallback>,
    pub on_submit: Option<ProjectsActionCallback>,
}

/// Props for rendering the standalone `38px` single-project `.cc-top` header bar.
pub struct SingleProjectHeaderProps<'a> {
    pub project: &'a ProjectSummary,
    pub active_tab: ProjectTab,
    pub usage: Option<&'a UsageSnapshot>,
    pub attention_count: usize,
    pub palette: &'a BeepPalette,
    pub on_back_to_projects: Option<ProjectsActionCallback>,
    pub on_select_tab: Option<SelectProjectTabCallback>,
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
    pub sessions_limit: usize,
    pub show_subagents: bool,
    pub usage: Option<&'a UsageSnapshot>,
    pub attention_count: usize,
    pub composer: Option<ProjectFloatingComposerProps<'a>>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ProjectLocalGlyph {
    Issue,
    Pin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ProjectGlyphCacheKey {
    kind: ProjectLocalGlyph,
    raster_px: u32,
    tint_rgba: u32,
}

static PROJECT_GLYPH_CACHE: OnceLock<RwLock<HashMap<ProjectGlyphCacheKey, Arc<RenderImage>>>> =
    OnceLock::new();

fn render_cached_project_svg(
    kind: ProjectLocalGlyph,
    svg_bytes: &[u8],
    size_px: f32,
    color: Hsla,
) -> AnyElement {
    let raster_px = if size_px.is_finite() && size_px > 0.0 {
        ((size_px * 2.0).round() as u32).clamp(2, 256)
    } else {
        2
    };
    let rgba = Rgba::from(color);
    let tint = [
        (rgba.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba.a.clamp(0.0, 1.0) * 255.0).round() as u8,
    ];
    let key = ProjectGlyphCacheKey {
        kind,
        raster_px,
        tint_rgba: u32::from_be_bytes(tint),
    };
    let cache = PROJECT_GLYPH_CACHE.get_or_init(|| RwLock::new(HashMap::new()));

    if let Some(hit) = cache
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .cloned()
    {
        return img(hit)
            .w(px(size_px))
            .h(px(size_px))
            .flex_shrink_0()
            .into_any_element();
    }

    let rendered = (|| -> Option<Arc<RenderImage>> {
        let options = resvg::usvg::Options::default();
        let tree = resvg::usvg::Tree::from_data(svg_bytes, &options).ok()?;
        let src_w = tree.size().width();
        let src_h = tree.size().height();
        if !(src_w > 0.0 && src_h > 0.0) {
            return None;
        }
        let mut pixmap = resvg::tiny_skia::Pixmap::new(raster_px, raster_px)?;
        let scale = (raster_px as f32 / src_w).min(raster_px as f32 / src_h);
        let ox = (raster_px as f32 - src_w * scale) * 0.5;
        let oy = (raster_px as f32 - src_h * scale) * 0.5;
        let transform = resvg::tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, ox, oy);
        resvg::render(&tree, transform, &mut pixmap.as_mut());
        let mut raw = pixmap.take();
        let [tr, tg, tb, ta] = tint;
        for px_bytes in raw.as_chunks_mut::<4>().0 {
            let out_a = ((u32::from(px_bytes[3]) * u32::from(ta) + 127) / 255) as u8;
            if out_a == 0 {
                *px_bytes = [0, 0, 0, 0];
            } else {
                *px_bytes = [tb, tg, tr, out_a];
            }
        }
        let buffer = image::RgbaImage::from_raw(raster_px, raster_px, raw)?;
        Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
    })();

    if let Some(image_arc) = rendered {
        let mut guard = cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let stored = Arc::clone(guard.entry(key).or_insert_with(|| Arc::clone(&image_arc)));
        img(stored)
            .w(px(size_px))
            .h(px(size_px))
            .flex_shrink_0()
            .into_any_element()
    } else {
        div()
            .w(px(size_px))
            .h(px(size_px))
            .flex_shrink_0()
            .into_any_element()
    }
}

fn render_issue_glyph(size_px: f32, color: Hsla) -> AnyElement {
    render_cached_project_svg(ProjectLocalGlyph::Issue, SVG_ISSUE, size_px, color)
}

fn render_pin_glyph(size_px: f32, color: Hsla) -> AnyElement {
    render_cached_project_svg(ProjectLocalGlyph::Pin, SVG_PIN, size_px, color)
}

fn render_arrow_left_glyph(size_px: f32, color: Hsla) -> AnyElement {
    icons::render_glyph(UiGlyph::ArrowLeft, size_px, color)
}

fn current_epoch_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// Resolves the quiet muted host or group label shown beside `project.name` in `.cc-top`
/// (custom `project.group` if configured, or `"github.com"` for `owner/repo` slugs).
pub fn resolve_project_host_or_group(project: &ProjectSummary) -> Option<String> {
    if let Some(group) = project
        .group
        .as_deref()
        .map(str::trim)
        .filter(|g| !g.is_empty())
    {
        return Some(group.to_owned());
    }

    if let Some((org, repo)) = project.name.trim().split_once('/')
        && !org.trim().is_empty()
        && !repo.trim().is_empty()
    {
        return Some("github.com".to_owned());
    }

    None
}

/// Formats a past session's timestamp in compact rail form matching `formatAgo(ms, "short")`
/// (`"now"`, `"12 m"`, `"8 h"`, `"15 h"`, `"1 d"`).
pub fn format_rail_past_age(updated_ms: i64, now_ms: i64, fallback: &str) -> String {
    if updated_ms > 0 && now_ms >= updated_ms {
        let secs = (now_ms - updated_ms) / 1_000;
        return if secs < 60 {
            "now".to_owned()
        } else if secs < 3_600 {
            format!("{} m", secs / 60)
        } else if secs < 86_400 {
            format!("{} h", secs / 3_600)
        } else if secs < 86_400 * 30 {
            format!("{} d", secs / 86_400)
        } else if secs < 86_400 * 365 {
            format!("{} mo", secs / (86_400 * 30))
        } else {
            format!("{} y", secs / (86_400 * 365))
        };
    }

    let trimmed = fallback.trim();
    if let Some(stripped) = trimmed.strip_suffix(" ago") {
        let s = stripped.trim();
        let digits_len = s.chars().take_while(char::is_ascii_digit).count();
        if digits_len > 0 && digits_len < s.len() {
            return format!("{} {}", &s[..digits_len], s[digits_len..].trim());
        }
        return s.to_owned();
    }

    if trimmed.is_empty() {
        "now".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn sort_folded_by_recent<'a>(rows: &mut [FoldedSessionRow<'a>]) {
    rows.sort_by(|a, b| {
        b.row
            .updated_ms
            .cmp(&a.row.updated_ms)
            .then_with(|| a.row.machine_id.cmp(&b.row.machine_id))
            .then_with(|| a.row.id.cmp(&b.row.id))
    });
}

fn session_matches_rail_filter(row: &SessionRow, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }

    contains_ascii_case_insensitive(&row.title, needle_lower)
        || contains_ascii_case_insensitive(&row.agent, needle_lower)
        || row
            .branch
            .as_deref()
            .is_some_and(|b| contains_ascii_case_insensitive(b, needle_lower))
        || row
            .doing
            .as_deref()
            .is_some_and(|d| contains_ascii_case_insensitive(d, needle_lower))
        || row
            .last_message_preview
            .as_deref()
            .is_some_and(|m| contains_ascii_case_insensitive(m, needle_lower))
}

/// Builds the Project Rail `RUNNING` (needs-you, working, and unread/ready-to-review) and
/// `PAST` (idle/ended, capped at [`RAIL_PAST_CAP`] = `40` rows) buckets, applying `filter_query`.
pub fn build_project_rail_buckets<'a>(
    rows: &[FoldedSessionRow<'a>],
    filter_query: &str,
) -> ProjectRailBuckets<'a> {
    let needle = filter_query.trim().to_ascii_lowercase();

    let mut needs = Vec::new();
    let mut working = Vec::new();
    let mut review = Vec::new();
    let mut past = Vec::new();

    for &entry in rows {
        if !session_matches_rail_filter(entry.row, &needle) {
            continue;
        }
        match entry.row.status {
            RowStatus::NeedsYou | RowStatus::Failed => needs.push(entry),
            RowStatus::Working => working.push(entry),
            RowStatus::Unread => {
                if entry.row.is_running {
                    working.push(entry);
                } else {
                    review.push(entry);
                }
            }
            RowStatus::Idle => {
                if entry.row.is_running {
                    working.push(entry);
                } else {
                    past.push(entry);
                }
            }
        }
    }

    sort_folded_by_recent(&mut needs);
    sort_folded_by_recent(&mut working);
    sort_folded_by_recent(&mut review);
    sort_folded_by_recent(&mut past);

    let mut running = Vec::with_capacity(needs.len() + working.len() + review.len());
    running.extend(needs);
    running.extend(working);
    running.extend(review);

    let past_total = past.len();
    past.truncate(RAIL_PAST_CAP);

    ProjectRailBuckets {
        running,
        past_shown: past,
        past_total,
    }
}

/// Partitions folded top-level project sessions into the 4 canonical Project Board lanes:
/// - `NeedsYou` (and `Failed`) -> `NEEDS YOU`
/// - `Working` (or `is_running`) -> `WORKING`
/// - `Unread` (or recent top-level sessions when no `Unread` rows are flagged, up to `8`) -> `READY TO REVIEW`
/// - Other recent ended-today sessions (`updated_ms` within 24h of `now_ms`, up to `10`) -> `DONE TODAY`
pub fn partition_project_board_lanes<'a>(
    rows: &[FoldedSessionRow<'a>],
    now_ms: i64,
) -> ProjectBoardLanes<'a> {
    let mut sorted = rows.to_vec();
    sort_folded_by_recent(&mut sorted);

    let mut needs_you = Vec::new();
    let mut working = Vec::new();
    let mut unread_pool = Vec::new();
    let mut idle_pool = Vec::new();

    for entry in sorted {
        match entry.row.status {
            RowStatus::NeedsYou | RowStatus::Failed => needs_you.push(entry),
            RowStatus::Working => working.push(entry),
            RowStatus::Unread => {
                if entry.row.is_running {
                    working.push(entry);
                } else {
                    unread_pool.push(entry);
                }
            }
            RowStatus::Idle => {
                if entry.row.is_running {
                    working.push(entry);
                } else {
                    idle_pool.push(entry);
                }
            }
        }
    }

    let mut ready_to_review = Vec::new();
    let mut done_today = Vec::new();

    let is_ended_today = |updated_ms: i64| -> bool {
        updated_ms > 0 && now_ms.saturating_sub(updated_ms) <= ONE_DAY_MS
    };

    if !unread_pool.is_empty() {
        for (idx, entry) in unread_pool.into_iter().enumerate() {
            if idx < BOARD_READY_TO_REVIEW_CAP {
                ready_to_review.push(entry);
            } else if done_today.len() < BOARD_DONE_TODAY_CAP
                && is_ended_today(entry.row.updated_ms)
            {
                done_today.push(entry);
            }
        }
        for entry in idle_pool {
            if done_today.len() >= BOARD_DONE_TODAY_CAP {
                break;
            }
            if is_ended_today(entry.row.updated_ms) {
                done_today.push(entry);
            }
        }
    } else {
        // Fallback when sessions come from local disk transcript scans where completed turns
        // carry `RowStatus::Idle`: recent top-level sessions go to `READY TO REVIEW` (up to 8),
        // and remaining ended-today sessions go to `DONE TODAY` (up to 10).
        for entry in idle_pool {
            let recent_for_review = entry.row.updated_ms > 0
                && now_ms.saturating_sub(entry.row.updated_ms) <= RECENT_REVIEW_FALLBACK_WINDOW_MS;
            if recent_for_review && ready_to_review.len() < BOARD_READY_TO_REVIEW_CAP {
                ready_to_review.push(entry);
            } else if is_ended_today(entry.row.updated_ms)
                && done_today.len() < BOARD_DONE_TODAY_CAP
            {
                done_today.push(entry);
            }
        }
    }

    ProjectBoardLanes {
        needs_you,
        working,
        ready_to_review,
        done_today,
    }
}

#[inline]
fn quantize_board_now_ms(now_ms: i64) -> i64 {
    if now_ms <= 0 {
        0
    } else {
        (now_ms / BOARD_LIVE_NOW_QUANTUM_MS) * BOARD_LIVE_NOW_QUANTUM_MS
    }
}

fn hash_project_identity(project: &ProjectSummary) -> (u64, u64) {
    let mut id_h = FastHasher::new();
    id_h.write_str(&project.id);
    let mut name_h = FastHasher::new();
    name_h.write_ascii_lower_str(project.name.trim());
    (id_h.finish(), name_h.finish())
}

fn cached_folded_sessions_model(
    project: &ProjectSummary,
    sessions: &[SessionRow],
) -> Arc<CachedFoldedSessionsModel> {
    let (project_id_fp, project_name_fp) = hash_project_identity(project);
    let sessions_fp = fingerprint_sessions_slice(sessions);
    let key = ProjectFoldedCacheKey {
        project_id_fp,
        project_name_fp,
        sessions_len: sessions.len(),
        sessions_fp,
    };

    if let Some(hit) = PROJECT_FOLDED_CACHE.with(|cache| cache.borrow_mut().get(&key)) {
        return hit;
    }

    let project_session_indices: Vec<usize> = sessions
        .iter()
        .enumerate()
        .filter_map(|(idx, s)| {
            let matches = s.project_id.as_deref() == Some(project.id.as_str())
                || s.project_name
                    .as_deref()
                    .is_some_and(|name| project_names_match(&project.name, name));
            matches.then_some(idx)
        })
        .collect();

    let known_ids: HashSet<&str> = project_session_indices
        .iter()
        .map(|&idx| sessions[idx].id.as_str())
        .collect();
    let mut parent_by_id: HashMap<&str, &str> = HashMap::new();
    for &idx in &project_session_indices {
        let row = &sessions[idx];
        if let Some(pid) = row
            .parent_id
            .as_deref()
            .map(str::trim)
            .filter(|pid| !pid.is_empty() && *pid != row.id && known_ids.contains(pid))
        {
            parent_by_id.insert(row.id.as_str(), pid);
        }
    }

    let resolve_root = |start_id: &str| -> Option<&str> {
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

    let mut subagent_counts: HashMap<&str, usize> = HashMap::new();
    let mut is_subagent_map: HashSet<&str> = HashSet::new();
    for &idx in &project_session_indices {
        let row = &sessions[idx];
        if let Some(root_id) = resolve_root(row.id.as_str()) {
            *subagent_counts.entry(root_id).or_insert(0) += 1;
            is_subagent_map.insert(row.id.as_str());
        }
    }

    let mut top_level = Vec::with_capacity(
        project_session_indices
            .len()
            .saturating_sub(is_subagent_map.len()),
    );
    let mut all = Vec::with_capacity(project_session_indices.len());
    for &session_idx in &project_session_indices {
        let row = &sessions[session_idx];
        let is_subagent = is_subagent_map.contains(row.id.as_str());
        let subagent_count = subagent_counts.get(row.id.as_str()).copied().unwrap_or(0);
        let entry = CachedFoldedIndexEntry {
            session_idx,
            subagent_count,
            is_subagent,
        };
        all.push(entry);
        if !is_subagent {
            top_level.push(entry);
        }
    }

    let mut needs_you = Vec::new();
    let mut running = Vec::new();
    let mut idle_count = 0usize;
    for &entry in &top_level {
        let row = &sessions[entry.session_idx];
        match row.status {
            RowStatus::NeedsYou | RowStatus::Failed => needs_you.push(entry),
            RowStatus::Working => running.push(entry),
            RowStatus::Unread | RowStatus::Idle => {
                if row.is_running {
                    running.push(entry);
                } else {
                    idle_count += 1;
                }
            }
        }
    }

    let project_refs: Vec<&SessionRow> = project_session_indices
        .iter()
        .map(|&idx| &sessions[idx])
        .collect();
    let branch = SharedString::from(resolve_project_branch(&project_refs));

    let computed = Arc::new(CachedFoldedSessionsModel {
        project_session_indices,
        top_level,
        all,
        folded_subagent_count: is_subagent_map.len(),
        needs_you,
        running,
        idle_count,
        branch,
    });

    PROJECT_FOLDED_CACHE.with(|cache| {
        cache.borrow_mut().insert(key, Arc::clone(&computed));
    });
    computed
}

fn sort_indexed_folded_by_recent(rows: &mut [CachedFoldedIndexEntry], sessions: &[SessionRow]) {
    rows.sort_by(|a, b| {
        let ra = &sessions[a.session_idx];
        let rb = &sessions[b.session_idx];
        rb.updated_ms
            .cmp(&ra.updated_ms)
            .then_with(|| ra.machine_id.cmp(&rb.machine_id))
            .then_with(|| ra.id.cmp(&rb.id))
    });
}

fn cached_project_rail_model(
    project: &ProjectSummary,
    sessions: &[SessionRow],
    filter_query: &str,
) -> Arc<CachedProjectRailModel> {
    let (project_id_fp, project_name_fp) = hash_project_identity(project);
    let mut filter_hasher = FastHasher::new();
    filter_hasher.write_ascii_lower_str(filter_query.trim());
    let filter_fp = filter_hasher.finish();
    let sessions_fp = fingerprint_sessions_slice(sessions);
    let key = ProjectRailCacheKey {
        project_id_fp,
        project_name_fp,
        filter_fp,
        sessions_len: sessions.len(),
        sessions_fp,
    };

    if let Some(hit) = PROJECT_RAIL_CACHE.with(|cache| cache.borrow_mut().get(&key)) {
        return hit;
    }

    let folded = cached_folded_sessions_model(project, sessions);
    let needle = filter_query.trim().to_ascii_lowercase();

    let mut needs = Vec::new();
    let mut working = Vec::new();
    let mut review = Vec::new();
    let mut past = Vec::new();

    for &entry in &folded.top_level {
        let row = &sessions[entry.session_idx];
        if !session_matches_rail_filter(row, &needle) {
            continue;
        }
        match row.status {
            RowStatus::NeedsYou | RowStatus::Failed => needs.push(entry),
            RowStatus::Working => working.push(entry),
            RowStatus::Unread => {
                if row.is_running {
                    working.push(entry);
                } else {
                    review.push(entry);
                }
            }
            RowStatus::Idle => {
                if row.is_running {
                    working.push(entry);
                } else {
                    past.push(entry);
                }
            }
        }
    }

    sort_indexed_folded_by_recent(&mut needs, sessions);
    sort_indexed_folded_by_recent(&mut working, sessions);
    sort_indexed_folded_by_recent(&mut review, sessions);
    sort_indexed_folded_by_recent(&mut past, sessions);

    let mut running_entries = Vec::with_capacity(needs.len() + working.len() + review.len());
    running_entries.extend(needs);
    running_entries.extend(working);
    running_entries.extend(review);

    let running: Vec<CachedRailRunningRow> = running_entries
        .into_iter()
        .enumerate()
        .map(|(idx, entry)| {
            let row = &sessions[entry.session_idx];
            CachedRailRunningRow {
                session_idx: entry.session_idx,
                subagent_count: entry.subagent_count,
                item_id: ElementId::Name(SharedString::from(format!(
                    "pj-rail-live-{idx}-{}",
                    row.id
                ))),
                title: SharedString::from(row.title.clone()),
                updated_label: SharedString::from(row.updated_label.clone()),
                work_preview: SharedString::from(resolve_session_work_preview(row)),
                subagent_badge: (entry.subagent_count > 0)
                    .then(|| SharedString::from(format!("+{}", entry.subagent_count))),
            }
        })
        .collect();

    let past_total = past.len();
    past.truncate(RAIL_PAST_CAP);
    let past_shown: Vec<CachedRailPastRow> = past
        .into_iter()
        .enumerate()
        .map(|(idx, entry)| {
            let row = &sessions[entry.session_idx];
            CachedRailPastRow {
                session_idx: entry.session_idx,
                subagent_count: entry.subagent_count,
                item_id: ElementId::Name(SharedString::from(format!(
                    "pj-rail-past-{idx}-{}",
                    row.id
                ))),
                title: SharedString::from(row.title.clone()),
            }
        })
        .collect();

    let folded_subagent_counts: Vec<(usize, usize)> = folded
        .top_level
        .iter()
        .filter(|e| e.subagent_count > 0)
        .map(|e| (e.session_idx, e.subagent_count))
        .collect();

    let computed = Arc::new(CachedProjectRailModel {
        running_count_label: SharedString::from(running.len().to_string()),
        past_total_label: SharedString::from(past_total.to_string()),
        all_past_button_label: (past_total > RAIL_PAST_CAP)
            .then(|| SharedString::from(format!("All {past_total} sessions"))),
        running,
        past_shown,
        past_total,
        unfiltered_past_count: folded.idle_count,
        folded_subagent_counts,
    });

    PROJECT_RAIL_CACHE.with(|cache| {
        cache.borrow_mut().insert(key, Arc::clone(&computed));
    });
    computed
}

/// Returns cached [`ProjectRailBuckets`] for `(project, sessions, filter_query)` without
/// rebuilding subagent `HashMap`s or re-sorting on repeated frames.
pub fn cached_project_rail_buckets<'a>(
    project: &ProjectSummary,
    sessions: &'a [SessionRow],
    filter_query: &str,
) -> ProjectRailBuckets<'a> {
    let model = cached_project_rail_model(project, sessions, filter_query);
    let _ = (&model.unfiltered_past_count, &model.folded_subagent_counts);
    ProjectRailBuckets {
        running: model
            .running
            .iter()
            .map(|r| FoldedSessionRow {
                row: &sessions[r.session_idx],
                subagent_count: r.subagent_count,
                is_subagent: false,
            })
            .collect(),
        past_shown: model
            .past_shown
            .iter()
            .map(|r| FoldedSessionRow {
                row: &sessions[r.session_idx],
                subagent_count: r.subagent_count,
                is_subagent: false,
            })
            .collect(),
        past_total: model.past_total,
    }
}

fn build_cached_board_card(
    lane_kind: ProjectBoardLaneKind,
    card_idx: usize,
    entry: CachedFoldedIndexEntry,
    sessions: &[SessionRow],
) -> CachedBoardCard {
    let row = &sessions[entry.session_idx];
    let lane_tag = match lane_kind {
        ProjectBoardLaneKind::NeedsYou => "needs",
        ProjectBoardLaneKind::Working => "work",
        ProjectBoardLaneKind::ReadyToReview => "review",
        ProjectBoardLaneKind::DoneToday => "done",
    };
    let footer_text = match lane_kind {
        ProjectBoardLaneKind::NeedsYou => row
            .doing
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                row.last_message_preview
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or(&row.updated_label)
            .to_owned(),
        ProjectBoardLaneKind::Working => row
            .doing
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                row.last_command
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or(&row.updated_label)
            .to_owned(),
        ProjectBoardLaneKind::ReadyToReview | ProjectBoardLaneKind::DoneToday => {
            row.updated_label.clone()
        }
    };

    CachedBoardCard {
        session_idx: entry.session_idx,
        subagent_count: entry.subagent_count,
        card_id: ElementId::Name(SharedString::from(format!(
            "pj-board-card-{lane_tag}-{card_idx}-{}",
            row.id
        ))),
        title: SharedString::from(row.title.clone()),
        subagent_badge: (entry.subagent_count > 0)
            .then(|| SharedString::from(format!("+{}", entry.subagent_count))),
        branch_machine_meta: SharedString::from(format_branch_machine_meta(row)),
        footer_text: SharedString::from(footer_text),
    }
}

fn cached_project_board_model(
    project: &ProjectSummary,
    sessions: &[SessionRow],
    now_ms: i64,
) -> Arc<CachedProjectBoardModel> {
    let (project_id_fp, project_name_fp) = hash_project_identity(project);
    let sessions_fp = fingerprint_sessions_slice(sessions);
    let key = ProjectBoardCacheKey {
        project_id_fp,
        project_name_fp,
        now_ms,
        sessions_len: sessions.len(),
        sessions_fp,
    };

    if let Some(hit) = PROJECT_BOARD_CACHE.with(|cache| cache.borrow_mut().get(&key)) {
        return hit;
    }

    let folded = cached_folded_sessions_model(project, sessions);
    let mut sorted = folded.top_level.clone();
    sort_indexed_folded_by_recent(&mut sorted, sessions);

    let mut needs_entries = Vec::new();
    let mut working_entries = Vec::new();
    let mut unread_pool = Vec::new();
    let mut idle_pool = Vec::new();

    for entry in sorted {
        let row = &sessions[entry.session_idx];
        match row.status {
            RowStatus::NeedsYou | RowStatus::Failed => needs_entries.push(entry),
            RowStatus::Working => working_entries.push(entry),
            RowStatus::Unread => {
                if row.is_running {
                    working_entries.push(entry);
                } else {
                    unread_pool.push(entry);
                }
            }
            RowStatus::Idle => {
                if row.is_running {
                    working_entries.push(entry);
                } else {
                    idle_pool.push(entry);
                }
            }
        }
    }

    let mut ready_entries = Vec::new();
    let mut done_entries = Vec::new();
    let is_ended_today = |updated_ms: i64| -> bool {
        updated_ms > 0 && now_ms.saturating_sub(updated_ms) <= ONE_DAY_MS
    };

    if !unread_pool.is_empty() {
        for (idx, entry) in unread_pool.into_iter().enumerate() {
            let updated_ms = sessions[entry.session_idx].updated_ms;
            if idx < BOARD_READY_TO_REVIEW_CAP {
                ready_entries.push(entry);
            } else if done_entries.len() < BOARD_DONE_TODAY_CAP && is_ended_today(updated_ms) {
                done_entries.push(entry);
            }
        }
        for entry in idle_pool {
            if done_entries.len() >= BOARD_DONE_TODAY_CAP {
                break;
            }
            if is_ended_today(sessions[entry.session_idx].updated_ms) {
                done_entries.push(entry);
            }
        }
    } else {
        for entry in idle_pool {
            let updated_ms = sessions[entry.session_idx].updated_ms;
            let recent_for_review = updated_ms > 0
                && now_ms.saturating_sub(updated_ms) <= RECENT_REVIEW_FALLBACK_WINDOW_MS;
            if recent_for_review && ready_entries.len() < BOARD_READY_TO_REVIEW_CAP {
                ready_entries.push(entry);
            } else if is_ended_today(updated_ms) && done_entries.len() < BOARD_DONE_TODAY_CAP {
                done_entries.push(entry);
            }
        }
    }

    let needs_you: Vec<CachedBoardCard> = needs_entries
        .into_iter()
        .enumerate()
        .map(|(idx, e)| build_cached_board_card(ProjectBoardLaneKind::NeedsYou, idx, e, sessions))
        .collect();
    let working: Vec<CachedBoardCard> = working_entries
        .into_iter()
        .enumerate()
        .map(|(idx, e)| build_cached_board_card(ProjectBoardLaneKind::Working, idx, e, sessions))
        .collect();
    let ready_to_review: Vec<CachedBoardCard> = ready_entries
        .into_iter()
        .enumerate()
        .map(|(idx, e)| {
            build_cached_board_card(ProjectBoardLaneKind::ReadyToReview, idx, e, sessions)
        })
        .collect();
    let done_today: Vec<CachedBoardCard> = done_entries
        .into_iter()
        .enumerate()
        .map(|(idx, e)| build_cached_board_card(ProjectBoardLaneKind::DoneToday, idx, e, sessions))
        .collect();

    let computed = Arc::new(CachedProjectBoardModel {
        needs_you_count_label: SharedString::from(needs_you.len().to_string()),
        working_count_label: SharedString::from(working.len().to_string()),
        ready_count_label: SharedString::from(ready_to_review.len().to_string()),
        done_count_label: SharedString::from(done_today.len().to_string()),
        needs_you,
        working,
        ready_to_review,
        done_today,
    });

    PROJECT_BOARD_CACHE.with(|cache| {
        cache.borrow_mut().insert(key, Arc::clone(&computed));
    });
    computed
}

/// Returns cached [`ProjectBoardLanes`] for `(project, sessions, now_ms)` without rebuilding
/// subagent maps or re-sorting on repeated frames.
pub fn cached_project_board_lanes<'a>(
    project: &ProjectSummary,
    sessions: &'a [SessionRow],
    now_ms: i64,
) -> ProjectBoardLanes<'a> {
    let model = cached_project_board_model(project, sessions, now_ms);
    let to_rows = |cards: &[CachedBoardCard]| -> Vec<FoldedSessionRow<'a>> {
        cards
            .iter()
            .map(|c| FoldedSessionRow {
                row: &sessions[c.session_idx],
                subagent_count: c.subagent_count,
                is_subagent: false,
            })
            .collect()
    };
    ProjectBoardLanes {
        needs_you: to_rows(&model.needs_you),
        working: to_rows(&model.working),
        ready_to_review: to_rows(&model.ready_to_review),
        done_today: to_rows(&model.done_today),
    }
}

fn cached_project_index_model(
    projects: &[ProjectSummary],
    sessions: &[SessionRow],
    machines: &[MachineSummary],
) -> Arc<CachedProjectIndexModel> {
    let key = ProjectIndexCacheKey {
        projects_len: projects.len(),
        projects_fp: fingerprint_projects_slice(projects),
        sessions_len: sessions.len(),
        sessions_fp: fingerprint_sessions_slice(sessions),
        machines_len: machines.len(),
        machines_fp: fingerprint_machines_slice(machines),
    };

    if let Some(hit) = PROJECT_INDEX_CACHE.with(|cache| cache.borrow_mut().get(&key)) {
        return hit;
    }

    let mut needs_attention_indices = Vec::new();
    let mut running_indices = Vec::new();
    let mut folders: Vec<CachedProjectFolderGroup> = Vec::new();
    let mut cards = Vec::with_capacity(projects.len());

    for (idx, project) in projects.iter().enumerate() {
        if project.needs_you_count > 0 {
            needs_attention_indices.push(idx);
        } else if project.active_count > 0 {
            running_indices.push(idx);
        }

        let custom = project
            .group
            .as_deref()
            .is_some_and(|group| !group.trim().is_empty());
        let name = resolve_project_folder(project);
        if let Some(folder) = folders
            .iter_mut()
            .find(|folder| folder.custom == custom && folder.name.eq_ignore_ascii_case(&name))
        {
            folder.project_indices.push(idx);
        } else {
            folders.push(CachedProjectFolderGroup {
                key: format!("projects-folder-{custom}-{name}").into(),
                name: name.into(),
                custom,
                project_indices: vec![idx],
            });
        }

        let project_sessions = filter_project_sessions(project, sessions);
        let mut open = fold_project_sessions(&project_sessions).top_level;
        open.retain(|entry| entry.row.is_running || entry.row.status != RowStatus::Idle);
        sort_folded_by_recent(&mut open);
        let project_machines = filter_project_machines(project, &project_sessions, machines);
        let latest = project_sessions.iter().max_by_key(|s| s.updated_ms);
        let where_label = match project_machines.as_slice() {
            [] => None,
            [first] => Some(SharedString::from(format!("on {}", first.name))),
            [first, rest @ ..] => Some(SharedString::from(format!(
                "on {} +{}",
                first.name,
                rest.len()
            ))),
        };
        let live = project.active_count > 0 || project.needs_you_count > 0;
        let run_label = live.then(|| {
            let count = project.active_count.max(project.needs_you_count);
            SharedString::from(plural_count(count, "agent", "agents"))
        });

        cards.push(CachedProjectIndexCard {
            project: project.clone(),
            session_count: project_sessions.len(),
            repo_label: SharedString::from(project_repo_basename(&project.name).to_owned()),
            latest_ms: latest.map_or(0, |row| row.updated_ms),
            latest_label: latest.map_or_else(
                || "No activity".into(),
                |row| row.updated_label.clone().into(),
            ),
            where_label,
            run_label,
            open: open.into_iter().map(|entry| entry.row.clone()).collect(),
        });
    }

    needs_attention_indices.extend(running_indices);
    folders.sort_by_key(|folder| (!folder.custom, folder.name.as_ref() == "Other projects"));
    let groups = folders.iter().filter(|folder| folder.custom).count();
    let orgs = folders
        .iter()
        .filter(|folder| !folder.custom && folder.name.as_ref() != "Other projects")
        .count();
    let computed = Arc::new(CachedProjectIndexModel {
        summary: format!(
            "{} in {} and {}",
            plural_count(projects.len(), "project", "projects"),
            plural_count(groups, "group", "groups"),
            plural_count(orgs, "org", "orgs")
        )
        .into(),
        active_indices: needs_attention_indices,
        folders,
        cards,
    });

    PROJECT_INDEX_CACHE.with(|cache| {
        cache.borrow_mut().insert(key, Arc::clone(&computed));
    });
    computed
}

/// Returns cached [`ProjectOverviewGroups`], [`ProjectIndexSections`], and per-project session
/// counts without rescanning all sessions per card on repeated frames.
pub fn cached_project_index_groups<'a>(
    projects: &'a [ProjectSummary],
    sessions: &[SessionRow],
    machines: &[MachineSummary],
) -> (
    ProjectOverviewGroups<'a>,
    ProjectIndexSections<'a>,
    Vec<usize>,
) {
    let model = cached_project_index_model(projects, sessions, machines);
    let overview = ProjectOverviewGroups {
        active: model.active_indices.iter().map(|&i| &projects[i]).collect(),
        all: projects.iter().collect(),
    };
    // The public grouping API still lists pins separately from folders.
    let sections = group_projects_by_folder(projects);
    let session_counts = model.cards.iter().map(|c| c.session_count).collect();
    (overview, sections, session_counts)
}

fn build_cached_forge_notice_row(notice: &ForgeNotice) -> CachedForgeNoticeRow {
    let (num_opt, clean_meta) = extract_forge_number_and_meta(notice);
    let session_pair = match (&notice.machine_id, &notice.session_id) {
        (Some(m), Some(s)) if !m.is_empty() && !s.is_empty() => Some((m.clone(), s.clone())),
        _ => None,
    };
    let url_target = notice.url.clone().filter(|u| !u.trim().is_empty());

    CachedForgeNoticeRow {
        kind: notice.kind,
        needs_you: notice.needs_you,
        num_badge: num_opt.map(SharedString::from),
        title: SharedString::from(notice.title.clone()),
        clean_meta: SharedString::from(clean_meta),
        session_pair,
        url_target,
        updated_ms: notice.updated_ms,
    }
}

fn cached_project_workspace_model(
    project: &ProjectSummary,
    sessions: &[SessionRow],
    forge_notices: &[ForgeNotice],
    machines: &[MachineSummary],
) -> Arc<CachedProjectWorkspaceModel> {
    let key = ProjectWorkspaceCacheKey {
        project_fp: fingerprint_project(project),
        sessions_len: sessions.len(),
        sessions_fp: fingerprint_sessions_slice(sessions),
        notices_len: forge_notices.len(),
        notices_fp: fingerprint_forge_notices_slice(forge_notices),
        machines_len: machines.len(),
        machines_fp: fingerprint_machines_slice(machines),
    };

    if let Some(hit) = PROJECT_WORKSPACE_CACHE.with(|cache| cache.borrow_mut().get(&key)) {
        return hit;
    }

    let folded = cached_folded_sessions_model(project, sessions);
    let mut prs_vec = Vec::new();
    let mut issues_vec = Vec::new();
    for notice in forge_notices {
        if !project_names_match(&project.name, &notice.project_name) {
            continue;
        }
        match notice.kind {
            ForgeNoticeKind::PullRequest => prs_vec.push(build_cached_forge_notice_row(notice)),
            ForgeNoticeKind::Issue => issues_vec.push(build_cached_forge_notice_row(notice)),
            ForgeNoticeKind::Approval => {}
        }
    }

    let machine_indices = if machines.is_empty() {
        Vec::new()
    } else {
        let session_machine_ids: HashSet<&str> = folded
            .project_session_indices
            .iter()
            .map(|&idx| sessions[idx].machine_id.as_str())
            .collect();
        let mut matched: Vec<usize> = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        for (m_idx, machine) in machines.iter().enumerate() {
            if (project.local_path.is_some() && machine.is_local)
                || session_machine_ids.contains(machine.id.as_str())
            {
                seen.insert(machine.id.as_str());
                matched.push(m_idx);
            }
        }
        let target = project.machine_count.min(machines.len());
        if matched.len() < target {
            for (m_idx, machine) in machines
                .iter()
                .enumerate()
                .filter(|(_, m)| m.online)
                .chain(machines.iter().enumerate().filter(|(_, m)| !m.online))
            {
                if matched.len() >= target {
                    break;
                }
                if seen.insert(machine.id.as_str()) {
                    matched.push(m_idx);
                }
            }
        }
        matched
    };

    let online_machines = machine_indices
        .iter()
        .filter(|&&idx| machines[idx].online)
        .count();
    let total_machines = machine_indices.len();
    let prs_count = prs_vec.len();
    let issues_count = issues_vec.len();
    let past_count = folded.idle_count;
    let running_count = folded.needs_you.len() + folded.running.len();

    let computed = Arc::new(CachedProjectWorkspaceModel {
        folded,
        prs: prs_vec.into(),
        issues: issues_vec.into(),
        machine_indices,
        online_machines,
        total_machines,
        rail_prs_label: SharedString::from(format!("{prs_count} open")),
        rail_issues_label: SharedString::from(format!("{issues_count} open")),
        rail_sessions_label: SharedString::from(format!("{past_count} past")),
        rail_machines_label: SharedString::from(format!("{online_machines}/{total_machines}")),
        strip_running_label: SharedString::from(plural_count(running_count, "agent", "agents")),
        strip_prs_label: SharedString::from(plural_count(prs_count, "PR", "PRs")),
        strip_issues_label: SharedString::from(plural_count(issues_count, "issue", "issues")),
    });

    PROJECT_WORKSPACE_CACHE.with(|cache| {
        cache.borrow_mut().insert(key, Arc::clone(&computed));
    });
    computed
}

fn render_project_usage_pill_item(pill: &UsagePill, palette: &BeepPalette) -> AnyElement {
    let value_color = match pill.tone {
        UsageTone::Normal => palette.muted,
        UsageTone::Warn => palette.needs_you,
        UsageTone::Err => palette.err,
        UsageTone::Ok => palette.ok,
    };

    let mut row = div().flex().items_center().gap(px(4.0));

    if pill.id != "today-spend" && !pill.label.eq_ignore_ascii_case("today") {
        let (mark_el, account_tag) = project_usage_provider_mark(&pill.id, &pill.label, palette);
        row = row.child(mark_el);
        if let Some(tag) = account_tag {
            row = row.child(
                div()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child(SharedString::from(tag)),
            );
        }
    }

    row.child(
        div()
            .font_family(mono_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(11.0))
            .text_color(value_color)
            .child(SharedString::from(pill.value.clone())),
    )
    .into_any_element()
}

fn project_usage_provider_mark(
    id: &str,
    label: &str,
    palette: &BeepPalette,
) -> (AnyElement, Option<String>) {
    let matches_any = |needle: &str| {
        contains_ascii_case_insensitive(id, needle)
            || contains_ascii_case_insensitive(label, needle)
    };
    let account = label
        .split_once('(')
        .and_then(|(_, rest)| rest.strip_suffix(')'))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    if matches_any("claude") || matches_any("anthropic") {
        (
            icons::render_harness_icon_sized("claude", 12.0, palette),
            account,
        )
    } else if matches_any("agy") || matches_any("antigravity") || matches_any("gemini") {
        (
            icons::render_harness_icon_sized("agy", 12.0, palette),
            account,
        )
    } else if matches_any("codex") || matches_any("openai") {
        (
            icons::render_harness_icon_sized("codex", 12.0, palette),
            account,
        )
    } else if matches_any("hermes") {
        (
            icons::render_harness_icon_sized("hermes", 12.0, palette),
            account,
        )
    } else if matches_any("opencode") || matches_any("open-code") {
        (
            icons::render_harness_icon_sized("opencode", 12.0, palette),
            account,
        )
    } else if matches_any("openrouter") {
        (
            icons::render_glyph(UiGlyph::Subagents, 12.0, Hsla::from(rgb(0xBB6BD9))),
            account,
        )
    } else if matches_any("eleven") || matches_any("voice") {
        (
            icons::render_glyph(UiGlyph::Mic, 12.0, Hsla::from(rgb(0xF2994A))),
            account,
        )
    } else if matches_any("flsh") || matches_any("flashmind") {
        (
            icons::render_harness_icon_sized("flsh", 12.0, palette),
            account,
        )
    } else if id.eq_ignore_ascii_case("pi") {
        (
            icons::render_harness_icon_sized("pi", 12.0, palette),
            account,
        )
    } else {
        let trimmed = label.trim();
        let generic_kind = trimmed.eq_ignore_ascii_case("agent")
            || trimmed.eq_ignore_ascii_case("plan")
            || trimmed.eq_ignore_ascii_case("credits")
            || trimmed.eq_ignore_ascii_case("balance")
            || trimmed.eq_ignore_ascii_case("spend")
            || trimmed.eq_ignore_ascii_case("today");
        let custom = (!trimmed.is_empty() && !generic_kind).then(|| trimmed.to_owned());
        (
            div()
                .w(px(5.0))
                .h(px(5.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(palette.muted)
                .into_any_element(),
            custom,
        )
    }
}

/// Renders the crisp `38px` single-project `.cc-top` window bar (`#0f1011`, `border_b_1()` `#212226`)
/// with `project.name` (`14px` semibold) + subtle muted host/group (`github.com` or group name in
/// `12px` dim), quiet hairline `Board` / `Pin` actions, live inline `IBM Plex Mono` `UsageSnapshot`
/// pills, and outline bell icon with `6px` amber dot.
pub fn render_single_project_header(props: SingleProjectHeaderProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let project = props.project;

    let mut left = div().flex().items_baseline().gap(px(8.0)).min_w_0().child(
        div()
            .flex_shrink_0()
            .font_family(sans_font())
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(14.0))
            .text_color(palette.fg)
            .child(SharedString::from(project.name.clone())),
    );

    if let Some(host_or_group) = resolve_project_host_or_group(project) {
        left = left.child(
            div()
                .min_w_0()
                .truncate()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(palette.dim)
                .child(SharedString::from(host_or_group)),
        );
    }

    let mut right = div().flex().items_center().gap(px(10.0)).flex_shrink_0();

    if props.active_tab != ProjectTab::Overview
        && let Some(on_select_tab) = props.on_select_tab.clone()
    {
        right = right.child(
            div()
                .id("single-project-top-board-btn")
                .h(px(24.0))
                .px(px(8.0))
                .rounded(px(RADIUS_XS))
                .bg(palette.bg_surface)
                .border_1()
                .border_color(palette.border)
                .cursor_pointer()
                .hover(move |s| s.bg(palette.bg_hover).text_color(palette.fg))
                .flex()
                .items_center()
                .gap(px(5.0))
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.5))
                .text_color(palette.fg)
                .on_click(move |_, window, cx| on_select_tab(ProjectTab::Overview, window, cx))
                .child(render_arrow_left_glyph(11.0, palette.muted))
                .child("Board"),
        );
    }

    if let Some(on_pin) = props.on_toggle_pin {
        let project_id = project.id.clone();
        let pinned = project.pinned;
        right = right.child(
            div()
                .id("single-project-pin-toggle")
                .h(px(24.0))
                .px(px(8.0))
                .rounded(px(RADIUS_XS))
                .bg(palette.bg_surface)
                .border_1()
                .border_color(palette.border)
                .cursor_pointer()
                .hover(move |s| s.bg(palette.bg_hover).text_color(palette.fg))
                .flex()
                .items_center()
                .gap(px(5.0))
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.5))
                .text_color(if pinned { palette.fg } else { palette.muted })
                .on_click(move |_, window, cx| on_pin(project_id.clone(), window, cx))
                .child(render_pin_glyph(
                    10.5,
                    if pinned { palette.hot } else { palette.dim },
                ))
                .child(if pinned { "Unpin" } else { "Pin" }),
        );
    }

    right = right.children(project_usage_strip(props.usage, &palette));

    let bell_tab_cb = props.on_select_tab;
    let mut bell = div()
        .id("single-project-header-bell")
        .relative()
        .w(px(26.0))
        .h(px(26.0))
        .rounded(px(RADIUS_XS))
        .cursor_pointer()
        .hover(move |s| s.bg(palette.bg_hover))
        .flex()
        .items_center()
        .justify_center()
        .on_click(move |_, window, cx| {
            if let Some(ref cb) = bell_tab_cb {
                cb(ProjectTab::Overview, window, cx);
            }
        })
        .child(icons::render_glyph(UiGlyph::Bell, 14.0, palette.muted));

    if props.attention_count > 0 {
        bell = bell.child(
            div()
                .absolute()
                .top(px(4.0))
                .right(px(4.0))
                .w(px(6.0))
                .h(px(6.0))
                .rounded_full()
                .bg(palette.needs_you),
        );
    }

    right = right.child(bell);

    div()
        .id("single-project-top-bar")
        .h(px(SINGLE_PROJECT_TOP_BAR_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(16.0))
        .bg(palette.bg_base)
        .border_b_1()
        .border_color(palette.border)
        .window_control_area(WindowControlArea::Drag)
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
        return render_single_project_screen(project, props, &palette);
    }

    let index_model = cached_project_index_model(props.projects, props.sessions, props.machines);
    let header = render_overview_header(&props, index_model.summary.clone());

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
        let column = ProjectIndex {
            model: index_model,
            palette,
            select: props.on_select_project,
            pin: props.on_toggle_pin,
            open: props.on_open_session,
        };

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

fn project_usage_strip(usage: Option<&UsageSnapshot>, palette: &BeepPalette) -> Option<AnyElement> {
    let usage = usage?;
    let mut strip = div()
        .id("project-usage-pill-strip")
        .min_w_0()
        .overflow_hidden()
        .h(px(26.0))
        .px(px(8.0))
        .rounded(px(5.0))
        .border_1()
        .border_color(project_tint(palette, 0.06))
        .flex()
        .items_center()
        .gap(px(10.0))
        .whitespace_nowrap();
    if usage.pills.is_empty() {
        let cost = usage.today_cost_usd?;
        strip = strip.child(
            div()
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.muted)
                .child(format!("${cost:.2} today")),
        );
    } else {
        for pill in &usage.pills {
            strip = strip.child(render_project_usage_pill_item(pill, palette));
        }
    }
    Some(strip.into_any_element())
}

fn render_overview_header(props: &ProjectsViewProps<'_>, summary: SharedString) -> AnyElement {
    let palette = *props.palette;
    let mut bar = div()
        .h(px(PROJECTS_HEADER_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(10.0))
        .bg(project_color(&palette, 0x0f1011, palette.bg_base))
        .border_b_1()
        .border_color(project_tint(&palette, 0.06))
        .flex()
        .items_center()
        .gap(px(8.0))
        .whitespace_nowrap()
        .child(
            div()
                .flex_shrink_0()
                .font_family(sans_font())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(13.5))
                .text_color(project_color(&palette, 0xeceef1, palette.fg))
                .child("Projects"),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_family(mono_font())
                .text_size(px(12.0))
                .text_color(project_color(&palette, 0x727782, palette.muted))
                .child(summary),
        );

    for (label, glyph) in [
        ("New group", UiGlyph::Folder),
        ("Join team", UiGlyph::Subagents),
        ("Add a project", UiGlyph::Plus),
    ] {
        let color = project_color(&palette, 0xd4d8e0, palette.fg);
        let mut button = div()
            .id(label)
            .flex_shrink_0()
            .h(px(26.0))
            .px(px(9.0))
            .rounded(px(5.0))
            .bg(project_tint(&palette, 0.04))
            .border_1()
            .border_color(project_tint(&palette, 0.08))
            .flex()
            .items_center()
            .gap(px(5.0))
            .font_family(sans_font())
            .text_size(px(12.0))
            .text_color(color)
            .child(icons::render_glyph(glyph, 13.0, color))
            .child(label);
        if let Some(add) = props
            .on_new_session
            .clone()
            .filter(|_| label == "Add a project")
        {
            button = button
                .cursor_pointer()
                .hover(move |s| s.bg(palette.bg_hover))
                .on_click(move |_, window, cx| add(None, window, cx));
        } else {
            button = button.opacity(0.7);
        }
        bar = bar.child(button);
    }

    let mut bell = div()
        .relative()
        .flex_shrink_0()
        .size(px(26.0))
        .flex()
        .items_center()
        .justify_center()
        .child(icons::render_glyph(UiGlyph::Bell, 14.0, palette.muted));
    if props.attention_count > 0 {
        bell = bell.child(
            div()
                .absolute()
                .top(px(-3.0))
                .right(px(-3.0))
                .min_w(px(13.0))
                .px(px(3.0))
                .rounded(px(4.0))
                .bg(palette.hot)
                .font_family(mono_font())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(9.0))
                .line_height(px(13.0))
                .text_center()
                .text_color(rgb(0x15161a))
                .child(props.attention_count.to_string()),
        );
    }
    bar.child(
        div()
            .flex_1()
            .h_full()
            .window_control_area(WindowControlArea::Drag),
    )
    .children(project_usage_strip(props.usage, &palette))
    .child(bell)
    .into_any_element()
}

#[derive(IntoElement)]
struct ProjectIndex {
    model: Arc<CachedProjectIndexModel>,
    palette: BeepPalette,
    select: SelectProjectCallback,
    pin: Option<ToggleProjectPinCallback>,
    open: Option<ProjectSessionCallback>,
}

#[derive(Default)]
struct IndexOptions {
    today: bool,
    default_sort: bool,
    collapsed: HashSet<SharedString>,
}

const INDEX_SESSION_LIMIT: usize = 5;

fn index_split(heights: &[usize]) -> usize {
    let total: usize = heights.iter().sum();
    let mut left = 0;
    heights
        .iter()
        .enumerate()
        .map(|(i, h)| {
            left += h;
            (left.abs_diff(total - left), i + 1)
        })
        .min()
        .map_or(0, |(_, i)| i)
}

impl RenderOnce for ProjectIndex {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let input = window.use_keyed_state("project-index-search", cx, |window, cx| {
            InputState::new(window, cx).placeholder("Search projects")
        });
        let focus = input.read(cx).focus_handle(cx);
        window.use_keyed_state("project-index-shortcut", cx, |window, cx| {
            let id = window.window_handle().window_id();
            cx.observe_keystrokes(move |_, event, window, cx| {
                if window.window_handle().window_id() == id
                    && event.action.is_none()
                    && matches!(event.keystroke.key.as_str(), "/" | "slash")
                    && event.keystroke.modifiers == Default::default()
                    && !focus.is_focused(window)
                {
                    focus.focus(window, cx);
                }
            })
        });
        let options =
            window.use_keyed_state("project-index-options", cx, |_, _| IndexOptions::default());
        let state = options.read(cx);
        let query = input.read(cx).value().trim().to_lowercase();
        let now = current_epoch_ms();
        let since = if state.today {
            now - now.rem_euclid(ONE_DAY_MS)
        } else {
            0
        };
        let mut column = div()
            .w_full()
            .px(px(18.0))
            .py(px(14.0))
            .flex()
            .flex_col()
            .gap(px(18.0))
            .child(self.toolbar(&input, &options, state, query.is_empty()));
        if query.is_empty() {
            column = column.children(self.active_projects(
                since,
                now,
                window.viewport_size().width < px(940.0),
            ));
        }
        let mut matches = false;
        for folder in &self.model.folders {
            let mut cards: Vec<_> = folder
                .project_indices
                .iter()
                .map(|&idx| &self.model.cards[idx])
                .filter(|card| {
                    let p = &card.project;
                    (since == 0
                        || card.latest_ms >= since
                        || card.run_label.is_some()
                        || card.open.iter().any(|row| row.status == RowStatus::Working))
                        && (query.is_empty()
                            || p.name.to_lowercase().contains(&query)
                            || folder.name.to_lowercase().contains(&query)
                            || p.local_path.as_ref().is_some_and(|path| {
                                path.to_string_lossy().to_lowercase().contains(&query)
                            }))
                })
                .collect();
            if cards.is_empty() {
                continue;
            }
            matches = true;
            cards.sort_by_key(|card| {
                (
                    !card.project.pinned,
                    std::cmp::Reverse(if state.default_sort {
                        0
                    } else {
                        card.latest_ms
                    }),
                )
            });
            column = column.child(self.section(
                folder,
                &cards,
                &options,
                query.is_empty() && state.collapsed.contains(&folder.key),
                now,
            ));
        }
        if !matches {
            column = column.child(render_quiet_empty_panel(
                if query.is_empty() {
                    "No projects active today."
                } else {
                    "No projects match."
                },
                &self.palette,
            ));
        }
        column
    }
}

impl ProjectIndex {
    fn toolbar(
        &self,
        input: &Entity<InputState>,
        options: &Entity<IndexOptions>,
        state: &IndexOptions,
        empty: bool,
    ) -> impl IntoElement {
        let palette = self.palette;
        let search = div()
            .w(px(240.0))
            .min_w_0()
            .h(px(28.0))
            .px(px(7.0))
            .rounded(px(6.0))
            .bg(project_tint(&palette, 0.04))
            .border_1()
            .border_color(project_tint(&palette, 0.08))
            .flex()
            .items_center()
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(input)
                        .appearance(false)
                        .xsmall()
                        .w_full()
                        .font_family(sans_font())
                        .text_size(px(12.5))
                        .text_color(palette.fg),
                ),
            )
            .children(empty.then(|| {
                div()
                    .px(px(5.0))
                    .rounded(px(3.0))
                    .bg(project_tint(&palette, 0.06))
                    .font_family(mono_font())
                    .text_size(px(10.5))
                    .line_height(px(16.0))
                    .text_color(palette.muted)
                    .child("/")
            }));

        let mut toggle = div()
            .flex_shrink_0()
            .h(px(26.0))
            .rounded(px(5.0))
            .bg(project_tint(&palette, 0.04))
            .flex()
            .items_center()
            .p(px(1.0));
        for (today, label) in [(false, "All"), (true, "Today")] {
            let options = options.clone();
            let active = state.today == today;
            toggle = toggle.child(
                div()
                    .id(label)
                    .h_full()
                    .px(px(10.0))
                    .rounded(px(4.0))
                    .bg(project_tint(&palette, if active { 0.09 } else { 0.0 }))
                    .border_1()
                    .border_color(project_tint(&palette, if active { 0.13 } else { 0.0 }))
                    .text_color(if active { palette.fg } else { palette.muted })
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .child(label)
                    .on_click(move |_, _, cx| {
                        options.update(cx, |state, cx| {
                            state.today = today;
                            cx.notify();
                        })
                    }),
            );
        }

        let options = options.clone();
        let default_sort = state.default_sort;
        let sort = Button::new("project-sort")
            .ghost()
            .xsmall()
            .flex_shrink_0()
            .h(px(26.0))
            .px(px(6.0))
            .rounded(px(5.0))
            .font_family(mono_font())
            .text_size(px(11.5))
            .gap(px(6.0))
            .text_color(palette.muted)
            .child(div().flex().flex_col().gap(px(3.0)).children(
                [11.0, 7.0, 3.0].map(|width| div().w(px(width)).h(px(1.0)).bg(palette.muted)),
            ))
            .child(if state.default_sort {
                "Default"
            } else {
                "Recent activity"
            })
            .child(icons::render_glyph(
                UiGlyph::ChevronDown,
                11.0,
                palette.muted,
            ))
            .dropdown_menu_with_anchor(gpui_kit::Anchor::TopRight, move |mut menu, _, _| {
                for (default, label) in [(true, "Default"), (false, "Recent activity")] {
                    let options = options.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(default == default_sort)
                            .on_click(move |_, _, cx| {
                                options.update(cx, |state, cx| {
                                    state.default_sort = default;
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            });
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(10.0))
            .font_family(mono_font())
            .text_size(px(11.5))
            .child(search)
            .child(div().flex_1())
            .child(toggle)
            .child(sort)
    }

    fn active_projects(&self, since: i64, now: i64, narrow: bool) -> Option<AnyElement> {
        let mut blocks: Vec<_> = self
            .model
            .cards
            .iter()
            .filter_map(|card| {
                let rows: Vec<_> = card
                    .open
                    .iter()
                    .filter(|row| {
                        since == 0
                            || row.updated_ms >= since
                            || matches!(row.status, RowStatus::Working | RowStatus::NeedsYou)
                    })
                    .collect();
                (!rows.is_empty()).then_some((card, rows))
            })
            .collect();
        if blocks.is_empty() {
            return None;
        }
        blocks.sort_by_key(|(_, rows)| std::cmp::Reverse(rows[0].updated_ms));
        let heights: Vec<_> = blocks
            .iter()
            .map(|(_, rows)| 46 + 55 * rows.len().min(INDEX_SESSION_LIMIT))
            .collect();
        let split = if narrow {
            blocks.len()
        } else {
            index_split(&heights)
        };
        let mut columns = div().w_full().flex().flex_row().gap(px(20.0)).mb(px(14.0));
        for group in [&blocks[..split], &blocks[split..]] {
            let mut column = div().flex_1().min_w_0().flex().flex_col().gap(px(18.0));
            for (card, rows) in group {
                column = column.child(self.session_card(&card.project, rows, now));
            }
            columns = columns.child(column);
            if narrow {
                break;
            }
        }
        Some(columns.into_any_element())
    }

    fn session_card(&self, project: &ProjectSummary, rows: &[&SessionRow], now: i64) -> AnyElement {
        let palette = self.palette;
        let select = self.select.clone();
        let id = project.id.clone();
        let heading = div()
            .id(SharedString::from(format!("project-heading-{id}")))
            .debug_selector(|| format!("project-heading-{id}"))
            .mb(px(6.0))
            .px(px(6.0))
            .h(px(18.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .cursor_pointer()
            .text_color(project_color(&palette, 0xb6bcc7, palette.muted))
            .hover(move |s| s.text_color(palette.fg))
            .font_family(sans_font())
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .child(project_badge(project.color_index, 16.0, 11.0))
            .child(div().min_w_0().truncate().child(project.name.clone()))
            .child(icons::render_glyph(
                UiGlyph::ExternalLink,
                10.0,
                palette.dim,
            ))
            .children((rows.len() > INDEX_SESSION_LIMIT).then(|| {
                div()
                    .ml_auto()
                    .text_color(palette.muted)
                    .child(format!("All {}", rows.len()))
            }))
            .on_click(move |_, window, cx| select(id.clone(), window, cx));
        let mut sessions = div()
            .w_full()
            .flex()
            .flex_col()
            .rounded(px(9.0))
            .bg(project_color(&palette, 0x15161a, palette.bg_surface).opacity(0.86))
            .border_1()
            .border_color(project_tint(&palette, 0.075))
            .overflow_hidden();
        for (i, row) in rows.iter().take(INDEX_SESSION_LIMIT).enumerate() {
            let open = self.open.clone();
            let machine = row.machine_id.clone();
            let session = row.id.clone();
            let preview = resolve_session_work_preview(row);
            let preview =
                if preview == format_branch_machine_meta(row) || row.machine_name.is_empty() {
                    preview
                } else {
                    format!("{} · {preview}", row.machine_name)
                };
            let mut item = div()
                .id(SharedString::from(format!(
                    "index-session-{}-{machine}-{session}",
                    project.id
                )))
                .w_full()
                .px(px(13.0))
                .py(px(10.0))
                .flex()
                .items_center()
                .gap(px(12.0))
                .cursor_pointer()
                .hover(move |s| s.bg(project_tint(&palette, 0.04)))
                .child(icons::render_harness_icon_sized(&row.agent, 16.0, &palette))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .font_family(sans_font())
                        .child(
                            div()
                                .truncate()
                                .text_size(px(13.0))
                                .line_height(px(17.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(project_color(&palette, 0xe6e8ec, palette.fg))
                                .child(row.title.clone()),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(11.5))
                                .line_height(px(15.0))
                                .text_color(project_color(&palette, 0x727782, palette.muted))
                                .child(preview),
                        ),
                )
                .child(session_age(
                    row.status,
                    compact_age(row, now),
                    11.5,
                    &palette,
                ))
                .on_click(move |_, window, cx| {
                    if let Some(cb) = &open {
                        cb(machine.clone(), session.clone(), window, cx);
                    }
                });
            if i > 0 {
                item = item.border_t_1().border_color(project_tint(&palette, 0.05));
            }
            sessions = sessions.child(item);
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(heading)
            .child(sessions)
            .into_any_element()
    }

    fn section(
        &self,
        folder: &CachedProjectFolderGroup,
        cards: &[&CachedProjectIndexCard],
        options: &Entity<IndexOptions>,
        collapsed: bool,
        now: i64,
    ) -> AnyElement {
        let palette = self.palette;
        let options = options.clone();
        let key = folder.key.clone();
        let mut heading = div()
            .id(key.clone())
            .debug_selector(|| folder.key.to_string())
            .group("projects-group")
            .w_full()
            .h(px(18.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .font_family(mono_font())
            .text_size(px(11.5))
            .text_color(project_color(&palette, 0x5e636d, palette.dim))
            .cursor_pointer()
            .child(icons::chevron(!collapsed, palette.muted))
            .on_click(move |_, _, cx| {
                options.update(cx, |state, cx| {
                    if !state.collapsed.remove(&key) {
                        state.collapsed.insert(key.clone());
                    }
                    cx.notify();
                })
            });
        if folder.custom {
            heading = heading.child(icons::render_glyph(UiGlyph::Folder, 13.0, palette.muted));
        }
        let name = if folder.custom || folder.name.as_ref() == "Other projects" {
            folder.name.clone()
        } else {
            format!("{}/", folder.name).into()
        };
        heading = heading
            .child(
                div()
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(project_color(&palette, 0xb0b5c0, palette.fg))
                    .child(name),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .child(plural_count(cards.len(), "repo", "repos")),
            );
        if folder.custom {
            let mut parents = folder.project_indices.iter().map(|&idx| {
                self.model.cards[idx]
                    .project
                    .local_path
                    .as_deref()
                    .and_then(std::path::Path::parent)
            });
            if let Some(Some(path)) = parents.next()
                && parents.all(|p| p == Some(path))
            {
                let display = dirs::home_dir()
                    .and_then(|home| path.strip_prefix(home).ok())
                    .map_or_else(
                        || path.to_owned(),
                        |rel| std::path::Path::new("~").join(rel),
                    );
                heading = heading.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(display.display().to_string()),
                );
            }
            heading = heading.child(
                div()
                    .ml_auto()
                    .flex_shrink_0()
                    .flex()
                    .gap(px(18.0))
                    .opacity(0.0)
                    .id("group-actions")
                    .cursor_default()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .group_hover("projects-group", |s| s.opacity(0.7))
                    .child("Rename")
                    .child("Folders...")
                    .child(div().text_color(palette.err).child("Remove")),
            );
        }
        let mut section = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .mb(px(12.0))
            .child(heading);
        if !collapsed {
            let mut grid = div().w_full().flex().flex_wrap().gap(px(10.0));
            for card in cards {
                grid = grid.child(self.tile(card, now));
            }
            section = section.child(grid);
        }
        section.into_any_element()
    }

    fn tile(&self, card: &CachedProjectIndexCard, now: i64) -> AnyElement {
        let palette = self.palette;
        let project = &card.project;
        let id = project.id.clone();
        let select = self.select.clone();
        let mut head = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(project_badge(project.color_index, 14.0, 10.0))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(12.5))
                    .line_height(px(17.0))
                    .text_color(project_color(&palette, 0xe6e8ec, palette.fg))
                    .child(card.repo_label.clone()),
            );
        if let Some(pin) = self.pin.clone() {
            let pid = id.clone();
            head = head.child(
                div()
                    .id(SharedString::from(format!("project-pin-{id}")))
                    .size(px(14.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(if project.pinned { 1.0 } else { 0.0 })
                    .group_hover("repo-tile", |s| s.opacity(1.0))
                    .child(render_pin_glyph(
                        11.0,
                        if project.pinned {
                            palette.hot
                        } else {
                            palette.muted
                        },
                    ))
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        pin(pid.clone(), window, cx);
                    }),
            );
        } else if project.pinned {
            head = head.child(render_pin_glyph(11.0, palette.hot));
        }
        if let Some(label) = &card.run_label {
            head = head.child(
                div()
                    .ml_auto()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .text_color(project_color(&palette, 0x9aa0aa, palette.muted))
                    .child(div().size(px(6.0)).rounded_full().bg(palette.accent))
                    .child(label.clone()),
            );
        }
        let age = if card.latest_ms > 0 {
            let short = display_short_age(card.latest_ms, now, &card.latest_label);
            match short.as_str() {
                "now" => "just now".into(),
                _ => format!("{short} ago").into(),
            }
        } else {
            card.latest_label.clone()
        };
        let foot = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(7.0))
            .text_color(project_color(&palette, 0x686d78, palette.muted))
            .child(div().flex_shrink_0().child(age))
            .children(
                card.where_label
                    .clone()
                    .map(|label| div().min_w_0().truncate().child(label)),
            )
            .children((project.machine_count > 1).then(|| {
                div()
                    .ml_auto()
                    .flex_shrink_0()
                    .text_size(px(10.5))
                    .text_color(project_color(&palette, 0x525762, palette.dim))
                    .child("Beep sync")
            }));
        div()
            .id(SharedString::from(format!("project-tile-{id}")))
            .debug_selector(|| format!("project-tile-{id}"))
            .group("repo-tile")
            .flex_1()
            .flex_basis(px(210.0))
            .min_w(px(195.0))
            .max_w(px(260.0))
            .px(px(12.0))
            .py(px(9.0))
            .rounded(px(8.0))
            .bg(project_color(&palette, 0x141519, palette.bg_surface).opacity(0.84))
            .border_1()
            .border_color(project_tint(&palette, 0.07))
            .cursor_pointer()
            .hover(move |s| s.border_color(project_tint(&palette, 0.14)))
            .flex()
            .flex_col()
            .gap(px(5.0))
            .font_family(mono_font())
            .text_size(px(11.0))
            .line_height(px(15.0))
            .on_click(move |_, window, cx| select(id.clone(), window, cx))
            .child(head)
            .child(foot)
            .into_any_element()
    }
}

fn display_short_age(updated_ms: i64, now: i64, fallback: &str) -> String {
    let age = format_rail_past_age(updated_ms, now, fallback);
    age.strip_suffix(" m")
        .map(|n| format!("{n} min"))
        .unwrap_or(age)
}

fn compact_age(row: &SessionRow, now: i64) -> SharedString {
    if row.updated_ms > 0 {
        icons::format_relative_time_compact(row.updated_ms, now).into()
    } else {
        row.updated_label.clone().into()
    }
}

fn project_badge(color_index: u8, width: f32, height: f32) -> impl IntoElement {
    let color = crate::theme::swatch_color(color_index);
    div()
        .w(px(width))
        .h(px(height))
        .flex_shrink_0()
        .rounded(px(3.0))
        .overflow_hidden()
        .bg(color)
        .flex()
        .flex_col()
        .justify_between()
        .child(div().h(px(2.0)).bg(Hsla::from(rgb(0xffffff)).opacity(0.32)))
        .child(div().h(px(2.0)).bg(Hsla::from(rgb(0)).opacity(0.4)))
        .child(div().h(px(2.0)).bg(Hsla::from(rgb(0)).opacity(0.52)))
}

fn project_color(palette: &BeepPalette, dark: u32, light: Hsla) -> Hsla {
    if palette.dark {
        rgb(dark).into()
    } else {
        light
    }
}

fn project_tint(palette: &BeepPalette, alpha: f32) -> Hsla {
    project_color(palette, 0xffffff, palette.fg).opacity(alpha)
}

fn session_age(
    status: RowStatus,
    label: SharedString,
    size: f32,
    palette: &BeepPalette,
) -> gpui_kit::Div {
    let mut age = div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(6.0))
        .font_family(mono_font())
        .text_size(px(size))
        .text_color(project_color(palette, 0x727782, palette.muted));
    match status {
        RowStatus::NeedsYou | RowStatus::Failed => {
            age = age.child(div().size(px(6.0)).rounded_full().bg(palette.needs_you));
        }
        RowStatus::Working => {
            let mark = div()
                .grid()
                .grid_cols(2)
                .grid_rows(2)
                .size(px(7.0))
                .gap(px(1.0))
                .children(
                    [0.45, 1.0, 0.8, 0.55].map(|opacity| div().bg(palette.accent.opacity(opacity))),
                );
            return age.child(mark).child("now");
        }
        RowStatus::Idle | RowStatus::Unread => {}
    }
    age.child(label)
}

fn rail_active_fill(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        Hsla::from(rgb(0xFFFFFF)).opacity(0.065)
    } else {
        palette.bg_selected
    }
}

fn rail_hover_fill(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        Hsla::from(rgb(0xFFFFFF)).opacity(0.04)
    } else {
        palette.bg_hover
    }
}

/// Renders the `268px` left Project Rail (`.rail`) replacing the global Home sidebar whenever
/// `MainScreen::Projects` has `selected_project: Some(project)`.
pub fn render_project_rail(props: ProjectRailProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let project = props.project;
    let active_bg = rail_active_fill(&palette);
    let hover_bg = rail_hover_fill(&palette);

    let rail_backdrop = painted_art::render_project_rail_art(&project.name, palette.dark);

    #[cfg(target_os = "macos")]
    let top_spacer = div()
        .w_full()
        .h(px(36.0))
        .flex_shrink_0()
        .window_control_area(WindowControlArea::Drag);

    #[cfg(not(target_os = "macos"))]
    let top_spacer = div()
        .w_full()
        .h(px(8.0))
        .flex_shrink_0()
        .window_control_area(WindowControlArea::Drag);

    let back_cb = props.on_back_to_projects;
    let back_btn = div()
        .id("project-rail-back-btn")
        .min_w_0()
        .flex_1()
        .h(px(26.0))
        .px(px(6.0))
        .rounded(px(RADIUS_XS))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .flex()
        .items_center()
        .gap(px(6.0))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            if let Some(ref cb) = back_cb {
                cb(window, cx);
            }
        })
        .child(render_arrow_left_glyph(12.0, palette.muted))
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.5))
                .text_color(palette.muted)
                .child(SharedString::from(project.name.clone())),
        );

    let toggle_cb = props.on_toggle_sidebar;
    let collapse_btn = div()
        .id("project-rail-collapse-btn")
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
            if let Some(ref cb) = toggle_cb {
                cb(window, cx);
            }
        })
        .child(icons::render_glyph(
            UiGlyph::SidebarToggle,
            14.0,
            palette.muted.opacity(0.78),
        ));

    let header_row = div()
        .w_full()
        .h(px(32.0))
        .flex_shrink_0()
        .px(px(8.0))
        .mb(px(4.0))
        .window_control_area(WindowControlArea::Drag)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(4.0))
        .child(back_btn)
        .child(collapse_btn);

    let filter_field = if let Some(input_el) = props.filter_input {
        div().flex_1().min_w_0().child(input_el).into_any_element()
    } else {
        let placeholder_text = if props.filter_query.trim().is_empty() {
            SharedString::from("Filter sessions")
        } else {
            SharedString::from(props.filter_query.to_owned())
        };
        let placeholder_color = if props.filter_query.trim().is_empty() {
            palette.dim
        } else {
            palette.fg
        };
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .font_family(sans_font())
            .text_size(px(12.0))
            .text_color(placeholder_color)
            .child(placeholder_text)
            .into_any_element()
    };

    let filter_row = div()
        .id("project-rail-filter-box")
        .mx(px(10.0))
        .mb(px(8.0))
        .h(px(28.0))
        .px(px(8.0))
        .flex_shrink_0()
        .rounded(px(6.0))
        .bg(project_tint(&palette, 0.035))
        .border_1()
        .border_color(project_tint(&palette, 0.075))
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(filter_field);

    let rail_model = cached_project_rail_model(project, props.sessions, props.filter_query);
    let workspace_model = cached_project_workspace_model(
        project,
        props.sessions,
        props.forge_notices,
        props.machines,
    );
    let now_ms = current_epoch_ms();

    let mut list_col = div().w_full().pb(px(10.0)).flex().flex_col().gap(px(2.0));

    if !rail_model.running.is_empty() {
        list_col = list_col.child(render_rail_section_heading(
            "RUNNING",
            rail_model.running_count_label.clone(),
            8.0,
            &palette,
        ));

        for entry in &rail_model.running {
            let row = &props.sessions[entry.session_idx];
            let is_current =
                props.active_session == Some((row.machine_id.as_str(), row.id.as_str()));
            let diff_counts = props.active_diff_stats.and_then(|(m_id, s_id, add, del)| {
                (m_id == row.machine_id && s_id == row.id && (add > 0 || del > 0))
                    .then_some((add, del))
            });
            list_col = list_col.child(render_rail_running_row(
                entry,
                row,
                is_current,
                diff_counts,
                &palette,
                props.on_open_session.clone(),
            ));
        }
    }

    if rail_model.past_total > 0 {
        list_col = list_col.child(render_rail_section_heading(
            "PAST",
            rail_model.past_total_label.clone(),
            10.0,
            &palette,
        ));

        for entry in &rail_model.past_shown {
            let row = &props.sessions[entry.session_idx];
            let is_current =
                props.active_session == Some((row.machine_id.as_str(), row.id.as_str()));
            let age = display_short_age(row.updated_ms, now_ms, &row.updated_label);
            list_col = list_col.child(render_rail_past_row(
                entry,
                row,
                is_current,
                age,
                &palette,
                props.on_open_session.clone(),
            ));
        }

        if let Some(ref all_label) = rail_model.all_past_button_label {
            let tab_cb = props.on_select_tab.clone();
            list_col = list_col.child(
                div()
                    .id("project-rail-all-sessions-btn")
                    .mx(px(6.0))
                    .mt(px(4.0))
                    .h(px(26.0))
                    .px(px(8.0))
                    .rounded(px(RADIUS_XS))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_bg).text_color(palette.fg))
                    .flex()
                    .items_center()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.0))
                    .text_color(palette.muted)
                    .on_click(move |_, window, cx| {
                        if let Some(ref cb) = tab_cb {
                            cb(ProjectTab::Sessions, window, cx);
                        }
                    })
                    .child(all_label.clone()),
            );
        }
    }

    if rail_model.running.is_empty() && rail_model.past_total == 0 {
        let empty_hint = if props.filter_query.trim().is_empty() {
            "No sessions yet"
        } else {
            "No matching sessions"
        };
        list_col = list_col.child(
            div()
                .px(px(12.0))
                .py(px(8.0))
                .font_family(sans_font())
                .text_size(px(12.0))
                .text_color(palette.dim)
                .child(empty_hint),
        );
    }

    let scroll_rail = div()
        .id("project-rail-sessions-scroll")
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .child(list_col);

    let card_rows: [(&str, &str, SharedString, ProjectTab); 4] = [
        (
            "rail-card-prs",
            "Pull requests",
            workspace_model.rail_prs_label.clone(),
            ProjectTab::PullRequests,
        ),
        (
            "rail-card-issues",
            "Issues",
            workspace_model.rail_issues_label.clone(),
            ProjectTab::Issues,
        ),
        (
            "rail-card-sessions",
            "Sessions",
            workspace_model.rail_sessions_label.clone(),
            ProjectTab::Sessions,
        ),
        (
            "rail-card-machines",
            "Machines",
            workspace_model.rail_machines_label.clone(),
            ProjectTab::Machines,
        ),
    ];

    let mut bottom_card = div()
        .id("project-rail-bottom-card")
        .flex_shrink_0()
        .mx(px(8.0))
        .mt(px(8.0))
        .mb(px(10.0))
        .p(px(4.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(project_tint(&palette, 0.075))
        .bg(project_color(&palette, 0x0f1011, palette.bg_base).opacity(0.86))
        .flex()
        .flex_col()
        .gap(px(1.0));

    for (row_id, label, count_label, tab) in card_rows {
        let is_active = props.active_tab == tab
            || (tab == ProjectTab::PullRequests && props.active_tab == ProjectTab::PrsAndIssues);
        let next_tab = if is_active { ProjectTab::Overview } else { tab };
        let icon_color = if is_active { palette.fg } else { palette.muted };
        let icon = match tab {
            ProjectTab::PullRequests => icons::render_glyph(UiGlyph::Pr, 13.0, icon_color),
            ProjectTab::Issues => render_issue_glyph(13.0, icon_color),
            ProjectTab::Sessions => icons::render_glyph(UiGlyph::Terminals, 13.0, icon_color),
            _ => icons::render_glyph(UiGlyph::Refresh, 13.0, icon_color),
        };
        let tab_cb = props.on_select_tab.clone();

        bottom_card = bottom_card.child(
            div()
                .id(row_id)
                .w_full()
                .h(px(28.0))
                .px(px(8.0))
                .rounded(px(RADIUS_XS))
                .bg(if is_active {
                    active_bg
                } else {
                    palette.bg_sidebar.opacity(0.0)
                })
                .cursor_pointer()
                .hover(move |s| s.bg(if is_active { active_bg } else { hover_bg }))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = tab_cb {
                        cb(next_tab, window, cx);
                    }
                })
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
                                .text_size(px(12.5))
                                .text_color(if is_active {
                                    palette.fg
                                } else {
                                    palette.fg.opacity(0.88)
                                })
                                .child(label),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(mono_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(11.0))
                        .text_color(palette.dim)
                        .child(count_label),
                ),
        );
    }

    div()
        .id("project-rail")
        .relative()
        .w(px(PROJECT_RAIL_WIDTH_PX))
        .flex_shrink_0()
        .h_full()
        .bg(palette.bg_sidebar)
        .border_r_1()
        .border_color(palette.border)
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(rail_backdrop)
        .child(top_spacer)
        .child(header_row)
        .child(filter_row)
        .child(scroll_rail)
        .child(bottom_card)
        .into_any_element()
}

fn render_rail_section_heading(
    title: &'static str,
    count_label: SharedString,
    pt_px: f32,
    palette: &BeepPalette,
) -> AnyElement {
    div()
        .w_full()
        .px(px(12.0))
        .pt(px(pt_px))
        .pb(px(4.0))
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
                .font_weight(FontWeight::NORMAL)
                .text_size(px(10.0))
                .text_color(palette.dim)
                .child(count_label),
        )
        .into_any_element()
}

fn resolve_session_work_preview(row: &SessionRow) -> String {
    row.doing
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            row.last_message_preview
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            row.last_command
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .map(str::to_owned)
        .unwrap_or_else(|| {
            if matches!(row.status, RowStatus::NeedsYou | RowStatus::Failed) {
                "Needs your input".to_owned()
            } else {
                format_branch_machine_meta(row)
            }
        })
}

fn render_rail_running_row(
    entry: &CachedRailRunningRow,
    row: &SessionRow,
    is_current: bool,
    diff_counts: Option<(usize, usize)>,
    palette: &BeepPalette,
    on_open_session: Option<ProjectSessionCallback>,
) -> AnyElement {
    let palette = *palette;
    let _ = entry.subagent_count;
    let active_bg = rail_active_fill(&palette);
    let hover_bg = rail_hover_fill(&palette);
    let item_id = entry.item_id.clone();
    let m_id = row.machine_id.clone();
    let s_id = row.id.clone();

    let top_line = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(7.0))
        .child(icons::render_harness_icon_sized(&row.agent, 15.0, &palette))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(sans_font())
                .font_weight(if is_current {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_size(px(12.5))
                .line_height(px(17.0))
                .text_color(project_color(&palette, 0xe6e8ec, palette.fg))
                .child(entry.title.clone()),
        )
        .child(session_age(
            row.status,
            entry.updated_label.clone(),
            11.0,
            &palette,
        ));

    let mut second_line = div()
        .w_full()
        .pl(px(22.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.5))
                .line_height(px(15.0))
                .text_color(project_color(&palette, 0x727782, palette.muted))
                .child(entry.work_preview.clone()),
        );

    if let Some((add, del)) = diff_counts {
        let mut diff_row = div().flex_shrink_0().flex().items_center().gap(px(4.0));
        if add > 0 {
            diff_row = diff_row.child(
                div()
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(palette.ok)
                    .child(SharedString::from(format!("+{add}"))),
            );
        }
        if del > 0 {
            diff_row = diff_row.child(
                div()
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(palette.err)
                    .child(SharedString::from(format!("-{del}"))),
            );
        }
        second_line = second_line.child(diff_row);
    } else if let Some(ref badge) = entry.subagent_badge {
        second_line = second_line.child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child(badge.clone()),
        );
    }

    div()
        .id(item_id)
        .relative()
        .mx(px(6.0))
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(project_tint(&palette, if is_current { 0.09 } else { 0.0 }))
        .children(is_current.then(|| {
            div()
                .absolute()
                .left_0()
                .top(px(5.0))
                .bottom(px(5.0))
                .w(px(2.0))
                .rounded_r(px(2.0))
                .bg(palette.accent)
        }))
        .bg(if is_current {
            active_bg
        } else {
            palette.bg_sidebar.opacity(0.0)
        })
        .cursor_pointer()
        .hover(move |s| s.bg(if is_current { active_bg } else { hover_bg }))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .on_click(move |_, window, cx| {
            if let Some(ref cb) = on_open_session {
                cb(m_id.clone(), s_id.clone(), window, cx);
            }
        })
        .child(top_line)
        .child(second_line)
        .into_any_element()
}

fn render_rail_past_row(
    entry: &CachedRailPastRow,
    row: &SessionRow,
    is_current: bool,
    short_age: String,
    palette: &BeepPalette,
    on_open_session: Option<ProjectSessionCallback>,
) -> AnyElement {
    let palette = *palette;
    let _ = entry.subagent_count;
    let active_bg = rail_active_fill(&palette);
    let hover_bg = rail_hover_fill(&palette);
    let item_id = entry.item_id.clone();
    let m_id = row.machine_id.clone();
    let s_id = row.id.clone();

    div()
        .id(item_id)
        .mx(px(6.0))
        .h(px(28.0))
        .px(px(10.0))
        .rounded(px(6.0))
        .bg(if is_current {
            active_bg
        } else {
            palette.bg_sidebar.opacity(0.0)
        })
        .cursor_pointer()
        .hover(move |s| s.bg(if is_current { active_bg } else { hover_bg }))
        .flex()
        .items_center()
        .gap(px(7.0))
        .on_click(move |_, window, cx| {
            if let Some(ref cb) = on_open_session {
                cb(m_id.clone(), s_id.clone(), window, cx);
            }
        })
        .child(icons::render_harness_icon_sized(&row.agent, 13.0, &palette))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(if is_current {
                    palette.fg
                } else {
                    project_color(&palette, 0xa8adb8, palette.muted)
                })
                .child(entry.title.clone()),
        )
        .child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.0))
                .text_color(project_color(&palette, 0x727782, palette.muted))
                .child(SharedString::from(short_age)),
        )
        .into_any_element()
}

fn render_single_project_screen(
    project: &ProjectSummary,
    props: ProjectsViewProps<'_>,
    palette: &BeepPalette,
) -> AnyElement {
    let palette = *palette;
    let header = render_single_project_header(SingleProjectHeaderProps {
        project,
        active_tab: props.active_tab,
        usage: props.usage,
        attention_count: props.attention_count,
        palette: &palette,
        on_back_to_projects: props.on_back_to_projects.clone(),
        on_select_tab: props.on_select_tab.clone(),
        on_toggle_pin: props.on_toggle_pin.clone(),
        on_new_session: props.on_new_session.clone(),
    });

    let workspace_model = cached_project_workspace_model(
        project,
        props.sessions,
        props.forge_notices,
        props.machines,
    );
    let _ = (
        workspace_model.online_machines,
        workspace_model.total_machines,
    );

    let status_strip = render_project_status_strip(
        &workspace_model,
        props.active_tab,
        &palette,
        props.on_select_tab.clone(),
    );

    let main_body = match props.active_tab {
        ProjectTab::Overview => render_project_board_overview(
            project,
            props.sessions,
            props.composer,
            &palette,
            props.on_open_session,
            props.on_new_session,
        ),
        ProjectTab::Running => render_project_running_detail(
            &workspace_model.folded.needs_you,
            &workspace_model.folded.running,
            props.sessions,
            &palette,
            props.on_select_tab,
            props.on_open_session,
        ),
        ProjectTab::Sessions => render_project_sessions_detail(
            &workspace_model.folded,
            props.sessions,
            props.sessions_limit,
            props.show_subagents,
            &palette,
            props.on_select_tab,
            props.on_open_session,
            props.on_show_more_sessions,
            props.on_toggle_subagents,
        ),
        ProjectTab::PullRequests => render_project_forge_list_detail(
            &project.id,
            "prs",
            "project-prs-show-more",
            "PULL REQUESTS",
            Arc::clone(&workspace_model.prs),
            "No open pull requests.",
            &palette,
            props.on_select_tab,
            props.on_open_session,
            props.on_open_forge_url,
        ),
        ProjectTab::Issues => render_project_forge_list_detail(
            &project.id,
            "issues",
            "project-issues-show-more",
            "ISSUES",
            Arc::clone(&workspace_model.issues),
            "No open issues.",
            &palette,
            props.on_select_tab,
            props.on_open_session,
            props.on_open_forge_url,
        ),
        ProjectTab::PrsAndIssues => render_project_combined_forge_detail(
            &project.id,
            Arc::clone(&workspace_model.prs),
            Arc::clone(&workspace_model.issues),
            &palette,
            props.on_select_tab,
            props.on_open_session,
            props.on_open_forge_url,
        ),
        ProjectTab::Machines => render_project_machines_detail(
            project,
            &workspace_model.machine_indices,
            props.machines,
            &palette,
            props.on_select_tab,
        ),
    };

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
        .child(main_body)
        .into_any_element()
}

fn render_project_status_strip(
    workspace_model: &CachedProjectWorkspaceModel,
    active_tab: ProjectTab,
    palette: &BeepPalette,
    on_select_tab: Option<SelectProjectTabCallback>,
) -> AnyElement {
    let palette = *palette;

    let cells: [(&str, SharedString, SharedString, ProjectTab, bool); 6] = [
        (
            "pj-strip-branch",
            workspace_model.folded.branch.clone(),
            SharedString::from("branch"),
            ProjectTab::Overview,
            false,
        ),
        (
            "pj-strip-running",
            workspace_model.strip_running_label.clone(),
            SharedString::from("running"),
            ProjectTab::Overview,
            false,
        ),
        (
            "pj-strip-machines",
            SharedString::from("Machines"),
            workspace_model.rail_machines_label.clone(),
            ProjectTab::Machines,
            true,
        ),
        (
            "pj-strip-prs",
            workspace_model.strip_prs_label.clone(),
            SharedString::from("open"),
            ProjectTab::PullRequests,
            true,
        ),
        (
            "pj-strip-issues",
            workspace_model.strip_issues_label.clone(),
            SharedString::from("open"),
            ProjectTab::Issues,
            true,
        ),
        (
            "pj-strip-sessions",
            SharedString::from("Sessions"),
            workspace_model.rail_sessions_label.clone(),
            ProjectTab::Sessions,
            true,
        ),
    ];

    let cell_len = cells.len();
    let mut strip = div()
        .id("project-status-strip")
        .mx(px(14.0))
        .my(px(10.0))
        .h(px(PROJECT_STATUS_STRIP_HEIGHT_PX))
        .flex_shrink_0()
        .bg(project_tint(&palette, 0.025))
        .border_1()
        .border_color(project_tint(&palette, 0.07))
        .rounded(px(8.0))
        .overflow_hidden()
        .flex()
        .items_center();

    for (idx, (id, bold_text, muted_text, target_tab, toggleable)) in cells.into_iter().enumerate()
    {
        let is_active = toggleable && active_tab == target_tab;
        let click_tab = if is_active {
            ProjectTab::Overview
        } else {
            target_tab
        };
        let cb = on_select_tab.clone();
        let mut cell = div()
            .id(id)
            .h_full()
            .px(px(12.0))
            .bg(if is_active {
                palette.bg_elevated
            } else {
                palette.bg_surface.opacity(0.0)
            })
            .cursor_pointer()
            .hover(move |s| s.bg(palette.bg_elevated))
            .flex()
            .items_center()
            .gap(px(5.0))
            .on_click(move |_, window, cx| {
                if let Some(ref select) = cb {
                    select(click_tab, window, cx);
                }
            })
            .child(
                div()
                    .font_family(sans_font())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(12.0))
                    .text_color(palette.fg)
                    .child(bold_text),
            )
            .child(
                div()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.0))
                    .text_color(palette.muted)
                    .child(muted_text),
            );

        if idx + 1 < cell_len {
            cell = cell.border_r_1().border_color(palette.border);
        }

        strip = strip.child(cell);
    }

    strip.into_any_element()
}

fn render_project_board_overview(
    project: &ProjectSummary,
    all_sessions: &[SessionRow],
    composer: Option<ProjectFloatingComposerProps<'_>>,
    palette: &BeepPalette,
    on_open_session: Option<ProjectSessionCallback>,
    on_new_session: Option<ProjectNewSessionCallback>,
) -> AnyElement {
    let palette = *palette;
    let now_ms = quantize_board_now_ms(current_epoch_ms());
    let board_model = cached_project_board_model(project, all_sessions, now_ms);
    let populated = board_model.populated_lanes();

    let lanes_content = if populated.is_empty() {
        div().w_full().pb(px(124.0)).into_any_element()
    } else {
        let mut row = div()
            .w_full()
            .px(px(16.0))
            .pt(px(6.0))
            .pb(px(124.0))
            .flex()
            .flex_row()
            .items_start()
            .gap(px(16.0));

        for (lane_kind, count_label, entries) in populated {
            let mut col = div()
                .w(px(PROJECT_BOARD_LANE_WIDTH_PX))
                .flex_1()
                .min_w(px(216.0))
                .max_w(px(320.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .w_full()
                        .px(px(2.0))
                        .pb(px(2.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .font_family(mono_font())
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(10.5))
                                .text_color(palette.dim)
                                .child(lane_kind.label()),
                        )
                        .child(
                            div()
                                .font_family(mono_font())
                                .font_weight(FontWeight::NORMAL)
                                .text_size(px(10.5))
                                .text_color(palette.dim)
                                .child(count_label.clone()),
                        ),
                );

            for card in entries {
                col = col.child(render_project_board_card(
                    lane_kind,
                    card,
                    &all_sessions[card.session_idx],
                    &palette,
                    on_open_session.clone(),
                ));
            }

            row = row.child(col);
        }

        row.into_any_element()
    };

    let board_scroll = div()
        .id("project-board-lanes-scroll")
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .child(lanes_content);

    let floating_composer =
        render_project_floating_composer(project, composer, &palette, on_new_session);

    div()
        .id("project-board-overview")
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .bg(palette.bg_base)
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(painted_art::render_project_horizon_backdrop(
            &project.name,
            palette.dark,
        ))
        .child(board_scroll)
        .child(floating_composer)
        .into_any_element()
}

fn format_branch_machine_meta(row: &SessionRow) -> String {
    match row
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty())
    {
        Some(branch) => format!("{branch} · {}", row.machine_name),
        None => row.machine_name.clone(),
    }
}

fn render_project_board_card(
    lane_kind: ProjectBoardLaneKind,
    card: &CachedBoardCard,
    row: &SessionRow,
    palette: &BeepPalette,
    on_open_session: Option<ProjectSessionCallback>,
) -> AnyElement {
    let palette = *palette;
    let _ = card.subagent_count;
    let m_id = row.machine_id.clone();
    let s_id = row.id.clone();

    let mut title_row = div().w_full().flex().items_center().gap(px(6.0)).child(
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .font_family(sans_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(13.0))
            .line_height(px(18.0))
            .text_color(palette.fg)
            .child(card.title.clone()),
    );
    if let Some(ref badge) = card.subagent_badge {
        title_row = title_row.child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(10.5))
                .text_color(palette.dim)
                .child(badge.clone()),
        );
    }

    let meta_row = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(icons::render_harness_icon_sized(&row.agent, 14.0, &palette))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(card.branch_machine_meta.clone()),
        );

    let footer_row = match lane_kind {
        ProjectBoardLaneKind::NeedsYou => div()
            .w_full()
            .pt(px(2.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(palette.needs_you)
                    .child(card.footer_text.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .h(px(21.0))
                    .px(px(8.0))
                    .rounded(px(RADIUS_XS))
                    .bg(palette.needs_you.opacity(0.14))
                    .border_1()
                    .border_color(palette.needs_you.opacity(0.45))
                    .flex()
                    .items_center()
                    .font_family(sans_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(11.0))
                    .text_color(palette.needs_you)
                    .child("Answer"),
            )
            .into_any_element(),
        ProjectBoardLaneKind::Working => div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .w(px(5.5))
                    .h(px(5.5))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(palette.ok),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child(card.footer_text.clone()),
            )
            .into_any_element(),
        ProjectBoardLaneKind::ReadyToReview | ProjectBoardLaneKind::DoneToday => div()
            .w_full()
            .font_family(mono_font())
            .text_size(px(11.0))
            .text_color(palette.dim)
            .child(card.footer_text.clone())
            .into_any_element(),
    };

    div()
        .id(card.card_id.clone())
        .w_full()
        .p(px(13.0))
        .rounded(px(9.0))
        .bg(project_color(&palette, 0x16171b, palette.bg_surface).opacity(0.84))
        .border_1()
        .border_color(project_tint(&palette, 0.085))
        .cursor_pointer()
        .hover(move |s| {
            s.bg(palette.bg_elevated.opacity(0.94))
                .border_color(palette.border_strong)
        })
        .flex()
        .flex_col()
        .gap(px(5.0))
        .on_click(move |_, window, cx| {
            if let Some(ref cb) = on_open_session {
                cb(m_id.clone(), s_id.clone(), window, cx);
            }
        })
        .child(title_row)
        .child(meta_row)
        .child(footer_row)
        .into_any_element()
}

fn render_project_floating_composer(
    project: &ProjectSummary,
    composer: Option<ProjectFloatingComposerProps<'_>>,
    palette: &BeepPalette,
    on_new_session: Option<ProjectNewSessionCallback>,
) -> AnyElement {
    let palette = *palette;

    let (
        input_area,
        has_text,
        mode,
        machine_name,
        machine_online,
        machine_color_index,
        agent_id,
        model_label,
        on_set_mode,
        on_cycle_machine,
        on_cycle_model,
        on_submit,
    ) = if let Some(comp) = composer {
        let field = if let Some(el) = comp.input_element {
            div().w_full().min_h(px(22.0)).child(el).into_any_element()
        } else {
            render_fallback_project_composer_prompt(project, &palette, on_new_session.clone())
        };
        (
            field,
            comp.has_text,
            comp.mode,
            comp.machine_name.to_owned(),
            comp.machine_online,
            comp.machine_color_index,
            comp.agent_id.to_owned(),
            comp.model_label.to_owned(),
            comp.on_set_mode,
            comp.on_cycle_machine,
            comp.on_cycle_model,
            comp.on_submit,
        )
    } else {
        (
            render_fallback_project_composer_prompt(project, &palette, on_new_session.clone()),
            false,
            ProjectComposerMode::Agent,
            "local".to_owned(),
            true,
            project.color_index,
            "claude".to_owned(),
            "Claude".to_owned(),
            None,
            None,
            None,
            None,
        )
    };

    let mut mode_pill = div()
        .flex_shrink_0()
        .p(px(1.0))
        .rounded(px(RADIUS_XS))
        .bg(palette.bg_base)
        .border_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .gap(px(1.0));

    for entry_mode in [ProjectComposerMode::Agent, ProjectComposerMode::Manager] {
        let is_selected = mode == entry_mode;
        let mode_cb = on_set_mode.clone();
        let btn_id = match entry_mode {
            ProjectComposerMode::Agent => "project-composer-mode-agent",
            ProjectComposerMode::Manager => "project-composer-mode-manager",
        };
        mode_pill = mode_pill.child(
            div()
                .id(btn_id)
                .h(px(20.0))
                .px(px(7.0))
                .rounded(px(3.5))
                .bg(if is_selected {
                    palette.bg_elevated
                } else {
                    palette.bg_base.opacity(0.0)
                })
                .cursor_pointer()
                .hover(move |s| {
                    if is_selected {
                        s.bg(palette.bg_elevated)
                    } else {
                        s.bg(palette.bg_hover)
                    }
                })
                .flex()
                .items_center()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.0))
                .text_color(if is_selected {
                    palette.fg
                } else {
                    palette.muted
                })
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = mode_cb {
                        cb(entry_mode, window, cx);
                    }
                })
                .child(entry_mode.label()),
        );
    }

    let machine_btn = div()
        .id("project-composer-machine-btn")
        .flex_shrink_0()
        .h(px(22.0))
        .px(px(6.0))
        .rounded(px(RADIUS_XS))
        .cursor_pointer()
        .hover(move |s| s.bg(palette.bg_hover))
        .flex()
        .items_center()
        .gap(px(5.0))
        .on_click(move |_, window, cx| {
            if let Some(ref cb) = on_cycle_machine {
                cb(window, cx);
            }
        })
        .child(icons::render_machine_dot(
            machine_online,
            machine_color_index,
            &palette,
        ))
        .child(
            div()
                .font_family(sans_font())
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(SharedString::from(machine_name)),
        );

    let left_controls = div()
        .min_w_0()
        .flex_1()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(mode_pill)
        .child(machine_btn)
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_family(sans_font())
                .text_size(px(11.5))
                .text_color(palette.dim)
                .child("Current checkout as it is"),
        );

    let model_btn = div()
        .id("project-composer-model-btn")
        .h(px(22.0))
        .px(px(6.0))
        .rounded(px(RADIUS_XS))
        .cursor_pointer()
        .hover(move |s| s.bg(palette.bg_hover))
        .flex()
        .items_center()
        .gap(px(5.0))
        .on_click(move |_, window, cx| {
            if let Some(ref cb) = on_cycle_model {
                cb(window, cx);
            }
        })
        .child(icons::render_harness_icon_sized(&agent_id, 14.0, &palette))
        .child(
            div()
                .max_w(px(140.0))
                .truncate()
                .font_family(sans_font())
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(SharedString::from(model_label)),
        );

    let project_id_fallback = project.id.clone();
    let send_btn = div()
        .id("project-composer-send-btn")
        .w(px(22.0))
        .h(px(22.0))
        .flex_shrink_0()
        .rounded(px(RADIUS_XS))
        .bg(if has_text {
            palette.accent
        } else {
            palette.bg_elevated
        })
        .border_1()
        .border_color(if has_text {
            palette.accent
        } else {
            palette.border
        })
        .cursor_pointer()
        .hover(move |s| {
            if has_text {
                s.opacity(0.92)
            } else {
                s.bg(palette.bg_hover)
            }
        })
        .flex()
        .items_center()
        .justify_center()
        .on_click(move |_, window, cx| {
            if let Some(ref submit) = on_submit {
                submit(window, cx);
            } else if let Some(ref fallback_new) = on_new_session {
                fallback_new(Some(project_id_fallback.clone()), window, cx);
            }
        })
        .child(icons::render_glyph(
            UiGlyph::Send,
            11.5,
            if has_text {
                Hsla::from(rgb(0xFFFFFF))
            } else {
                palette.dim
            },
        ));

    let right_controls = div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(model_btn)
        .child(send_btn);

    let controls_row = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(left_controls)
        .child(right_controls);

    let card = div()
        .id("project-floating-composer-card")
        .w_full()
        .max_w(px(PROJECT_COMPOSER_MAX_WIDTH_PX))
        .occlude()
        .px(px(14.0))
        .py(px(10.0))
        .rounded(px(12.0))
        .bg(project_color(&palette, 0x111215, palette.bg_surface).opacity(0.88))
        .border_1()
        .border_color(project_tint(&palette, 0.12))
        .shadow_lg()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(input_area)
        .child(controls_row);

    let hints = div()
        .font_family(mono_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(10.5))
        .text_color(palette.dim)
        .child("⌘M model   esc back");

    div()
        .absolute()
        .bottom(px(16.0))
        .left_0()
        .right_0()
        .px(px(16.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(5.0))
        .child(card)
        .child(hints)
        .into_any_element()
}

fn render_fallback_project_composer_prompt(
    project: &ProjectSummary,
    palette: &BeepPalette,
    on_new_session: Option<ProjectNewSessionCallback>,
) -> AnyElement {
    let palette = *palette;
    let project_id = project.id.clone();
    let placeholder = format!("Describe a task for a coding agent in {}", project.name);

    div()
        .id("project-floating-composer-fallback")
        .w_full()
        .min_h(px(22.0))
        .cursor_pointer()
        .flex()
        .items_center()
        .font_family(sans_font())
        .text_size(px(13.0))
        .text_color(palette.dim)
        .on_click(move |_, window, cx| {
            if let Some(ref cb) = on_new_session {
                cb(Some(project_id.clone()), window, cx);
            }
        })
        .child(SharedString::from(placeholder))
        .into_any_element()
}

fn render_subtab_back_bar(
    trailing: Option<AnyElement>,
    palette: &BeepPalette,
    on_select_tab: Option<SelectProjectTabCallback>,
) -> AnyElement {
    let palette = *palette;
    let back_btn = div()
        .id("project-subtab-back-board")
        .h(px(24.0))
        .px(px(7.0))
        .rounded(px(RADIUS_XS))
        .cursor_pointer()
        .hover(move |s| s.bg(palette.bg_hover).text_color(palette.fg))
        .flex()
        .items_center()
        .gap(px(5.0))
        .font_family(sans_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(12.0))
        .text_color(palette.muted)
        .on_click(move |_, window, cx| {
            if let Some(ref cb) = on_select_tab {
                cb(ProjectTab::Overview, window, cx);
            }
        })
        .child(render_arrow_left_glyph(11.5, palette.muted))
        .child("Board");

    let mut bar = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(back_btn);

    if let Some(right) = trailing {
        bar = bar.child(right);
    }

    bar.into_any_element()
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

#[allow(clippy::too_many_arguments)]
fn render_forge_hairline_row(
    prefix: &str,
    idx: usize,
    notice: &CachedForgeNoticeRow,
    now_ms: i64,
    top_border: bool,
    palette: &BeepPalette,
    on_open_session: Option<ProjectSessionCallback>,
    on_open_forge_url: Option<ProjectOpenUrlCallback>,
) -> AnyElement {
    let palette = *palette;
    let row_id = ElementId::Name(SharedString::from(format!("{prefix}-{idx}")));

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

    let clickable = (notice.session_pair.is_some() && on_open_session.is_some())
        || (notice.url_target.is_some() && on_open_forge_url.is_some());

    let mut title_line = div().flex().items_center().gap(px(6.0)).min_w_0();
    if let Some(ref num) = notice.num_badge {
        title_line = title_line.child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.muted)
                .child(num.clone()),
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
            .child(notice.title.clone()),
    );

    let mut center = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(title_line);
    if !notice.clean_meta.is_empty() {
        center = center.child(
            div()
                .w_full()
                .truncate()
                .font_family(sans_font())
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(notice.clean_meta.clone()),
        );
    }

    let clamped_now_ms = now_ms.max(notice.updated_ms);
    let age_label = icons::format_relative_time_compact(notice.updated_ms, clamped_now_ms);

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
        let session_pair = notice.session_pair.clone();
        let url_target = notice.url_target.clone();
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

#[allow(clippy::too_many_arguments)]
fn render_project_sessions_detail(
    folded: &CachedFoldedSessionsModel,
    all_sessions: &[SessionRow],
    sessions_limit: usize,
    show_subagents: bool,
    palette: &BeepPalette,
    on_select_tab: Option<SelectProjectTabCallback>,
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

    let mut right_tools = div().flex().items_center().gap(px(10.0)).child(
        div()
            .font_family(mono_font())
            .text_size(px(11.5))
            .text_color(palette.muted)
            .child(SharedString::from(summary_text)),
    );

    if folded_subagents > 0
        && let Some(toggle_cb) = on_toggle_subagents
    {
        right_tools = right_tools.child(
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
        .py(px(12.0))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(render_subtab_back_bar(
            Some(right_tools.into_any_element()),
            &palette,
            on_select_tab,
        ));

    if active_list.is_empty() {
        column = column.child(render_quiet_empty_panel(
            "No sessions in this project yet.",
            &palette,
        ));
    } else {
        let mut panel = hairline_panel(&palette);
        for (idx, entry) in active_list.iter().take(limit).enumerate() {
            let folded_row = FoldedSessionRow {
                row: &all_sessions[entry.session_idx],
                subagent_count: entry.subagent_count,
                is_subagent: entry.is_subagent,
            };
            panel = panel.child(render_past_session_hairline_row(
                "pj-sess",
                idx,
                folded_row,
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
    needs_you: &[CachedFoldedIndexEntry],
    running: &[CachedFoldedIndexEntry],
    all_sessions: &[SessionRow],
    palette: &BeepPalette,
    on_select_tab: Option<SelectProjectTabCallback>,
    on_open_session: Option<ProjectSessionCallback>,
) -> AnyElement {
    let palette = *palette;
    let mut column = div()
        .w_full()
        .px(px(18.0))
        .py(px(12.0))
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(render_subtab_back_bar(None, &palette, on_select_tab));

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
                let folded_row = FoldedSessionRow {
                    row: &all_sessions[entry.session_idx],
                    subagent_count: entry.subagent_count,
                    is_subagent: entry.is_subagent,
                };
                panel = panel.child(render_active_hairline_row(
                    "run-needs",
                    idx,
                    folded_row,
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
                let folded_row = FoldedSessionRow {
                    row: &all_sessions[entry.session_idx],
                    subagent_count: entry.subagent_count,
                    is_subagent: entry.is_subagent,
                };
                panel = panel.child(render_active_hairline_row(
                    "run-live",
                    idx,
                    folded_row,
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

#[allow(clippy::too_many_arguments)]
fn render_bounded_forge_section(
    header_id: &'static str,
    row_prefix: &'static str,
    show_more_id: &'static str,
    section_title: &'static str,
    empty_message: &'static str,
    rows: &[CachedForgeNoticeRow],
    limit: usize,
    limit_state: gpui_kit::Entity<usize>,
    now_ms: i64,
    palette: &BeepPalette,
    on_open_session: Option<ProjectSessionCallback>,
    on_open_forge_url: Option<ProjectOpenUrlCallback>,
) -> AnyElement {
    let palette = *palette;
    let shown_limit = limit.max(DEFAULT_PROJECT_FORGE_PAGE_LIMIT);

    let (body, footer) = if rows.is_empty() {
        (render_quiet_empty_panel(empty_message, &palette), None)
    } else {
        let mut panel = hairline_panel(&palette);
        for (idx, notice) in rows.iter().take(shown_limit).enumerate() {
            panel = panel.child(render_forge_hairline_row(
                row_prefix,
                idx,
                notice,
                now_ms,
                idx > 0,
                &palette,
                on_open_session.clone(),
                on_open_forge_url.clone(),
            ));
        }

        let show_more_btn = (rows.len() > shown_limit).then(|| {
            let remaining = rows.len() - shown_limit;
            let more_label = format!(
                "Show {} more ({remaining} remaining)",
                DEFAULT_PROJECT_FORGE_PAGE_LIMIT
            );
            div()
                .id(show_more_id)
                .self_start()
                .mt(px(4.0))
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
                .on_click(move |_, _, cx| {
                    limit_state.update(cx, |cur, cx| {
                        *cur = (*cur)
                            .max(DEFAULT_PROJECT_FORGE_PAGE_LIMIT)
                            .saturating_add(DEFAULT_PROJECT_FORGE_PAGE_LIMIT);
                        cx.notify();
                    });
                })
                .child(SharedString::from(more_label))
                .into_any_element()
        });

        (panel.into_any_element(), show_more_btn)
    };

    render_overview_box(
        header_id,
        section_title,
        (!rows.is_empty()).then_some(rows.len()),
        None,
        body,
        footer,
        &palette,
        None,
    )
}

#[derive(IntoElement)]
struct ProjectForgeListDetailElement {
    state_id: ElementId,
    show_more_id: &'static str,
    section_title: &'static str,
    rows: Arc<[CachedForgeNoticeRow]>,
    empty_message: &'static str,
    palette: BeepPalette,
    on_select_tab: Option<SelectProjectTabCallback>,
    on_open_session: Option<ProjectSessionCallback>,
    on_open_forge_url: Option<ProjectOpenUrlCallback>,
}

impl RenderOnce for ProjectForgeListDetailElement {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        let limit_state =
            window.use_keyed_state(self.state_id, cx, |_, _| DEFAULT_PROJECT_FORGE_PAGE_LIMIT);
        let limit = *limit_state.read(cx);
        let now_ms = current_epoch_ms();

        let section = render_bounded_forge_section(
            "pj-forge-list-head",
            "pj-forge-row",
            self.show_more_id,
            self.section_title,
            self.empty_message,
            &self.rows,
            limit,
            limit_state,
            now_ms,
            &palette,
            self.on_open_session,
            self.on_open_forge_url,
        );

        let column = div()
            .w_full()
            .px(px(18.0))
            .py(px(12.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(render_subtab_back_bar(None, &palette, self.on_select_tab))
            .child(section);

        div()
            .id("project-detail-forge-scroll")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scrollbar()
            .child(column)
    }
}

#[allow(clippy::too_many_arguments)]
fn render_project_forge_list_detail(
    project_id: &str,
    state_tag: &str,
    show_more_id: &'static str,
    section_title: &'static str,
    rows: Arc<[CachedForgeNoticeRow]>,
    empty_message: &'static str,
    palette: &BeepPalette,
    on_select_tab: Option<SelectProjectTabCallback>,
    on_open_session: Option<ProjectSessionCallback>,
    on_open_forge_url: Option<ProjectOpenUrlCallback>,
) -> AnyElement {
    ProjectForgeListDetailElement {
        state_id: ElementId::Name(SharedString::from(format!(
            "pj-forge-limit-{state_tag}-{project_id}"
        ))),
        show_more_id,
        section_title,
        rows,
        empty_message,
        palette: *palette,
        on_select_tab,
        on_open_session,
        on_open_forge_url,
    }
    .into_any_element()
}

#[derive(IntoElement)]
struct ProjectCombinedForgeDetailElement {
    prs_state_id: ElementId,
    issues_state_id: ElementId,
    prs: Arc<[CachedForgeNoticeRow]>,
    issues: Arc<[CachedForgeNoticeRow]>,
    palette: BeepPalette,
    on_select_tab: Option<SelectProjectTabCallback>,
    on_open_session: Option<ProjectSessionCallback>,
    on_open_forge_url: Option<ProjectOpenUrlCallback>,
}

impl RenderOnce for ProjectCombinedForgeDetailElement {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        let prs_limit_state = window.use_keyed_state(self.prs_state_id, cx, |_, _| {
            DEFAULT_PROJECT_FORGE_PAGE_LIMIT
        });
        let issues_limit_state = window.use_keyed_state(self.issues_state_id, cx, |_, _| {
            DEFAULT_PROJECT_FORGE_PAGE_LIMIT
        });
        let prs_limit = *prs_limit_state.read(cx);
        let issues_limit = *issues_limit_state.read(cx);
        let now_ms = current_epoch_ms();

        let prs_section = render_bounded_forge_section(
            "comb-prs-head",
            "comb-pr",
            "comb-prs-show-more",
            "PULL REQUESTS",
            "No open pull requests.",
            &self.prs,
            prs_limit,
            prs_limit_state,
            now_ms,
            &palette,
            self.on_open_session.clone(),
            self.on_open_forge_url.clone(),
        );

        let issues_section = render_bounded_forge_section(
            "comb-issues-head",
            "comb-issue",
            "comb-issues-show-more",
            "ISSUES",
            "No open issues.",
            &self.issues,
            issues_limit,
            issues_limit_state,
            now_ms,
            &palette,
            self.on_open_session,
            self.on_open_forge_url,
        );

        let column = div()
            .w_full()
            .px(px(18.0))
            .py(px(12.0))
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(render_subtab_back_bar(None, &palette, self.on_select_tab))
            .child(prs_section)
            .child(issues_section);

        div()
            .id("project-detail-combined-forge-scroll")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scrollbar()
            .child(column)
    }
}

fn render_project_combined_forge_detail(
    project_id: &str,
    prs: Arc<[CachedForgeNoticeRow]>,
    issues: Arc<[CachedForgeNoticeRow]>,
    palette: &BeepPalette,
    on_select_tab: Option<SelectProjectTabCallback>,
    on_open_session: Option<ProjectSessionCallback>,
    on_open_forge_url: Option<ProjectOpenUrlCallback>,
) -> AnyElement {
    ProjectCombinedForgeDetailElement {
        prs_state_id: ElementId::Name(SharedString::from(format!(
            "pj-comb-prs-limit-{project_id}"
        ))),
        issues_state_id: ElementId::Name(SharedString::from(format!(
            "pj-comb-issues-limit-{project_id}"
        ))),
        prs,
        issues,
        palette: *palette,
        on_select_tab,
        on_open_session,
        on_open_forge_url,
    }
    .into_any_element()
}

fn render_project_machines_detail(
    project: &ProjectSummary,
    machine_indices: &[usize],
    all_machines: &[MachineSummary],
    palette: &BeepPalette,
    on_select_tab: Option<SelectProjectTabCallback>,
) -> AnyElement {
    let palette = *palette;

    let body = if machine_indices.is_empty() {
        render_quiet_empty_panel("No paired machines currently host this project.", &palette)
    } else {
        let mut panel = hairline_panel(&palette);
        for (idx, &m_idx) in machine_indices.iter().enumerate() {
            let machine = &all_machines[m_idx];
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
        .py(px(12.0))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(render_subtab_back_bar(None, &palette, on_select_tab))
        .child(render_overview_box(
            "pj-machines-head",
            "MACHINES",
            (!machine_indices.is_empty()).then_some(machine_indices.len()),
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
        BOARD_DONE_TODAY_CAP, BOARD_READY_TO_REVIEW_CAP, DEFAULT_PROJECT_FORGE_PAGE_LIMIT,
        DEFAULT_PROJECT_SESSIONS_LIMIT, OVERVIEW_PAST_SESSIONS_CAP, PROJECT_RAIL_WIDTH_PX,
        PROJECTS_INDEX_HAZE_HEIGHT_PX, PROJECTS_INDEX_HAZE_OPACITY_DARK,
        PROJECTS_INDEX_HAZE_OPACITY_LIGHT, ProjectBoardLaneKind, ProjectComposerMode, ProjectTab,
        RAIL_PAST_CAP, SINGLE_PROJECT_TOP_BAR_HEIGHT_PX, SVG_ISSUE, SVG_PIN,
        build_project_rail_buckets, cached_project_board_lanes, cached_project_board_model,
        cached_project_index_groups, cached_project_index_model, cached_project_rail_buckets,
        cached_project_rail_model, cached_project_workspace_model, extract_forge_number_and_meta,
        filter_project_machines, filter_project_notices, filter_project_sessions,
        fold_project_sessions, format_disk_space, format_project_activity, format_rail_past_age,
        group_projects, group_projects_by_folder, partition_folded_sessions,
        partition_project_board_lanes, partition_project_sessions, project_repo_basename,
        project_row_status, resolve_project_branch, resolve_project_host_or_group,
    };
    use beep_app::{
        ForgeNotice, ForgeNoticeKind, MachineSummary, ProjectSummary, RowStatus, SessionRow,
    };
    use std::path::PathBuf;
    use std::sync::Arc;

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
    fn index_balances_whole_projects_and_keeps_pins_in_their_folders() {
        assert_eq!(
            super::index_split(&[154, 154, 262, 100, 100, 100, 100, 100, 100]),
            3
        );
        assert_eq!(super::display_short_age(1_000, 601_000, ""), "10 min");
        assert_eq!(super::display_short_age(1_000, 31 * 86_400_000, ""), "1 mo");

        let mut pinned = sample_project("p1", "acme/api", 1, 0);
        pinned.pinned = true;
        let mut grouped = sample_project("p2", "acme/web", 0, 0);
        grouped.group = Some("acme".to_owned());
        let sessions = [
            sample_session("root", "p1", "host", None, RowStatus::Working, true),
            sample_session(
                "child",
                "p1",
                "host",
                Some("root"),
                RowStatus::Working,
                true,
            ),
            sample_session("past", "p1", "host", None, RowStatus::Idle, false),
        ];
        let model = cached_project_index_model(&[pinned, grouped], &sessions, &[]);
        assert_eq!(model.summary.as_ref(), "2 projects in 1 group and 1 org");
        assert_eq!(model.folders[0].project_indices, [1]);
        assert_eq!(model.folders[1].project_indices, [0]);
        assert_eq!(model.cards[0].open.len(), 1);
        assert_eq!(model.cards[0].open[0].id, "root");
    }

    #[cfg(debug_assertions)]
    #[gpui_kit::test]
    fn index_folds_and_searches_projects(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{Context, IntoElement, Render, Window};
        use std::rc::Rc;

        struct IndexPreview;
        impl Render for IndexPreview {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let projects = [
                    sample_project("p1", "acme/api", 1, 0),
                    sample_project("p2", "acme/web", 1, 0),
                    sample_project("p3", "acme/cli", 0, 0),
                    sample_project("p4", "acme/tools", 0, 0),
                    sample_project("p5", "acme/ui", 0, 0),
                    sample_project("p6", "acme/core", 0, 0),
                ];
                let sessions = [
                    sample_session("root", "p1", "host", None, RowStatus::Working, true),
                    sample_session("second", "p2", "host", None, RowStatus::NeedsYou, true),
                ];
                super::ProjectIndex {
                    model: cached_project_index_model(&projects, &sessions, &[]),
                    palette: super::BeepPalette::dark(),
                    select: Rc::new(|_, _, _| {}),
                    pin: None,
                    open: None,
                }
            }
        }

        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply_beep_theme(true, cx);
        });
        let (_view, cx) = cx.add_window_view(|_, _| IndexPreview);
        cx.simulate_resize(gpui_kit::size(gpui_kit::px(1160.0), gpui_kit::px(850.0)));
        cx.run_until_parked();
        let left = cx.debug_bounds("project-heading-p1").expect("left column");
        let right = cx.debug_bounds("project-heading-p2").expect("right column");
        assert_eq!(left.size.width, right.size.width);
        assert!(left.right() < right.left());
        let first = cx.debug_bounds("project-tile-p1").expect("first tile");
        let fifth = cx.debug_bounds("project-tile-p5").expect("fifth tile");
        let sixth = cx.debug_bounds("project-tile-p6").expect("sixth tile");
        assert_eq!(first.top(), fifth.top());
        assert!(sixth.top() > fifth.bottom());
        assert!(cx.debug_bounds("project-tile-p2").is_some());
        let group = cx
            .debug_bounds("projects-folder-false-acme")
            .expect("group header");
        cx.simulate_click(group.center(), Default::default());
        assert!(cx.debug_bounds("project-tile-p2").is_none());
        cx.simulate_keystrokes("/");
        cx.simulate_input("web");
        assert!(cx.debug_bounds("project-heading-p1").is_none());
        assert!(cx.debug_bounds("project-tile-p1").is_none());
        assert!(cx.debug_bounds("project-tile-p2").is_some());
    }

    #[test]
    fn embedded_project_svgs_parse_cleanly() {
        let options = resvg::usvg::Options::default();
        assert!(resvg::usvg::Tree::from_data(SVG_ISSUE, &options).is_ok());
        assert!(resvg::usvg::Tree::from_data(SVG_PIN, &options).is_ok());
        assert_eq!(OVERVIEW_PAST_SESSIONS_CAP, 5);
        assert_eq!(DEFAULT_PROJECT_SESSIONS_LIMIT, 40);
        assert_eq!(RAIL_PAST_CAP, 40);
        assert_eq!(PROJECT_RAIL_WIDTH_PX, 268.0);
        assert_eq!(SINGLE_PROJECT_TOP_BAR_HEIGHT_PX, 38.0);
        assert_eq!(PROJECTS_INDEX_HAZE_HEIGHT_PX, 180.0);
        assert_eq!(PROJECTS_INDEX_HAZE_OPACITY_DARK, 0.42);
        assert_eq!(PROJECTS_INDEX_HAZE_OPACITY_LIGHT, 0.30);
        assert_eq!(project_repo_basename("flashmind-labs/beep"), "beep");
        assert_eq!(project_repo_basename("standalone"), "standalone");
        assert_eq!(ProjectComposerMode::default(), ProjectComposerMode::Agent);
        assert_eq!(ProjectComposerMode::Manager.label(), "Manager");
    }

    #[test]
    fn resolves_project_host_or_group_and_rail_past_age() {
        let slug_project = sample_project("p1", "acme/api", 0, 0);
        assert_eq!(
            resolve_project_host_or_group(&slug_project).as_deref(),
            Some("github.com")
        );

        let mut grouped = sample_project("p2", "acme/web", 0, 0);
        grouped.group = Some("Platform".to_owned());
        assert_eq!(
            resolve_project_host_or_group(&grouped).as_deref(),
            Some("Platform")
        );

        let plain = sample_project("p3", "scratch", 0, 0);
        assert_eq!(resolve_project_host_or_group(&plain), None);

        let now = 1_750_000_000_000_i64;
        assert_eq!(format_rail_past_age(now - 20_000, now, ""), "now");
        assert_eq!(format_rail_past_age(now - 15 * 60_000, now, ""), "15 m");
        assert_eq!(format_rail_past_age(now - 8 * 3_600_000, now, ""), "8 h");
        assert_eq!(format_rail_past_age(now - 2 * 86_400_000, now, ""), "2 d");
        assert_eq!(format_rail_past_age(0, now, "8h ago"), "8 h");
    }

    #[test]
    fn partitions_project_board_lanes_and_omits_empty_lanes() {
        let now_ms = 1_750_000_000_000_i64;

        let mut needs = sample_session("s-needs", "p1", "m1", None, RowStatus::NeedsYou, false);
        needs.updated_ms = now_ms - 120_000;

        let mut working = sample_session("s-work", "p1", "m1", None, RowStatus::Working, true);
        working.updated_ms = now_ms - 60_000;

        let mut unread_rows: Vec<SessionRow> = (0..10)
            .map(|i| {
                let mut s = sample_session(
                    &format!("s-unread-{i}"),
                    "p1",
                    "m1",
                    None,
                    RowStatus::Unread,
                    false,
                );
                s.updated_ms = now_ms - (i as i64 + 1) * 300_000;
                s
            })
            .collect();

        let mut ended_rows: Vec<SessionRow> = (0..12)
            .map(|i| {
                let mut s = sample_session(
                    &format!("s-done-{i}"),
                    "p1",
                    "m1",
                    None,
                    RowStatus::Idle,
                    false,
                );
                s.updated_ms = now_ms - (i as i64 + 1) * 1_800_000;
                s
            })
            .collect();

        let mut stale = sample_session("s-old", "p1", "m1", None, RowStatus::Idle, false);
        stale.updated_ms = now_ms - 3 * 86_400_000;

        let mut all = Vec::new();
        all.push(needs);
        all.push(working);
        all.append(&mut unread_rows);
        all.append(&mut ended_rows);
        all.push(stale);

        let refs: Vec<&SessionRow> = all.iter().collect();
        let folded = fold_project_sessions(&refs);
        let lanes = partition_project_board_lanes(&folded.top_level, now_ms);

        assert_eq!(lanes.needs_you.len(), 1);
        assert_eq!(lanes.working.len(), 1);
        assert_eq!(lanes.ready_to_review.len(), BOARD_READY_TO_REVIEW_CAP);
        assert_eq!(lanes.done_today.len(), BOARD_DONE_TODAY_CAP);
        assert!(lanes.done_today.iter().all(|e| e.row.id != "s-old"));

        let populated = lanes.populated_lanes();
        let kinds: Vec<ProjectBoardLaneKind> = populated.iter().map(|(k, _)| *k).collect();
        assert_eq!(
            kinds,
            vec![
                ProjectBoardLaneKind::NeedsYou,
                ProjectBoardLaneKind::Working,
                ProjectBoardLaneKind::ReadyToReview,
                ProjectBoardLaneKind::DoneToday,
            ]
        );

        // Fallback mode when only `Idle` sessions exist: recent sessions populate `READY TO REVIEW`,
        // older ended-today sessions populate `DONE TODAY`, and empty `NEEDS YOU` / `WORKING` are omitted.
        let mut recent_idle =
            sample_session("idle-recent", "p1", "m1", None, RowStatus::Idle, false);
        recent_idle.updated_ms = now_ms - 30 * 60_000;
        let mut earlier_today =
            sample_session("idle-today", "p1", "m1", None, RowStatus::Idle, false);
        earlier_today.updated_ms = now_ms - 10 * 3_600_000;

        let idle_only_refs = vec![&recent_idle, &earlier_today];
        let folded_idle = fold_project_sessions(&idle_only_refs);
        let fallback_lanes = partition_project_board_lanes(&folded_idle.top_level, now_ms);
        let fallback_kinds: Vec<ProjectBoardLaneKind> = fallback_lanes
            .populated_lanes()
            .iter()
            .map(|(k, _)| *k)
            .collect();
        assert_eq!(
            fallback_kinds,
            vec![
                ProjectBoardLaneKind::ReadyToReview,
                ProjectBoardLaneKind::DoneToday,
            ]
        );
    }

    #[test]
    fn builds_project_rail_buckets_with_filter_and_forty_past_cap() {
        let mut live_need = sample_session("need-1", "p1", "m1", None, RowStatus::NeedsYou, false);
        live_need.title = "Approve database migration".to_owned();
        live_need.updated_ms = 9_000;

        let mut live_work = sample_session("work-1", "p1", "m1", None, RowStatus::Working, true);
        live_work.title = "Refactor board lanes".to_owned();
        live_work.updated_ms = 10_000;

        let mut review = sample_session("rev-1", "p1", "m1", None, RowStatus::Unread, false);
        review.title = "Update changelog script".to_owned();
        review.updated_ms = 8_000;

        let mut past_sessions: Vec<SessionRow> = (0..45)
            .map(|idx| {
                let mut s = sample_session(
                    &format!("past-{idx}"),
                    "p1",
                    "m1",
                    None,
                    RowStatus::Idle,
                    false,
                );
                s.title = format!("Past task {idx}");
                s.updated_ms = 1_000 + idx as i64;
                s
            })
            .collect();

        let mut all = vec![live_need, live_work, review];
        all.append(&mut past_sessions);
        let refs: Vec<&SessionRow> = all.iter().collect();
        let folded = fold_project_sessions(&refs);

        let unfiltered = build_project_rail_buckets(&folded.top_level, "");
        assert_eq!(unfiltered.running.len(), 3);
        assert_eq!(unfiltered.running[0].row.id, "need-1");
        assert_eq!(unfiltered.running[1].row.id, "work-1");
        assert_eq!(unfiltered.running[2].row.id, "rev-1");
        assert_eq!(unfiltered.past_total, 45);
        assert_eq!(unfiltered.past_shown.len(), RAIL_PAST_CAP);
        assert_eq!(unfiltered.past_shown[0].row.id, "past-44");

        let filtered = build_project_rail_buckets(&folded.top_level, "migration");
        assert_eq!(filtered.running.len(), 1);
        assert_eq!(filtered.running[0].row.id, "need-1");
        assert_eq!(filtered.past_total, 0);
        assert!(filtered.past_shown.is_empty());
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

    #[test]
    fn cached_project_models_match_uncached_for_one_thousand_synthetic_sessions() {
        assert_eq!(DEFAULT_PROJECT_FORGE_PAGE_LIMIT, 50);

        let now_ms = 1_750_000_000_000_i64;
        let mut p1 = sample_project("p1", "acme/api", 18, 6);
        p1.pinned = true;
        p1.machine_count = 2;
        let mut p2 = sample_project("p2", "acme/web", 9, 0);
        p2.group = Some("Frontend".to_owned());
        let p3 = sample_project("p3", "infra/deploy", 0, 0);
        let p4 = sample_project("p4", "standalone-tools", 2, 1);
        let projects = vec![p1.clone(), p2.clone(), p3.clone(), p4.clone()];

        let machines = vec![
            MachineSummary {
                id: "m1".to_owned(),
                name: "build-box".to_owned(),
                online: true,
                is_local: true,
                running_sessions: 12,
                free_disk_bytes: Some(80_000_000_000),
                total_disk_bytes: Some(512_000_000_000),
                platform: Some("linux".to_owned()),
                color_index: 0,
            },
            MachineSummary {
                id: "m2".to_owned(),
                name: "gpu-box".to_owned(),
                online: true,
                is_local: false,
                running_sessions: 4,
                free_disk_bytes: Some(900_000_000_000),
                total_disk_bytes: Some(2_000_000_000_000),
                platform: Some("linux".to_owned()),
                color_index: 1,
            },
        ];

        let mut sessions = Vec::with_capacity(1_000);
        for i in 0..1_000usize {
            let (pid, pname) = match i % 5 {
                0..=2 => ("p1", "acme/api"),
                3 => ("p2", "acme/web"),
                _ => ("p3", "infra/deploy"),
            };
            let machine_id = if i % 2 == 0 { "m1" } else { "m2" };
            let parent_id = if pid == "p1" && i >= 10 && i % 10 == 5 {
                Some(format!("syn-{}", i - 5))
            } else {
                None
            };
            let (status, is_running) = match i % 17 {
                0 => (RowStatus::NeedsYou, false),
                1 => (RowStatus::Failed, false),
                2 | 3 => (RowStatus::Working, true),
                4 => (RowStatus::Unread, false),
                5 => (RowStatus::Idle, true),
                _ => (RowStatus::Idle, false),
            };
            let mut s = sample_session(
                &format!("syn-{i}"),
                pid,
                machine_id,
                parent_id.as_deref(),
                status,
                is_running,
            );
            s.project_name = Some(pname.to_owned());
            s.title = if i % 25 == 0 {
                format!("Migration audit #{i}")
            } else {
                format!("Synthetic task #{i}")
            };
            s.branch = Some(format!("feat/batch-{}", i % 7));
            s.updated_ms = now_ms - (i as i64 * 120_000);
            s.updated_label = format!("{}m ago", (i * 2).max(1));
            sessions.push(s);
        }

        let mut forge_notices = Vec::with_capacity(150);
        for i in 0..150usize {
            let kind = if i < 130 {
                ForgeNoticeKind::Issue
            } else {
                ForgeNoticeKind::PullRequest
            };
            forge_notices.push(ForgeNotice {
                id: format!("forge-{i}"),
                kind,
                title: format!("Forge item {i}"),
                project_name: "acme/api".to_owned(),
                project_color_index: 0,
                subtitle: format!("#{} · triage", 100 + i),
                action_label: "Open".to_owned(),
                secondary_action: None,
                url: Some(format!("https://example.invalid/items/{}", 100 + i)),
                needs_you: i % 11 == 0,
                machine_id: None,
                session_id: None,
                updated_ms: now_ms - (i as i64 * 60_000),
            });
        }

        // 1. Project Rail buckets equivalence + pointer-identical cache hits
        let uncached_p1 = filter_project_sessions(&p1, &sessions);
        let uncached_folded = fold_project_sessions(&uncached_p1);
        for query in ["", "MIGRATION", "feat/batch-3", "nonexistent-needle"] {
            let expected_rail = build_project_rail_buckets(&uncached_folded.top_level, query);
            let actual_rail = cached_project_rail_buckets(&p1, &sessions, query);
            assert_eq!(
                actual_rail, expected_rail,
                "rail mismatch for query {query:?}"
            );

            let arc_a = cached_project_rail_model(&p1, &sessions, query);
            let arc_b = cached_project_rail_model(&p1, &sessions, query);
            assert!(Arc::ptr_eq(&arc_a, &arc_b));
        }
        let unfiltered_rail = cached_project_rail_buckets(&p1, &sessions, "");
        assert_eq!(unfiltered_rail.past_shown.len(), RAIL_PAST_CAP);
        assert!(unfiltered_rail.past_total > RAIL_PAST_CAP);

        // 2. Project Board lanes equivalence + pointer-identical cache hits
        let expected_board = partition_project_board_lanes(&uncached_folded.top_level, now_ms);
        let actual_board = cached_project_board_lanes(&p1, &sessions, now_ms);
        assert_eq!(actual_board, expected_board);
        let board_a = cached_project_board_model(&p1, &sessions, now_ms);
        let board_b = cached_project_board_model(&p1, &sessions, now_ms);
        assert!(Arc::ptr_eq(&board_a, &board_b));

        // 3. Project Index groups equivalence + session counts + pointer-identical cache hits
        let expected_overview = group_projects(&projects);
        let expected_sections = group_projects_by_folder(&projects);
        let expected_counts: Vec<usize> = projects
            .iter()
            .map(|proj| filter_project_sessions(proj, &sessions).len())
            .collect();
        let (actual_overview, actual_sections, actual_counts) =
            cached_project_index_groups(&projects, &sessions, &machines);
        assert_eq!(actual_overview, expected_overview);
        assert_eq!(actual_sections, expected_sections);
        assert_eq!(actual_counts, expected_counts);
        let idx_a = cached_project_index_model(&projects, &sessions, &machines);
        let idx_b = cached_project_index_model(&projects, &sessions, &machines);
        assert!(Arc::ptr_eq(&idx_a, &idx_b));

        // 4. Workspace cache filters 130 issues + 20 PRs cleanly
        let ws_a = cached_project_workspace_model(&p1, &sessions, &forge_notices, &machines);
        let ws_b = cached_project_workspace_model(&p1, &sessions, &forge_notices, &machines);
        assert!(Arc::ptr_eq(&ws_a, &ws_b));
        assert_eq!(ws_a.issues.len(), 130);
        assert_eq!(ws_a.prs.len(), 20);

        // 5. Mutating a session invalidates caches and matches recomputed uncached results
        sessions[0].status = RowStatus::Working;
        sessions[0].is_running = true;
        sessions[0].updated_ms = now_ms + 5_000;
        let mutated_refs = filter_project_sessions(&p1, &sessions);
        let mutated_folded = fold_project_sessions(&mutated_refs);
        assert_eq!(
            cached_project_rail_buckets(&p1, &sessions, ""),
            build_project_rail_buckets(&mutated_folded.top_level, "")
        );
        assert_eq!(
            cached_project_board_lanes(&p1, &sessions, now_ms),
            partition_project_board_lanes(&mutated_folded.top_level, now_ms)
        );
    }
}
