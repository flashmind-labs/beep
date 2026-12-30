//! Horizontal session timeline with a fixed session column and scrollable turn tracks.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use beep_controller::RowStatus;
use beep_controller::state::{
    ChatEntryKind, ProjectSummary, SessionDetail, SessionRow, UsageSnapshot,
    deterministic_color_index,
};
use gpui_kit::component::{
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement as _,
    tooltip::Tooltip,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, FocusHandle, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, RenderOnce,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    div, point, px,
};

use crate::icons::{self, UiGlyph};
use crate::page::{page, title_row};
use crate::theme::{
    BeepPalette, CTL_HEIGHT_PX, RADIUS_SM, RADIUS_XS, chrome_font, label, sans_font, swatch_color,
};
use crate::top_bar_popovers::{TopBarCluster, render_top_bar_right_cluster};

/// Fixed height of the Timeline top page header (`40px`).
pub const TIMELINE_HEADER_HEIGHT_PX: f32 = 40.0;

/// Fixed height of the Timeline filter/zoom/split toolbar (`38px`).
pub const TIMELINE_TOOLBAR_HEIGHT_PX: f32 = 38.0;

/// Fixed width of the left sticky session column (`248px`, matching `.htl-left`).
pub const TIMELINE_LEFT_COL_WIDTH_PX: f32 = 248.0;

/// Fixed height of the Gantt header row (`SESSION | STATE` + time axis ticks, `28px`).
pub const TIMELINE_AXIS_HEADER_HEIGHT_PX: f32 = 28.0;

/// Fixed height of each session swimlane row (`44px`).
pub const TIMELINE_ROW_HEIGHT_PX: f32 = 44.0;

/// Fixed height of the bottom keyboard hints bar (`28px`).
pub const TIMELINE_FOOTER_HEIGHT_PX: f32 = 28.0;

/// Preferred minimum width of an uncrowded turn pill (`112px`).
pub const MIN_TURN_PILL_WIDTH_PX: f32 = 112.0;

/// Hard floor width when turns sit back-to-back or near the canvas edge (`36px`).
pub const HARD_MIN_TURN_PILL_WIDTH_PX: f32 = 36.0;

/// Width threshold at which a turn bar renders its right-aligned `"{tools} tools · {dur}"` label.
pub const TURN_DETAIL_MIN_WIDTH_PX: f32 = 136.0;

/// Default initial and step count of visible session swimlane rows mounted in the Gantt grid (`50`).
pub const DEFAULT_TIMELINE_VISIBLE_ROWS: usize = 50;

/// Height of each horizontal turn bar inside a `44px` swimlane row (`26px`).
const TURN_BAR_HEIGHT_PX: f32 = 26.0;

/// Corner radius of each horizontal turn bar (`4.5px`).
const TURN_BAR_RADIUS_PX: f32 = RADIUS_XS;

/// Minimum width at which delicate `1px` tool-call tick hairlines render along a turn bar.
const TURN_TICK_MIN_WIDTH_PX: f32 = 96.0;

/// Horizontal inset kept clear at the left and right edges of the Gantt canvas.
const CANVAS_EDGE_PAD_PX: f32 = 6.0;

/// Right headroom past `now_ms` (`6 minutes`) so the `"Now"` badge and playhead sit cleanly inside the right edge.
const DEFAULT_NOW_HEADROOM_MS: i64 = 6 * 60_000;

/// Large negative X offset clamped by GPUI prepaint to `-max_offset.x` (the rightmost `"Now"` edge).
const SCROLL_TO_RIGHT_SENTINEL_PX: f32 = -200_000.0;

const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const TIMELINE_LIVE_NOW_QUANTUM_MS: i64 = 1_000;
const TIMELINE_CACHE_CAPACITY: usize = 32;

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
fn row_status_tag(status: RowStatus) -> u8 {
    match status {
        RowStatus::NeedsYou => 0,
        RowStatus::Working => 1,
        RowStatus::Unread => 2,
        RowStatus::Failed => 3,
        RowStatus::Idle => 4,
    }
}

fn fingerprint_timeline_sessions(sessions: &[SessionRow]) -> (usize, u64, u64) {
    let mut h = FastHasher::new();
    let mut machine_h = FastHasher::new();
    h.write_usize(sessions.len());
    for row in sessions {
        h.write_str(&row.id);
        h.write_str(&row.machine_id);
        machine_h.write_str(&row.machine_id);
        h.write_str(&row.machine_name);
        h.write_opt_str(row.project_id.as_deref());
        h.write_opt_str(row.project_name.as_deref());
        h.write_str(&row.title);
        h.write_str(&row.agent);
        h.write_u8(row_status_tag(row.status));
        h.write_bool(row.is_running);
        h.write_i64(row.updated_ms);
        h.write_usize(row.changed_files);
        h.write_opt_str(row.doing.as_deref());
        h.write_opt_str(row.last_message_preview.as_deref());
        h.write_opt_str(row.last_command.as_deref());
        match &row.cwd {
            Some(path) => {
                h.write_u8(1);
                h.write_bytes(path.as_os_str().as_encoded_bytes());
            }
            None => h.write_u8(0),
        }
    }
    (sessions.len(), h.finish(), machine_h.finish())
}

fn fingerprint_timeline_projects(projects: &[ProjectSummary]) -> (usize, u64) {
    let mut h = FastHasher::new();
    h.write_usize(projects.len());
    for proj in projects {
        h.write_str(&proj.id);
        h.write_str(&proj.name);
        h.write_u8(proj.color_index);
    }
    (projects.len(), h.finish())
}

fn fingerprint_open_session(open_session: Option<&SessionDetail>) -> u64 {
    let Some(detail) = open_session else {
        return 0;
    };
    let mut h = FastHasher::new();
    h.write_u8(1);
    h.write_str(&detail.row.machine_id);
    h.write_str(&detail.row.id);
    h.write_str(&detail.row.title);
    h.write_u8(row_status_tag(detail.row.status));
    h.write_bool(detail.row.is_running);
    h.write_i64(detail.row.updated_ms);
    h.write_usize(detail.row.changed_files);
    h.write_opt_str(detail.row.doing.as_deref());
    h.write_opt_str(detail.row.last_message_preview.as_deref());
    h.write_opt_str(detail.row.last_command.as_deref());
    h.write_bool(detail.pending_question.is_some());
    h.write_usize(detail.entries.len());
    for entry in &detail.entries {
        h.write_str(&entry.id);
        h.write_opt_str(entry.timestamp_label.as_deref());
        h.write_str(&entry.markdown);
        match &entry.kind {
            ChatEntryKind::User => h.write_u8(1),
            ChatEntryKind::Assistant { tools, .. } => {
                h.write_u8(2);
                h.write_usize(tools.len());
                h.write_bool(tools.iter().any(|t| t.failed));
            }
            ChatEntryKind::Error => h.write_u8(3),
            ChatEntryKind::SystemNote => h.write_u8(4),
        }
    }
    h.finish()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct TimelineCacheKey {
    history_revision: u64,
    filter: TimelineFilter,
    machine_filter_fp: u64,
    window_start_ms: i64,
    window_end_ms: i64,
    now_ms: i64,
    density: TimelineDensity,
    selected_turn_key_fp: u64,
    open_session_fp: u64,
    projects_len: usize,
    projects_fp: u64,
    sessions_len: usize,
    sessions_fp: u64,
}

struct CachedTimelineBarMeta {
    pill_id: ElementId,
    snippet: SharedString,
    meta_label: SharedString,
    tooltip: SharedString,
    anchor_ms: Option<i64>,
}

struct CachedTimelineRowMeta {
    left_cell_id: ElementId,
    track_id: ElementId,
    title: SharedString,
    subtitle: SharedString,
    agent: SharedString,
    is_selected: bool,
    latest_turn_action: Option<(String, Option<i64>)>,
    bars_meta: Vec<CachedTimelineBarMeta>,
}

struct CachedTimelineModel {
    layout: TimelineLayout,
    any_open: bool,
    filter_button_labels: [SharedString; 3],
    tick_labels: Vec<SharedString>,
    rows_meta: Vec<CachedTimelineRowMeta>,
}

thread_local! {
    static TIMELINE_MODEL_CACHE: RefCell<
        BoundedLruCache<TimelineCacheKey, Arc<CachedTimelineModel>>,
    > = RefCell::new(BoundedLruCache::with_capacity(TIMELINE_CACHE_CAPACITY));
}

/// Maps a `0..8` color slot index to its deterministic Beep swatch [`Hsla`].
pub fn timeline_swatch_color(color_index: u8) -> Hsla {
    swatch_color(color_index)
}

/// Session filter pill mode in the `36px` Timeline toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TimelineFilter {
    #[default]
    All,
    Active,
    Attention,
}

impl TimelineFilter {
    pub const ALL: [Self; 3] = [Self::All, Self::Active, Self::Attention];

    /// Display prefix before the numeric count.
    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Active => "Active",
            Self::Attention => "Attention",
        }
    }

    const fn element_id(self) -> &'static str {
        match self {
            Self::All => "timeline-filter-all",
            Self::Active => "timeline-filter-active",
            Self::Attention => "timeline-filter-attention",
        }
    }

    const fn limit_state_id(self) -> &'static str {
        match self {
            Self::All => "timeline-visible-rows-all",
            Self::Active => "timeline-visible-rows-active",
            Self::Attention => "timeline-visible-rows-attention",
        }
    }
}

/// Horizontal time-axis zoom and tick density mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TimelineDensity {
    Tight,
    #[default]
    Normal,
    Wide,
    Hour1,
    Hours6,
    Hours24,
    Days7,
}

impl TimelineDensity {
    pub const ALL: [Self; 3] = [Self::Tight, Self::Normal, Self::Wide];

    /// Canonical toolbar zoom range presets (`1h | 6h | 24h | 7d`).
    pub const ZOOM_RANGES: [Self; 4] = [Self::Hour1, Self::Hours6, Self::Hours24, Self::Days7];

    /// Toolbar segment label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Tight => "Tight",
            Self::Normal => "Normal",
            Self::Wide => "Wide",
            Self::Hour1 => "1h",
            Self::Hours6 => "6h",
            Self::Hours24 => "24h",
            Self::Days7 => "7d",
        }
    }

    /// Maps any density preset onto the highlighted toolbar zoom pill (`Tight | Normal | Wide`).
    pub const fn active_density_preset(self) -> Self {
        match self {
            Self::Tight | Self::Hours6 | Self::Hours24 | Self::Days7 => Self::Tight,
            Self::Normal => Self::Normal,
            Self::Wide | Self::Hour1 => Self::Wide,
        }
    }

    /// Default visible time-window span in minutes.
    pub const fn window_minutes(self) -> i64 {
        match self {
            Self::Tight => 210,
            Self::Normal => 110,
            Self::Wide => 80,
            Self::Hour1 => 60,
            Self::Hours6 => 360,
            Self::Hours24 => 1_440,
            Self::Days7 => 7 * 1_440,
        }
    }

    /// Horizontal pixel density per minute on the Gantt canvas.
    pub const fn px_per_min(self) -> f32 {
        match self {
            Self::Tight => 6.0,
            Self::Normal => 11.0,
            Self::Wide => 18.0,
            Self::Hour1 => 18.0,
            Self::Hours6 => 4.0,
            Self::Hours24 => 1.25,
            Self::Days7 => 0.25,
        }
    }

    /// Total horizontal canvas width in pixels for this density's time window.
    pub fn canvas_width_px(self) -> f32 {
        (self.window_minutes() as f32 * self.px_per_min()).max(1_200.0)
    }

    const fn element_id(self) -> &'static str {
        match self {
            Self::Tight => "timeline-density-tight",
            Self::Normal => "timeline-density-normal",
            Self::Wide => "timeline-density-wide",
            Self::Hour1 => "timeline-zoom-1h",
            Self::Hours6 => "timeline-zoom-6h",
            Self::Hours24 => "timeline-zoom-24h",
            Self::Days7 => "timeline-zoom-7d",
        }
    }
}

/// Split layout positioning the live Session Inspector relative to the Timeline Gantt pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TimelineSplit {
    #[default]
    SplitBottom,
    SplitRight,
    None,
}

impl TimelineSplit {
    pub const ALL: [Self; 3] = [Self::SplitBottom, Self::SplitRight, Self::None];

    /// Toolbar segment label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::SplitBottom => "Split bottom",
            Self::SplitRight => "Split right",
            Self::None => "None",
        }
    }

    const fn element_id(self) -> &'static str {
        match self {
            Self::SplitBottom => "timeline-split-split-bottom",
            Self::SplitRight => "timeline-split-split-right",
            Self::None => "timeline-split-none",
        }
    }
}

/// Visual state badge shown on the right of each `236px` left session cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimelineRowState {
    NeedsYou,
    Working,
    Failed,
    Idle,
}

impl TimelineRowState {
    /// Badge text shown in the left session cell.
    pub const fn label(self) -> &'static str {
        match self {
            Self::NeedsYou => "Needs you",
            Self::Working => "Working",
            Self::Failed => "Failed",
            Self::Idle => "Idle",
        }
    }

    const fn sort_priority(self) -> u8 {
        match self {
            Self::NeedsYou => 0,
            Self::Working => 1,
            Self::Failed => 2,
            Self::Idle => 3,
        }
    }
}

/// Session counts rendered inside the `All`, `Active`, and `Needs you` filter pills.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TimelineFilterCounts {
    pub total: usize,
    pub active: usize,
    pub attention: usize,
}

/// One tick label and vertical gridline position along the horizontal time axis.
#[derive(Debug, Clone, PartialEq)]
pub struct TimeAxisTick {
    pub timestamp_ms: i64,
    pub x_px: f32,
    pub label: String,
}

/// One logical prompt/response turn span along a session's horizontal Gantt lane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineTurn {
    pub key: String,
    pub prompt_preview: String,
    pub started_ms: i64,
    pub ended_ms: i64,
    pub tool_count: usize,
    pub duration_label: String,
    pub running: bool,
    pub failed: bool,
    pub needs_you: bool,
    /// Normalized `0..=100` horizontal offsets for top tool-call tick marks.
    pub tool_tick_pcts: Vec<u8>,
}

impl TimelineTurn {
    /// Formats `"{tools} tools · {dur}"` (or `"{dur}"` when `tool_count == 0`).
    pub fn meta_label(&self) -> String {
        match (self.tool_count, self.duration_label.trim()) {
            (0, dur) => dur.to_owned(),
            (1, "") => "1 tool".to_owned(),
            (1, dur) => format!("1 tool · {dur}"),
            (n, "") => format!("{n} tools"),
            (n, dur) => format!("{n} tools · {dur}"),
        }
    }
}

/// Pixel-positioned turn pill inside `[0.0 .. canvas_width_px]`.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedTimelineTurn {
    pub turn: TimelineTurn,
    pub left_px: f32,
    pub width_px: f32,
    pub clamped_before_window: bool,
    pub selected: bool,
}

/// One laid-out horizontal swimlane row ready to paint.
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineSwimlaneRow {
    pub machine_id: String,
    pub session_id: String,
    pub title: String,
    pub subtitle: String,
    pub project_color_index: u8,
    pub state: TimelineRowState,
    pub is_open: bool,
    pub updated_ms: i64,
    pub baseline: Option<(f32, f32)>,
    pub bars: Vec<PlacedTimelineTurn>,
}

/// A collapsed quiet stretch (`>= 45 min` without activity) between active clusters.
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineQuietGap {
    pub x_px: f32,
    pub width_px: f32,
    pub label: SharedString,
}

/// Complete horizontal Gantt layout computed from sessions, open transcript, and toolbar state.
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineLayout {
    pub window_start_ms: i64,
    pub window_end_ms: i64,
    pub canvas_width_px: f32,
    pub tick_step_minutes: i64,
    pub ticks: Vec<TimeAxisTick>,
    pub quiet_gaps: Vec<TimelineQuietGap>,
    pub now_x_px: Option<f32>,
    pub counts: TimelineFilterCounts,
    pub rows: Vec<TimelineSwimlaneRow>,
}

/// Persistent UI state owned by the workspace for `MainScreen::Timeline`.
pub struct TimelineViewState {
    pub filter: TimelineFilter,
    pub density: TimelineDensity,
    pub split: TimelineSplit,
    pub selected_turn_key: Option<String>,
    pub selected_session: Option<(String, String)>,
    /// Optional custom right-edge timestamp when inspecting older turns (`None` tracks live `Now`).
    pub window_anchor_ms: Option<i64>,
    pub v_scroll: ScrollHandle,
    pub h_scroll: ScrollHandle,
    pub focus_handle: FocusHandle,
}

impl TimelineViewState {
    /// Creates initial Timeline UI state (`All`, `Normal` density, `SplitBottom`, scrolled to `"Now"`).
    pub fn new<V: 'static>(cx: &mut Context<V>) -> Self {
        let h_scroll = ScrollHandle::new();
        h_scroll.set_offset(point(px(SCROLL_TO_RIGHT_SENTINEL_PX), px(0.0)));

        Self {
            filter: TimelineFilter::All,
            density: TimelineDensity::Normal,
            split: TimelineSplit::SplitBottom,
            selected_turn_key: None,
            selected_session: None,
            window_anchor_ms: None,
            v_scroll: ScrollHandle::new(),
            h_scroll,
            focus_handle: cx.focus_handle(),
        }
    }

    /// Resets the time window to live current time and scrolls horizontally to the `"Now"` playhead.
    pub fn jump_to_now(&mut self) {
        self.window_anchor_ms = None;
        self.h_scroll
            .set_offset(point(px(SCROLL_TO_RIGHT_SENTINEL_PX), px(0.0)));
    }

    /// Updates zoom density and keeps the `"Now"` playhead visible when tracking current time.
    pub fn set_density(&mut self, density: TimelineDensity) {
        self.density = density;
        if self.window_anchor_ms.is_none() {
            self.h_scroll
                .set_offset(point(px(SCROLL_TO_RIGHT_SENTINEL_PX), px(0.0)));
        }
    }
}

/// Outcome of handling a keyboard navigation key (`Up`, `Down`, `Left`, `Right`, `Enter`) on Timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimelineKeyOutcome {
    Ignored,
    MovedFocus,
    OpenSession {
        machine_id: String,
        session_id: String,
        turn_key: String,
        anchor_ms: Option<i64>,
    },
}

/// Callback invoked when changing [`TimelineFilter`].
pub type TimelineFilterCallback = Rc<dyn Fn(TimelineFilter, &mut Window, &mut App)>;

/// Callback invoked when changing [`TimelineDensity`].
pub type TimelineDensityCallback = Rc<dyn Fn(TimelineDensity, &mut Window, &mut App)>;

/// Callback invoked when changing [`TimelineSplit`].
pub type TimelineSplitCallback = Rc<dyn Fn(TimelineSplit, &mut Window, &mut App)>;

/// Callback invoked when clicking `"Now"`.
pub type TimelineNowCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Callback invoked for header popover actions (such as Usage or Notifications).
pub type TimelineActionCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Callback invoked when clicking a session row or turn pill:
/// `(machine_id, session_id, optional_turn_key, optional_window_anchor_ms)`.
pub type TimelineSelectTurnCallback =
    Rc<dyn Fn(String, String, Option<String>, Option<i64>, &mut Window, &mut App)>;

/// Callback invoked on keyboard navigation inside the Timeline pane.
pub type TimelineKeyCallback = Rc<dyn Fn(&KeyDownEvent, &mut Window, &mut App)>;

/// Interactive callbacks wired into [`render_timeline_view`].
pub struct TimelineViewHandlers {
    pub on_set_filter: TimelineFilterCallback,
    pub on_set_density: TimelineDensityCallback,
    pub on_set_split: TimelineSplitCallback,
    pub on_jump_now: TimelineNowCallback,
    pub on_open_session: TimelineSelectTurnCallback,
    pub on_key_down: Option<TimelineKeyCallback>,
}

impl TimelineViewHandlers {
    /// No-op callbacks for headless unit tests.
    pub fn noop() -> Self {
        Self {
            on_set_filter: Rc::new(|_, _, _| {}),
            on_set_density: Rc::new(|_, _, _| {}),
            on_set_split: Rc::new(|_, _, _| {}),
            on_jump_now: Rc::new(|_, _| {}),
            on_open_session: Rc::new(|_, _, _, _, _, _| {}),
            on_key_down: None,
        }
    }
}

/// Snapshot props required to render the Beep Horizontal Timeline screen.
pub struct TimelineViewProps<'a> {
    pub history: Option<&'a beep_controller::TimelineHistory>,
    pub sessions: &'a [SessionRow],
    pub projects: &'a [ProjectSummary],
    pub open_session: Option<&'a SessionDetail>,
    pub usage: &'a UsageSnapshot,
    pub unread_notes: usize,
    pub usage_open: bool,
    pub notifications_open: bool,
    pub on_open_usage: Option<TimelineActionCallback>,
    pub on_open_notifications: Option<TimelineActionCallback>,
    pub filter: TimelineFilter,
    pub density: TimelineDensity,
    pub split: TimelineSplit,
    pub selected_turn_key: Option<&'a str>,
    pub window_anchor_ms: Option<i64>,
    pub v_scroll: &'a ScrollHandle,
    pub h_scroll: &'a ScrollHandle,
    pub focus_handle: Option<&'a FocusHandle>,
    pub now_ms: Option<i64>,
    pub palette: &'a BeepPalette,
    pub handlers: TimelineViewHandlers,
}

/// Classifies a [`SessionRow`] into its [`TimelineRowState`] badge (`Needs you`, `Working`, `Failed`, or `Idle`).
pub fn classify_session_state(row: &SessionRow) -> TimelineRowState {
    match row.status {
        RowStatus::NeedsYou => TimelineRowState::NeedsYou,
        RowStatus::Working => TimelineRowState::Working,
        RowStatus::Failed => TimelineRowState::Failed,
        RowStatus::Unread | RowStatus::Idle => {
            if row.is_running {
                TimelineRowState::Working
            } else {
                TimelineRowState::Idle
            }
        }
    }
}

/// Computes `All`, `Active` (`Working` + `Needs you`), and `Attention` (`Needs you` + `Failed`) counts.
pub fn compute_filter_counts(sessions: &[SessionRow]) -> TimelineFilterCounts {
    let mut active = 0usize;
    let mut attention = 0usize;

    for row in sessions {
        match classify_session_state(row) {
            TimelineRowState::NeedsYou => {
                active += 1;
                attention += 1;
            }
            TimelineRowState::Working => {
                active += 1;
            }
            TimelineRowState::Failed => {
                attention += 1;
            }
            TimelineRowState::Idle => {}
        }
    }

    TimelineFilterCounts {
        total: sessions.len(),
        active,
        attention,
    }
}

/// Filters sessions by [`TimelineFilter`] and orders them by state priority (`Needs you`,
/// `Working`, `Failed`, `Idle`), then `updated_ms` descending.
pub fn filter_sessions(sessions: &[SessionRow], filter: TimelineFilter) -> Vec<&SessionRow> {
    let mut out: Vec<&SessionRow> = sessions
        .iter()
        .filter(|row| {
            let state = classify_session_state(row);
            match filter {
                TimelineFilter::All => true,
                TimelineFilter::Active => {
                    matches!(
                        state,
                        TimelineRowState::NeedsYou | TimelineRowState::Working
                    )
                }
                TimelineFilter::Attention => {
                    matches!(state, TimelineRowState::NeedsYou | TimelineRowState::Failed)
                }
            }
        })
        .collect();

    out.sort_by(|a, b| {
        classify_session_state(a)
            .sort_priority()
            .cmp(&classify_session_state(b).sort_priority())
            .then_with(|| b.updated_ms.cmp(&a.updated_ms))
            .then_with(|| a.machine_id.cmp(&b.machine_id))
            .then_with(|| a.id.cmp(&b.id))
    });

    out
}

/// Picks a clean tick step in minutes from [`TimelineDensity`] and the active time window span.
pub fn select_tick_step_minutes(density: TimelineDensity, window_span_ms: i64) -> i64 {
    let span_min = (window_span_ms / MINUTE_MS).max(10);
    match density {
        TimelineDensity::Wide | TimelineDensity::Hour1 => {
            if span_min <= 150 {
                10
            } else if span_min <= 300 {
                15
            } else {
                30
            }
        }
        TimelineDensity::Normal => {
            if span_min <= 135 {
                10
            } else if span_min <= 270 {
                15
            } else {
                30
            }
        }
        TimelineDensity::Tight | TimelineDensity::Hours6 => {
            if span_min <= 135 {
                15
            } else if span_min <= 420 {
                30
            } else {
                60
            }
        }
        TimelineDensity::Hours24 => 120,
        TimelineDensity::Days7 => 720,
    }
}

/// Formats an epoch-millisecond timestamp into 24-hour `"HH:MM"` clock notation.
pub fn format_clock_hh_mm(timestamp_ms: i64) -> String {
    let total_minutes = timestamp_ms.div_euclid(MINUTE_MS);
    let day_minutes = total_minutes.rem_euclid(1_440);
    let hours = day_minutes / 60;
    let minutes = day_minutes % 60;
    format!("{hours:02}:{minutes:02}")
}

fn format_axis_tick_label(timestamp_ms: i64, span_ms: i64) -> String {
    let clock = format_clock_hh_mm(timestamp_ms);
    if span_ms <= 24 * HOUR_MS + 30 * MINUTE_MS {
        return clock;
    }
    let total_minutes = timestamp_ms.div_euclid(MINUTE_MS);
    let day_minutes = total_minutes.rem_euclid(1_440);
    if day_minutes == 0 {
        const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
        let days_since_epoch = total_minutes.div_euclid(1_440);
        let weekday = WEEKDAYS[(days_since_epoch + 3).rem_euclid(7) as usize];
        format!("{weekday} {clock}")
    } else {
        clock
    }
}

/// Formats a turn duration in milliseconds as `"45 s"`, `"4 min"`, or `"1 h 15 m"`.
pub fn format_turn_duration(duration_ms: i64) -> String {
    let secs = (duration_ms.max(1_000) / 1_000).max(1);
    if secs < 60 {
        return format!("{secs} s");
    }
    let mins = (secs + 30) / 60;
    if mins < 60 {
        return format!("{mins} min");
    }
    let hours = mins / 60;
    let rem = mins % 60;
    if rem > 0 {
        format!("{hours} h {rem} m")
    } else {
        format!("{hours} h")
    }
}

/// Generates `10` / `15` / `30`-minute clock ticks proportionally positioned across `canvas_width_px`.
pub fn generate_time_axis_ticks(
    window_start_ms: i64,
    window_end_ms: i64,
    canvas_width_px: f32,
    density: TimelineDensity,
) -> (i64, Vec<TimeAxisTick>) {
    let safe_end = window_end_ms.max(window_start_ms + MINUTE_MS);
    let span_ms = safe_end - window_start_ms;
    let step_min = select_tick_step_minutes(density, span_ms);
    let step_ms = step_min * MINUTE_MS;
    let width = canvas_width_px.max(200.0);

    let rem = window_start_ms.rem_euclid(step_ms);
    let first_tick_ms = if rem == 0 {
        window_start_ms
    } else {
        window_start_ms + (step_ms - rem)
    };

    let mut ticks = Vec::new();
    let mut ts = first_tick_ms;
    while ts <= safe_end {
        let ratio = ((ts - window_start_ms) as f32 / span_ms as f32).clamp(0.0, 1.0);
        let x_px = (ratio * width).clamp(0.0, width);
        ticks.push(TimeAxisTick {
            timestamp_ms: ts,
            x_px,
            label: format_axis_tick_label(ts, span_ms),
        });
        ts += step_ms;
    }

    (step_min, ticks)
}

/// Maps `timestamp_ms` proportionally onto `[0.0 .. canvas_width_px]` when inside `[window_start_ms, window_end_ms]`.
pub fn timestamp_to_x_px(
    timestamp_ms: i64,
    window_start_ms: i64,
    window_end_ms: i64,
    canvas_width_px: f32,
) -> Option<f32> {
    let safe_end = window_end_ms.max(window_start_ms + 1);
    if timestamp_ms < window_start_ms || timestamp_ms > safe_end {
        return None;
    }
    let ratio = (timestamp_ms - window_start_ms) as f32 / (safe_end - window_start_ms) as f32;
    Some((ratio * canvas_width_px).clamp(CANVAS_EDGE_PAD_PX, canvas_width_px - CANVAS_EDGE_PAD_PX))
}

/// Places a sequence of chronological [`TimelineTurn`] items onto `[0.0 .. canvas_width_px]`
/// with non-overlapping pixel clamping so pills never overflow or take negative coordinates.
pub fn place_turns_on_axis(
    turns: &[TimelineTurn],
    window_start_ms: i64,
    window_end_ms: i64,
    canvas_width_px: f32,
    selected_turn_key: Option<&str>,
    default_select_last: bool,
) -> Vec<PlacedTimelineTurn> {
    if turns.is_empty() {
        return Vec::new();
    }

    let safe_end = window_end_ms.max(window_start_ms + MINUTE_MS);
    let span_ms = (safe_end - window_start_ms) as f32;
    let safe_width = canvas_width_px.max(HARD_MIN_TURN_PILL_WIDTH_PX + CANVAS_EDGE_PAD_PX * 2.0);
    let max_right_px = safe_width - CANVAS_EDGE_PAD_PX;

    let any_in_window = turns
        .iter()
        .any(|t| t.ended_ms >= window_start_ms && t.started_ms <= safe_end);

    if !any_in_window {
        // Every turn in this session ended before the active window (or after an older panned window):
        // dock the representative turn cleanly at the clamped edge so the row remains clickable.
        let latest = &turns[turns.len() - 1];
        let before = latest.ended_ms < window_start_ms;
        let width_px = MIN_TURN_PILL_WIDTH_PX.min(max_right_px - CANVAS_EDGE_PAD_PX);
        let left_px = if before {
            CANVAS_EDGE_PAD_PX
        } else {
            (max_right_px - width_px).max(CANVAS_EDGE_PAD_PX)
        };
        let selected = selected_turn_key
            .map(|k| k == latest.key)
            .unwrap_or(default_select_last);
        return vec![PlacedTimelineTurn {
            turn: latest.clone(),
            left_px,
            width_px,
            clamped_before_window: before,
            selected,
        }];
    }

    let visible_indices: Vec<usize> = turns
        .iter()
        .enumerate()
        .filter_map(|(idx, t)| {
            (t.ended_ms >= window_start_ms && t.started_ms <= safe_end).then_some(idx)
        })
        .collect();

    let raw_starts: Vec<f32> = visible_indices
        .iter()
        .map(|&idx| {
            let t = &turns[idx];
            let cs = t.started_ms.clamp(window_start_ms, safe_end);
            let ratio = (cs - window_start_ms) as f32 / span_ms;
            (ratio * safe_width).clamp(
                CANVAS_EDGE_PAD_PX,
                max_right_px - HARD_MIN_TURN_PILL_WIDTH_PX,
            )
        })
        .collect();

    let has_explicit_match = selected_turn_key
        .is_some_and(|target| visible_indices.iter().any(|&idx| turns[idx].key == target));

    let mut placed = Vec::with_capacity(visible_indices.len());
    for (pos, &turn_idx) in visible_indices.iter().enumerate() {
        let turn = &turns[turn_idx];
        let clamped_before = turn.started_ms < window_start_ms;
        let left_px = raw_starts[pos];

        let ce = turn
            .ended_ms
            .max(turn.started_ms)
            .clamp(window_start_ms, safe_end);
        let end_ratio = (ce - window_start_ms) as f32 / span_ms;
        let raw_end_px = (end_ratio * safe_width).clamp(left_px, max_right_px);

        let desired_width = (raw_end_px - left_px).max(MIN_TURN_PILL_WIDTH_PX);
        let max_before_next = if let Some(&next_left) = raw_starts.get(pos + 1) {
            (next_left - left_px - 4.0).max(HARD_MIN_TURN_PILL_WIDTH_PX)
        } else {
            max_right_px - left_px
        };
        let max_in_canvas = (max_right_px - left_px).max(HARD_MIN_TURN_PILL_WIDTH_PX);
        let width_px = desired_width
            .min(max_before_next)
            .min(max_in_canvas)
            .max(HARD_MIN_TURN_PILL_WIDTH_PX.min(max_right_px - CANVAS_EDGE_PAD_PX));

        let final_left = left_px.clamp(
            CANVAS_EDGE_PAD_PX,
            (max_right_px - width_px).max(CANVAS_EDGE_PAD_PX),
        );
        let is_last_visible = pos + 1 == visible_indices.len();
        let selected = if has_explicit_match {
            selected_turn_key == Some(turn.key.as_str())
        } else {
            default_select_last && is_last_visible
        };

        placed.push(PlacedTimelineTurn {
            turn: turn.clone(),
            left_px: final_left,
            width_px,
            clamped_before_window: clamped_before,
            selected,
        });
    }

    placed
}

/// Extracts real [`TimelineTurn`] spans from an open [`SessionDetail`]'s `ChatEntry` transcript,
/// grouping each user prompt with its assistant tool calls and replies.
pub fn extract_turns_from_session_detail(detail: &SessionDetail, now_ms: i64) -> Vec<TimelineTurn> {
    struct RawTurn {
        id: String,
        prompt: String,
        tool_count: usize,
        has_error: bool,
        ts_min: Option<i64>,
    }

    let mut raw_turns: Vec<RawTurn> = Vec::new();

    for (idx, entry) in detail.entries.iter().enumerate() {
        let parsed_min = entry
            .timestamp_label
            .as_deref()
            .and_then(parse_hh_mm_minutes);
        match &entry.kind {
            ChatEntryKind::User => {
                let prompt = clean_prompt_snippet(&entry.markdown, &detail.row.title);
                raw_turns.push(RawTurn {
                    id: format!("{}:{}:u{idx}", detail.row.machine_id, detail.row.id),
                    prompt,
                    tool_count: 0,
                    has_error: false,
                    ts_min: parsed_min,
                });
            }
            ChatEntryKind::Assistant { tools, .. } => {
                let tool_failed = tools.iter().any(|t| t.failed);
                if let Some(current) = raw_turns.last_mut() {
                    current.tool_count += tools.len();
                    current.has_error |= tool_failed;
                } else {
                    let prompt = clean_prompt_snippet(&detail.row.title, &entry.markdown);
                    raw_turns.push(RawTurn {
                        id: format!("{}:{}:a{idx}", detail.row.machine_id, detail.row.id),
                        prompt,
                        tool_count: tools.len(),
                        has_error: tool_failed,
                        ts_min: parsed_min,
                    });
                }
            }
            ChatEntryKind::Error => {
                if let Some(current) = raw_turns.last_mut() {
                    current.has_error = true;
                } else {
                    raw_turns.push(RawTurn {
                        id: format!("{}:{}:e{idx}", detail.row.machine_id, detail.row.id),
                        prompt: clean_prompt_snippet(&entry.markdown, &detail.row.title),
                        tool_count: 0,
                        has_error: true,
                        ts_min: parsed_min,
                    });
                }
            }
            ChatEntryKind::SystemNote => {
                if raw_turns.is_empty() {
                    raw_turns.push(RawTurn {
                        id: format!("{}:{}:n{idx}", detail.row.machine_id, detail.row.id),
                        prompt: clean_prompt_snippet(&detail.row.title, &entry.markdown),
                        tool_count: 0,
                        has_error: false,
                        ts_min: parsed_min,
                    });
                }
            }
        }
    }

    if raw_turns.is_empty() {
        return derive_turns_for_session_row(&detail.row, now_ms);
    }

    let row_state = classify_session_state(&detail.row);
    let anchor_end_ms = if matches!(
        row_state,
        TimelineRowState::Working | TimelineRowState::NeedsYou
    ) {
        now_ms.max(detail.row.updated_ms)
    } else if detail.row.updated_ms > 0 {
        detail.row.updated_ms
    } else {
        now_ms
    };

    let total = raw_turns.len();
    let mut durations_ms = Vec::with_capacity(total);
    for i in 0..total {
        let rt = &raw_turns[i];
        let label_delta_min =
            raw_turns
                .get(i + 1)
                .and_then(|next| match (rt.ts_min, next.ts_min) {
                    (Some(a), Some(b)) if b > a && (b - a) <= 35 => Some((b - a - 1).max(1)),
                    _ => None,
                });
        let dur_ms = match label_delta_min {
            Some(mins) => mins * MINUTE_MS,
            None => (95_000 + (rt.tool_count as i64) * 55_000).clamp(90_000, 14 * MINUTE_MS),
        };
        durations_ms.push(dur_ms);
    }

    let gap_ms = 2 * MINUTE_MS + 30_000;
    let mut rev_spans: Vec<(i64, i64)> = Vec::with_capacity(total);
    let mut cursor_end = anchor_end_ms;
    for &dur in durations_ms.iter().rev() {
        let start = cursor_end - dur;
        rev_spans.push((start, cursor_end));
        cursor_end = start - gap_ms;
    }
    rev_spans.reverse();

    raw_turns
        .into_iter()
        .enumerate()
        .map(|(idx, rt)| {
            let is_last = idx + 1 == total;
            let (started_ms, ended_ms) = rev_spans[idx];
            let running = is_last && row_state == TimelineRowState::Working;
            let needs_you = is_last
                && (row_state == TimelineRowState::NeedsYou || detail.pending_question.is_some());
            let failed = rt.has_error || (is_last && row_state == TimelineRowState::Failed);

            TimelineTurn {
                key: rt.id,
                prompt_preview: rt.prompt,
                started_ms,
                ended_ms,
                tool_count: rt.tool_count,
                duration_label: format_turn_duration(ended_ms - started_ms),
                running,
                failed,
                needs_you,
                tool_tick_pcts: build_tool_tick_pcts(rt.tool_count),
            }
        })
        .collect()
}

/// A summary can locate the last activity but cannot establish a turn duration.
pub fn derive_turns_for_session_row(row: &SessionRow, _now_ms: i64) -> Vec<TimelineTurn> {
    if row.updated_ms <= 0 {
        return Vec::new();
    }
    vec![TimelineTurn {
        key: format!("{}:{}:activity", row.machine_id, row.id),
        prompt_preview: row
            .doing
            .clone()
            .or_else(|| row.last_message_preview.clone())
            .unwrap_or_else(|| row.title.clone()),
        started_ms: row.updated_ms,
        ended_ms: row.updated_ms,
        tool_count: 0,
        duration_label: "Last activity".into(),
        running: row.is_running,
        failed: row.status == RowStatus::Failed,
        needs_you: row.status == RowStatus::NeedsYou,
        tool_tick_pcts: Vec::new(),
    }]
}

/// Input parameters for computing a [`TimelineLayout`].
pub struct TimelineLayoutInput<'a> {
    pub history: Option<&'a beep_controller::TimelineHistory>,
    pub sessions: &'a [SessionRow],
    pub projects: &'a [ProjectSummary],
    pub open_session: Option<&'a SessionDetail>,
    pub filter: TimelineFilter,
    pub density: TimelineDensity,
    pub selected_turn_key: Option<&'a str>,
    pub window_anchor_ms: Option<i64>,
    pub now_ms: i64,
}

const QUIET_GAP_MS: i64 = 45 * MINUTE_MS;
const QUIET_GAP_WIDTH_PX: f32 = 84.0;
const MIN_BAND_WIDTH_PX: f32 = 96.0;
const AXIS_LEFT_PAD_PX: f32 = 24.0;
const AXIS_RIGHT_HEADROOM_PX: f32 = 168.0;

#[derive(Debug, Clone, Copy)]
struct AxisBand {
    start_ms: i64,
    end_ms: i64,
    x_px: f32,
    width_px: f32,
}

struct PiecewiseAxis {
    window_start_ms: i64,
    window_end_ms: i64,
    canvas_width_px: f32,
    tick_step_minutes: i64,
    bands: Vec<AxisBand>,
    gaps: Vec<TimelineQuietGap>,
    ticks: Vec<TimeAxisTick>,
    now_x_px: Option<f32>,
}

impl PiecewiseAxis {
    fn x_at(&self, ts_ms: i64) -> f32 {
        for band in &self.bands {
            if ts_ms <= band.end_ms {
                let clamped = ts_ms.max(band.start_ms);
                let span = (band.end_ms - band.start_ms).max(1) as f32;
                return band.x_px + ((clamped - band.start_ms) as f32 / span) * band.width_px;
            }
        }
        self.bands
            .last()
            .map_or(AXIS_LEFT_PAD_PX, |band| band.x_px + band.width_px)
    }
}

fn format_quiet_gap(gap_ms: i64) -> String {
    let mins = ((gap_ms + MINUTE_MS / 2) / MINUTE_MS).max(1);
    if mins < 60 {
        return format!("{mins} m quiet");
    }
    let hours = ((gap_ms + HOUR_MS / 2) / HOUR_MS).max(1);
    if hours < 24 {
        return format!("{hours} h quiet");
    }
    let days = ((hours + 12) / 24).max(1);
    format!("{days} d quiet")
}

/// Builds a piecewise horizontal time axis where active clusters scale at `density.px_per_min()`
/// and quiet stretches `>= 45 min` collapse into compact `84px` bands.
fn build_piecewise_axis(
    all_turns: &[&TimelineTurn],
    density: TimelineDensity,
    window_anchor_ms: Option<i64>,
    now_ms: i64,
) -> PiecewiseAxis {
    if all_turns.is_empty() {
        let span_ms = density.window_minutes() * MINUTE_MS;
        let window_end_ms = window_anchor_ms.unwrap_or(now_ms) + DEFAULT_NOW_HEADROOM_MS;
        let window_start_ms = window_end_ms - span_ms;
        let canvas_width_px = density.canvas_width_px();
        let (tick_step_minutes, ticks) =
            generate_time_axis_ticks(window_start_ms, window_end_ms, canvas_width_px, density);
        let now_x_px = timestamp_to_x_px(now_ms, window_start_ms, window_end_ms, canvas_width_px);
        return PiecewiseAxis {
            window_start_ms,
            window_end_ms,
            canvas_width_px,
            tick_step_minutes,
            bands: vec![AxisBand {
                start_ms: window_start_ms,
                end_ms: window_end_ms,
                x_px: 0.0,
                width_px: canvas_width_px,
            }],
            gaps: Vec::new(),
            ticks,
            now_x_px,
        };
    }

    let mut intervals: Vec<(i64, i64)> = all_turns
        .iter()
        .map(|turn| {
            let end = if turn.running {
                now_ms.max(turn.started_ms)
            } else {
                turn.ended_ms.max(turn.started_ms)
            };
            (turn.started_ms - 2 * MINUTE_MS, end + 2 * MINUTE_MS)
        })
        .collect();
    intervals.sort_by_key(|&(start, _)| start);

    let mut clusters: Vec<(i64, i64)> = Vec::new();
    for (start_ms, end_ms) in intervals {
        if let Some(last) = clusters.last_mut()
            && start_ms - last.1 < QUIET_GAP_MS
        {
            last.1 = last.1.max(end_ms);
        } else {
            clusters.push((start_ms, end_ms));
        }
    }

    if let Some(rightmost) = clusters.last_mut()
        && now_ms > rightmost.1
        && now_ms - rightmost.1 < QUIET_GAP_MS
    {
        rightmost.1 = now_ms + MINUTE_MS;
    }

    let px_per_min = density.px_per_min();
    let mut x = AXIS_LEFT_PAD_PX;
    let mut bands = Vec::with_capacity(clusters.len());
    let mut gaps = Vec::new();

    for (idx, &(start_ms, end_ms)) in clusters.iter().enumerate() {
        if idx > 0 {
            let prev_end = clusters[idx - 1].1;
            let gap_ms = (start_ms - prev_end).max(QUIET_GAP_MS);
            gaps.push(TimelineQuietGap {
                x_px: x,
                width_px: QUIET_GAP_WIDTH_PX,
                label: SharedString::from(format_quiet_gap(gap_ms)),
            });
            x += QUIET_GAP_WIDTH_PX;
        }
        let span_min = ((end_ms - start_ms) as f32 / MINUTE_MS as f32).max(1.0);
        let width_px = (span_min * px_per_min).round().max(MIN_BAND_WIDTH_PX);
        bands.push(AxisBand {
            start_ms,
            end_ms,
            x_px: x,
            width_px,
        });
        x += width_px;
    }

    let canvas_width_px = (x + AXIS_RIGHT_HEADROOM_PX).round().max(600.0);
    let window_start_ms = bands.first().map_or(now_ms, |b| b.start_ms);
    let window_end_ms = bands.last().map_or(now_ms, |b| b.end_ms);

    let tick_step_minutes = if px_per_min >= 16.0 {
        5
    } else if px_per_min >= 10.0 {
        10
    } else {
        15
    };
    let step_ms = tick_step_minutes * MINUTE_MS;
    let mut ticks = Vec::new();
    for band in &bands {
        let rem = band.start_ms.rem_euclid(step_ms);
        let mut ts = if rem == 0 {
            band.start_ms
        } else {
            band.start_ms + (step_ms - rem)
        };
        let span = (band.end_ms - band.start_ms).max(1) as f32;
        while ts <= band.end_ms {
            let x_px = band.x_px + ((ts - band.start_ms) as f32 / span) * band.width_px;
            ticks.push(TimeAxisTick {
                timestamp_ms: ts,
                x_px,
                label: format_clock_hh_mm(ts),
            });
            ts += step_ms;
        }
    }

    let axis = PiecewiseAxis {
        window_start_ms,
        window_end_ms,
        canvas_width_px,
        tick_step_minutes,
        bands,
        gaps,
        ticks,
        now_x_px: None,
    };
    let now_x_px = Some(axis.x_at(now_ms));
    PiecewiseAxis { now_x_px, ..axis }
}

fn place_turns_on_piecewise_axis(
    turns: &[TimelineTurn],
    axis: &PiecewiseAxis,
    selected_turn_key: Option<&str>,
    default_select_last: bool,
) -> Vec<PlacedTimelineTurn> {
    if turns.is_empty() {
        return Vec::new();
    }

    let max_right_px = (axis.canvas_width_px - CANVAS_EDGE_PAD_PX)
        .max(CANVAS_EDGE_PAD_PX + HARD_MIN_TURN_PILL_WIDTH_PX);
    let raw_starts: Vec<f32> = turns
        .iter()
        .map(|turn| {
            axis.x_at(turn.started_ms).clamp(
                CANVAS_EDGE_PAD_PX,
                max_right_px - HARD_MIN_TURN_PILL_WIDTH_PX,
            )
        })
        .collect();

    let has_explicit_match =
        selected_turn_key.is_some_and(|target| turns.iter().any(|turn| turn.key == target));

    let mut placed = Vec::with_capacity(turns.len());
    for (pos, turn) in turns.iter().enumerate() {
        let left_px = raw_starts[pos];
        let raw_end_px = axis
            .x_at(turn.ended_ms.max(turn.started_ms))
            .clamp(left_px, max_right_px);
        let desired_width = (raw_end_px - left_px).max(MIN_TURN_PILL_WIDTH_PX);
        let max_before_next = if let Some(&next_left) = raw_starts.get(pos + 1) {
            (next_left - left_px - 4.0).max(HARD_MIN_TURN_PILL_WIDTH_PX)
        } else {
            max_right_px - left_px
        };
        let max_in_canvas = (max_right_px - left_px).max(HARD_MIN_TURN_PILL_WIDTH_PX);
        let width_px = desired_width
            .min(max_before_next)
            .min(max_in_canvas)
            .max(HARD_MIN_TURN_PILL_WIDTH_PX.min(max_right_px - CANVAS_EDGE_PAD_PX));

        let final_left = left_px.clamp(
            CANVAS_EDGE_PAD_PX,
            (max_right_px - width_px).max(CANVAS_EDGE_PAD_PX),
        );
        let is_last = pos + 1 == turns.len();
        let selected = if has_explicit_match {
            selected_turn_key == Some(turn.key.as_str())
        } else {
            default_select_last && is_last
        };

        placed.push(PlacedTimelineTurn {
            turn: turn.clone(),
            left_px: final_left,
            width_px,
            clamped_before_window: false,
            selected,
        });
    }

    placed
}

/// Builds the full [`TimelineLayout`] for rendering and keyboard navigation.
pub fn build_timeline_layout(input: TimelineLayoutInput<'_>) -> TimelineLayout {
    let TimelineLayoutInput {
        history,
        sessions,
        projects,
        open_session,
        filter,
        density,
        selected_turn_key,
        window_anchor_ms,
        now_ms,
    } = input;
    let counts = compute_filter_counts(sessions);
    let filtered = filter_sessions(sessions, filter);

    let mut row_turns: Vec<(&SessionRow, bool, Vec<TimelineTurn>)> =
        Vec::with_capacity(filtered.len());
    for row in filtered {
        let is_open = open_session.is_some_and(|detail| {
            detail.row.machine_id == row.machine_id && detail.row.id == row.id
        });
        let recorded = history.and_then(|history| history.turns.get(&row.machine_id)?.get(&row.id));
        let turns = if let Some(recorded) = recorded {
            recorded
                .iter()
                .map(|turn| {
                    let started_ms =
                        i64::try_from(turn.at.saturating_mul(1000)).unwrap_or(i64::MAX);
                    let ended_ms = turn
                        .ended_at
                        .and_then(|at| i64::try_from(at.saturating_mul(1000)).ok())
                        .unwrap_or(now_ms)
                        .max(started_ms);
                    let duration = ended_ms - started_ms;
                    TimelineTurn {
                        key: format!("{}:{}:{}", row.machine_id, row.id, turn.at),
                        prompt_preview: clean_prompt_snippet(&turn.text, &row.title),
                        started_ms,
                        ended_ms,
                        tool_count: turn.tools.len(),
                        duration_label: format_turn_duration(duration),
                        running: turn.ended_at.is_none(),
                        failed: turn.stop == Some(beep_controller::StopReason::Failed),
                        needs_you: turn.ended_at.is_none()
                            && turn.questions.iter().any(|q| q.answered.is_none()),
                        tool_tick_pcts: turn
                            .tools
                            .iter()
                            .map(|offset| {
                                u8::try_from(
                                    (i64::from(*offset) * 100_000 / duration.max(1)).min(100),
                                )
                                .unwrap_or(100)
                            })
                            .collect(),
                    }
                })
                .collect()
        } else {
            match open_session {
                Some(detail) if is_open => extract_turns_from_session_detail(detail, now_ms),
                _ => derive_turns_for_session_row(row, now_ms),
            }
        };
        row_turns.push((row, is_open, turns));
    }

    let all_turns: Vec<&TimelineTurn> = row_turns
        .iter()
        .flat_map(|(_, _, turns)| turns.iter())
        .collect();
    let axis = build_piecewise_axis(&all_turns, density, window_anchor_ms, now_ms);

    let mut rows = Vec::with_capacity(row_turns.len());
    for (row, is_open, turns) in row_turns {
        let bars = place_turns_on_piecewise_axis(&turns, &axis, selected_turn_key, is_open);

        let baseline = if bars.len() > 1 {
            let first_x = bars[0].left_px;
            let last = &bars[bars.len() - 1];
            let end_x = (last.left_px + last.width_px).max(first_x);
            Some((first_x, end_x - first_x))
        } else {
            None
        };

        let project_color_index = resolve_session_project_color(row, projects);
        let title = if row.title.trim().is_empty() {
            fallback_project_label(row).unwrap_or_else(|| row.id.chars().take(8).collect())
        } else {
            row.title.trim().to_owned()
        };
        let subtitle = format_session_row_subtitle(row);

        rows.push(TimelineSwimlaneRow {
            machine_id: row.machine_id.clone(),
            session_id: row.id.clone(),
            title,
            subtitle,
            project_color_index,
            state: classify_session_state(row),
            is_open,
            updated_ms: row.updated_ms,
            baseline,
            bars,
        });
    }

    TimelineLayout {
        window_start_ms: axis.window_start_ms,
        window_end_ms: axis.window_end_ms,
        canvas_width_px: axis.canvas_width_px,
        tick_step_minutes: axis.tick_step_minutes,
        ticks: axis.ticks,
        quiet_gaps: axis.gaps,
        now_x_px: axis.now_x_px,
        counts,
        rows,
    }
}

#[inline]
fn quantize_timeline_now_ms(now_ms: i64) -> i64 {
    if now_ms <= 0 {
        0
    } else {
        (now_ms / TIMELINE_LIVE_NOW_QUANTUM_MS) * TIMELINE_LIVE_NOW_QUANTUM_MS
    }
}

fn cached_timeline_model(input: TimelineLayoutInput<'_>) -> Arc<CachedTimelineModel> {
    let span_ms = input.density.window_minutes() * MINUTE_MS;
    let window_end_ms = input.window_anchor_ms.unwrap_or(input.now_ms) + DEFAULT_NOW_HEADROOM_MS;
    let window_start_ms = window_end_ms - span_ms;

    let (sessions_len, sessions_fp, machine_filter_fp) =
        fingerprint_timeline_sessions(input.sessions);
    let (projects_len, projects_fp) = fingerprint_timeline_projects(input.projects);
    let open_session_fp = fingerprint_open_session(input.open_session);
    let selected_turn_key_fp = {
        let mut h = FastHasher::new();
        h.write_opt_str(input.selected_turn_key);
        h.finish()
    };

    let key = TimelineCacheKey {
        history_revision: input.history.map_or(0, |history| history.revision),
        filter: input.filter,
        machine_filter_fp,
        window_start_ms,
        window_end_ms,
        now_ms: input.now_ms,
        density: input.density,
        selected_turn_key_fp,
        open_session_fp,
        projects_len,
        projects_fp,
        sessions_len,
        sessions_fp,
    };

    if let Some(hit) = TIMELINE_MODEL_CACHE.with(|cache| cache.borrow_mut().get(&key)) {
        return hit;
    }

    let agent_by_session: HashMap<(&str, &str), (&str, &str)> = input
        .sessions
        .iter()
        .map(|s| {
            (
                (s.machine_id.as_str(), s.id.as_str()),
                (s.agent.trim(), s.machine_name.trim()),
            )
        })
        .collect();

    let mut row_agents: Vec<(String, String)> = Vec::new();
    let layout = {
        let built = build_timeline_layout(input);
        for row in &built.rows {
            let (ag, mach) = agent_by_session
                .get(&(row.machine_id.as_str(), row.session_id.as_str()))
                .copied()
                .unwrap_or(("agent", row.machine_id.as_str()));
            row_agents.push((
                if ag.is_empty() {
                    "agent".to_owned()
                } else {
                    ag.to_owned()
                },
                if mach.is_empty() {
                    row.machine_id.clone()
                } else {
                    mach.to_owned()
                },
            ));
        }
        built
    };

    let filter_button_labels = [
        SharedString::from(format!("All {}", layout.counts.total)),
        SharedString::from(format!("Active {}", layout.counts.active)),
        SharedString::from(format!(
            "{} {}",
            TimelineFilter::Attention.label(),
            layout.counts.attention
        )),
    ];
    let tick_labels: Vec<SharedString> = layout
        .ticks
        .iter()
        .map(|t| SharedString::from(t.label.clone()))
        .collect();

    let mut any_open = false;
    let mut rows_meta = Vec::with_capacity(layout.rows.len());

    for (r_idx, row) in layout.rows.iter().enumerate() {
        let is_selected = row.is_open || row.bars.iter().any(|b| b.selected);
        if is_selected {
            any_open = true;
        }

        let (ref agent_str, ref machine_str) = row_agents[r_idx];
        let latest_turn_action = row.bars.last().map(|b| {
            let anchor = b
                .clamped_before_window
                .then_some(b.turn.ended_ms.max(row.updated_ms));
            (b.turn.key.clone(), anchor)
        });

        let bars_meta = row
            .bars
            .iter()
            .enumerate()
            .map(|(b_idx, bar)| {
                let snippet = SharedString::from(bar.turn.prompt_preview.clone());
                let meta = bar.turn.meta_label();
                let clock = format_clock_hh_mm(bar.turn.started_ms);
                let status_note = if bar.turn.needs_you {
                    "Needs you"
                } else if bar.turn.running {
                    "Working"
                } else if bar.turn.failed {
                    "Failed"
                } else {
                    "Finished"
                };
                let tooltip = if meta.is_empty() {
                    format!(
                        "{} | {} · {} @ {} · {} ({status_note})",
                        bar.turn.prompt_preview, row.title, agent_str, machine_str, clock
                    )
                } else {
                    format!(
                        "{} | {} · {} @ {} · {} · {} ({status_note})",
                        bar.turn.prompt_preview, row.title, agent_str, machine_str, clock, meta
                    )
                };
                CachedTimelineBarMeta {
                    pill_id: ElementId::Name(SharedString::from(format!(
                        "timeline-pill-{r_idx}-{b_idx}"
                    ))),
                    snippet,
                    meta_label: SharedString::from(meta),
                    tooltip: SharedString::from(tooltip),
                    anchor_ms: bar
                        .clamped_before_window
                        .then_some(bar.turn.ended_ms.max(row.updated_ms)),
                }
            })
            .collect();

        rows_meta.push(CachedTimelineRowMeta {
            left_cell_id: ElementId::Name(SharedString::from(format!(
                "timeline-srow-{r_idx}-{}",
                row.session_id
            ))),
            track_id: ElementId::Name(SharedString::from(format!(
                "timeline-track-{r_idx}-{}",
                row.session_id
            ))),
            title: SharedString::from(row.title.clone()),
            subtitle: SharedString::from(row.subtitle.clone()),
            agent: SharedString::from(agent_str.clone()),
            is_selected,
            latest_turn_action,
            bars_meta,
        });
    }

    let computed = Arc::new(CachedTimelineModel {
        layout,
        any_open,
        filter_button_labels,
        tick_labels,
        rows_meta,
    });

    TIMELINE_MODEL_CACHE.with(|cache| {
        cache.borrow_mut().insert(key, Arc::clone(&computed));
    });
    computed
}

/// Returns the thread-local cached [`TimelineLayout`] matching [`build_timeline_layout`] without
/// per-frame sorting, filter count scanning, or turn extraction when inputs are unchanged.
pub fn cached_timeline_layout(input: TimelineLayoutInput<'_>) -> TimelineLayout {
    cached_timeline_model(input).layout.clone()
}

/// Processes `Up`, `Down`, `Left`, `Right`, and `Enter` navigation keys against `state` and `layout`.
pub fn handle_timeline_key_down(
    state: &mut TimelineViewState,
    layout: &TimelineLayout,
    event: &KeyDownEvent,
) -> TimelineKeyOutcome {
    let m = event.keystroke.modifiers;
    if m.platform || m.control || m.alt || m.shift || layout.rows.is_empty() {
        return TimelineKeyOutcome::Ignored;
    }

    let key = event.keystroke.key.as_str();
    if !matches!(key, "up" | "down" | "left" | "right" | "enter") {
        return TimelineKeyOutcome::Ignored;
    }

    let (cur_row_idx, cur_bar_idx) =
        find_active_indices(layout, state.selected_turn_key.as_deref());

    match key {
        "up" | "down" => {
            let next_row_idx = if key == "down" {
                (cur_row_idx + 1).min(layout.rows.len() - 1)
            } else {
                cur_row_idx.saturating_sub(1)
            };
            let next_row = &layout.rows[next_row_idx];
            if let Some(last_bar) = next_row.bars.last() {
                state.selected_turn_key = Some(last_bar.turn.key.clone());
                state.selected_session =
                    Some((next_row.machine_id.clone(), next_row.session_id.clone()));
                scroll_row_into_view(&state.v_scroll, next_row_idx);
                scroll_bar_into_view(&state.h_scroll, last_bar);
            }
            TimelineKeyOutcome::MovedFocus
        }
        "left" | "right" => {
            let row = &layout.rows[cur_row_idx];
            if row.bars.is_empty() {
                return TimelineKeyOutcome::Ignored;
            }
            let next_bar_idx = if key == "left" {
                cur_bar_idx.saturating_sub(1)
            } else {
                (cur_bar_idx + 1).min(row.bars.len() - 1)
            };
            let next_bar = &row.bars[next_bar_idx];
            state.selected_turn_key = Some(next_bar.turn.key.clone());
            state.selected_session = Some((row.machine_id.clone(), row.session_id.clone()));
            scroll_bar_into_view(&state.h_scroll, next_bar);
            TimelineKeyOutcome::MovedFocus
        }
        "enter" => {
            let row = &layout.rows[cur_row_idx];
            let Some(bar) = row.bars.get(cur_bar_idx).or_else(|| row.bars.last()) else {
                return TimelineKeyOutcome::Ignored;
            };
            let anchor_ms = bar
                .clamped_before_window
                .then_some(bar.turn.ended_ms.max(row.updated_ms));
            state.selected_turn_key = Some(bar.turn.key.clone());
            state.selected_session = Some((row.machine_id.clone(), row.session_id.clone()));
            if state.split == TimelineSplit::None {
                state.split = TimelineSplit::SplitBottom;
            }
            TimelineKeyOutcome::OpenSession {
                machine_id: row.machine_id.clone(),
                session_id: row.session_id.clone(),
                turn_key: bar.turn.key.clone(),
                anchor_ms,
            }
        }
        _ => TimelineKeyOutcome::Ignored,
    }
}

struct TimelineSearchBoxState {
    input: Entity<InputState>,
    palette: BeepPalette,
    _sub: Subscription,
}

impl TimelineSearchBoxState {
    fn new(window: &mut Window, cx: &mut Context<Self>, palette: BeepPalette) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter sessions…"));
        let sub = cx.subscribe_in(&input, window, |_, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Change) {
                window.refresh();
                cx.notify();
            }
        });
        Self {
            input,
            palette,
            _sub: sub,
        }
    }

    fn query(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }
}

impl Render for TimelineSearchBoxState {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let has_query = !self.input.read(cx).value().trim().is_empty();
        let input_entity = self.input.clone();

        let mut wrap = div()
            .id("timeline-search-box")
            .h(px(CTL_HEIGHT_PX))
            .w(px(196.0))
            .px(px(8.0))
            .rounded(px(RADIUS_XS))
            .bg(palette.bg_hover)
            .flex()
            .items_center()
            .gap(px(6.0))
            .flex_shrink_0()
            .child(icons::render_glyph(UiGlyph::Search, 12.0, palette.dim))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.input)
                        .appearance(false)
                        .bordered(false)
                        .focus_bordered(false),
                ),
            );

        if has_query {
            wrap = wrap.child(
                div()
                    .id("timeline-search-clear")
                    .size(px(16.0))
                    .rounded(px(RADIUS_SM))
                    .cursor_pointer()
                    .hover(move |s| s.bg(palette.bg_selected))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        input_entity.update(cx, |s, cx| s.clean(window, cx));
                        window.refresh();
                    })
                    .child(icons::render_glyph(UiGlyph::Close, 10.0, palette.muted)),
            );
        }

        wrap
    }
}

fn timeline_row_matches_query(
    row: &TimelineSwimlaneRow,
    meta: &CachedTimelineRowMeta,
    query: &str,
) -> bool {
    let words: Vec<String> = query
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        return true;
    }

    let mut hay = String::with_capacity(128);
    hay.push_str(&row.title.to_ascii_lowercase());
    hay.push(' ');
    hay.push_str(&row.subtitle.to_ascii_lowercase());
    hay.push(' ');
    hay.push_str(&meta.agent.to_ascii_lowercase());
    for bar in &row.bars {
        hay.push(' ');
        hay.push_str(&bar.turn.prompt_preview.to_ascii_lowercase());
    }

    words.iter().all(|w| hay.contains(w.as_str()))
}

/// Renders the complete Beep Horizontal Gantt Timeline pane.
pub fn render_timeline_view(props: TimelineViewProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let now_ms = props
        .now_ms
        .unwrap_or_else(|| quantize_timeline_now_ms(current_epoch_ms()));
    let has_unfiltered_sessions = !props.sessions.is_empty();

    let cached = cached_timeline_model(TimelineLayoutInput {
        history: props.history,
        sessions: props.sessions,
        projects: props.projects,
        open_session: props.open_session,
        filter: props.filter,
        density: props.density,
        selected_turn_key: props.selected_turn_key,
        window_anchor_ms: props.window_anchor_ms,
        now_ms,
    });

    let on_toggle_usage = props.on_open_usage.unwrap_or_else(|| Rc::new(|_, _| {}));
    let on_toggle_notifications = props.on_open_notifications.unwrap_or_else(|| {
        let on_set_filter = Rc::clone(&props.handlers.on_set_filter);
        let next_bell_filter = if props.filter == TimelineFilter::Attention {
            TimelineFilter::All
        } else {
            TimelineFilter::Attention
        };
        Rc::new(move |window, cx| {
            on_set_filter(next_bell_filter, window, cx);
        })
    });
    let header = render_top_header(
        &TopBarCluster {
            usage: Some(props.usage),
            bell_count: props.unread_notes,
            usage_open: props.usage_open,
            notifications_open: props.notifications_open,
            on_toggle_usage,
            on_toggle_notifications,
        },
        &palette,
    );

    let body_and_toolbar = TimelineInteractiveBodyElement {
        cached: Arc::clone(&cached),
        has_unfiltered_sessions,
        filter: props.filter,
        density: props.density,
        split: props.split,
        v_scroll: props.v_scroll.clone(),
        h_scroll: props.h_scroll.clone(),
        focus_handle: props.focus_handle.cloned(),
        palette,
        on_set_filter: Rc::clone(&props.handlers.on_set_filter),
        on_set_density: Rc::clone(&props.handlers.on_set_density),
        on_set_split: Rc::clone(&props.handlers.on_set_split),
        on_jump_now: Rc::clone(&props.handlers.on_jump_now),
        on_open_session: Rc::clone(&props.handlers.on_open_session),
    }
    .into_any_element();

    let footer = render_keyboard_hints_footer(&cached.layout, &palette);

    let card = div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .child(body_and_toolbar)
        .child(footer);
    let mut root = page(header, card, &palette)
        .id("timeline-gantt-root")
        .min_h_0()
        .size_full()
        .overflow_hidden();

    if let Some(focus) = props.focus_handle {
        root = root.track_focus(focus);
    }
    if let Some(on_key) = props.handlers.on_key_down {
        root = root.on_key_down(move |ev, window, cx| on_key(ev, window, cx));
    }

    root.into_any_element()
}

fn render_top_header(top_bar: &TopBarCluster<'_>, palette: &BeepPalette) -> AnyElement {
    let palette = *palette;

    let left = div()
        .flex()
        .items_baseline()
        .gap(px(9.0))
        .min_w(px(60.0))
        .child(
            div()
                .flex_shrink_0()
                .font_family(sans_font())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(14.0))
                .text_color(palette.primary_text())
                .child("Timeline"),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_family(chrome_font())
                .text_size(px(11.0))
                .text_color(palette.muted)
                .child("Sessions and prompts across your machines"),
        );

    let right = render_top_bar_right_cluster(top_bar, &palette);

    title_row(TIMELINE_HEADER_HEIGHT_PX, &palette)
        .id("timeline-top-header")
        .justify_between()
        .gap(px(12.0))
        .child(left)
        .child(right)
        .into_any_element()
}

#[derive(IntoElement)]
struct TimelineInteractiveBodyElement {
    cached: Arc<CachedTimelineModel>,
    has_unfiltered_sessions: bool,
    filter: TimelineFilter,
    density: TimelineDensity,
    split: TimelineSplit,
    v_scroll: ScrollHandle,
    h_scroll: ScrollHandle,
    focus_handle: Option<FocusHandle>,
    palette: BeepPalette,
    on_set_filter: TimelineFilterCallback,
    on_set_density: TimelineDensityCallback,
    on_set_split: TimelineSplitCallback,
    on_jump_now: TimelineNowCallback,
    on_open_session: TimelineSelectTurnCallback,
}

impl RenderOnce for TimelineInteractiveBodyElement {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        let search_entity = window.use_keyed_state(
            ElementId::Name("timeline-search-box-state".into()),
            cx,
            |window, cx| TimelineSearchBoxState::new(window, cx, palette),
        );
        search_entity.update(cx, |s, _| {
            s.palette = palette;
        });
        let query = search_entity.read(cx).query(cx);
        let has_query = !query.trim().is_empty();

        let matched_indices: Vec<usize> = if has_query {
            (0..self.cached.layout.rows.len())
                .filter(|&idx| {
                    timeline_row_matches_query(
                        &self.cached.layout.rows[idx],
                        &self.cached.rows_meta[idx],
                        &query,
                    )
                })
                .collect()
        } else {
            (0..self.cached.layout.rows.len()).collect()
        };

        let toolbar = render_toolbar(
            &self.cached.filter_button_labels,
            self.filter,
            self.density,
            self.split,
            search_entity.clone().into_any_element(),
            &palette,
            Rc::clone(&self.on_set_filter),
            Rc::clone(&self.on_set_density),
            Rc::clone(&self.on_set_split),
            Rc::clone(&self.on_jump_now),
        );

        let limit_state = window.use_keyed_state(
            ElementId::Name(SharedString::from(self.filter.limit_state_id())),
            cx,
            |_, _| DEFAULT_TIMELINE_VISIBLE_ROWS,
        );
        let raw_limit = (*limit_state.read(cx)).max(DEFAULT_TIMELINE_VISIBLE_ROWS);
        let total_rows = matched_indices.len();
        let min_for_selected = matched_indices
            .iter()
            .position(|&orig_idx| self.cached.rows_meta[orig_idx].is_selected)
            .map_or(0, |pos| pos + 1);
        let shown_rows = raw_limit.max(min_for_selected).min(total_rows);
        let remaining = total_rows.saturating_sub(shown_rows);

        let grid = if matched_indices.is_empty() {
            render_empty_state(
                self.has_unfiltered_sessions || has_query,
                has_query,
                search_entity,
                &palette,
                Rc::clone(&self.on_set_filter),
            )
        } else {
            render_gantt_grid(
                &self.cached,
                &matched_indices[..shown_rows],
                remaining,
                limit_state,
                &self.v_scroll,
                &self.h_scroll,
                self.focus_handle,
                &palette,
                self.on_open_session,
            )
        };

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .child(toolbar)
            .child(grid)
    }
}

#[allow(clippy::too_many_arguments)]
fn render_toolbar(
    filter_labels: &[SharedString; 3],
    active_filter: TimelineFilter,
    active_density: TimelineDensity,
    active_split: TimelineSplit,
    search_box: AnyElement,
    palette: &BeepPalette,
    on_set_filter: TimelineFilterCallback,
    on_set_density: TimelineDensityCallback,
    on_set_split: TimelineSplitCallback,
    on_jump_now: TimelineNowCallback,
) -> AnyElement {
    let palette = *palette;

    let mut filter_group = render_segment_container(&palette);
    for (idx, mode) in TimelineFilter::ALL.into_iter().enumerate() {
        let cb = Rc::clone(&on_set_filter);
        let id = ElementId::Name(SharedString::from(mode.element_id()));
        filter_group = filter_group.child(render_segment_button(
            id,
            filter_labels[idx].clone(),
            active_filter == mode,
            &palette,
            Rc::new(move |window, cx| cb(mode, window, cx)),
        ));
    }

    let left_controls = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0()
        .child(filter_group)
        .child(search_box);

    let highlighted_zoom = active_density.active_density_preset();
    let mut zoom_group = render_segment_container(&palette);
    for mode in TimelineDensity::ALL {
        let cb = Rc::clone(&on_set_density);
        let id = ElementId::Name(SharedString::from(mode.element_id()));
        zoom_group = zoom_group.child(render_segment_button(
            id,
            SharedString::from(mode.label()),
            highlighted_zoom == mode,
            &palette,
            Rc::new(move |window, cx| cb(mode, window, cx)),
        ));
    }

    let mut split_group = render_segment_container(&palette);
    for mode in [TimelineSplit::SplitBottom, TimelineSplit::SplitRight] {
        let cb = Rc::clone(&on_set_split);
        let id = ElementId::Name(SharedString::from(mode.element_id()));
        let is_on = active_split == mode;
        split_group = split_group.child(render_segment_button(
            id,
            SharedString::from(mode.label()),
            is_on,
            &palette,
            Rc::new(move |window, cx| {
                let next = if is_on { TimelineSplit::None } else { mode };
                cb(next, window, cx);
            }),
        ));
    }

    let now_btn = div()
        .id("timeline-now-btn")
        .h(px(CTL_HEIGHT_PX))
        .px(px(10.0))
        .rounded(px(RADIUS_XS))
        .bg(palette.bg_hover)
        .cursor_pointer()
        .hover(move |s| s.bg(palette.bg_selected))
        .flex()
        .items_center()
        .justify_center()
        .font_family(sans_font())
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(12.0))
        .text_color(palette.fg)
        .on_click(move |_, window, cx| on_jump_now(window, cx))
        .child("Now");

    let right_controls = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0()
        .child(zoom_group)
        .child(split_group)
        .child(now_btn);

    div()
        .id("timeline-toolbar")
        .overflow_x_scroll()
        .h(px(TIMELINE_TOOLBAR_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(10.0))
        .bg(palette.sheet)
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(left_controls)
        .child(right_controls)
        .into_any_element()
}

fn render_segment_container(palette: &BeepPalette) -> gpui_kit::Div {
    div()
        .h(px(CTL_HEIGHT_PX))
        .rounded(px(RADIUS_XS))
        .bg(palette.bg_hover)
        .overflow_hidden()
        .flex()
        .items_center()
        .flex_shrink_0()
}

type SegmentClick = Rc<dyn Fn(&mut Window, &mut App)>;

fn render_segment_button(
    id: ElementId,
    label: SharedString,
    active: bool,
    palette: &BeepPalette,
    on_click: SegmentClick,
) -> AnyElement {
    let palette = *palette;
    let active_bg = palette.bg_selected;
    let active_ring = palette.fg.opacity(0.24);
    let transparent = palette.sheet.opacity(0.0);

    div()
        .id(id)
        .h(px(CTL_HEIGHT_PX))
        .px(px(8.0))
        .rounded(px(RADIUS_XS))
        .bg(if active { active_bg } else { transparent })
        .border_1()
        .border_color(if active { active_ring } else { transparent })
        .cursor_pointer()
        .hover(move |s| {
            if active {
                s
            } else {
                s.bg(palette.bg_selected).text_color(palette.fg)
            }
        })
        .flex()
        .items_center()
        .justify_center()
        .font_family(chrome_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(11.0))
        .text_color(if active { palette.fg } else { palette.muted })
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(label)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_gantt_grid(
    cached: &CachedTimelineModel,
    visible_row_indices: &[usize],
    remaining: usize,
    limit_state: gpui_kit::Entity<usize>,
    v_scroll: &ScrollHandle,
    h_scroll: &ScrollHandle,
    focus_handle: Option<FocusHandle>,
    palette: &BeepPalette,
    on_open_session: TimelineSelectTurnCallback,
) -> AnyElement {
    let palette = *palette;
    let layout = &cached.layout;
    let any_open = cached.any_open;
    let shown_rows = visible_row_indices.len();

    let corner_header = div()
        .h(px(TIMELINE_AXIS_HEADER_HEIGHT_PX))
        .w(px(TIMELINE_LEFT_COL_WIDTH_PX))
        .border_r_1()
        .flex_shrink_0()
        .px(px(10.0))
        .bg(palette.sheet)
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .justify_between()
        .font_family(chrome_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(10.0))
        .text_color(palette.dim)
        .child(label("Session"))
        .child(label("State"));

    let mut left_col = div()
        .w(px(TIMELINE_LEFT_COL_WIDTH_PX))
        .flex_shrink_0()
        .bg(palette.sheet)
        .border_r_1()
        .border_color(palette.border)
        .flex()
        .flex_col();

    for &idx in visible_row_indices {
        left_col = left_col.child(render_left_session_cell(
            &layout.rows[idx],
            &cached.rows_meta[idx],
            any_open,
            focus_handle.clone(),
            &palette,
            Rc::clone(&on_open_session),
        ));
    }

    // Give the ruler its own viewport so it stays visible during vertical
    // scrolling. Both horizontal viewports clamp the same offset to the canvas.
    let ruler_scroll = ScrollHandle::new();
    ruler_scroll.set_offset(h_scroll.offset());
    let header = div()
        .flex()
        .w_full()
        .flex_shrink_0()
        .child(corner_header)
        .child(
            div()
                .id("timeline-ruler-viewport")
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .track_scroll(&ruler_scroll)
                .child(render_time_axis_header(
                    layout,
                    &cached.tick_labels,
                    &palette,
                )),
        );

    let mut canvas = div()
        .w(px(layout.canvas_width_px))
        .min_w_full()
        .min_h_full()
        .bg(palette.sheet)
        .relative()
        .flex()
        .flex_col();

    let gap_wash = palette.dark_tint(0.03, palette.hover.opacity(0.45));
    let gap_edge = palette.border.opacity(0.75);
    for gap in &layout.quiet_gaps {
        canvas = canvas.child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(gap.x_px))
                .w(px(gap.width_px))
                .bg(gap_wash)
                .border_l_1()
                .border_r_1()
                .border_color(gap_edge),
        );
    }

    let gridline_color = palette.border.opacity(0.55);
    for tick in &layout.ticks {
        canvas = canvas.child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(tick.x_px))
                .w(px(1.0))
                .bg(gridline_color),
        );
    }

    for &idx in visible_row_indices {
        canvas = canvas.child(render_swimlane_track(
            &layout.rows[idx],
            &cached.rows_meta[idx],
            any_open,
            focus_handle.clone(),
            &palette,
            Rc::clone(&on_open_session),
        ));
    }

    if let Some(now_x) = layout.now_x_px {
        let playhead_color = palette.primary_text().opacity(0.36);
        canvas = canvas.child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(now_x))
                .w(px(1.0))
                .bg(playhead_color),
        );
    }

    let right_scroll = div()
        .id("timeline-gantt-h-scroll")
        .flex_1()
        .min_w_0()
        .overflow_x_scroll()
        .track_scroll(h_scroll)
        .horizontal_scrollbar(h_scroll)
        .child(canvas);

    let grid_row = div()
        .w_full()
        .flex_1()
        .flex()
        .flex_row()
        .items_stretch()
        .child(left_col)
        .child(right_scroll);

    let mut v_content = div()
        .w_full()
        .min_h_full()
        .flex()
        .flex_col()
        .child(grid_row);

    if remaining > 0 {
        let more_label = format!(
            "Show {} more sessions ({remaining} remaining)",
            DEFAULT_TIMELINE_VISIBLE_ROWS
        );
        let next_limit = shown_rows.saturating_add(DEFAULT_TIMELINE_VISIBLE_ROWS);
        v_content = v_content.child(
            div()
                .id("timeline-show-more-sessions")
                .w_full()
                .h(px(TIMELINE_ROW_HEIGHT_PX))
                .flex_shrink_0()
                .px(px(12.0))
                .bg(palette.sheet)
                .border_t_1()
                .border_b_1()
                .border_color(palette.border)
                .cursor_pointer()
                .hover(move |s| s.bg(palette.hover.opacity(0.65)).text_color(palette.fg))
                .flex()
                .items_center()
                .font_family(chrome_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.0))
                .text_color(palette.muted)
                .on_click(move |_, _, cx| {
                    limit_state.update(cx, |cur, cx| {
                        *cur = next_limit;
                        cx.notify();
                    });
                })
                .child(SharedString::from(more_label)),
        );
    }

    let body = div()
        .id("timeline-gantt-v-scroll")
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .track_scroll(v_scroll)
        .vertical_scrollbar(v_scroll)
        .child(v_content);

    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(header)
        .child(body)
        .into_any_element()
}

fn render_time_axis_header(
    layout: &TimelineLayout,
    tick_labels: &[SharedString],
    palette: &BeepPalette,
) -> AnyElement {
    let palette = *palette;
    let notch_color = palette.dark_tint(0.08, palette.border);

    let mut ruler = div()
        .h(px(TIMELINE_AXIS_HEADER_HEIGHT_PX))
        .flex_shrink_0()
        .w(px(layout.canvas_width_px))
        .min_w_full()
        .bg(palette.sheet)
        .border_b_1()
        .border_color(palette.border)
        .relative();

    let gap_wash = palette.dark_tint(0.04, palette.hover.opacity(0.55));
    let gap_edge = palette.border.opacity(0.8);
    for gap in &layout.quiet_gaps {
        ruler = ruler.child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(gap.x_px))
                .w(px(gap.width_px))
                .bg(gap_wash)
                .border_l_1()
                .border_r_1()
                .border_color(gap_edge)
                .flex()
                .items_center()
                .justify_center()
                .font_family(chrome_font())
                .text_size(px(9.5))
                .line_height(px(12.0))
                .text_color(palette.dim)
                .child(gap.label.clone()),
        );
    }

    for (idx, tick) in layout.ticks.iter().enumerate() {
        let collides_with_now = layout
            .now_x_px
            .is_some_and(|nx| (tick.x_px - nx).abs() < 28.0);

        ruler = ruler.child(
            div()
                .absolute()
                .bottom_0()
                .left(px(tick.x_px))
                .w(px(1.0))
                .h(px(3.0))
                .bg(notch_color),
        );

        if !collides_with_now {
            let label = &tick_labels[idx];
            let half_w = (label.chars().count() as f32 * 3.1).max(15.5);
            let label_left = (tick.x_px - half_w)
                .clamp(4.0, (layout.canvas_width_px - half_w * 2.0 - 6.0).max(4.0));
            ruler = ruler.child(
                div()
                    .absolute()
                    .bottom(px(6.0))
                    .left(px(label_left))
                    .font_family(chrome_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(10.0))
                    .line_height(px(13.0))
                    .text_color(palette.dim)
                    .child(label.clone()),
            );
        }
    }

    if let Some(now_x) = layout.now_x_px {
        let pill_bg = palette.primary_text();
        let pill_fg = palette.sheet;
        let pill_left = (now_x - 14.5).clamp(4.0, layout.canvas_width_px - 34.0);

        ruler = ruler.child(
            div()
                .id("timeline-now-pill")
                .absolute()
                .bottom(px(4.0))
                .left(px(pill_left))
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(RADIUS_SM))
                .bg(pill_bg)
                .flex()
                .items_center()
                .justify_center()
                .font_family(chrome_font())
                .font_weight(FontWeight::BOLD)
                .text_size(px(10.0))
                .line_height(px(13.0))
                .text_color(pill_fg)
                .child("Now"),
        );
    }

    ruler.into_any_element()
}

fn render_left_session_cell(
    row: &TimelineSwimlaneRow,
    row_meta: &CachedTimelineRowMeta,
    any_open: bool,
    focus_handle: Option<FocusHandle>,
    palette: &BeepPalette,
    on_open_session: TimelineSelectTurnCallback,
) -> AnyElement {
    let palette = *palette;
    let accent_color = swatch_color(row.project_color_index);
    let is_selected = row_meta.is_selected;
    let faint = any_open && !is_selected;

    let latest_turn = row_meta.latest_turn_action.clone();
    let machine_id = row.machine_id.clone();
    let session_id = row.session_id.clone();

    let stripe_color = if row.state == TimelineRowState::Idle {
        accent_color.opacity(0.32)
    } else if is_selected {
        accent_color.opacity(0.95)
    } else {
        accent_color.opacity(0.75)
    };

    let title_row = div()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(5.0))
        .child(
            div()
                .flex_shrink_0()
                .opacity(if faint { 0.72 } else { 1.0 })
                .child(icons::render_harness_icon_sized(
                    &row_meta.agent,
                    12.5,
                    &palette,
                )),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .font_family(sans_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(12.5))
                .line_height(px(16.0))
                .text_color(if faint {
                    palette.fg.opacity(0.72)
                } else {
                    palette.fg
                })
                .child(row_meta.title.clone()),
        );

    let info = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(2.0))
        .child(title_row)
        .child(
            div()
                .truncate()
                .font_family(chrome_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(10.5))
                .line_height(px(13.0))
                .text_color(palette.dim)
                .child(row_meta.subtitle.clone()),
        );

    let selected_bg = palette.bg_hover;
    let mut cell = div()
        .id(row_meta.left_cell_id.clone())
        .relative()
        .w_full()
        .flex_shrink_0()
        .h(px(TIMELINE_ROW_HEIGHT_PX))
        .px(px(10.0))
        .bg(if is_selected {
            selected_bg
        } else {
            palette.sheet
        })
        .border_b_1()
        .border_color(palette.border.opacity(0.55))
        .cursor_pointer()
        .hover(move |s| {
            if is_selected {
                s
            } else {
                s.bg(palette.fg.opacity(0.04))
            }
        })
        .flex()
        .items_center()
        .gap(px(8.0))
        .on_click(move |_, window, cx| {
            if let Some(ref focus) = focus_handle {
                focus.focus(window, cx);
            }
            let (turn_key, anchor_ms) = match &latest_turn {
                Some((k, a)) => (Some(k.clone()), *a),
                None => (None, None),
            };
            on_open_session(
                machine_id.clone(),
                session_id.clone(),
                turn_key,
                anchor_ms,
                window,
                cx,
            );
        })
        .child(
            div()
                .w(px(3.0))
                .h(px(22.0))
                .rounded(px(2.0))
                .flex_shrink_0()
                .bg(stripe_color),
        )
        .child(info);

    if let Some(badge) = render_row_state_pill(row.state, &palette) {
        cell = cell.child(badge);
    }

    if is_selected {
        cell = cell.child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(2.0))
                .bg(palette.accent),
        );
    }

    cell.into_any_element()
}

fn render_row_state_pill(state: TimelineRowState, palette: &BeepPalette) -> Option<AnyElement> {
    if state == TimelineRowState::Idle {
        return None;
    }
    let (badge_fg, bg_alpha) = match state {
        TimelineRowState::NeedsYou => (palette.accent, 0.16),
        TimelineRowState::Working => (palette.ok, 0.15),
        TimelineRowState::Failed => (palette.err, 0.16),
        TimelineRowState::Idle => (palette.dim, 0.06),
    };

    Some(
        div()
            .flex_shrink_0()
            .px(px(5.0))
            .py(px(1.0))
            .rounded(px(RADIUS_SM))
            .bg(badge_fg.opacity(bg_alpha))
            .font_family(chrome_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(10.0))
            .line_height(px(13.0))
            .text_color(badge_fg)
            .child(state.label())
            .into_any_element(),
    )
}

fn render_swimlane_track(
    row: &TimelineSwimlaneRow,
    row_meta: &CachedTimelineRowMeta,
    any_open: bool,
    focus_handle: Option<FocusHandle>,
    palette: &BeepPalette,
    on_open_session: TimelineSelectTurnCallback,
) -> AnyElement {
    let palette = *palette;
    let swatch = swatch_color(row.project_color_index);
    let agent_color = {
        let hc = icons::harness_color(&row_meta.agent, &palette);
        if hc == palette.muted { swatch } else { hc }
    };
    let is_selected = row_meta.is_selected;
    let faint = any_open && !is_selected;

    let row_machine = row.machine_id.clone();
    let row_session = row.session_id.clone();
    let row_latest = row_meta.latest_turn_action.clone();
    let row_focus = focus_handle.clone();
    let on_row_click = Rc::clone(&on_open_session);

    let mut track = div()
        .id(row_meta.track_id.clone())
        .w_full()
        .h(px(TIMELINE_ROW_HEIGHT_PX))
        .flex_shrink_0()
        .border_b_1()
        .border_color(palette.border.opacity(0.55))
        .relative()
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            if let Some(ref focus) = row_focus {
                focus.focus(window, cx);
            }
            let (turn_key, anchor_ms) = match &row_latest {
                Some((k, a)) => (Some(k.clone()), *a),
                None => (None, None),
            };
            on_row_click(
                row_machine.clone(),
                row_session.clone(),
                turn_key,
                anchor_ms,
                window,
                cx,
            );
        });

    if is_selected {
        track = track.bg(palette.fg.opacity(0.03));
    }

    if let Some((base_left, base_width)) = row.baseline
        && base_width > 1.0
    {
        track = track.child(
            div()
                .absolute()
                .top(px(TIMELINE_ROW_HEIGHT_PX * 0.5))
                .left(px(base_left))
                .w(px(base_width))
                .h(px(1.0))
                .bg(swatch.opacity(if faint { 0.18 } else { 0.34 })),
        );
    }

    for (bar_idx, bar) in row.bars.iter().enumerate() {
        track = track.child(render_turn_pill(
            row,
            &row_meta.agent,
            bar,
            &row_meta.bars_meta[bar_idx],
            agent_color,
            faint,
            focus_handle.clone(),
            &palette,
            Rc::clone(&on_open_session),
        ));
    }

    track.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_turn_pill(
    row: &TimelineSwimlaneRow,
    agent: &str,
    bar: &PlacedTimelineTurn,
    bar_meta: &CachedTimelineBarMeta,
    agent_color: Hsla,
    faint: bool,
    focus_handle: Option<FocusHandle>,
    palette: &BeepPalette,
    on_open_session: TimelineSelectTurnCallback,
) -> AnyElement {
    let palette = *palette;
    let bar_color = if bar.turn.failed {
        palette.err
    } else if bar.turn.needs_you {
        palette.hot
    } else {
        agent_color
    };

    let machine_id = row.machine_id.clone();
    let session_id = row.session_id.clone();
    let turn_key = bar.turn.key.clone();
    let anchor_ms = bar_meta.anchor_ms;
    let tooltip_text = bar_meta.tooltip.clone();

    let fill_alpha = if faint && !bar.selected { 0.13 } else { 0.19 };
    let border_alpha = if faint && !bar.selected { 0.45 } else { 0.72 };

    let bar_top = (TIMELINE_ROW_HEIGHT_PX - TURN_BAR_HEIGHT_PX) * 0.5;
    let mut bar_el = div()
        .id(bar_meta.pill_id.clone())
        .absolute()
        .top(px(bar_top))
        .left(px(bar.left_px))
        .w(px(bar.width_px))
        .h(px(TURN_BAR_HEIGHT_PX))
        .pl(px(8.0))
        .pr(px(7.0))
        .rounded(px(TURN_BAR_RADIUS_PX))
        .bg(bar_color.opacity(fill_alpha))
        .border_1()
        .border_color(bar_color.opacity(border_alpha))
        .hover(move |s| {
            s.bg(bar_color.opacity(0.28))
                .border_color(bar_color.opacity(0.95))
        })
        .tooltip(move |window, cx| Tooltip::new(tooltip_text.clone()).build(window, cx))
        .cursor_pointer()
        .overflow_hidden()
        .flex()
        .items_center()
        .gap(px(6.0))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            if let Some(ref focus) = focus_handle {
                focus.focus(window, cx);
            }
            on_open_session(
                machine_id.clone(),
                session_id.clone(),
                Some(turn_key.clone()),
                anchor_ms,
                window,
                cx,
            );
        });

    if bar.width_px >= TURN_TICK_MIN_WIDTH_PX {
        for &pct in &bar.turn.tool_tick_pcts {
            let tick_x =
                (bar.width_px * (f32::from(pct) / 100.0)).clamp(3.0, (bar.width_px - 4.0).max(3.0));
            bar_el = bar_el.child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(tick_x))
                    .w(px(1.0))
                    .h(px(5.0))
                    .bg(bar_color.opacity(0.68)),
            );
        }
    }

    if bar.turn.needs_you {
        bar_el = bar_el.child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(2.5))
                .bg(palette.accent),
        );
    }

    if bar.clamped_before_window {
        bar_el = bar_el.child(icons::render_glyph(
            UiGlyph::ChevronLeft,
            9.5,
            bar_color.opacity(0.92),
        ));
    }

    if bar.width_px >= 56.0 {
        bar_el = bar_el.child(
            div()
                .flex_shrink_0()
                .opacity(if faint && !bar.selected { 0.78 } else { 1.0 })
                .child(icons::render_harness_icon_sized(agent, 12.0, &palette)),
        );
    }

    if bar.turn.running {
        bar_el = bar_el.child(
            div()
                .size(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(palette.ok),
        );
    } else if bar.width_px < 56.0 {
        bar_el = bar_el.child(
            div()
                .size(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(bar_color),
        );
    }

    let prompt_fg = palette.fg;
    bar_el = bar_el.child(
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .font_family(sans_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(11.5))
            .line_height(px(14.0))
            .text_color(if faint && !bar.selected {
                prompt_fg.opacity(0.72)
            } else {
                prompt_fg
            })
            .child(bar_meta.snippet.clone()),
    );

    if bar.width_px
        >= TURN_DETAIL_MIN_WIDTH_PX.max(76.0 + bar_meta.meta_label.chars().count() as f32 * 6.0)
        && !bar_meta.meta_label.is_empty()
    {
        bar_el = bar_el.child(
            div()
                .flex_shrink_0()
                .font_family(chrome_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(10.0))
                .line_height(px(13.0))
                .text_color(palette.muted)
                .child(bar_meta.meta_label.clone()),
        );
    }

    if bar.selected {
        return div()
            .absolute()
            .top(px(bar_top - 2.0))
            .left(px(bar.left_px - 2.0))
            .w(px(bar.width_px + 4.0))
            .h(px(TURN_BAR_HEIGHT_PX + 4.0))
            .rounded(px(TURN_BAR_RADIUS_PX + 2.0))
            .border_1()
            .border_color(palette.primary_text())
            .child(bar_el.top(px(1.0)).left(px(1.0)))
            .into_any_element();
    }

    bar_el.into_any_element()
}

fn render_empty_state(
    has_unfiltered_sessions: bool,
    has_search_query: bool,
    search_entity: Entity<TimelineSearchBoxState>,
    palette: &BeepPalette,
    on_set_filter: TimelineFilterCallback,
) -> AnyElement {
    let palette = *palette;
    let (title, body) = if has_search_query {
        (
            "No matching sessions",
            "Clear your filter query or switch back to All to see every session.",
        )
    } else if has_unfiltered_sessions {
        (
            "No matching sessions",
            "Switch back to All to see every session.",
        )
    } else {
        ("Nothing yet", "Prompts you send to your agents show here.")
    };

    let mut box_el = div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .p(px(24.0))
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(14.0))
                .text_color(palette.fg)
                .child(title),
        )
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.5))
                .text_color(palette.muted)
                .child(body),
        );

    if has_search_query || has_unfiltered_sessions {
        box_el = box_el.child(
            div()
                .id("timeline-empty-reset-all")
                .mt(px(4.0))
                .h(px(CTL_HEIGHT_PX))
                .px(px(10.0))
                .rounded(px(RADIUS_XS))
                .bg(palette.bg_hover)
                .cursor_pointer()
                .hover(move |s| s.bg(palette.bg_selected))
                .flex()
                .items_center()
                .font_family(sans_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(12.0))
                .text_color(palette.fg)
                .on_click(move |_, window, cx| {
                    if has_search_query {
                        let input = search_entity.read(cx).input.clone();
                        input.update(cx, |s, cx| s.clean(window, cx));
                        window.refresh();
                    }
                    on_set_filter(TimelineFilter::All, window, cx);
                })
                .child(if has_search_query {
                    "Clear filter"
                } else {
                    "Show All"
                }),
        );
    }

    box_el.into_any_element()
}

fn render_keyboard_hints_footer(layout: &TimelineLayout, palette: &BeepPalette) -> AnyElement {
    let palette = *palette;

    let hints = div().flex().items_center().gap(px(14.0)).children(
        [("↑↓", "sessions"), ("←→", "turns"), ("↵", "open")].map(|(key, action)| {
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .px(px(4.0))
                        .rounded(px(RADIUS_SM))
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.elevated)
                        .font_family(chrome_font())
                        .text_size(px(10.5))
                        .text_color(palette.muted)
                        .line_height(px(15.0))
                        .child(key),
                )
                .child(action)
        }),
    );

    let window_summary = format!(
        "{} to {} · {} {}",
        format_clock_hh_mm(layout.window_start_ms),
        format_clock_hh_mm(layout.window_end_ms),
        layout.rows.len(),
        if layout.rows.len() == 1 {
            "session"
        } else {
            "sessions"
        }
    );

    div()
        .id("timeline-keyboard-hints")
        .h(px(TIMELINE_FOOTER_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(10.0))
        .bg(palette.sheet)
        .border_t_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .justify_between()
        .font_family(chrome_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(11.0))
        .text_color(palette.dim)
        .child(hints)
        .child(div().text_color(palette.dim).child(window_summary))
        .into_any_element()
}

fn resolve_session_project_color(row: &SessionRow, projects: &[ProjectSummary]) -> u8 {
    if let Some(ref pid) = row.project_id
        && let Some(proj) = projects.iter().find(|p| &p.id == pid)
    {
        return proj.color_index;
    }
    if let Some(ref pname) = row.project_name
        && let Some(proj) = projects
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(pname.trim()))
    {
        return proj.color_index;
    }
    if let Some(label) = fallback_project_label(row) {
        return deterministic_color_index(&label);
    }
    deterministic_color_index(&row.machine_name)
}

fn fallback_project_label(row: &SessionRow) -> Option<String> {
    if let Some(name) = row
        .project_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(short_project_name(name).to_owned());
    }
    row.cwd
        .as_deref()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn short_project_name(raw: &str) -> &str {
    raw.rsplit_once('/')
        .map(|(_, tail)| tail)
        .filter(|tail| !tail.is_empty())
        .unwrap_or(raw)
}

fn session_project_subtitle_label(row: &SessionRow) -> Option<String> {
    if let Some(name) = row
        .project_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(name.to_owned());
    }
    fallback_project_label(row)
}

fn format_session_row_subtitle(row: &SessionRow) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(3);
    if let Some(project) = session_project_subtitle_label(row) {
        parts.push(project);
    }
    let agent = row.agent.trim();
    if !agent.is_empty() {
        parts.push(agent.to_owned());
    }
    let machine = row.machine_name.trim();
    if !machine.is_empty() {
        parts.push(machine.to_owned());
    }
    parts.join(" · ")
}

fn clean_prompt_snippet(primary: &str, fallback: &str) -> String {
    let first_line = primary
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("```") && !line.starts_with('<'))
        .unwrap_or_else(|| fallback.trim());

    let stripped = first_line
        .trim_start_matches('#')
        .trim_start_matches('-')
        .trim_start_matches('*')
        .trim();

    if stripped.is_empty() {
        if fallback.trim().is_empty() {
            "Prompt".to_owned()
        } else {
            fallback.trim().to_owned()
        }
    } else {
        stripped.to_owned()
    }
}

fn build_tool_tick_pcts(tool_count: usize) -> Vec<u8> {
    let shown = tool_count.min(10);
    if shown == 0 {
        return Vec::new();
    }
    (0..shown)
        .map(|i| {
            let pct = 12 + ((i + 1) * 76) / (shown + 1);
            (pct.clamp(8, 92)) as u8
        })
        .collect()
}

fn parse_hh_mm_minutes(label: &str) -> Option<i64> {
    let (h_str, m_str) = label.trim().split_once(':')?;
    let h: i64 = h_str.trim().parse().ok()?;
    let m: i64 = m_str
        .trim()
        .get(0..2)
        .unwrap_or(m_str.trim())
        .parse()
        .ok()?;
    if (0..24).contains(&h) && (0..60).contains(&m) {
        Some(h * 60 + m)
    } else {
        None
    }
}

fn find_active_indices(layout: &TimelineLayout, selected_turn_key: Option<&str>) -> (usize, usize) {
    if let Some(key) = selected_turn_key {
        for (r_idx, row) in layout.rows.iter().enumerate() {
            if let Some(b_idx) = row.bars.iter().position(|b| b.turn.key == key) {
                return (r_idx, b_idx);
            }
        }
    }
    for (r_idx, row) in layout.rows.iter().enumerate() {
        if let Some(b_idx) = row.bars.iter().position(|b| b.selected) {
            return (r_idx, b_idx);
        }
    }
    if let Some((r_idx, row)) = layout.rows.iter().enumerate().find(|(_, r)| r.is_open) {
        return (r_idx, row.bars.len().saturating_sub(1));
    }
    let last_bar = layout
        .rows
        .first()
        .map(|r| r.bars.len().saturating_sub(1))
        .unwrap_or(0);
    (0, last_bar)
}

fn scroll_row_into_view(v_scroll: &ScrollHandle, row_idx: usize) {
    let viewport_h = f32::from(v_scroll.bounds().size.height);
    if viewport_h <= 1.0 {
        return;
    }
    let cur_top = (-f32::from(v_scroll.offset().y)).max(0.0);
    let row_top = row_idx as f32 * TIMELINE_ROW_HEIGHT_PX;
    let row_bottom = row_top + TIMELINE_ROW_HEIGHT_PX;

    if row_top < cur_top {
        v_scroll.set_offset(point(px(0.0), px(-row_top)));
    } else if row_bottom > cur_top + viewport_h {
        let next_top = (row_bottom - viewport_h).max(0.0);
        v_scroll.set_offset(point(px(0.0), px(-next_top)));
    }
}

fn scroll_bar_into_view(h_scroll: &ScrollHandle, bar: &PlacedTimelineTurn) {
    let viewport_w = f32::from(h_scroll.bounds().size.width);
    if viewport_w <= 1.0 {
        return;
    }
    let cur_left = (-f32::from(h_scroll.offset().x)).max(0.0);
    let pad = 24.0;
    if bar.left_px < cur_left + pad {
        let next_left = (bar.left_px - pad).max(0.0);
        h_scroll.set_offset(point(px(-next_left), px(0.0)));
    } else if bar.left_px + bar.width_px > cur_left + viewport_w - pad {
        let next_left = (bar.left_px + bar.width_px - viewport_w + pad).max(0.0);
        h_scroll.set_offset(point(px(-next_left), px(0.0)));
    }
}

fn current_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(12 * HOUR_MS)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use beep_controller::RowStatus;
    use beep_controller::state::{
        ChatEntry, ChatEntryKind, ProjectSummary, SessionDetail, SessionRow, ToolStep,
        TranscriptLoad,
    };

    use super::{
        DEFAULT_TIMELINE_VISIBLE_ROWS, HARD_MIN_TURN_PILL_WIDTH_PX, HOUR_MS,
        MIN_TURN_PILL_WIDTH_PX, MINUTE_MS, TimelineDensity, TimelineFilter, TimelineLayoutInput,
        TimelineRowState, TimelineTurn, build_timeline_layout, cached_timeline_layout,
        cached_timeline_model, compute_filter_counts, extract_turns_from_session_detail,
        filter_sessions, generate_time_axis_ticks, place_turns_on_axis, select_tick_step_minutes,
    };

    fn sample_session(
        id: &str,
        status: RowStatus,
        is_running: bool,
        updated_ms: i64,
    ) -> SessionRow {
        SessionRow {
            is_idle: false,
            manager: false,
            id: id.to_owned(),
            machine_id: "m-local".to_owned(),
            machine_name: "build-box".to_owned(),
            project_id: Some("p1".to_owned()),
            project_name: Some("acme/widget".to_owned()),
            parent_id: None,
            title: format!("Session {id}"),
            agent: "claude".to_owned(),
            model: Some("claude-sonnet-4-6".to_owned()),
            status,
            doing: Some("Running unit tests".to_owned()),
            updated_label: "1m ago".to_owned(),
            updated_ms,
            changed_files: 2,
            cwd: Some(PathBuf::from("/srv/project/widget")),
            branch: Some("main".to_owned()),
            last_message_preview: Some("Verified all assertions.".to_owned()),
            last_command: Some("cargo test".to_owned()),
            is_running,
        }
    }

    #[test]
    fn generates_ten_fifteen_and_thirty_minute_time_axis_ticks() {
        // 11:42:56 -> Normal window [09:58:56 .. 11:48:56] produces 10-minute ticks 10:00..11:40
        let now_ms = 11 * HOUR_MS + 42 * MINUTE_MS + 56_000;
        let win_end = now_ms + 6 * MINUTE_MS;
        let win_start = win_end - TimelineDensity::Normal.window_minutes() * MINUTE_MS;
        let (step_normal, ticks_normal) = generate_time_axis_ticks(
            win_start,
            win_end,
            TimelineDensity::Normal.canvas_width_px(),
            TimelineDensity::Normal,
        );
        assert_eq!(step_normal, 10);
        let labels: Vec<&str> = ticks_normal.iter().map(|t| t.label.as_str()).collect();
        assert_eq!(
            labels,
            vec![
                "10:00", "10:10", "10:20", "10:30", "10:40", "10:50", "11:00", "11:10", "11:20",
                "11:30", "11:40"
            ]
        );
        for pair in ticks_normal.windows(2) {
            assert!(pair[1].x_px > pair[0].x_px);
        }

        // 3-hour Normal window switches to 15-minute ticks
        assert_eq!(
            select_tick_step_minutes(TimelineDensity::Normal, 180 * MINUTE_MS),
            15
        );
        let (step_15, ticks_15) =
            generate_time_axis_ticks(10 * HOUR_MS, 13 * HOUR_MS, 1_200.0, TimelineDensity::Normal);
        assert_eq!(step_15, 15);
        assert_eq!(ticks_15.first().map(|t| t.label.as_str()), Some("10:00"));
        assert_eq!(ticks_15.get(1).map(|t| t.label.as_str()), Some("10:15"));

        // Default Tight window (210 minutes) produces 30-minute ticks
        let tight_start = win_end - TimelineDensity::Tight.window_minutes() * MINUTE_MS;
        let (step_tight, ticks_tight) = generate_time_axis_ticks(
            tight_start,
            win_end,
            TimelineDensity::Tight.canvas_width_px(),
            TimelineDensity::Tight,
        );
        assert_eq!(step_tight, 30);
        assert!(
            ticks_tight
                .iter()
                .all(|t| t.label.ends_with(":00") || t.label.ends_with(":30"))
        );

        // Default Wide window (80 minutes) produces 10-minute ticks
        assert_eq!(
            select_tick_step_minutes(TimelineDensity::Wide, 80 * MINUTE_MS),
            10
        );
    }

    #[test]
    fn places_turns_proportionally_and_clamps_px_bounds() {
        let win_start = 10 * HOUR_MS;
        let win_end = 11 * HOUR_MS + 40 * MINUTE_MS; // 100-minute window
        let canvas_w = 1_000.0;

        let turns = vec![
            TimelineTurn {
                key: "t1".to_owned(),
                prompt_preview: "Early span crossing left boundary".to_owned(),
                started_ms: 9 * HOUR_MS + 45 * MINUTE_MS,
                ended_ms: 10 * HOUR_MS + 20 * MINUTE_MS,
                tool_count: 3,
                duration_label: "35 min".to_owned(),
                running: false,
                failed: false,
                needs_you: false,
                tool_tick_pcts: vec![25, 50, 75],
            },
            TimelineTurn {
                key: "t2".to_owned(),
                prompt_preview: "Mid-window prompt".to_owned(),
                started_ms: 10 * HOUR_MS + 50 * MINUTE_MS, // exact 50% of window -> ~500px
                ended_ms: 11 * HOUR_MS + 10 * MINUTE_MS,   // 70% of window -> ~700px
                tool_count: 2,
                duration_label: "20 min".to_owned(),
                running: false,
                failed: false,
                needs_you: false,
                tool_tick_pcts: vec![35, 65],
            },
            TimelineTurn {
                key: "t3".to_owned(),
                prompt_preview: "Late span near right edge".to_owned(),
                started_ms: 11 * HOUR_MS + 35 * MINUTE_MS,
                ended_ms: 11 * HOUR_MS + 55 * MINUTE_MS,
                tool_count: 1,
                duration_label: "20 min".to_owned(),
                running: true,
                failed: false,
                needs_you: false,
                tool_tick_pcts: vec![50],
            },
        ];

        let placed = place_turns_on_axis(&turns, win_start, win_end, canvas_w, Some("t2"), false);
        assert_eq!(placed.len(), 3);

        // t1 clamps cleanly to left padding (>= 6px) and flags clamped_before_window
        assert!(placed[0].clamped_before_window);
        assert!(placed[0].left_px >= 6.0);
        assert!(!placed[0].selected);

        // t2 starts at 50% of 1000px = 500px, width 20% = 200px, and carries selection
        assert!((placed[1].left_px - 500.0).abs() < 1.0);
        assert!((placed[1].width_px - 200.0).abs() < 1.0);
        assert!(placed[1].selected);

        // t3 never overflows past canvas_w - 6px
        assert!(placed[2].width_px >= HARD_MIN_TURN_PILL_WIDTH_PX);
        assert!(placed[2].left_px + placed[2].width_px <= canvas_w - 6.0 + 0.01);

        // Pre-window historical session docks a single clamped turn at the left edge
        let older_only = vec![TimelineTurn {
            key: "old-1".to_owned(),
            prompt_preview: "Yesterday audit".to_owned(),
            started_ms: win_start - 10 * HOUR_MS,
            ended_ms: win_start - 9 * HOUR_MS,
            tool_count: 4,
            duration_label: "1 h".to_owned(),
            running: false,
            failed: false,
            needs_you: false,
            tool_tick_pcts: vec![20, 40, 60, 80],
        }];
        let docked = place_turns_on_axis(&older_only, win_start, win_end, canvas_w, None, true);
        assert_eq!(docked.len(), 1);
        assert!(docked[0].clamped_before_window);
        assert_eq!(docked[0].left_px, 6.0);
        assert_eq!(docked[0].width_px, MIN_TURN_PILL_WIDTH_PX);
        assert!(docked[0].selected);
    }

    #[test]
    fn computes_all_active_and_attention_filter_counts_and_ordering() {
        let now = 12 * HOUR_MS;
        let sessions = vec![
            sample_session("s-idle", RowStatus::Idle, false, now - 5 * MINUTE_MS),
            sample_session("s-work", RowStatus::Working, true, now - MINUTE_MS),
            sample_session("s-ask", RowStatus::NeedsYou, false, now - 8 * MINUTE_MS),
            sample_session("s-fail", RowStatus::Failed, false, now - 3 * MINUTE_MS),
            sample_session("s-unread-run", RowStatus::Unread, true, now - 2 * MINUTE_MS),
        ];

        let counts = compute_filter_counts(&sessions);
        assert_eq!(counts.total, 5);
        // Active = Working + NeedsYou + running Unread = 3
        assert_eq!(counts.active, 3);
        // Attention = NeedsYou + Failed = 2
        assert_eq!(counts.attention, 2);

        let all = filter_sessions(&sessions, TimelineFilter::All);
        assert_eq!(all.len(), 5);
        assert_eq!(all[0].id, "s-ask");
        assert_eq!(all[1].id, "s-work");
        assert_eq!(all[2].id, "s-unread-run");
        assert_eq!(all[3].id, "s-fail");
        assert_eq!(all[4].id, "s-idle");

        let active_only = filter_sessions(&sessions, TimelineFilter::Active);
        assert_eq!(active_only.len(), 3);
        assert!(
            active_only
                .iter()
                .all(|r| r.id != "s-fail" && r.id != "s-idle")
        );

        let attention_only = filter_sessions(&sessions, TimelineFilter::Attention);
        assert_eq!(attention_only.len(), 2);
        assert_eq!(attention_only[0].id, "s-ask");
        assert_eq!(attention_only[1].id, "s-fail");
    }

    #[test]
    fn extracts_real_turns_and_tool_counts_from_open_session_detail() {
        let now = 11 * HOUR_MS + 42 * MINUTE_MS;
        let row = sample_session("s-open", RowStatus::Working, true, now);

        let detail = SessionDetail {
            context_usage: None,
            tokens: 0,
            spent_micros: None,
            row: row.clone(),
            entries: vec![
                ChatEntry {
                    id: "e1".to_owned(),
                    kind: ChatEntryKind::User,
                    markdown: "Inspect the horizontal timeline axis layout.".to_owned(),
                    timestamp_label: Some("11:20".to_owned()),
                },
                ChatEntry {
                    id: "e2".to_owned(),
                    kind: ChatEntryKind::Assistant {
                        agent: "claude".to_owned(),
                        model: Some("claude-sonnet-4-6".to_owned()),
                        tools: vec![
                            ToolStep {
                                id: "t1".to_owned(),
                                label: "Read timeline_view.rs".to_owned(),
                                detail: None,
                                running: false,
                                failed: false,
                                started_at_secs: None,
                            },
                            ToolStep {
                                id: "t2".to_owned(),
                                label: "Read workspace.rs".to_owned(),
                                detail: None,
                                running: false,
                                failed: false,
                                started_at_secs: None,
                            },
                        ],
                    },
                    markdown: "Checked both modules.".to_owned(),
                    timestamp_label: Some("11:23".to_owned()),
                },
                ChatEntry {
                    id: "e3".to_owned(),
                    kind: ChatEntryKind::User,
                    markdown: "Wire SplitBottom and SplitRight session inspector.".to_owned(),
                    timestamp_label: Some("11:30".to_owned()),
                },
                ChatEntry {
                    id: "e4".to_owned(),
                    kind: ChatEntryKind::Assistant {
                        agent: "claude".to_owned(),
                        model: Some("claude-sonnet-4-6".to_owned()),
                        tools: vec![
                            ToolStep {
                                id: "t3".to_owned(),
                                label: "Edit timeline_view.rs".to_owned(),
                                detail: None,
                                running: false,
                                failed: false,
                                started_at_secs: None,
                            },
                            ToolStep {
                                id: "t4".to_owned(),
                                label: "Edit workspace.rs".to_owned(),
                                detail: None,
                                running: false,
                                failed: false,
                                started_at_secs: None,
                            },
                            ToolStep {
                                id: "t5".to_owned(),
                                label: "cargo test -p beep-gpui".to_owned(),
                                detail: None,
                                running: true,
                                failed: false,
                                started_at_secs: None,
                            },
                        ],
                    },
                    markdown: "Running tests now.".to_owned(),
                    timestamp_label: Some("11:41".to_owned()),
                },
            ],
            todos: Vec::new(),
            load: TranscriptLoad::Loaded,
            can_reply: true,
            pending_question: None,
            worktrees: Vec::new(),
            active_worktree: None,
            manual_worktree: false,
            queued_messages: Vec::new(),
        };

        let turns = extract_turns_from_session_detail(&detail, now);
        assert_eq!(turns.len(), 2);

        assert_eq!(
            turns[0].prompt_preview,
            "Inspect the horizontal timeline axis layout."
        );
        assert_eq!(turns[0].tool_count, 2);
        assert_eq!(turns[0].tool_tick_pcts.len(), 2);
        assert!(!turns[0].running);

        assert_eq!(
            turns[1].prompt_preview,
            "Wire SplitBottom and SplitRight session inspector."
        );
        assert_eq!(turns[1].tool_count, 3);
        assert_eq!(turns[1].tool_tick_pcts.len(), 3);
        assert!(turns[1].running);
        assert_eq!(turns[1].ended_ms, now);
        assert!(turns[0].ended_ms < turns[1].started_ms);
        assert!(turns[1].meta_label().starts_with("3 tools · "));

        let projects = vec![ProjectSummary {
            last_activity_ms: 0,
            primary_machine_name: None,
            synced: false,
            id: "p1".to_owned(),
            name: "acme/widget".to_owned(),
            local_path: None,
            group: None,
            active_count: 1,
            needs_you_count: 0,
            pinned: true,
            color_index: 4,
            machine_count: 1,
            display_name: None,
            url: None,
            harnesses: None,
        }];
        let layout = build_timeline_layout(TimelineLayoutInput {
            history: None,
            sessions: &[row],
            projects: &projects,
            open_session: Some(&detail),
            filter: TimelineFilter::All,
            density: TimelineDensity::Normal,
            selected_turn_key: None,
            window_anchor_ms: None,
            now_ms: now,
        });
        assert_eq!(layout.rows.len(), 1);
        assert_eq!(layout.rows[0].state, TimelineRowState::Working);
        assert_eq!(layout.rows[0].project_color_index, 4);
        assert_eq!(layout.rows[0].subtitle, "acme/widget · claude · build-box");
        assert_eq!(layout.rows[0].bars.len(), 2);
        assert!(layout.rows[0].baseline.is_some());
    }

    #[test]
    fn cached_timeline_model_matches_uncached_for_one_thousand_synthetic_sessions() {
        assert_eq!(DEFAULT_TIMELINE_VISIBLE_ROWS, 50);

        let now = 14 * HOUR_MS + 25 * MINUTE_MS;
        let projects = vec![
            ProjectSummary {
                last_activity_ms: 0,
                primary_machine_name: None,
                synced: false,
                id: "p1".to_owned(),
                name: "acme/widget".to_owned(),
                local_path: None,
                group: None,
                active_count: 10,
                needs_you_count: 3,
                pinned: true,
                color_index: 2,
                machine_count: 2,
                display_name: None,
                url: None,
                harnesses: None,
            },
            ProjectSummary {
                last_activity_ms: 0,
                primary_machine_name: None,
                synced: false,
                id: "p2".to_owned(),
                name: "infra/mesh".to_owned(),
                local_path: None,
                group: None,
                active_count: 4,
                needs_you_count: 1,
                pinned: false,
                color_index: 6,
                machine_count: 1,
                display_name: None,
                url: None,
                harnesses: None,
            },
        ];

        let mut sessions = Vec::with_capacity(1_000);
        for i in 0..1_000usize {
            let (status, is_running) = match i % 20 {
                0 => (RowStatus::NeedsYou, false),
                1 | 2 => (RowStatus::Working, true),
                3 => (RowStatus::Failed, false),
                4 => (RowStatus::Unread, true),
                _ => (RowStatus::Idle, false),
            };
            let mut s = sample_session(
                &format!("gantt-{i:04}"),
                status,
                is_running,
                now - (i as i64 * 45_000),
            );
            s.machine_id = if i % 3 == 0 {
                "m-local".to_owned()
            } else {
                "m-gpu".to_owned()
            };
            s.machine_name = if i % 3 == 0 {
                "build-box".to_owned()
            } else {
                "gpu-box".to_owned()
            };
            s.project_id = Some(if i % 2 == 0 { "p1" } else { "p2" }.to_owned());
            s.project_name = Some(
                if i % 2 == 0 {
                    "acme/widget"
                } else {
                    "infra/mesh"
                }
                .to_owned(),
            );
            sessions.push(s);
        }

        let open_detail = SessionDetail {
            context_usage: None,
            tokens: 0,
            spent_micros: None,
            row: sessions[1].clone(),
            entries: vec![
                ChatEntry {
                    id: "u1".to_owned(),
                    kind: ChatEntryKind::User,
                    markdown: "Profile 1000-row Gantt frame budget.".to_owned(),
                    timestamp_label: Some("14:10".to_owned()),
                },
                ChatEntry {
                    id: "a1".to_owned(),
                    kind: ChatEntryKind::Assistant {
                        agent: "claude".to_owned(),
                        model: Some("claude-sonnet-4-6".to_owned()),
                        tools: vec![ToolStep {
                            id: "tool-1".to_owned(),
                            label: "cargo test".to_owned(),
                            detail: None,
                            running: true,
                            failed: false,
                            started_at_secs: None,
                        }],
                    },
                    markdown: "Profiling timeline layout.".to_owned(),
                    timestamp_label: Some("14:22".to_owned()),
                },
            ],
            todos: Vec::new(),
            load: TranscriptLoad::Loaded,
            can_reply: true,
            pending_question: None,
            worktrees: Vec::new(),
            active_worktree: None,
            manual_worktree: false,
            queued_messages: Vec::new(),
        };

        for filter in TimelineFilter::ALL {
            for density in TimelineDensity::ALL {
                let expected = build_timeline_layout(TimelineLayoutInput {
                    history: None,
                    sessions: &sessions,
                    projects: &projects,
                    open_session: Some(&open_detail),
                    filter,
                    density,
                    selected_turn_key: None,
                    window_anchor_ms: None,
                    now_ms: now,
                });
                let actual = cached_timeline_layout(TimelineLayoutInput {
                    history: None,
                    sessions: &sessions,
                    projects: &projects,
                    open_session: Some(&open_detail),
                    filter,
                    density,
                    selected_turn_key: None,
                    window_anchor_ms: None,
                    now_ms: now,
                });
                assert_eq!(actual, expected);

                let model_a = cached_timeline_model(TimelineLayoutInput {
                    history: None,
                    sessions: &sessions,
                    projects: &projects,
                    open_session: Some(&open_detail),
                    filter,
                    density,
                    selected_turn_key: None,
                    window_anchor_ms: None,
                    now_ms: now,
                });
                let model_b = cached_timeline_model(TimelineLayoutInput {
                    history: None,
                    sessions: &sessions,
                    projects: &projects,
                    open_session: Some(&open_detail),
                    filter,
                    density,
                    selected_turn_key: None,
                    window_anchor_ms: None,
                    now_ms: now,
                });
                assert!(Arc::ptr_eq(&model_a, &model_b));
                assert_eq!(model_a.rows_meta.len(), expected.rows.len());
            }
        }

        let all_cached = cached_timeline_layout(TimelineLayoutInput {
            history: None,
            sessions: &sessions,
            projects: &projects,
            open_session: Some(&open_detail),
            filter: TimelineFilter::All,
            density: TimelineDensity::Normal,
            selected_turn_key: None,
            window_anchor_ms: None,
            now_ms: now,
        });
        assert_eq!(all_cached.rows.len(), 1_000);
        assert_eq!(all_cached.rows[0].state, TimelineRowState::NeedsYou);

        // Mutating session status invalidates cache and matches fresh uncached layout
        sessions[999].status = RowStatus::NeedsYou;
        sessions[999].updated_ms = now + MINUTE_MS;
        let expected_after = build_timeline_layout(TimelineLayoutInput {
            history: None,
            sessions: &sessions,
            projects: &projects,
            open_session: Some(&open_detail),
            filter: TimelineFilter::Attention,
            density: TimelineDensity::Normal,
            selected_turn_key: None,
            window_anchor_ms: None,
            now_ms: now,
        });
        let actual_after = cached_timeline_layout(TimelineLayoutInput {
            history: None,
            sessions: &sessions,
            projects: &projects,
            open_session: Some(&open_detail),
            filter: TimelineFilter::Attention,
            density: TimelineDensity::Normal,
            selected_turn_key: None,
            window_anchor_ms: None,
            now_ms: now,
        });
        assert_eq!(actual_after, expected_after);
        assert_eq!(actual_after.rows[0].session_id, "gantt-0999");
    }

    #[test]
    fn collapses_quiet_hours_into_compact_band_and_scales_tight_normal_wide() {
        let now = 15 * HOUR_MS;
        let t1_end = 10 * HOUR_MS + 15 * MINUTE_MS;
        let t2_end = 13 * HOUR_MS + 50 * MINUTE_MS;

        let sessions = vec![
            sample_session("s1", RowStatus::Idle, false, t1_end),
            sample_session("s2", RowStatus::Idle, false, t2_end),
        ];

        let layout_for = |density| {
            build_timeline_layout(TimelineLayoutInput {
                history: None,
                sessions: &sessions,
                projects: &[],
                open_session: None,
                filter: TimelineFilter::All,
                density,
                selected_turn_key: None,
                window_anchor_ms: None,
                now_ms: now,
            })
        };

        let tight = layout_for(TimelineDensity::Tight);
        let normal = layout_for(TimelineDensity::Normal);
        let wide = layout_for(TimelineDensity::Wide);

        assert_eq!(normal.quiet_gaps.len(), 1);
        assert_eq!(normal.quiet_gaps[0].width_px, super::QUIET_GAP_WIDTH_PX);
        assert!(
            normal.quiet_gaps[0].label.as_ref().ends_with(" h quiet"),
            "unexpected quiet gap label: {}",
            normal.quiet_gaps[0].label
        );

        // Tight <= Normal <= Wide canvas width for active clusters.
        assert!(tight.canvas_width_px <= normal.canvas_width_px);
        assert!(normal.canvas_width_px <= wide.canvas_width_px);
    }
}
