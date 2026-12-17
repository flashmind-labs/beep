//! Native GPUI Horizontal Session & Prompt Timeline (`MainScreen::Timeline`).
//!
//! Matches Beep's horizontal Gantt swimlane Timeline:
//! - `38px` top header bar with title, subtitle, inline `11px` mono usage items, and bare bell
//! - `34px` toolbar with `TimelineFilter` (`All` / `Active` / `Attention`), `TimelineDensity`
//!   (`Tight` / `Normal` / `Wide`), `TimelineSplit` (`Split bottom` / `Split right` / `None`),
//!   and compact `24px` `"Now"` action
//! - Sticky `236px` left session column (`SESSION` / `STATE`) paired with a horizontally and
//!   vertically scrollable Gantt time canvas (`10m` / `15m` / `30m` ticks, `"Now"` pill badge +
//!   vertical playhead hairline, inter-turn connectors, and flat translucent `20px` turn bars)
//! - `24px` `#0d0e10` bottom mono keyboard hints bar.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use beep_app::RowStatus;
use beep_app::state::{
    ChatEntryKind, ProjectSummary, SessionDetail, SessionRow, UsagePill, UsageSnapshot, UsageTone,
    deterministic_color_index,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, Context, ElementId, FocusHandle, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, RenderOnce, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, WindowControlArea, div, point, px, rgb,
};

use crate::icons::{self, UiGlyph};
use crate::theme::{BeepPalette, RADIUS_XS, mono_font, sans_font, swatch_color};

/// Fixed height of the Timeline top page header (`38px`).
pub const TIMELINE_HEADER_HEIGHT_PX: f32 = 38.0;

/// Fixed height of the Timeline filter/zoom/split toolbar (`34px`).
pub const TIMELINE_TOOLBAR_HEIGHT_PX: f32 = 34.0;

/// Fixed width of the left sticky session column (`236px`).
pub const TIMELINE_LEFT_COL_WIDTH_PX: f32 = 236.0;

/// Fixed height of the Gantt header row (`SESSION | STATE` + time axis ticks, `26px`).
pub const TIMELINE_AXIS_HEADER_HEIGHT_PX: f32 = 26.0;

/// Fixed height of each session swimlane row (`34px`).
pub const TIMELINE_ROW_HEIGHT_PX: f32 = 34.0;

/// Fixed height of the bottom keyboard hints bar (`24px`).
pub const TIMELINE_FOOTER_HEIGHT_PX: f32 = 24.0;

/// Preferred minimum width of an uncrowded turn pill (`112px`).
pub const MIN_TURN_PILL_WIDTH_PX: f32 = 112.0;

/// Hard floor width when turns sit back-to-back or near the canvas edge (`36px`).
pub const HARD_MIN_TURN_PILL_WIDTH_PX: f32 = 36.0;

/// Width threshold at which a turn bar renders its right-aligned `"{tools} tools · {dur}"` label.
pub const TURN_DETAIL_MIN_WIDTH_PX: f32 = 136.0;

/// Default initial and step count of visible session swimlane rows mounted in the Gantt grid (`50`).
pub const DEFAULT_TIMELINE_VISIBLE_ROWS: usize = 50;

/// Height of each horizontal turn bar inside a `34px` swimlane row (`20px`).
const TURN_BAR_HEIGHT_PX: f32 = 20.0;

/// Corner radius of each horizontal turn bar (`3.5px`).
const TURN_BAR_RADIUS_PX: f32 = 3.5;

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

/// Bright selection ring color (`#e3e4e6`) used on the active turn pill in dark mode.
const SELECTED_RING_DARK_HEX: u32 = 0xE3E4E6;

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
    anchor_ms: Option<i64>,
}

struct CachedTimelineRowMeta {
    left_cell_id: ElementId,
    track_id: ElementId,
    title: SharedString,
    subtitle: SharedString,
    is_selected: bool,
    latest_turn_action: Option<(String, Option<i64>)>,
    bars_meta: Vec<CachedTimelineBarMeta>,
}

struct CachedTimelineModel {
    layout: TimelineLayout,
    any_open: bool,
    selected_row_index: Option<usize>,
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
}

impl TimelineDensity {
    pub const ALL: [Self; 3] = [Self::Tight, Self::Normal, Self::Wide];

    /// Toolbar segment label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Tight => "Tight",
            Self::Normal => "Normal",
            Self::Wide => "Wide",
        }
    }

    /// Default visible time-window span in minutes.
    pub const fn window_minutes(self) -> i64 {
        match self {
            Self::Tight => 210,
            Self::Normal => 110,
            Self::Wide => 80,
        }
    }

    /// Horizontal pixel density per minute on the Gantt canvas.
    pub const fn px_per_min(self) -> f32 {
        match self {
            Self::Tight => 6.0,
            Self::Normal => 12.0,
            Self::Wide => 20.0,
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

/// Session counts rendered inside the `All`, `Active`, and `Attention` filter pills.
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

/// Complete horizontal Gantt layout computed from sessions, open transcript, and toolbar state.
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineLayout {
    pub window_start_ms: i64,
    pub window_end_ms: i64,
    pub canvas_width_px: f32,
    pub tick_step_minutes: i64,
    pub ticks: Vec<TimeAxisTick>,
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
    pub sessions: &'a [SessionRow],
    pub projects: &'a [ProjectSummary],
    pub open_session: Option<&'a SessionDetail>,
    pub usage: &'a UsageSnapshot,
    pub attention_count: usize,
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

/// Picks a `10`, `15`, or `30` minute tick step from [`TimelineDensity`] and the active time window span.
pub fn select_tick_step_minutes(density: TimelineDensity, window_span_ms: i64) -> i64 {
    let span_min = (window_span_ms / MINUTE_MS).max(10);
    match density {
        TimelineDensity::Wide => {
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
        TimelineDensity::Tight => {
            if span_min <= 135 {
                15
            } else {
                30
            }
        }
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
            label: format_clock_hh_mm(ts),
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

/// Derives realistic chronological [`TimelineTurn`] spans for a [`SessionRow`] when its full
/// transcript is not currently loaded in `open_session`.
pub fn derive_turns_for_session_row(row: &SessionRow, now_ms: i64) -> Vec<TimelineTurn> {
    let state = classify_session_state(row);
    let base_updated = if row.updated_ms > 0 {
        row.updated_ms
    } else {
        now_ms
    };
    let latest_end_ms = if state == TimelineRowState::Working {
        now_ms.max(base_updated)
    } else {
        base_updated
    };

    let seed = stable_hash(&row.machine_id) ^ stable_hash(&row.id).rotate_left(13);
    let latest_dur_ms = ((2 + (seed % 7) as i64) * MINUTE_MS) + ((seed % 45) as i64 * 1_000);
    let latest_tools = (1 + row.changed_files.min(6) + ((seed >> 4) % 5) as usize)
        .max(usize::from(row.last_command.is_some()) * 2);

    let title_clean = clean_prompt_snippet(&row.title, "Session prompt");
    let doing_clean = row
        .doing
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| clean_prompt_snippet(s, &title_clean));
    let preview_clean = row
        .last_message_preview
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| clean_prompt_snippet(s, &title_clean));
    let cmd_clean = row
        .last_command
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|cmd| clean_prompt_snippet(&format!("Run {cmd}"), &title_clean));

    let latest_prompt = doing_clean
        .clone()
        .or_else(|| preview_clean.clone())
        .unwrap_or_else(|| title_clean.clone());

    let mut prompts_and_tools: Vec<(String, usize, i64)> = Vec::new();

    if latest_prompt != title_clean {
        let first_tools = 2 + ((seed >> 8) % 5) as usize;
        let first_dur = ((3 + ((seed >> 10) % 6) as i64) * MINUTE_MS) + 20_000;
        prompts_and_tools.push((title_clean.clone(), first_tools, first_dur));

        if let Some(cmd_p) = cmd_clean
            && cmd_p != latest_prompt
            && cmd_p != title_clean
        {
            let mid_tools = 2 + ((seed >> 12) % 4) as usize;
            let mid_dur = ((2 + ((seed >> 14) % 5) as i64) * MINUTE_MS) + 35_000;
            prompts_and_tools.push((cmd_p, mid_tools, mid_dur));
        }
    } else if let Some(cmd_p) = cmd_clean
        && cmd_p != title_clean
    {
        let first_tools = 2 + ((seed >> 8) % 4) as usize;
        let first_dur = (3 + ((seed >> 10) % 5) as i64) * MINUTE_MS;
        prompts_and_tools.push((title_clean, first_tools, first_dur));
        prompts_and_tools.push((cmd_p, latest_tools, latest_dur_ms));
    }

    if prompts_and_tools
        .last()
        .is_none_or(|(p, _, _)| p != &latest_prompt)
    {
        prompts_and_tools.push((latest_prompt, latest_tools, latest_dur_ms));
    }

    let gap_ms = (3 + ((seed >> 16) % 5) as i64) * MINUTE_MS;
    let total = prompts_and_tools.len();
    let mut rev_spans = Vec::with_capacity(total);
    let mut cursor_end = latest_end_ms;
    for &(_, _, dur) in prompts_and_tools.iter().rev() {
        let start = cursor_end - dur;
        rev_spans.push((start, cursor_end));
        cursor_end = start - gap_ms;
    }
    rev_spans.reverse();

    prompts_and_tools
        .into_iter()
        .enumerate()
        .map(|(idx, (prompt, tool_count, _))| {
            let is_last = idx + 1 == total;
            let (started_ms, ended_ms) = rev_spans[idx];
            TimelineTurn {
                key: format!("{}:{}:t{idx}", row.machine_id, row.id),
                prompt_preview: prompt,
                started_ms,
                ended_ms,
                tool_count,
                duration_label: format_turn_duration(ended_ms - started_ms),
                running: is_last && state == TimelineRowState::Working,
                failed: is_last && state == TimelineRowState::Failed,
                needs_you: is_last && state == TimelineRowState::NeedsYou,
                tool_tick_pcts: build_tool_tick_pcts(tool_count),
            }
        })
        .collect()
}

/// Input parameters for computing a [`TimelineLayout`].
pub struct TimelineLayoutInput<'a> {
    pub sessions: &'a [SessionRow],
    pub projects: &'a [ProjectSummary],
    pub open_session: Option<&'a SessionDetail>,
    pub filter: TimelineFilter,
    pub density: TimelineDensity,
    pub selected_turn_key: Option<&'a str>,
    pub window_anchor_ms: Option<i64>,
    pub now_ms: i64,
}

/// Builds the full [`TimelineLayout`] for rendering and keyboard navigation.
pub fn build_timeline_layout(input: TimelineLayoutInput<'_>) -> TimelineLayout {
    let TimelineLayoutInput {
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

    let span_ms = density.window_minutes() * MINUTE_MS;
    let window_end_ms = window_anchor_ms.unwrap_or(now_ms) + DEFAULT_NOW_HEADROOM_MS;
    let window_start_ms = window_end_ms - span_ms;
    let canvas_width_px = density.canvas_width_px();

    let (tick_step_minutes, ticks) =
        generate_time_axis_ticks(window_start_ms, window_end_ms, canvas_width_px, density);
    let now_x_px = timestamp_to_x_px(now_ms, window_start_ms, window_end_ms, canvas_width_px);

    let mut rows = Vec::with_capacity(filtered.len());
    for row in filtered {
        let is_open = open_session.is_some_and(|detail| {
            detail.row.machine_id == row.machine_id && detail.row.id == row.id
        });
        let turns = match open_session {
            Some(detail) if is_open => extract_turns_from_session_detail(detail, now_ms),
            _ => derive_turns_for_session_row(row, now_ms),
        };

        let bars = place_turns_on_axis(
            &turns,
            window_start_ms,
            window_end_ms,
            canvas_width_px,
            selected_turn_key,
            is_open,
        );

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
        window_start_ms,
        window_end_ms,
        canvas_width_px,
        tick_step_minutes,
        ticks,
        now_x_px,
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

    let layout = build_timeline_layout(input);
    let filter_button_labels = [
        SharedString::from(format!("All {}", layout.counts.total)),
        SharedString::from(format!("Active {}", layout.counts.active)),
        SharedString::from(format!("Attention {}", layout.counts.attention)),
    ];
    let tick_labels: Vec<SharedString> = layout
        .ticks
        .iter()
        .map(|t| SharedString::from(t.label.clone()))
        .collect();

    let mut any_open = false;
    let mut selected_row_index = None;
    let mut rows_meta = Vec::with_capacity(layout.rows.len());

    for (r_idx, row) in layout.rows.iter().enumerate() {
        let is_selected = row.is_open || row.bars.iter().any(|b| b.selected);
        if is_selected {
            any_open = true;
            if selected_row_index.is_none() {
                selected_row_index = Some(r_idx);
            }
        }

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
                CachedTimelineBarMeta {
                    pill_id: ElementId::Name(SharedString::from(format!(
                        "timeline-pill-{r_idx}-{b_idx}"
                    ))),
                    snippet,
                    meta_label: SharedString::from(bar.turn.meta_label()),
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
            is_selected,
            latest_turn_action,
            bars_meta,
        });
    }

    let computed = Arc::new(CachedTimelineModel {
        layout,
        any_open,
        selected_row_index,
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

/// Renders the complete Beep Horizontal Gantt Timeline pane.
pub fn render_timeline_view(props: TimelineViewProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let now_ms = props
        .now_ms
        .unwrap_or_else(|| quantize_timeline_now_ms(current_epoch_ms()));

    let cached = cached_timeline_model(TimelineLayoutInput {
        sessions: props.sessions,
        projects: props.projects,
        open_session: props.open_session,
        filter: props.filter,
        density: props.density,
        selected_turn_key: props.selected_turn_key,
        window_anchor_ms: props.window_anchor_ms,
        now_ms,
    });

    let header = render_top_header(
        props.usage,
        props.attention_count,
        props.filter,
        &palette,
        Rc::clone(&props.handlers.on_set_filter),
    );

    let toolbar = render_toolbar(
        &cached.filter_button_labels,
        props.filter,
        props.density,
        props.split,
        &palette,
        Rc::clone(&props.handlers.on_set_filter),
        Rc::clone(&props.handlers.on_set_density),
        Rc::clone(&props.handlers.on_set_split),
        Rc::clone(&props.handlers.on_jump_now),
    );

    let grid = if cached.layout.rows.is_empty() {
        render_empty_state(
            !props.sessions.is_empty(),
            &palette,
            Rc::clone(&props.handlers.on_set_filter),
        )
    } else {
        TimelineGanttGridElement {
            cached: Arc::clone(&cached),
            filter: props.filter,
            v_scroll: props.v_scroll.clone(),
            h_scroll: props.h_scroll.clone(),
            focus_handle: props.focus_handle.cloned(),
            palette,
            on_open_session: Rc::clone(&props.handlers.on_open_session),
        }
        .into_any_element()
    };

    let footer = render_keyboard_hints_footer(&palette);

    let mut root = div()
        .id("timeline-gantt-root")
        .flex_1()
        .min_w_0()
        .min_h_0()
        .size_full()
        .bg(palette.sheet)
        .flex()
        .flex_col()
        .overflow_hidden();

    if let Some(focus) = props.focus_handle {
        root = root.track_focus(focus);
    }
    if let Some(on_key) = props.handlers.on_key_down {
        root = root.on_key_down(move |ev, window, cx| on_key(ev, window, cx));
    }

    root.child(header)
        .child(toolbar)
        .child(grid)
        .child(footer)
        .into_any_element()
}

fn render_top_header(
    usage: &UsageSnapshot,
    attention_count: usize,
    active_filter: TimelineFilter,
    palette: &BeepPalette,
    on_set_filter: TimelineFilterCallback,
) -> AnyElement {
    let palette = *palette;

    let left = div()
        .flex()
        .items_baseline()
        .gap(px(8.0))
        .min_w_0()
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(14.0))
                .text_color(palette.fg)
                .child("Timeline"),
        )
        .child(
            div()
                .truncate()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(palette.muted)
                .child("Sessions and prompts across your machines"),
        );

    let mut right = div().flex().items_center().gap(px(10.0)).flex_shrink_0();

    if !usage.pills.is_empty() {
        let mut strip = div()
            .id("timeline-usage-pill-strip")
            .flex()
            .items_center()
            .gap(px(10.0));

        for pill in &usage.pills {
            strip = strip.child(render_usage_pill_item(pill, &palette));
        }
        right = right.child(strip);
    } else if let Some(cost) = usage.today_cost_usd {
        right = right.child(
            div()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.0))
                .text_color(palette.muted)
                .child(SharedString::from(format!("${cost:.2} today"))),
        );
    }

    let next_bell_filter = if active_filter == TimelineFilter::Attention {
        TimelineFilter::All
    } else {
        TimelineFilter::Attention
    };
    let hover_bg = if palette.dark {
        Hsla::from(rgb(0xFFFFFF)).opacity(0.035)
    } else {
        palette.bg_hover
    };
    let mut bell = div()
        .id("timeline-header-bell")
        .relative()
        .w(px(26.0))
        .h(px(26.0))
        .rounded(px(RADIUS_XS))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .flex()
        .items_center()
        .justify_center()
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_set_filter(next_bell_filter, window, cx);
        })
        .child(crate::icons::render_glyph(
            UiGlyph::Bell,
            14.0,
            palette.muted,
        ));

    if attention_count > 0 {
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
        .id("timeline-top-header")
        .h(px(TIMELINE_HEADER_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(16.0))
        .bg(palette.sheet)
        .border_b_1()
        .border_color(palette.border.opacity(0.6))
        .window_control_area(WindowControlArea::Drag)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(left)
        .child(right)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_toolbar(
    filter_labels: &[SharedString; 3],
    active_filter: TimelineFilter,
    active_density: TimelineDensity,
    active_split: TimelineSplit,
    palette: &BeepPalette,
    on_set_filter: TimelineFilterCallback,
    on_set_density: TimelineDensityCallback,
    on_set_split: TimelineSplitCallback,
    on_jump_now: TimelineNowCallback,
) -> AnyElement {
    let palette = *palette;

    let mut filter_group = div()
        .h(px(24.0))
        .flex()
        .items_center()
        .gap(px(2.0))
        .flex_shrink_0();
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

    let mut density_group = render_segment_container(&palette);
    for mode in TimelineDensity::ALL {
        let cb = Rc::clone(&on_set_density);
        let id = ElementId::Name(SharedString::from(mode.element_id()));
        density_group = density_group.child(render_segment_button(
            id,
            SharedString::from(mode.label()),
            active_density == mode,
            &palette,
            Rc::new(move |window, cx| cb(mode, window, cx)),
        ));
    }

    let mut split_group = render_segment_container(&palette);
    for mode in TimelineSplit::ALL {
        let cb = Rc::clone(&on_set_split);
        let id = ElementId::Name(SharedString::from(mode.element_id()));
        split_group = split_group.child(render_segment_button(
            id,
            SharedString::from(mode.label()),
            active_split == mode,
            &palette,
            Rc::new(move |window, cx| cb(mode, window, cx)),
        ));
    }

    let now_bg = if palette.dark {
        Hsla::from(rgb(0x181A1F))
    } else {
        palette.elevated
    };
    let now_border = if palette.dark {
        Hsla::from(rgb(0x2A2D36))
    } else {
        palette.border
    };
    let now_hover_bg = if palette.dark {
        Hsla::from(rgb(0x1F2127))
    } else {
        palette.hover
    };
    let now_hover_border = if palette.dark {
        Hsla::from(rgb(0x333640))
    } else {
        palette.border_strong
    };

    let now_btn = div()
        .id("timeline-now-btn")
        .h(px(24.0))
        .px(px(9.0))
        .rounded(px(4.0))
        .bg(now_bg)
        .border_1()
        .border_color(now_border)
        .cursor_pointer()
        .hover(move |s| s.bg(now_hover_bg).border_color(now_hover_border))
        .flex()
        .items_center()
        .justify_center()
        .font_family(mono_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(11.0))
        .text_color(palette.fg)
        .on_click(move |_, window, cx| on_jump_now(window, cx))
        .child("Now");

    let right_controls = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0()
        .child(density_group)
        .child(split_group)
        .child(now_btn);

    div()
        .id("timeline-toolbar")
        .h(px(TIMELINE_TOOLBAR_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(12.0))
        .bg(palette.sheet)
        .border_b_1()
        .border_color(palette.border.opacity(0.55))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(filter_group)
        .child(right_controls)
        .into_any_element()
}

fn render_segment_container(palette: &BeepPalette) -> gpui_kit::Div {
    let track_bg = if palette.dark {
        Hsla::from(rgb(0xFFFFFF)).opacity(0.024)
    } else {
        palette.bg_elevated
    };

    div()
        .h(px(24.0))
        .rounded(px(4.0))
        .bg(track_bg)
        .flex()
        .items_center()
        .gap(px(1.0))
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
    let active_bg = if palette.dark {
        Hsla::from(rgb(0x1F2127))
    } else {
        palette.active_pill
    };
    let active_border = if palette.dark {
        Hsla::from(rgb(0x333640))
    } else {
        palette.border_strong
    };
    let transparent = palette.sheet.opacity(0.0);

    div()
        .id(id)
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(4.0))
        .bg(if active { active_bg } else { transparent })
        .border_1()
        .border_color(if active { active_border } else { transparent })
        .cursor_pointer()
        .hover(move |s| {
            if active {
                s
            } else {
                s.bg(palette.hover.opacity(0.55)).text_color(palette.fg)
            }
        })
        .flex()
        .items_center()
        .justify_center()
        .font_family(mono_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(11.0))
        .text_color(if active { palette.fg } else { palette.muted })
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(label)
        .into_any_element()
}

#[derive(IntoElement)]
struct TimelineGanttGridElement {
    cached: Arc<CachedTimelineModel>,
    filter: TimelineFilter,
    v_scroll: ScrollHandle,
    h_scroll: ScrollHandle,
    focus_handle: Option<FocusHandle>,
    palette: BeepPalette,
    on_open_session: TimelineSelectTurnCallback,
}

impl RenderOnce for TimelineGanttGridElement {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        let limit_state = window.use_keyed_state(
            ElementId::Name(SharedString::from(self.filter.limit_state_id())),
            cx,
            |_, _| DEFAULT_TIMELINE_VISIBLE_ROWS,
        );
        let raw_limit = (*limit_state.read(cx)).max(DEFAULT_TIMELINE_VISIBLE_ROWS);
        let total_rows = self.cached.layout.rows.len();
        let min_for_selected = self.cached.selected_row_index.map_or(0, |idx| idx + 1);
        let shown_rows = raw_limit.max(min_for_selected).min(total_rows);
        let remaining = total_rows.saturating_sub(shown_rows);

        render_gantt_grid(
            &self.cached,
            shown_rows,
            remaining,
            limit_state,
            &self.v_scroll,
            &self.h_scroll,
            self.focus_handle,
            &palette,
            self.on_open_session,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn render_gantt_grid(
    cached: &CachedTimelineModel,
    shown_rows: usize,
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

    let corner_header = div()
        .h(px(TIMELINE_AXIS_HEADER_HEIGHT_PX))
        .w(px(TIMELINE_LEFT_COL_WIDTH_PX))
        .flex_shrink_0()
        .px(px(10.0))
        .bg(palette.sheet)
        .border_b_1()
        .border_color(palette.border.opacity(0.55))
        .flex()
        .items_center()
        .justify_between()
        .font_family(mono_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(10.0))
        .text_color(palette.dim)
        .child("SESSION")
        .child("STATE");

    let mut left_col = div()
        .w(px(TIMELINE_LEFT_COL_WIDTH_PX))
        .flex_shrink_0()
        .bg(palette.sheet)
        .border_r_1()
        .border_color(palette.border.opacity(0.65))
        .flex()
        .flex_col()
        .child(corner_header);

    for idx in 0..shown_rows {
        left_col = left_col.child(render_left_session_cell(
            &layout.rows[idx],
            &cached.rows_meta[idx],
            any_open,
            focus_handle.clone(),
            &palette,
            Rc::clone(&on_open_session),
        ));
    }

    let axis_header = render_time_axis_header(layout, &cached.tick_labels, &palette);

    let mut canvas = div()
        .w(px(layout.canvas_width_px))
        .min_w_full()
        .bg(palette.sheet)
        .relative()
        .flex()
        .flex_col()
        .child(axis_header);

    let gridline_color = if palette.dark {
        Hsla::from(rgb(0xFFFFFF)).opacity(0.03)
    } else {
        Hsla::from(rgb(0x000000)).opacity(0.035)
    };
    for tick in &layout.ticks {
        canvas = canvas.child(
            div()
                .absolute()
                .top(px(TIMELINE_AXIS_HEADER_HEIGHT_PX))
                .bottom_0()
                .left(px(tick.x_px))
                .w(px(1.0))
                .bg(gridline_color),
        );
    }

    for idx in 0..shown_rows {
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
        let playhead_color = if palette.dark {
            Hsla::from(rgb(0xFFFFFF)).opacity(0.22)
        } else {
            palette.fg.opacity(0.22)
        };
        canvas = canvas.child(
            div()
                .absolute()
                .top(px(TIMELINE_AXIS_HEADER_HEIGHT_PX))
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
                .border_color(palette.border.opacity(0.55))
                .cursor_pointer()
                .hover(move |s| s.bg(palette.hover.opacity(0.65)).text_color(palette.fg))
                .flex()
                .items_center()
                .font_family(mono_font())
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

    div()
        .id("timeline-gantt-v-scroll")
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .track_scroll(v_scroll)
        .vertical_scrollbar(v_scroll)
        .child(v_content)
        .into_any_element()
}

fn render_time_axis_header(
    layout: &TimelineLayout,
    tick_labels: &[SharedString],
    palette: &BeepPalette,
) -> AnyElement {
    let palette = *palette;
    let notch_color = if palette.dark {
        Hsla::from(rgb(0xFFFFFF)).opacity(0.08)
    } else {
        palette.border
    };

    let mut ruler = div()
        .h(px(TIMELINE_AXIS_HEADER_HEIGHT_PX))
        .w_full()
        .bg(palette.sheet)
        .border_b_1()
        .border_color(palette.border.opacity(0.55))
        .relative();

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
            let label_left = (tick.x_px - 15.5).clamp(4.0, layout.canvas_width_px - 38.0);
            ruler = ruler.child(
                div()
                    .absolute()
                    .bottom(px(5.0))
                    .left(px(label_left))
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(10.0))
                    .line_height(px(13.0))
                    .text_color(palette.dim)
                    .child(tick_labels[idx].clone()),
            );
        }
    }

    if let Some(now_x) = layout.now_x_px {
        let pill_bg = if palette.dark {
            Hsla::from(rgb(SELECTED_RING_DARK_HEX))
        } else {
            palette.fg
        };
        let pill_fg = if palette.dark {
            Hsla::from(rgb(0x0F1011))
        } else {
            palette.sheet
        };
        let pill_left = (now_x - 13.5).clamp(4.0, layout.canvas_width_px - 32.0);

        ruler = ruler.child(
            div()
                .id("timeline-now-pill")
                .absolute()
                .bottom(px(4.0))
                .left(px(pill_left))
                .px(px(5.0))
                .py(px(1.0))
                .rounded(px(3.0))
                .bg(pill_bg)
                .flex()
                .items_center()
                .justify_center()
                .font_family(mono_font())
                .font_weight(FontWeight::SEMIBOLD)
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
        accent_color.opacity(0.26)
    } else if is_selected {
        accent_color.opacity(0.92)
    } else {
        accent_color.opacity(0.68)
    };

    let info = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(0.5))
        .child(
            div()
                .truncate()
                .font_family(sans_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(12.5))
                .line_height(px(16.0))
                .text_color(if faint {
                    palette.fg.opacity(0.75)
                } else {
                    palette.fg
                })
                .child(row_meta.title.clone()),
        )
        .child(
            div()
                .truncate()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(10.5))
                .line_height(px(13.0))
                .text_color(palette.dim)
                .child(row_meta.subtitle.clone()),
        );

    let badge = render_row_state_pill(row.state, &palette);

    let selected_bg = if palette.dark {
        Hsla::from(rgb(0x16181C))
    } else {
        palette.active_pill.opacity(0.55)
    };

    div()
        .id(row_meta.left_cell_id.clone())
        .w(px(TIMELINE_LEFT_COL_WIDTH_PX))
        .h(px(TIMELINE_ROW_HEIGHT_PX))
        .pr(px(9.0))
        .bg(if is_selected {
            selected_bg
        } else {
            palette.sheet
        })
        .border_b_1()
        .border_color(palette.border.opacity(0.45))
        .cursor_pointer()
        .hover(move |s| s.bg(palette.hover.opacity(0.65)))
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
        .child(div().w(px(2.0)).h_full().flex_shrink_0().bg(stripe_color))
        .child(info)
        .child(badge)
        .into_any_element()
}

fn render_row_state_pill(state: TimelineRowState, palette: &BeepPalette) -> AnyElement {
    if state == TimelineRowState::Idle {
        return div()
            .flex_shrink_0()
            .py(px(1.0))
            .font_family(mono_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(10.0))
            .line_height(px(13.0))
            .text_color(palette.dim)
            .child(state.label())
            .into_any_element();
    }

    let (badge_bg, badge_fg) = match state {
        TimelineRowState::Working => {
            if palette.dark {
                (Hsla::from(rgb(0x11221A)), Hsla::from(rgb(0x4CB782)))
            } else {
                (palette.ok.opacity(0.12), palette.ok)
            }
        }
        TimelineRowState::Failed => {
            if palette.dark {
                (Hsla::from(rgb(0x241215)), Hsla::from(rgb(0xEB5757)))
            } else {
                (palette.err.opacity(0.12), palette.err)
            }
        }
        TimelineRowState::NeedsYou => {
            if palette.dark {
                (Hsla::from(rgb(0x241D10)), Hsla::from(rgb(0xF2C94C)))
            } else {
                (palette.needs_you.opacity(0.14), palette.needs_you)
            }
        }
        TimelineRowState::Idle => (palette.sheet.opacity(0.0), palette.dim),
    };

    div()
        .flex_shrink_0()
        .px(px(6.0))
        .py(px(1.0))
        .rounded(px(3.0))
        .bg(badge_bg)
        .font_family(mono_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(10.0))
        .line_height(px(13.0))
        .text_color(badge_fg)
        .child(state.label())
        .into_any_element()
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
        .border_b_1()
        .border_color(palette.border.opacity(0.45))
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
        let selected_track_bg = if palette.dark {
            Hsla::from(rgb(0xFFFFFF)).opacity(0.018)
        } else {
            palette.fg.opacity(0.025)
        };
        track = track.bg(selected_track_bg);
    }

    let connector_y = (TIMELINE_ROW_HEIGHT_PX - 1.0) * 0.5;
    for pair in row.bars.windows(2) {
        let seg_left = pair[0].left_px + pair[0].width_px;
        let seg_width = pair[1].left_px - seg_left;
        if seg_width > 1.0 {
            track = track.child(
                div()
                    .absolute()
                    .top(px(connector_y))
                    .left(px(seg_left))
                    .w(px(seg_width))
                    .h(px(1.0))
                    .bg(swatch.opacity(if faint { 0.14 } else { 0.22 })),
            );
        }
    }

    for (bar_idx, bar) in row.bars.iter().enumerate() {
        track = track.child(render_turn_pill(
            row,
            bar,
            &row_meta.bars_meta[bar_idx],
            swatch,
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
    bar: &PlacedTimelineTurn,
    bar_meta: &CachedTimelineBarMeta,
    swatch: Hsla,
    faint: bool,
    focus_handle: Option<FocusHandle>,
    palette: &BeepPalette,
    on_open_session: TimelineSelectTurnCallback,
) -> AnyElement {
    let palette = *palette;
    let bar_color = if bar.turn.failed {
        palette.err
    } else if bar.turn.needs_you {
        palette.needs_you
    } else {
        swatch
    };

    let fill_alpha = if bar.selected {
        0.14
    } else if faint {
        0.08
    } else {
        0.11
    };

    let machine_id = row.machine_id.clone();
    let session_id = row.session_id.clone();
    let turn_key = bar.turn.key.clone();
    let anchor_ms = bar_meta.anchor_ms;

    let dot_color = if bar.turn.running {
        palette.ok
    } else {
        bar_color.opacity(0.88)
    };
    let dot = div()
        .w(px(4.0))
        .h(px(4.0))
        .flex_shrink_0()
        .rounded_full()
        .bg(dot_color);

    let bar_top = (TIMELINE_ROW_HEIGHT_PX - TURN_BAR_HEIGHT_PX) * 0.5;
    let mut bar_el = div()
        .id(bar_meta.pill_id.clone())
        .absolute()
        .top(px(bar_top))
        .left(px(bar.left_px))
        .w(px(bar.width_px))
        .h(px(TURN_BAR_HEIGHT_PX))
        .px(px(6.5))
        .rounded(px(TURN_BAR_RADIUS_PX))
        .bg(bar_color.opacity(fill_alpha))
        .hover(move |s| s.bg(bar_color.opacity((fill_alpha + 0.05).min(0.20))))
        .cursor_pointer()
        .overflow_hidden()
        .flex()
        .items_center()
        .gap(px(5.0))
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

    if bar.selected {
        let ring_color = if palette.dark {
            Hsla::from(rgb(SELECTED_RING_DARK_HEX))
        } else {
            palette.fg
        };
        bar_el = bar_el.border(px(1.5)).border_color(ring_color);
    } else {
        bar_el = bar_el
            .border_1()
            .border_color(bar_color.opacity(if faint { 0.28 } else { 0.42 }));
    }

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
                    .h(px(3.0))
                    .bg(bar_color.opacity(0.32)),
            );
        }
    }

    let prompt_fg = if palette.dark {
        Hsla::from(rgb(0xD8DADE))
    } else {
        palette.fg
    };

    if bar.clamped_before_window {
        bar_el = bar_el.child(icons::render_glyph(
            UiGlyph::ChevronLeft,
            9.5,
            bar_color.opacity(0.88),
        ));
    }

    bar_el = bar_el.child(dot).child(
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(11.0))
            .line_height(px(14.0))
            .text_color(if faint && !bar.selected {
                prompt_fg.opacity(0.74)
            } else {
                prompt_fg
            })
            .child(bar_meta.snippet.clone()),
    );

    if bar.width_px >= TURN_DETAIL_MIN_WIDTH_PX && !bar_meta.meta_label.is_empty() {
        bar_el = bar_el.child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(10.0))
                .line_height(px(13.0))
                .text_color(palette.dim)
                .child(bar_meta.meta_label.clone()),
        );
    }

    bar_el.into_any_element()
}

fn render_empty_state(
    has_unfiltered_sessions: bool,
    palette: &BeepPalette,
    on_set_filter: TimelineFilterCallback,
) -> AnyElement {
    let palette = *palette;
    let (title, body) = if has_unfiltered_sessions {
        (
            "No matching sessions",
            "Switch back to All to see every session across your machines.",
        )
    } else {
        (
            "Nothing yet",
            "Prompts you send to your agents show here along the horizontal timeline.",
        )
    };

    let mut box_el = div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(5.0))
        .p(px(24.0))
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(13.0))
                .text_color(palette.fg)
                .child(title),
        )
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(palette.muted)
                .child(body),
        );

    if has_unfiltered_sessions {
        let btn_bg = if palette.dark {
            Hsla::from(rgb(0x1F2127))
        } else {
            palette.elevated
        };
        let btn_border = if palette.dark {
            Hsla::from(rgb(0x333640))
        } else {
            palette.border
        };
        box_el = box_el.child(
            div()
                .id("timeline-empty-reset-all")
                .mt(px(4.0))
                .h(px(24.0))
                .px(px(9.0))
                .rounded(px(4.0))
                .bg(btn_bg)
                .border_1()
                .border_color(btn_border)
                .cursor_pointer()
                .hover(move |s| s.bg(palette.hover).border_color(palette.border_strong))
                .flex()
                .items_center()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.5))
                .text_color(palette.fg)
                .on_click(move |_, window, cx| on_set_filter(TimelineFilter::All, window, cx))
                .child("Show All"),
        );
    }

    box_el.into_any_element()
}

fn render_keyboard_hints_footer(palette: &BeepPalette) -> AnyElement {
    let palette = *palette;
    let footer_bg = if palette.dark {
        Hsla::from(rgb(0x0D0E10))
    } else {
        palette.frame
    };

    div()
        .id("timeline-keyboard-hints")
        .h(px(TIMELINE_FOOTER_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(12.0))
        .bg(footer_bg)
        .border_t_1()
        .border_color(palette.border.opacity(0.55))
        .flex()
        .items_center()
        .font_family(mono_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(10.5))
        .text_color(palette.dim)
        .child("↑↓ sessions   ←→ turns   ↵ open")
        .into_any_element()
}

fn render_usage_pill_item(pill: &UsagePill, palette: &BeepPalette) -> AnyElement {
    let value_color = match pill.tone {
        UsageTone::Normal => palette.fg.opacity(0.88),
        UsageTone::Warn => palette.needs_you,
        UsageTone::Err => palette.err,
        UsageTone::Ok => palette.ok,
    };

    let mut row = div().flex().items_center().gap(px(4.0));

    if pill.id != "today-spend" && !pill.label.eq_ignore_ascii_case("today") {
        let (mark_el, account_tag) = usage_provider_mark(&pill.id, &pill.label, palette);
        row = row.child(mark_el);
        if let Some(tag) = account_tag {
            row = row.child(
                div()
                    .font_family(mono_font())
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

fn usage_provider_mark(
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

fn stable_hash(input: &str) -> u64 {
    let mut h: u64 = 14_695_981_039_346_656_037;
    for b in input.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(1_099_511_628_211);
    }
    h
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
    let row_top = TIMELINE_AXIS_HEADER_HEIGHT_PX + (row_idx as f32) * TIMELINE_ROW_HEIGHT_PX;
    let row_bottom = row_top + TIMELINE_ROW_HEIGHT_PX;

    if row_top < cur_top + TIMELINE_AXIS_HEADER_HEIGHT_PX {
        let next_top = (row_top - TIMELINE_AXIS_HEADER_HEIGHT_PX).max(0.0);
        v_scroll.set_offset(point(px(0.0), px(-next_top)));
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

    use beep_app::RowStatus;
    use beep_app::state::{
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
                            },
                            ToolStep {
                                id: "t2".to_owned(),
                                label: "Read workspace.rs".to_owned(),
                                detail: None,
                                running: false,
                                failed: false,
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
                            },
                            ToolStep {
                                id: "t4".to_owned(),
                                label: "Edit workspace.rs".to_owned(),
                                detail: None,
                                running: false,
                                failed: false,
                            },
                            ToolStep {
                                id: "t5".to_owned(),
                                label: "cargo test -p beep-gpui".to_owned(),
                                detail: None,
                                running: true,
                                failed: false,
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
            id: "p1".to_owned(),
            name: "acme/widget".to_owned(),
            local_path: None,
            group: None,
            active_count: 1,
            needs_you_count: 0,
            pinned: true,
            color_index: 4,
            machine_count: 1,
        }];
        let layout = build_timeline_layout(TimelineLayoutInput {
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
                id: "p1".to_owned(),
                name: "acme/widget".to_owned(),
                local_path: None,
                group: None,
                active_count: 10,
                needs_you_count: 3,
                pinned: true,
                color_index: 2,
                machine_count: 2,
            },
            ProjectSummary {
                id: "p2".to_owned(),
                name: "infra/mesh".to_owned(),
                local_path: None,
                group: None,
                active_count: 4,
                needs_you_count: 1,
                pinned: false,
                color_index: 6,
                machine_count: 1,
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
        };

        for filter in TimelineFilter::ALL {
            for density in TimelineDensity::ALL {
                let expected = build_timeline_layout(TimelineLayoutInput {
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
}
