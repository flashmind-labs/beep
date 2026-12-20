//! Native GPUI port of the original Beep Home screen:
//! - Top header bar (`40px`, draggable) with date, live inline `UsageSnapshot` items, and bell badge
//! - Machine health strip (`30px`) across paired nodes
//! - Sub-navigation tabs (`BOARD`, `PRS AND ISSUES`, `MACHINES`) with `Review | Lanes` switch
//! - `BOARD` `Review` mode: `NEEDS YOU` queue, `{idx+1} OF {total}` inline Quick Review deck with
//!   `gpui_kit::component::input::Input` reply field, `RUNNING` cards, and collapsible time-bucketed
//!   `IDLE` rows (`LAST HOUR`, `TODAY`, `YESTERDAY`, `LAST WEEK`, `OLDER`)
//! - `BOARD` `Lanes` mode: horizontal project columns (`300px`)
//! - `PRS AND ISSUES` filterable forge notice list and `MACHINES` grid with phone pairing QR slot.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use beep_app::RowStatus;
use beep_app::state::{
    AppSnapshot, ForgeNotice, ForgeNoticeKind, MachineSummary, MeshBanner, ProjectSummary,
    SessionRow, UsageSnapshot, deterministic_color_index,
};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Render, RenderImage, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, WindowControlArea, div, img, linear_color_stop,
    linear_gradient, px, rgb,
};

use crate::icons;
use crate::painted_art;
use crate::theme::{
    BeepPalette, CTL_HEIGHT_PX, RADIUS_MD, RADIUS_SM, RADIUS_XS, mono_font, sans_font,
};
use crate::top_bar_popovers::{
    NotificationItem, TopBarAction, TopBarCluster, TopBarPopover, notice_button_spec,
    notification_items, render_notice_kind_glyph, render_top_bar_right_cluster, session_prompt,
};

/// Height of the top Home window header bar (`42px`, `.cc-top`).
pub const HOME_TOP_HEADER_HEIGHT_PX: f32 = 42.0;

/// Legacy alias kept so existing workspace callers compile without changes.
pub const HOME_HEADER_HEIGHT_PX: f32 = HOME_TOP_HEADER_HEIGHT_PX;

/// Height of the horizontal machine health strip (`30px`).
pub const HOME_MACHINE_STRIP_HEIGHT_PX: f32 = 30.0;

/// Height of the sub-navigation tab bar (`36px`).
pub const HOME_TAB_BAR_HEIGHT_PX: f32 = 36.0;

/// Fixed width of the left column (`Quick Review` + `RUNNING`) in `BOARD -> Review` mode (`400px`, `.bd-review`).
pub const HOME_REVIEW_LEFT_WIDTH_PX: f32 = 400.0;

/// Aligned width of the project swatch + project name column in `IDLE` rows (`190px`).
pub const HOME_IDLE_PROJECT_COL_WIDTH_PX: f32 = 190.0;

/// Fixed width of each project column in `BOARD -> Lanes` mode (`300px`).
pub const HOME_LANE_WIDTH_PX: f32 = 300.0;

/// Side length of the phone pairing QR frame on the `MACHINES` tab (`148px`).
pub const HOME_PAIRING_QR_SLOT_PX: f32 = 148.0;

/// Maximum width constant preserved for legacy callers.
pub const HOME_MAX_WIDTH_PX: f32 = 1080.0;

const LINEAR_INDIGO_HEX: u32 = 0x5E6AD2;

const SWATCH_HEX: [u32; 8] = [
    0x4CB782, // 0: emerald
    0xEB5757, // 1: coral
    0xF2C94C, // 2: amber
    0x5E6AD2, // 3: indigo
    0x56CCF2, // 4: cyan
    0xBB6BD9, // 5: violet
    0xF2994A, // 6: orange
    0x38B2AC, // 7: teal
];

const ONE_HOUR_MS: i64 = 3_600_000;

/// Default number of rows rendered inside an expanded `IDLE` time bucket before `"Show 40 more"`.
pub const DEFAULT_IDLE_BUCKET_LIMIT: usize = 30;

/// Number of additional rows revealed each time `"Show 40 more (N remaining)"` is clicked.
pub const IDLE_BUCKET_SHOW_MORE_STEP: usize = 40;

/// Default number of forge notices rendered on `PRS AND ISSUES` before `"Show 50 more"`.
pub const DEFAULT_NOTICES_LIMIT: usize = 50;

/// Number of additional forge notices revealed each time `"Show 50 more"` is clicked.
pub const NOTICES_SHOW_MORE_STEP: usize = 50;

/// Default number of session cards rendered per project column in `BOARD` `Lanes` mode.
pub const DEFAULT_LANE_CARDS_LIMIT: usize = 30;

/// Number of additional lane cards revealed per click on `"Show 40 more (N remaining)"`.
pub const LANE_CARDS_SHOW_MORE_STEP: usize = 40;

/// Deterministic 8-slot Beep swatch color for projects and machines.
pub fn home_swatch_color(index: u8) -> Hsla {
    Hsla::from(rgb(SWATCH_HEX[(index as usize) % SWATCH_HEX.len()]))
}

/// Linear indigo (`#5e6ad2`) accent used for primary `Send` actions and active selection bars.
pub fn linear_indigo() -> Hsla {
    Hsla::from(rgb(LINEAR_INDIGO_HEX))
}

/// Sub-navigation tabs on the Home screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum HomeTab {
    #[default]
    Board,
    PrsAndIssues,
    Machines,
}

impl HomeTab {
    /// Uppercase mono label rendered in the `38px` sub-navigation bar.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Board => "BOARD",
            Self::PrsAndIssues => "PRS AND ISSUES",
            Self::Machines => "MACHINES",
        }
    }
}

/// Layout mode for the `BOARD` tab (`Review` deck + idle log vs horizontal project `Lanes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BoardLayout {
    #[default]
    Review,
    Lanes,
}

impl BoardLayout {
    /// Segment label rendered in the right-hand `BOARD` layout switch.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Review => "Review",
            Self::Lanes => "Lanes",
        }
    }
}

/// Chronological sort direction for the `IDLE` session list and Quick Review deck.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum IdleOrder {
    #[default]
    Latest,
    Oldest,
}

impl IdleOrder {
    /// Segment label rendered in the `IDLE` header bar.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Latest => "Latest",
            Self::Oldest => "Oldest",
        }
    }
}

/// Collapsible time stretch grouping idle sessions in `BOARD -> Review` mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimeBucket {
    LastHour,
    Today,
    Yesterday,
    LastWeek,
    Older,
}

impl TimeBucket {
    /// Ordered from most recent to oldest.
    pub const ALL: [Self; 5] = [
        Self::LastHour,
        Self::Today,
        Self::Yesterday,
        Self::LastWeek,
        Self::Older,
    ];

    /// Ordered from oldest to most recent (used when `IdleOrder::Oldest` is active).
    pub const ALL_OLDEST: [Self; 5] = [
        Self::Older,
        Self::LastWeek,
        Self::Yesterday,
        Self::Today,
        Self::LastHour,
    ];

    /// Uppercase micro-mono section title.
    pub const fn label(self) -> &'static str {
        match self {
            Self::LastHour => "LAST HOUR",
            Self::Today => "TODAY",
            Self::Yesterday => "YESTERDAY",
            Self::LastWeek => "LAST WEEK",
            Self::Older => "OLDER",
        }
    }

    /// Default expansion state before user overrides (`LAST HOUR` and `YESTERDAY` start open;
    /// `LAST WEEK` and `OLDER` start folded unless they hold the active review session).
    pub const fn default_expanded(self) -> bool {
        matches!(self, Self::LastHour | Self::Today | Self::Yesterday)
    }

    /// Classifies an idle session timestamp (`updated_ms`) relative to `now_ms`.
    pub fn classify(updated_ms: i64, now_ms: i64) -> Self {
        classify_time_bucket(updated_ms, now_ms)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NoticeRange {
    All,
    Day,
    Week,
    Month,
}
impl NoticeRange {
    fn includes(self, updated: i64, now: i64) -> bool {
        let days = match self {
            Self::All => return true,
            Self::Day => 1,
            Self::Week => 7,
            Self::Month => 30,
        };
        updated > 0 && now.saturating_sub(updated) <= days * 86_400_000
    }
}

/// Filter options for the `PRS AND ISSUES` tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum NoticeFilter {
    #[default]
    All,
    NeedsYou,
    PullRequests,
    Issues,
}

impl NoticeFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::NeedsYou, Self::PullRequests, Self::Issues];

    /// Filter pill label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::NeedsYou => "Needs you",
            Self::PullRequests => "PRs",
            Self::Issues => "Issues",
        }
    }

    const fn slot_index(self) -> usize {
        match self {
            Self::All => 0,
            Self::NeedsYou => 1,
            Self::PullRequests => 2,
            Self::Issues => 3,
        }
    }
}

/// Events emitted by [`HomeView`] to the parent workspace controller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HomeViewEvent {
    ReviewQuestion {
        machine: String,
        session: String,
    },
    CloseSession {
        machine_id: String,
        session_id: String,
    },
    TogglePopover(TopBarPopover),
    OpenSession {
        machine_id: String,
        session_id: String,
    },
    OpenMachine(String),
    OpenProject {
        project_id: String,
    },
    NewSession {
        project_id: Option<String>,
    },
    NoticeAction {
        notice_id: String,
        url: Option<String>,
        machine_id: Option<String>,
        session_id: Option<String>,
    },
    QuickReply {
        machine_id: String,
        session_id: String,
        text: String,
    },
    RequestPairing,
}

/// Domain snapshot pushed into [`HomeView::sync_data`].
#[derive(Clone)]
pub struct HomeViewData {
    pub banner: MeshBanner,
    pub machines: Arc<[MachineSummary]>,
    pub projects: Arc<[ProjectSummary]>,
    pub sessions: Arc<[SessionRow]>,
    pub usage: Arc<UsageSnapshot>,
    pub forge_notices: Arc<[ForgeNotice]>,
    pub pairing_qr: Option<Arc<RenderImage>>,
    pub pairing_ticket: Option<String>,
}

impl Default for HomeViewData {
    fn default() -> Self {
        Self {
            banner: MeshBanner::default(),
            machines: Arc::from([]),
            projects: Arc::from([]),
            sessions: Arc::from([]),
            usage: Arc::new(UsageSnapshot::default()),
            forge_notices: Arc::from([]),
            pairing_qr: None,
            pairing_ticket: None,
        }
    }
}

impl HomeViewData {
    /// Builds [`HomeViewData`] directly from an [`AppSnapshot`] and optional pairing state.
    pub fn from_snapshot(
        snapshot: &AppSnapshot,
        pairing_qr: Option<Arc<RenderImage>>,
        pairing_ticket: Option<String>,
    ) -> Self {
        Self {
            banner: snapshot.banner.clone(),
            machines: Arc::from(snapshot.machines.as_slice()),
            projects: Arc::from(snapshot.projects.as_slice()),
            sessions: Arc::from(snapshot.sessions.as_slice()),
            usage: Arc::new(snapshot.usage.clone()),
            forge_notices: Arc::from(snapshot.forge_notices.as_slice()),
            pairing_qr,
            pairing_ticket,
        }
    }
}

/// Classifies `updated_ms` relative to `now_ms` into one of the five Home idle [`TimeBucket`]s.
pub fn classify_time_bucket(updated_ms: i64, now_ms: i64) -> TimeBucket {
    if updated_ms <= 0 {
        return TimeBucket::Older;
    }
    if now_ms.saturating_sub(updated_ms) < ONE_HOUR_MS {
        return TimeBucket::LastHour;
    }
    let local_day = |ms| {
        chrono::DateTime::from_timestamp_millis(ms)
            .map(|date| date.with_timezone(&chrono::Local).date_naive())
    };
    let (Some(today), Some(day)) = (local_day(now_ms), local_day(updated_ms)) else {
        return TimeBucket::Older;
    };
    match (today - day).num_days() {
        0 => TimeBucket::Today,
        1 => TimeBucket::Yesterday,
        2..=7 => TimeBucket::LastWeek,
        _ => TimeBucket::Older,
    }
}

/// Sorts idle sessions chronologically according to `order` (`Latest` newest-first,
/// `Oldest` oldest-first) with deterministic tie-breaking.
pub fn sort_idle_sessions<'a>(
    sessions: &[&'a SessionRow],
    order: IdleOrder,
) -> Vec<&'a SessionRow> {
    let mut out = sessions.to_vec();
    out.sort_by(|a, b| match order {
        IdleOrder::Latest => b
            .updated_ms
            .cmp(&a.updated_ms)
            .then_with(|| a.machine_id.cmp(&b.machine_id))
            .then_with(|| a.id.cmp(&b.id)),
        IdleOrder::Oldest => a
            .updated_ms
            .cmp(&b.updated_ms)
            .then_with(|| a.machine_id.cmp(&b.machine_id))
            .then_with(|| a.id.cmp(&b.id)),
    });
    out
}

/// Groups already-filtered idle sessions into non-empty `(TimeBucket, Vec<&SessionRow>)` sections,
/// ordered to match `order`.
pub fn group_idle_by_bucket<'a>(
    sessions: &[&'a SessionRow],
    order: IdleOrder,
    now_ms: i64,
) -> Vec<(TimeBucket, Vec<&'a SessionRow>)> {
    let sorted = sort_idle_sessions(sessions, order);
    let bucket_order = match order {
        IdleOrder::Latest => TimeBucket::ALL,
        IdleOrder::Oldest => TimeBucket::ALL_OLDEST,
    };

    let mut groups = Vec::with_capacity(bucket_order.len());
    for bucket in bucket_order {
        let rows: Vec<&'a SessionRow> = sorted
            .iter()
            .copied()
            .filter(|s| classify_time_bucket(s.updated_ms, now_ms) == bucket)
            .collect();
        if !rows.is_empty() {
            groups.push((bucket, rows));
        }
    }
    groups
}

/// Wraps `current` forward or backward by `delta` across `0..total` for Quick Review `Back`/`Next`.
pub fn step_review_index(current: usize, total: usize, delta: isize) -> usize {
    if total == 0 {
        return 0;
    }
    let clamped = clamp_review_index(current, total) as isize;
    (clamped + delta).rem_euclid(total as isize) as usize
}

/// Clamps `index` into `0..total.saturating_sub(1)` when the filtered idle list shrinks.
pub fn clamp_review_index(index: usize, total: usize) -> usize {
    if total == 0 { 0 } else { index.min(total - 1) }
}

/// Counts open Pull Requests and Issues in `notices` (excluding `Approval` items) for the
/// `PRS AND ISSUES {total}` tab badge.
pub fn pr_and_issue_count(notices: &[ForgeNotice]) -> usize {
    notices
        .iter()
        .filter(|n| {
            matches!(
                n.kind,
                ForgeNoticeKind::PullRequest | ForgeNoticeKind::Issue
            )
        })
        .count()
}

/// Filters `notices` according to the active [`NoticeFilter`] on the `PRS AND ISSUES` tab.
pub fn filter_forge_notices(notices: &[ForgeNotice], filter: NoticeFilter) -> Vec<&ForgeNotice> {
    notices
        .iter()
        .filter(|n| match filter {
            NoticeFilter::All => true,
            NoticeFilter::NeedsYou => n.needs_you,
            NoticeFilter::PullRequests => n.kind == ForgeNoticeKind::PullRequest,
            NoticeFilter::Issues => n.kind == ForgeNoticeKind::Issue,
        })
        .collect()
}

/// Formats compact byte capacities (`54 GB`, `6.5 GB`, `1.1 TB`, `512 MB`).
pub fn format_disk_bytes(bytes: u64) -> String {
    const KB: f64 = 1_000.0;
    const MB: f64 = 1_000_000.0;
    const GB: f64 = 1_000_000_000.0;
    const TB: f64 = 1_000_000_000_000.0;

    let b = bytes as f64;
    if b >= TB {
        let tb = b / TB;
        if tb >= 10.0 {
            format!("{:.0} TB", tb.round())
        } else {
            format!("{tb:.1} TB")
        }
    } else if b >= GB {
        let gb = b / GB;
        if gb >= 10.0 {
            format!("{:.0} GB", gb.round())
        } else {
            format!("{gb:.1} GB")
        }
    } else if b >= MB {
        format!("{:.0} MB", (b / MB).round())
    } else if b >= KB {
        format!("{:.0} KB", (b / KB).round())
    } else {
        format!("{bytes} B")
    }
}

/// Formats the mono status summary shown beside a machine name in the `32px` health strip.
pub fn format_machine_strip_stats(machine: &MachineSummary) -> String {
    if !machine.online {
        return "offline".to_owned();
    }

    let activity = match machine.running_sessions {
        0 => "idle".to_owned(),
        1 => "1 agent".to_owned(),
        n => format!("{n} agents"),
    };

    match machine.free_disk_bytes {
        Some(free) => format!("{activity} · {} free", format_disk_bytes(free)),
        None => activity,
    }
}

/// Formats compact relative elapsed times (`now`, `2m ago`, `15h ago`, `1d ago`, `3w ago`).
pub fn format_relative_time(updated_ms: i64, now_ms: i64) -> String {
    if updated_ms <= 0 {
        return "now".to_owned();
    }
    let secs = ((now_ms - updated_ms).max(0)) / 1_000;
    if secs < 60 {
        "now".to_owned()
    } else if secs < 3_600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86_400 {
        format!("{}h ago", secs / 3_600)
    } else if secs < 14 * 86_400 {
        format!("{}d ago", secs / 86_400)
    } else {
        format!("{}w ago", secs / (7 * 86_400))
    }
}

/// Formats a Unix epoch second timestamp as `"Weekday, Month Day"` (e.g. `"Wednesday, December 16"`)
/// using Howard Hinnant's civil calendar algorithm with zero external dependencies.
pub fn format_unix_date(unix_secs: i64) -> String {
    const WEEKDAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];

    let days = unix_secs.div_euclid(86_400);
    let weekday_idx = (days + 4).rem_euclid(7) as usize;
    let (_, month, day) = civil_from_days(days);
    let month_name = MONTHS[(month.saturating_sub(1) as usize).min(11)];

    format!("{}, {month_name} {day}", WEEKDAYS[weekday_idx])
}

/// Formats today's date from [`SystemTime::now`] as `"Weekday, Month Day"`.
pub fn format_today_date() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    format_unix_date(secs)
}

fn civil_from_days(days_since_unix_epoch: i64) -> (i32, u32, u32) {
    let z = days_since_unix_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year as i32, m, d)
}

fn current_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// True when a session belongs in the `RUNNING` section (`is_running` or `RowStatus::Working`).
pub fn is_session_running(row: &SessionRow) -> bool {
    row.is_running || row.status == RowStatus::Working
}

/// Only open idle agents belong in Home review. Closed chats remain in project history.
pub fn is_session_reviewable_idle(row: &SessionRow) -> bool {
    row.is_idle && row.status == RowStatus::Idle && !row.is_running
}

fn friendly_agent_name(agent: &str) -> String {
    match agent.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => "Claude".to_owned(),
        "codex" => "Codex".to_owned(),
        "agy" | "antigravity" => "Antigravity".to_owned(),
        "gemini" => "Gemini".to_owned(),
        "hermes" => "Hermes".to_owned(),
        "pi" => "Pi".to_owned(),
        "flsh" => "Flsh".to_owned(),
        "opencode" => "OpenCode".to_owned(),
        "" => "agent".to_owned(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
                None => "agent".to_owned(),
            }
        }
    }
}

fn session_time_label(row: &SessionRow, now_ms: i64) -> String {
    if row.updated_ms > 0 {
        format_relative_time(row.updated_ms, now_ms)
    } else if !row.updated_label.trim().is_empty() {
        row.updated_label.clone()
    } else {
        "now".to_owned()
    }
}

#[derive(Clone)]
struct NeedsYouItem {
    id: String,
    kind: ForgeNoticeKind,
    title: String,
    project_name: String,
    project_color_index: u8,
    subtitle: String,
    action_label: String,
    action_has_menu: bool,
    url: Option<String>,
    machine_id: Option<String>,
    session_id: Option<String>,
}

#[derive(Clone)]
struct CachedStatusLane {
    key: String,
    name: String,
    color_index: u8,
    row_indices: Vec<usize>,
}

struct FastHasher(u64);

impl FastHasher {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    const fn new() -> Self {
        Self(Self::OFFSET)
    }

    fn write_u8(&mut self, byte: u8) {
        self.0 ^= byte as u64;
        self.0 = self.0.wrapping_mul(Self::PRIME);
    }

    fn write_bool(&mut self, flag: bool) {
        self.write_u8(u8::from(flag));
    }

    fn write_u64(&mut self, val: u64) {
        for b in val.to_le_bytes() {
            self.write_u8(b);
        }
    }

    fn write_i64(&mut self, val: i64) {
        self.write_u64(val as u64);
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

    const fn finish(self) -> u64 {
        self.0
    }
}

fn row_status_tag(status: RowStatus) -> u8 {
    match status {
        RowStatus::NeedsYou => 1,
        RowStatus::Failed => 2,
        RowStatus::Working => 3,
        RowStatus::Unread => 4,
        RowStatus::Idle => 5,
    }
}

fn notice_kind_tag(kind: ForgeNoticeKind) -> u8 {
    match kind {
        ForgeNoticeKind::PullRequest => 1,
        ForgeNoticeKind::Issue => 2,
        ForgeNoticeKind::Approval => 3,
    }
}

fn fingerprint_projects(projects: &[ProjectSummary]) -> u64 {
    let mut h = FastHasher::new();
    h.write_usize(projects.len());
    for p in projects {
        h.write_str(&p.id);
        h.write_str(&p.name);
        h.write_opt_str(p.group.as_deref());
        h.write_bool(p.pinned);
        h.write_u8(p.color_index);
        h.write_usize(p.active_count);
        h.write_usize(p.needs_you_count);
        h.write_usize(p.machine_count);
    }
    h.finish()
}

fn fingerprint_sessions(sessions: &[SessionRow]) -> u64 {
    let mut h = FastHasher::new();
    h.write_usize(sessions.len());
    for s in sessions {
        h.write_str(&s.id);
        h.write_str(&s.machine_id);
        h.write_str(&s.machine_name);
        h.write_opt_str(s.project_id.as_deref());
        h.write_opt_str(s.project_name.as_deref());
        h.write_opt_str(s.parent_id.as_deref());
        h.write_str(&s.title);
        h.write_u8(u8::from(s.manager));
        h.write_str(&s.agent);
        h.write_u8(row_status_tag(s.status));
        h.write_bool(s.is_running);
        h.write_bool(s.is_idle);
        h.write_i64(s.updated_ms);
        h.write_str(&s.updated_label);
        h.write_usize(s.changed_files);
        h.write_opt_str(s.branch.as_deref());
        h.write_opt_str(s.doing.as_deref());
        h.write_opt_str(s.last_message_preview.as_deref());
        h.write_opt_str(s.last_command.as_deref());
    }
    h.finish()
}

fn fingerprint_forge_notices(notices: &[ForgeNotice]) -> u64 {
    let mut h = FastHasher::new();
    h.write_usize(notices.len());
    for n in notices {
        h.write_str(&n.id);
        h.write_u8(notice_kind_tag(n.kind));
        h.write_str(&n.title);
        h.write_str(&n.project_name);
        h.write_u8(n.project_color_index);
        h.write_str(&n.subtitle);
        h.write_str(&n.action_label);
        h.write_opt_str(n.secondary_action.as_deref());
        h.write_opt_str(n.url.as_deref());
        h.write_bool(n.needs_you);
        h.write_opt_str(n.machine_id.as_deref());
        h.write_opt_str(n.session_id.as_deref());
        h.write_i64(n.updated_ms);
    }
    h.finish()
}

fn opt_arc_ptr_eq<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => Arc::ptr_eq(x, y),
        (None, None) => true,
        _ => false,
    }
}

struct ComputedHomeDerived {
    needs_you_items: Vec<NeedsYouItem>,
    running: Vec<usize>,
    has_any_idle: bool,
    review_idle: Vec<usize>,
    idle_buckets: Vec<(TimeBucket, Vec<usize>)>,
    notice_counts: [usize; 4],
    pr_issue_total: usize,
    filtered_notices: Vec<usize>,
    project_chips: Vec<(String, String)>,
    session_colors: Vec<u8>,
    lanes: Vec<CachedStatusLane>,
    effective_project_filter: Option<String>,
}

fn compute_idle_derived_indices(
    sessions: &[SessionRow],
    idle_order: IdleOrder,
    project_filter: Option<&str>,
    now_ms: i64,
) -> (Vec<usize>, Vec<(TimeBucket, Vec<usize>)>) {
    let filter_trimmed = project_filter.map(str::trim).filter(|s| !s.is_empty());
    let mut review_idle: Vec<usize> = sessions
        .iter()
        .enumerate()
        .filter(|(_, s)| is_session_reviewable_idle(s))
        .filter(|(_, s)| match filter_trimmed {
            None => true,
            Some(target) => s
                .project_name
                .as_deref()
                .is_some_and(|p| p.trim().eq_ignore_ascii_case(target)),
        })
        .map(|(idx, _)| idx)
        .collect();

    review_idle.sort_by(|&ia, &ib| {
        let a = &sessions[ia];
        let b = &sessions[ib];
        match idle_order {
            IdleOrder::Latest => b
                .updated_ms
                .cmp(&a.updated_ms)
                .then_with(|| a.machine_id.cmp(&b.machine_id))
                .then_with(|| a.id.cmp(&b.id)),
            IdleOrder::Oldest => a
                .updated_ms
                .cmp(&b.updated_ms)
                .then_with(|| a.machine_id.cmp(&b.machine_id))
                .then_with(|| a.id.cmp(&b.id)),
        }
    });

    let mut per_bucket: [Vec<usize>; TimeBucket::ALL.len()] = Default::default();
    for &idx in &review_idle {
        let bucket = classify_time_bucket(sessions[idx].updated_ms, now_ms);
        per_bucket[bucket as usize].push(idx);
    }

    let bucket_order = match idle_order {
        IdleOrder::Latest => TimeBucket::ALL,
        IdleOrder::Oldest => TimeBucket::ALL_OLDEST,
    };

    let mut idle_buckets = Vec::with_capacity(bucket_order.len());
    for bucket in bucket_order {
        let slot = bucket as usize;
        let rows = std::mem::take(&mut per_bucket[slot]);
        if !rows.is_empty() {
            idle_buckets.push((bucket, rows));
        }
    }

    (review_idle, idle_buckets)
}

fn compute_filtered_notice_indices(notices: &[ForgeNotice], filter: NoticeFilter) -> Vec<usize> {
    notices
        .iter()
        .enumerate()
        .filter(|(_, n)| match filter {
            NoticeFilter::All => true,
            NoticeFilter::NeedsYou => n.needs_you,
            NoticeFilter::PullRequests => n.kind == ForgeNoticeKind::PullRequest,
            NoticeFilter::Issues => n.kind == ForgeNoticeKind::Issue,
        })
        .map(|(idx, _)| idx)
        .collect()
}

fn compute_derived_home_state(
    projects: &[ProjectSummary],
    sessions: &[SessionRow],
    forge_notices: &[ForgeNotice],
    idle_order: IdleOrder,
    project_filter: Option<&str>,
    notice_filter: NoticeFilter,
    now_ms: i64,
) -> ComputedHomeDerived {
    let mut project_color_by_lower: HashMap<String, u8> = HashMap::with_capacity(projects.len());
    let mut chip_by_lower: HashMap<String, String> = HashMap::with_capacity(projects.len());
    let mut lanes = [("Working", 2), ("Ready to review", 3), ("Done today", 5)]
        .map(|(name, color_index)| CachedStatusLane {
            key: name.to_owned(),
            name: name.to_owned(),
            color_index,
            row_indices: Vec::new(),
        })
        .to_vec();

    for proj in projects {
        let trimmed = proj.name.trim();
        if !trimmed.is_empty() {
            let lower = trimmed.to_ascii_lowercase();
            project_color_by_lower
                .entry(lower.clone())
                .or_insert(proj.color_index);
            chip_by_lower
                .entry(lower)
                .or_insert_with(|| trimmed.to_owned());
        }
    }

    let resolve_color_fast = |name: Option<&str>| -> u8 {
        let Some(trimmed) = name.map(str::trim).filter(|s| !s.is_empty()) else {
            return 0;
        };
        if let Some(&color) = project_color_by_lower.get(&trimmed.to_ascii_lowercase()) {
            color
        } else {
            deterministic_color_index(trimmed)
        }
    };

    let mut notice_counts = [0usize; 4];
    let mut needs_you_items = Vec::new();
    for item in notification_items(sessions, forge_notices) {
        match item {
            NotificationItem::Notice(notice) => {
                let (action_label, action_has_menu) = notice_button_spec(notice);
                needs_you_items.push(NeedsYouItem {
                    id: notice.id.clone(),
                    kind: notice.kind,
                    title: notice.title.clone(),
                    project_name: notice.project_name.clone(),
                    project_color_index: notice.project_color_index,
                    subtitle: notice.subtitle.clone(),
                    action_label,
                    action_has_menu,
                    url: notice.url.clone(),
                    machine_id: notice.machine_id.clone(),
                    session_id: notice.session_id.clone(),
                });
            }
            NotificationItem::Session(row) => {
                let project_name = row
                    .project_name
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&row.machine_name)
                    .to_owned();
                let swatch_idx = resolve_color_fast(Some(&project_name));
                let prompt = session_prompt(row);
                needs_you_items.push(NeedsYouItem {
                    id: format!("approval:{}:{}", row.machine_id, row.id),
                    kind: ForgeNoticeKind::Approval,
                    title: row.overview_title(),
                    project_name,
                    project_color_index: swatch_idx,
                    subtitle: format!(
                        "{} on {} · {prompt}",
                        friendly_agent_name(&row.agent),
                        row.machine_name
                    ),
                    action_label: "Review".to_owned(),
                    action_has_menu: false,
                    url: None,
                    machine_id: Some(row.machine_id.clone()),
                    session_id: Some(row.id.clone()),
                });
            }
        }
    }

    for notice in forge_notices {
        notice_counts[NoticeFilter::All.slot_index()] += 1;
        if notice.needs_you {
            notice_counts[NoticeFilter::NeedsYou.slot_index()] += 1;
        }
        match notice.kind {
            ForgeNoticeKind::PullRequest => {
                notice_counts[NoticeFilter::PullRequests.slot_index()] += 1;
            }
            ForgeNoticeKind::Issue => {
                notice_counts[NoticeFilter::Issues.slot_index()] += 1;
            }
            ForgeNoticeKind::Approval => {}
        }
    }

    let pr_issue_total = notice_counts[NoticeFilter::PullRequests.slot_index()]
        + notice_counts[NoticeFilter::Issues.slot_index()];
    let filtered_notices = compute_filtered_notice_indices(forge_notices, notice_filter);

    let mut running = Vec::new();
    let mut has_any_idle = false;
    let mut session_colors = Vec::with_capacity(sessions.len());

    for (idx, row) in sessions.iter().enumerate() {
        let project_label = row
            .project_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(row.machine_name.as_str());
        let swatch_idx = resolve_color_fast(Some(project_label));
        session_colors.push(swatch_idx);

        if is_session_running(row) {
            running.push(idx);
        } else if is_session_reviewable_idle(row) {
            has_any_idle = true;
            if let Some(name) = row
                .project_name
                .as_deref()
                .map(str::trim)
                .filter(|n| !n.is_empty())
            {
                chip_by_lower
                    .entry(name.to_ascii_lowercase())
                    .or_insert_with(|| name.to_owned());
            }
        }

        let lane = match row.status {
            RowStatus::NeedsYou => continue,
            _ if is_session_running(row) => 0,
            RowStatus::Idle if is_session_reviewable_idle(row) => 1,
            RowStatus::Failed | RowStatus::Unread => 1,
            RowStatus::Idle
                if row.updated_ms > 0
                    && row.updated_ms.div_euclid(86_400_000) == now_ms.div_euclid(86_400_000) =>
            {
                2
            }
            _ => continue,
        };
        lanes[lane].row_indices.push(idx);
    }
    lanes.retain(|lane| !lane.row_indices.is_empty());
    for lane in &mut lanes {
        lane.row_indices
            .sort_by_key(|&idx| std::cmp::Reverse(sessions[idx].updated_ms));
    }

    let mut project_chips: Vec<(String, String)> = chip_by_lower.into_iter().collect();
    project_chips.sort_by(|a, b| a.0.cmp(&b.0));

    let effective_project_filter = project_filter.and_then(|active| {
        project_chips
            .iter()
            .find(|(lower, disp)| disp == active || lower.eq_ignore_ascii_case(active))
            .map(|(_, disp)| disp.clone())
    });

    let (review_idle, idle_buckets) = compute_idle_derived_indices(
        sessions,
        idle_order,
        effective_project_filter.as_deref(),
        now_ms,
    );

    ComputedHomeDerived {
        needs_you_items,
        running,
        has_any_idle,
        review_idle,
        idle_buckets,
        notice_counts,
        pr_issue_total,
        filtered_notices,
        project_chips,
        session_colors,
        lanes,
        effective_project_filter,
    }
}

/// Self-contained stateful GPUI entity rendering the complete Beep Home screen.
pub struct HomeView {
    banner: MeshBanner,
    machines: Arc<[MachineSummary]>,
    projects: Arc<[ProjectSummary]>,
    sessions: Arc<[SessionRow]>,
    usage: Arc<UsageSnapshot>,
    forge_notices: Arc<[ForgeNotice]>,
    pairing_qr: Option<Arc<RenderImage>>,
    pairing_ticket: Option<String>,
    projects_fingerprint: u64,
    sessions_fingerprint: u64,
    notices_fingerprint: u64,
    derived_dirty: bool,
    top_bar_popover: Option<TopBarPopover>,
    needs_filter: Option<ForgeNoticeKind>,
    cached_needs_you_items: Vec<NeedsYouItem>,
    cached_running: Vec<usize>,
    cached_has_any_idle: bool,
    cached_review_idle: Vec<usize>,
    cached_idle_buckets: Vec<(TimeBucket, Vec<usize>)>,
    cached_notice_counts: [usize; 4],
    cached_pr_issue_total: usize,
    cached_filtered_notices: Vec<usize>,
    cached_project_chips: Vec<(String, String)>,
    cached_session_colors: Vec<u8>,
    cached_lanes: Vec<CachedStatusLane>,
    cached_active_reply_placeholder: SharedString,
    idle_bucket_limits: HashMap<TimeBucket, usize>,
    notices_limit: usize,
    lane_limits: HashMap<String, usize>,
    tab: HomeTab,
    board_layout: BoardLayout,
    idle_order: IdleOrder,
    project_filter: Option<String>,
    notice_range: NoticeRange,
    notice_order: IdleOrder,
    notice_filter: NoticeFilter,
    bucket_overrides: HashMap<TimeBucket, bool>,
    selected_review_key: Option<(String, String)>,
    review_index: usize,
    review_closed: bool,
    review_expanded: bool,
    reply_input: Entity<InputState>,
    reply_placeholder: SharedString,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<HomeViewEvent> for HomeView {}

impl Focusable for HomeView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl HomeView {
    /// Creates a new stateful [`HomeView`] with its inline Quick Review reply input wired up.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial_placeholder = SharedString::from("Reply to agent...");
        let placeholder_for_init = initial_placeholder.clone();
        let reply_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder_for_init));

        let reply_sub = cx.subscribe_in(
            &reply_input,
            window,
            |this, _state, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    cx.notify();
                }
                InputEvent::PressEnter { shift, .. } => {
                    if !shift {
                        this.submit_quick_reply(window, cx);
                    }
                }
                InputEvent::Focus | InputEvent::Blur => {}
            },
        );

        Self {
            banner: MeshBanner::default(),
            machines: Arc::from([]),
            projects: Arc::from([]),
            sessions: Arc::from([]),
            usage: Arc::new(UsageSnapshot::default()),
            forge_notices: Arc::from([]),
            pairing_qr: None,
            pairing_ticket: None,
            projects_fingerprint: fingerprint_projects(&[]),
            sessions_fingerprint: fingerprint_sessions(&[]),
            notices_fingerprint: fingerprint_forge_notices(&[]),
            derived_dirty: false,
            top_bar_popover: None,
            needs_filter: None,
            cached_needs_you_items: Vec::new(),
            cached_running: Vec::new(),
            cached_has_any_idle: false,
            cached_review_idle: Vec::new(),
            cached_idle_buckets: Vec::new(),
            cached_notice_counts: [0; 4],
            cached_pr_issue_total: 0,
            cached_filtered_notices: Vec::new(),
            cached_project_chips: Vec::new(),
            cached_session_colors: Vec::new(),
            cached_lanes: Vec::new(),
            cached_active_reply_placeholder: initial_placeholder.clone(),
            idle_bucket_limits: HashMap::new(),
            notices_limit: DEFAULT_NOTICES_LIMIT,
            lane_limits: HashMap::new(),
            tab: HomeTab::Board,
            board_layout: BoardLayout::Review,
            idle_order: IdleOrder::Latest,
            project_filter: None,
            notice_filter: NoticeFilter::All,
            notice_range: NoticeRange::All,
            notice_order: IdleOrder::Latest,
            bucket_overrides: HashMap::new(),
            selected_review_key: None,
            review_index: 0,
            review_closed: false,
            review_expanded: false,
            reply_input,
            reply_placeholder: initial_placeholder,
            focus_handle: cx.focus_handle(),
            _subscriptions: vec![reply_sub],
        }
    }

    pub(crate) fn set_top_bar_popover(
        &mut self,
        popover: Option<TopBarPopover>,
        cx: &mut Context<Self>,
    ) {
        self.top_bar_popover = popover;
        cx.notify();
    }

    /// Synchronizes domain state into [`HomeView`], calling `cx.notify()` strictly when values change.
    pub fn sync_data(&mut self, data: HomeViewData, cx: &mut Context<Self>) {
        let qr_changed = !opt_arc_ptr_eq(&self.pairing_qr, &data.pairing_qr);
        let (new_projects_fp, projects_changed) = if Arc::ptr_eq(&self.projects, &data.projects) {
            (self.projects_fingerprint, false)
        } else {
            let fp = fingerprint_projects(&data.projects);
            let changed = fp != self.projects_fingerprint || *self.projects != *data.projects;
            (fp, changed)
        };
        let (new_sessions_fp, sessions_changed) = if Arc::ptr_eq(&self.sessions, &data.sessions) {
            (self.sessions_fingerprint, false)
        } else {
            let fp = fingerprint_sessions(&data.sessions);
            let changed = fp != self.sessions_fingerprint || *self.sessions != *data.sessions;
            (fp, changed)
        };
        let (new_notices_fp, notices_changed) =
            if Arc::ptr_eq(&self.forge_notices, &data.forge_notices) {
                (self.notices_fingerprint, false)
            } else {
                let fp = fingerprint_forge_notices(&data.forge_notices);
                let changed =
                    fp != self.notices_fingerprint || *self.forge_notices != *data.forge_notices;
                (fp, changed)
            };
        let derived_inputs_changed = projects_changed || sessions_changed || notices_changed;

        let machines_changed =
            !Arc::ptr_eq(&self.machines, &data.machines) && *self.machines != *data.machines;
        let usage_changed = !Arc::ptr_eq(&self.usage, &data.usage) && *self.usage != *data.usage;

        let chrome_changed = qr_changed
            || self.banner != data.banner
            || machines_changed
            || usage_changed
            || self.pairing_ticket != data.pairing_ticket;

        if !derived_inputs_changed && !chrome_changed {
            self.machines = data.machines;
            self.projects = data.projects;
            self.sessions = data.sessions;
            self.usage = data.usage;
            self.forge_notices = data.forge_notices;
            return;
        }

        self.banner = data.banner;
        self.machines = data.machines;
        self.projects = data.projects;
        self.sessions = data.sessions;
        self.usage = data.usage;
        self.forge_notices = data.forge_notices;
        self.pairing_qr = data.pairing_qr;
        self.pairing_ticket = data.pairing_ticket;
        self.projects_fingerprint = new_projects_fp;
        self.sessions_fingerprint = new_sessions_fp;
        self.notices_fingerprint = new_notices_fp;

        if derived_inputs_changed {
            self.derived_dirty = true;
            self.ensure_derived_cache(current_epoch_ms());
        }
        cx.notify();
    }

    /// Convenience wrapper around [`Self::sync_data`] accepting an [`AppSnapshot`] without
    /// cloning unchanged vectors when the snapshot fingerprint matches.
    pub fn sync_snapshot(
        &mut self,
        snapshot: &AppSnapshot,
        pairing_qr: Option<Arc<RenderImage>>,
        pairing_ticket: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let qr_changed = !opt_arc_ptr_eq(&self.pairing_qr, &pairing_qr);
        let new_projects_fp = fingerprint_projects(&snapshot.projects);
        let new_sessions_fp = fingerprint_sessions(&snapshot.sessions);
        let new_notices_fp = fingerprint_forge_notices(&snapshot.forge_notices);

        let projects_changed = new_projects_fp != self.projects_fingerprint
            || self.projects.as_ref() != snapshot.projects.as_slice();
        let sessions_changed = new_sessions_fp != self.sessions_fingerprint
            || self.sessions.as_ref() != snapshot.sessions.as_slice();
        let notices_changed = new_notices_fp != self.notices_fingerprint
            || self.forge_notices.as_ref() != snapshot.forge_notices.as_slice();
        let derived_inputs_changed = projects_changed || sessions_changed || notices_changed;

        let banner_changed = self.banner != snapshot.banner;
        let machines_changed = self.machines.as_ref() != snapshot.machines.as_slice();
        let usage_changed = self.usage.as_ref() != &snapshot.usage;
        let ticket_changed = self.pairing_ticket != pairing_ticket;

        if !derived_inputs_changed
            && !qr_changed
            && !banner_changed
            && !machines_changed
            && !usage_changed
            && !ticket_changed
        {
            return;
        }

        if banner_changed {
            self.banner = snapshot.banner.clone();
        }
        if machines_changed {
            self.machines = Arc::from(snapshot.machines.as_slice());
        }
        if projects_changed {
            self.projects = Arc::from(snapshot.projects.as_slice());
            self.projects_fingerprint = new_projects_fp;
        }
        if sessions_changed {
            self.sessions = Arc::from(snapshot.sessions.as_slice());
            self.sessions_fingerprint = new_sessions_fp;
        }
        if usage_changed {
            self.usage = Arc::new(snapshot.usage.clone());
        }
        if notices_changed {
            self.forge_notices = Arc::from(snapshot.forge_notices.as_slice());
            self.notices_fingerprint = new_notices_fp;
        }
        self.pairing_qr = pairing_qr;
        self.pairing_ticket = pairing_ticket;

        if derived_inputs_changed {
            self.derived_dirty = true;
            self.ensure_derived_cache(current_epoch_ms());
        }
        cx.notify();
    }

    /// Updates only the phone pairing QR image and ticket string.
    pub fn set_pairing(
        &mut self,
        pairing_qr: Option<Arc<RenderImage>>,
        pairing_ticket: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let qr_changed = match (&self.pairing_qr, &pairing_qr) {
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
            (None, None) => false,
            _ => true,
        };
        if !qr_changed && self.pairing_ticket == pairing_ticket {
            return;
        }
        self.pairing_qr = pairing_qr;
        self.pairing_ticket = pairing_ticket;
        cx.notify();
    }

    /// Currently active sub-navigation tab.
    pub const fn active_tab(&self) -> HomeTab {
        self.tab
    }

    /// Switches to `tab`.
    pub fn set_tab(&mut self, tab: HomeTab, cx: &mut Context<Self>) {
        if self.tab != tab {
            self.tab = tab;
            cx.notify();
        }
    }

    /// Currently active `BOARD` layout (`Review` or `Lanes`).
    pub const fn board_layout(&self) -> BoardLayout {
        self.board_layout
    }

    /// Switches `BOARD` layout (`Review` or `Lanes`).
    pub fn set_board_layout(&mut self, layout: BoardLayout, cx: &mut Context<Self>) {
        if self.board_layout != layout {
            self.board_layout = layout;
            cx.notify();
        }
    }

    /// Current idle sort order (`Latest` or `Oldest`).
    pub const fn idle_order(&self) -> IdleOrder {
        self.idle_order
    }

    /// Switches `IDLE` chronological ordering (`Latest` vs `Oldest`).
    pub fn set_idle_order(&mut self, order: IdleOrder, cx: &mut Context<Self>) {
        if self.idle_order != order {
            self.idle_order = order;
            if self.derived_dirty {
                self.ensure_derived_cache(current_epoch_ms());
            } else {
                self.rebuild_idle_derived(current_epoch_ms());
            }
            cx.notify();
        }
    }

    fn order_notices(&mut self, now: i64) {
        let notices = &self.forge_notices;
        self.cached_filtered_notices
            .retain(|&idx| self.notice_range.includes(notices[idx].updated_ms, now));
        self.cached_filtered_notices.sort_by(|&a, &b| {
            let order = notices[a].updated_ms.cmp(&notices[b].updated_ms);
            match self.notice_order {
                IdleOrder::Latest => order.reverse(),
                IdleOrder::Oldest => order,
            }
        });
    }

    fn refresh_notice_list(&mut self, cx: &mut Context<Self>) {
        self.notices_limit = DEFAULT_NOTICES_LIMIT;
        self.cached_filtered_notices =
            compute_filtered_notice_indices(&self.forge_notices, self.notice_filter);
        self.order_notices(current_epoch_ms());
        cx.notify();
    }

    /// Active filter on the `PRS AND ISSUES` tab.
    pub const fn notice_filter(&self) -> NoticeFilter {
        self.notice_filter
    }

    /// Switches the active `PRS AND ISSUES` notice filter and resets the visible notice limit.
    pub fn set_notice_filter(&mut self, filter: NoticeFilter, cx: &mut Context<Self>) {
        if self.notice_filter != filter {
            self.notice_filter = filter;
            self.refresh_notice_list(cx);
        }
    }

    /// Cycles the `IDLE` project filter button across `All projects` and active project names.
    pub fn cycle_project_filter(&mut self, cx: &mut Context<Self>) {
        if self.derived_dirty {
            self.ensure_derived_cache(current_epoch_ms());
        }
        if self.cached_project_chips.is_empty() {
            self.project_filter = None;
            cx.notify();
            return;
        }

        self.project_filter =
            match self.project_filter.as_deref() {
                None => Some(self.cached_project_chips[0].1.clone()),
                Some(current) => match self.cached_project_chips.iter().position(|(lower, disp)| {
                    disp == current || lower.eq_ignore_ascii_case(current)
                }) {
                    Some(idx) if idx + 1 < self.cached_project_chips.len() => {
                        Some(self.cached_project_chips[idx + 1].1.clone())
                    }
                    _ => None,
                },
            };
        self.idle_bucket_limits.clear();
        self.review_index = 0;
        self.selected_review_key = None;
        self.rebuild_idle_derived(current_epoch_ms());
        cx.notify();
    }

    /// Toggles expand/collapse state for a [`TimeBucket`] header in the `IDLE` list.
    pub fn toggle_bucket(
        &mut self,
        bucket: TimeBucket,
        active_bucket: Option<TimeBucket>,
        cx: &mut Context<Self>,
    ) {
        let currently_open = self.is_bucket_expanded(bucket, active_bucket);
        if currently_open {
            self.idle_bucket_limits.remove(&bucket);
        }
        self.bucket_overrides.insert(bucket, !currently_open);
        cx.notify();
    }

    /// Steps the inline Quick Review deck forward (`1`) or backward (`-1`) with wrap-around,
    /// automatically unfolding the destination session's time bucket.
    pub fn step_review(&mut self, delta: isize, cx: &mut Context<Self>) {
        let now_ms = current_epoch_ms();
        if self.derived_dirty {
            self.ensure_derived_cache(now_ms);
        }
        if self.cached_review_idle.is_empty() {
            return;
        }

        let current = self.resolved_cached_review_index();
        let next_idx = step_review_index(current, self.cached_review_idle.len(), delta);
        let target_session_idx = self.cached_review_idle[next_idx];
        let target = &self.sessions[target_session_idx];
        let bucket = classify_time_bucket(target.updated_ms, now_ms);
        let machine_id = target.machine_id.clone();
        let session_id = target.id.clone();
        let placeholder = SharedString::from(format!(
            "Reply to {}...",
            friendly_agent_name(&target.agent)
        ));

        self.review_closed = false;
        self.review_index = next_idx;
        self.selected_review_key = Some((machine_id, session_id));
        self.cached_active_reply_placeholder = placeholder;
        self.bucket_overrides.insert(bucket, true);
        cx.notify();
    }

    fn is_bucket_expanded(&self, bucket: TimeBucket, active_bucket: Option<TimeBucket>) -> bool {
        if let Some(&explicit) = self.bucket_overrides.get(&bucket) {
            return explicit;
        }
        bucket.default_expanded() || active_bucket == Some(bucket)
    }

    fn ensure_derived_cache(&mut self, now_ms: i64) {
        if !self.derived_dirty {
            return;
        }
        let computed = compute_derived_home_state(
            &self.projects,
            &self.sessions,
            &self.forge_notices,
            self.idle_order,
            self.project_filter.as_deref(),
            self.notice_filter,
            now_ms,
        );
        if self.project_filter != computed.effective_project_filter {
            self.idle_bucket_limits.clear();
            self.project_filter = computed.effective_project_filter;
        }
        self.cached_needs_you_items = computed.needs_you_items;
        self.cached_running = computed.running;
        self.cached_has_any_idle = computed.has_any_idle;
        self.cached_review_idle = computed.review_idle;
        self.cached_idle_buckets = computed.idle_buckets;
        self.cached_notice_counts = computed.notice_counts;
        self.cached_pr_issue_total = computed.pr_issue_total;
        self.cached_filtered_notices = computed.filtered_notices;
        self.order_notices(now_ms);
        self.cached_project_chips = computed.project_chips;
        self.cached_session_colors = computed.session_colors;
        self.cached_lanes = computed.lanes;
        self.derived_dirty = false;
        self.reconcile_review_selection();
    }

    fn rebuild_idle_derived(&mut self, now_ms: i64) {
        let (review_idle, idle_buckets) = compute_idle_derived_indices(
            &self.sessions,
            self.idle_order,
            self.project_filter.as_deref(),
            now_ms,
        );
        self.cached_review_idle = review_idle;
        self.cached_idle_buckets = idle_buckets;
        self.reconcile_review_selection();
    }

    fn resolved_cached_review_index(&self) -> usize {
        if self.cached_review_idle.is_empty() {
            return 0;
        }
        if let Some((ref m_id, ref s_id)) = self.selected_review_key
            && let Some(pos) = self.cached_review_idle.iter().position(|&idx| {
                self.sessions
                    .get(idx)
                    .is_some_and(|s| &s.machine_id == m_id && &s.id == s_id)
            })
        {
            return pos;
        }
        clamp_review_index(self.review_index, self.cached_review_idle.len())
    }

    fn reconcile_review_selection(&mut self) {
        if self.cached_review_idle.is_empty() {
            self.review_index = 0;
            self.selected_review_key = None;
            self.cached_active_reply_placeholder = SharedString::from("Reply to agent...");
            return;
        }

        let idx = self.resolved_cached_review_index();
        let session_idx = self.cached_review_idle[idx];
        let row = &self.sessions[session_idx];
        self.review_index = idx;
        self.selected_review_key = Some((row.machine_id.clone(), row.id.clone()));
        self.cached_active_reply_placeholder =
            SharedString::from(format!("Reply to {}...", friendly_agent_name(&row.agent)));
    }

    fn submit_quick_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.reply_input.read(cx).value().trim().to_owned();
        if text.is_empty() || self.review_closed {
            return;
        }

        if self.derived_dirty {
            self.ensure_derived_cache(current_epoch_ms());
        }

        let target = self
            .cached_review_idle
            .get(self.review_index)
            .and_then(|&session_idx| self.sessions.get(session_idx))
            .map(|row| (row.machine_id.clone(), row.id.clone()));

        let Some((machine_id, session_id)) = target else {
            return;
        };

        self.reply_input
            .update(cx, |state, cx| state.clean(window, cx));
        cx.emit(HomeViewEvent::QuickReply {
            machine_id,
            session_id,
            text,
        });
        cx.notify();
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tab != HomeTab::Board || self.board_layout != BoardLayout::Review {
            return;
        }
        if self
            .reply_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            return;
        }
        let m = event.keystroke.modifiers;
        if m.platform || m.control || m.alt {
            return;
        }
        match event.keystroke.key.as_str() {
            "left" if !m.shift => self.step_review(-1, cx),
            "right" if !m.shift => self.step_review(1, cx),
            "e" | "E" if !self.review_closed && !self.cached_review_idle.is_empty() => {
                self.review_expanded = !self.review_expanded;
                cx.notify();
            }
            "escape" if self.review_expanded => {
                self.review_expanded = false;
                cx.notify();
            }
            _ => {}
        }
    }

    fn render_top_header(&self, palette: &BeepPalette, cx: &Context<Self>) -> AnyElement {
        let palette = *palette;
        let date_str = format_today_date();

        let left = div()
            .flex()
            .items_baseline()
            .gap(px(10.0))
            .min_w_0()
            .child(
                div()
                    .font_family(sans_font())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.0))
                    .text_color(palette.fg)
                    .child("Home"),
            )
            .child(
                div()
                    .truncate()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(date_str)),
            );

        let toggle = |popover| -> TopBarAction {
            let view = cx.entity().downgrade();
            Rc::new(move |_, cx| {
                let _ = view.update(cx, |_, cx| cx.emit(HomeViewEvent::TogglePopover(popover)));
            })
        };
        let right = render_top_bar_right_cluster(
            &TopBarCluster {
                usage: Some(&self.usage),
                bell_count: self.cached_needs_you_items.len(),
                usage_open: self.top_bar_popover == Some(TopBarPopover::Usage),
                notifications_open: self.top_bar_popover == Some(TopBarPopover::Notifications),
                on_toggle_usage: toggle(TopBarPopover::Usage),
                on_toggle_notifications: toggle(TopBarPopover::Notifications),
            },
            &palette,
        );

        div()
            .id("home-top-header")
            .h(px(HOME_TOP_HEADER_HEIGHT_PX))
            .flex_shrink_0()
            .w_full()
            .px(px(16.0))
            .bg(if palette.dark {
                palette.bg_sidebar
            } else {
                palette.bg_base
            })
            .window_control_area(WindowControlArea::Drag)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(left)
            .child(right)
            .into_any_element()
    }

    fn render_machine_strip(&self, palette: &BeepPalette, cx: &Context<Self>) -> AnyElement {
        let palette = *palette;
        let ctl_fill = home_ctl_fill(&palette);
        let ctl_fill_hi = home_ctl_fill_hi(&palette);

        let mut row = div()
            .id("home-machine-strip")
            .min_h(px(HOME_MACHINE_STRIP_HEIGHT_PX))
            .flex_shrink_0()
            .w_full()
            .px(px(16.0))
            .pt(px(10.0))
            .overflow_x_scroll()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0));

        if self.machines.is_empty() {
            let banner_text = match &self.banner {
                MeshBanner::Opening => "Connecting to your machines...",
                MeshBanner::Unpaired => "Unpaired desktop controller",
                MeshBanner::Failed(err) => err.as_str(),
                MeshBanner::Ready { .. } => "No paired machines",
            };
            let banner_dot = match &self.banner {
                MeshBanner::Opening | MeshBanner::Unpaired => palette.warn,
                MeshBanner::Failed(_) => palette.err,
                MeshBanner::Ready { .. } => palette.dim,
            };
            return row
                .child(
                    div()
                        .h(px(CTL_HEIGHT_PX))
                        .px(px(9.0))
                        .rounded(px(RADIUS_SM))
                        .bg(ctl_fill)
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .w(px(7.0))
                                .h(px(7.0))
                                .rounded_full()
                                .flex_shrink_0()
                                .bg(banner_dot),
                        )
                        .child(
                            div()
                                .whitespace_nowrap()
                                .font_family(mono_font())
                                .font_weight(FontWeight::NORMAL)
                                .text_size(px(11.0))
                                .text_color(palette.muted)
                                .child(SharedString::from(banner_text.to_owned())),
                        ),
                )
                .into_any_element();
        }

        for machine in self.machines.iter() {
            let machine_id = machine.id.clone();
            let online = machine.online;
            let dot_color = if online { palette.ok } else { palette.dim };
            let stats_label = format_machine_strip_stats(machine);

            let item = div()
                .id(ElementId::Name(SharedString::from(format!(
                    "home-mstrip-{}",
                    machine.id
                ))))
                .h(px(CTL_HEIGHT_PX))
                .px(px(9.0))
                .rounded(px(RADIUS_SM))
                .bg(ctl_fill)
                .flex_shrink_0()
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(move |s| s.bg(ctl_fill_hi))
                .flex()
                .items_center()
                .gap(px(8.0))
                .on_click(cx.listener(move |_this, _, _, cx| {
                    cx.emit(HomeViewEvent::OpenMachine(machine_id.clone()));
                }))
                .child(
                    div()
                        .w(px(7.0))
                        .h(px(7.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(dot_color),
                )
                .child(
                    div()
                        .whitespace_nowrap()
                        .font_family(sans_font())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(12.0))
                        .text_color(if online { palette.fg } else { palette.muted })
                        .child(SharedString::from(machine.name.clone())),
                )
                .child(
                    div()
                        .whitespace_nowrap()
                        .font_family(mono_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(11.0))
                        .text_color(if online { palette.muted } else { palette.dim })
                        .child(SharedString::from(stats_label)),
                );

            row = row.child(item);
        }

        row.into_any_element()
    }

    fn render_sub_nav_bar(&self, palette: &BeepPalette, cx: &Context<Self>) -> AnyElement {
        let palette = *palette;
        let ctl_fill = home_ctl_fill(&palette);
        let ctl_fill_hi = home_ctl_fill_hi(&palette);
        let pr_issue_total = self.cached_pr_issue_total;

        let tabs_spec: [(HomeTab, Option<usize>); 3] = [
            (HomeTab::Board, None),
            (
                HomeTab::PrsAndIssues,
                (pr_issue_total > 0).then_some(pr_issue_total),
            ),
            (HomeTab::Machines, None),
        ];

        let mut left_tabs = div().flex().items_center().gap(px(2.0));

        for (tab_variant, count_opt) in tabs_spec {
            let active = self.tab == tab_variant;
            let tab_id = match tab_variant {
                HomeTab::Board => "home-tab-board",
                HomeTab::PrsAndIssues => "home-tab-prs",
                HomeTab::Machines => "home-tab-machines",
            };

            let mut btn = div()
                .id(tab_id)
                .h(px(CTL_HEIGHT_PX))
                .px(px(9.0))
                .rounded(px(RADIUS_SM))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(5.0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_tab(tab_variant, cx);
                }))
                .child(
                    div()
                        .font_family(mono_font())
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(10.5))
                        .text_color(if active { palette.fg } else { palette.muted })
                        .child(tab_variant.label()),
                );

            if let Some(count) = count_opt {
                btn = btn.child(
                    div()
                        .font_family(mono_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(10.5))
                        .text_color(if active { palette.muted } else { palette.dim })
                        .child(SharedString::from(count.to_string())),
                );
            }

            if active {
                btn = btn.bg(ctl_fill_hi);
            } else {
                btn = btn.hover(move |s| s.bg(ctl_fill).text_color(palette.fg));
            }

            left_tabs = left_tabs.child(btn);
        }

        let mut bar = div()
            .h(px(HOME_TAB_BAR_HEIGHT_PX))
            .flex_shrink_0()
            .w_full()
            .px(px(16.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(left_tabs);

        let has_board_sessions = !self.cached_needs_you_items.is_empty()
            || !self.cached_running.is_empty()
            || self.cached_has_any_idle;
        if self.tab == HomeTab::Board && has_board_sessions {
            let toggle = div()
                .h(px(CTL_HEIGHT_PX))
                .rounded(px(RADIUS_SM))
                .bg(ctl_fill)
                .flex()
                .items_center()
                .child(self.render_board_mode_pill(BoardLayout::Review, &palette, cx))
                .child(self.render_board_mode_pill(BoardLayout::Lanes, &palette, cx));
            bar = bar.child(toggle);
        }

        bar.into_any_element()
    }

    fn render_board_mode_pill(
        &self,
        mode: BoardLayout,
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let active = self.board_layout == mode;
        let id = match mode {
            BoardLayout::Review => "home-layout-review",
            BoardLayout::Lanes => "home-layout-lanes",
        };

        let mut pill = div()
            .id(id)
            .h(px(CTL_HEIGHT_PX))
            .px(px(10.0))
            .rounded(px(RADIUS_SM))
            .cursor_pointer()
            .flex()
            .items_center()
            .font_family(mono_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(11.5))
            .text_color(if active { palette.fg } else { palette.muted })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_board_layout(mode, cx);
            }))
            .child(mode.label());

        if active {
            pill = pill
                .bg(home_ctl_fill_hi(&palette))
                .border_1()
                .border_color(palette.fg.opacity(0.24));
        } else {
            pill = pill.hover(move |s| s.text_color(palette.fg));
        }

        pill.into_any_element()
    }

    fn render_board_review(
        &self,
        now_ms: i64,
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = *palette;

        if self.cached_needs_you_items.is_empty()
            && self.cached_running.is_empty()
            && !self.cached_has_any_idle
        {
            return self.render_board_empty(&palette, cx);
        }

        let mut content = div()
            .w_full()
            .px(px(16.0))
            .pt(px(8.0))
            .pb(px(18.0))
            .flex()
            .flex_col()
            .gap(px(16.0));

        if !self.cached_needs_you_items.is_empty() {
            content = content.child(self.render_needs_you_section(
                &self.cached_needs_you_items,
                &palette,
                cx,
            ));
        }

        let active_idx = clamp_review_index(self.review_index, self.cached_review_idle.len());
        let active_review_session_idx = (!self.review_closed)
            .then(|| self.cached_review_idle.get(active_idx).copied())
            .flatten();
        let active_review = active_review_session_idx.and_then(|idx| self.sessions.get(idx));
        let active_bucket = active_review.map(|s| classify_time_bucket(s.updated_ms, now_ms));

        let deck_element =
            active_review_session_idx
                .zip(active_review)
                .map(|(session_idx, review_row)| {
                    let color_idx = self
                        .cached_session_colors
                        .get(session_idx)
                        .copied()
                        .unwrap_or(0);
                    self.render_quick_review_deck(
                        review_row,
                        color_idx,
                        active_idx,
                        self.cached_review_idle.len(),
                        now_ms,
                        &palette,
                        cx,
                    )
                });

        let has_running = !self.cached_running.is_empty();

        if self.review_expanded
            && let Some(deck) = deck_element
        {
            content = content.child(deck);
            let mut lower = div()
                .w_full()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(22.0));
            if has_running {
                lower = lower.child(
                    div()
                        .w(px(HOME_REVIEW_LEFT_WIDTH_PX))
                        .flex_shrink_0()
                        .child(self.render_running_section(&self.cached_running, &palette, cx)),
                );
            }
            lower = lower.child(self.render_idle_column(
                active_review.map(|r| (r.machine_id.as_str(), r.id.as_str())),
                active_bucket,
                now_ms,
                &palette,
                cx,
            ));
            content = content.child(lower);
        } else {
            let show_left_side = deck_element.is_some() || has_running;
            let right_col = self.render_idle_column(
                active_review.map(|r| (r.machine_id.as_str(), r.id.as_str())),
                active_bucket,
                now_ms,
                &palette,
                cx,
            );

            if show_left_side {
                let mut left_col = div()
                    .w(px(HOME_REVIEW_LEFT_WIDTH_PX))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(16.0));
                if let Some(deck) = deck_element {
                    left_col = left_col.child(deck);
                }
                if has_running {
                    left_col = left_col.child(self.render_running_section(
                        &self.cached_running,
                        &palette,
                        cx,
                    ));
                }
                content = content.child(
                    div()
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(22.0))
                        .child(left_col)
                        .child(right_col),
                );
            } else {
                content = content.child(right_col);
            }
        }

        div()
            .id("home-board-review-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .child(content)
            .into_any_element()
    }

    fn render_needs_you_section(
        &self,
        items: &[NeedsYouItem],
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let row_hover = home_row_hover_bg(&palette);
        let ctl_fill = home_ctl_fill(&palette);
        let ctl_fill_hi = home_ctl_fill_hi(&palette);

        let active = self
            .needs_filter
            .filter(|kind| items.iter().any(|item| item.kind == *kind));
        let mut filters = div().flex().items_center().gap(px(3.)).text_size(px(11.));
        for (label, kind) in [
            ("All", None),
            ("Agents", Some(ForgeNoticeKind::Approval)),
            ("PRs", Some(ForgeNoticeKind::PullRequest)),
            ("Issues", Some(ForgeNoticeKind::Issue)),
        ] {
            let count = items
                .iter()
                .filter(|i| kind.is_none_or(|k| k == i.kind))
                .count();
            let mut pill = div()
                .id(label)
                .px(px(7.))
                .py(px(4.))
                .rounded(px(3.))
                .text_color(if count == 0 { palette.dim } else { palette.fg })
                .child(format!("{label} {count}"));
            if active == kind {
                pill = pill.bg(ctl_fill_hi);
            }
            if count > 0 {
                pill = pill
                    .cursor_pointer()
                    .hover(move |s| s.bg(ctl_fill))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.needs_filter = kind;
                        cx.notify();
                    }));
            }
            filters = filters.child(pill);
        }
        let mut container = home_card(&palette)
            .id((
                "needs-queue",
                active.map_or(0, |k| notice_kind_tag(k) as usize),
            ))
            .h(px(3. * 52. + 10.))
            .flex_shrink_0()
            .overflow_y_scroll()
            .w_full()
            .p(px(4.0))
            .flex()
            .flex_col();

        for (idx, item) in items
            .iter()
            .filter(|i| active.is_none_or(|k| k == i.kind))
            .enumerate()
        {
            let notice_id = item.id.clone();
            let url = item.url.clone();
            let machine_id = item.machine_id.clone();
            let session_id = item.session_id.clone();

            let row_notice_id = notice_id.clone();
            let row_url = url.clone();
            let row_machine = machine_id.clone();
            let row_session = session_id.clone();

            let swatch = home_swatch_color(item.project_color_index);
            let sub_text = if item.subtitle.trim().is_empty() {
                item.project_name.clone()
            } else {
                format!("{} · {}", item.project_name, item.subtitle)
            };

            let approval = item.kind == ForgeNoticeKind::Approval;
            let mut action_btn = div()
                .id(ElementId::Name(SharedString::from(format!(
                    "home-needs-act-{idx}"
                ))))
                .h(px(CTL_HEIGHT_PX))
                .px(px(10.0))
                .rounded(px(RADIUS_SM))
                .bg(ctl_fill)
                .cursor_pointer()
                .hover(move |s| s.bg(ctl_fill_hi))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(5.0))
                .font_family(mono_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(11.5))
                .text_color(palette.fg)
                .on_click(cx.listener(move |_this, _, _, cx| {
                    cx.stop_propagation();
                    if approval && let (Some(machine), Some(session)) = (&machine_id, &session_id) {
                        cx.emit(HomeViewEvent::ReviewQuestion {
                            machine: machine.clone(),
                            session: session.clone(),
                        });
                        return;
                    }
                    cx.emit(HomeViewEvent::NoticeAction {
                        notice_id: notice_id.clone(),
                        url: url.clone(),
                        machine_id: machine_id.clone(),
                        session_id: session_id.clone(),
                    });
                }))
                .child(SharedString::from(if approval {
                    "Review".to_string()
                } else {
                    item.action_label.clone()
                }));

            if item.action_has_menu {
                action_btn = action_btn.child(icons::render_glyph(
                    icons::UiGlyph::ChevronDown,
                    9.0,
                    palette.muted,
                ));
            }

            let row = div()
                .id(ElementId::Name(SharedString::from(format!(
                    "home-needs-row-{idx}"
                ))))
                .h(px(52.))
                .flex_shrink_0()
                .w_full()
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(RADIUS_SM))
                .cursor_pointer()
                .hover(move |s| s.bg(row_hover))
                .flex()
                .items_center()
                .gap(px(10.0))
                .on_click(cx.listener(move |_this, _, _, cx| {
                    if let (Some(m), Some(s)) = (row_machine.as_ref(), row_session.as_ref()) {
                        cx.emit(HomeViewEvent::OpenSession {
                            machine_id: m.clone(),
                            session_id: s.clone(),
                        });
                    } else {
                        cx.emit(HomeViewEvent::NoticeAction {
                            notice_id: row_notice_id.clone(),
                            url: row_url.clone(),
                            machine_id: row_machine.clone(),
                            session_id: row_session.clone(),
                        });
                    }
                }))
                .child(render_notice_kind_glyph(item.kind, &palette))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .font_family(sans_font())
                                .font_weight(FontWeight::MEDIUM)
                                .text_size(px(13.0))
                                .line_height(px(18.0))
                                .text_color(palette.fg)
                                .child(SharedString::from(item.title.clone())),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .min_w_0()
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded(px(RADIUS_SM))
                                        .flex_shrink_0()
                                        .bg(swatch),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(mono_font())
                                        .font_weight(FontWeight::NORMAL)
                                        .text_size(px(11.0))
                                        .text_color(palette.muted)
                                        .child(SharedString::from(sub_text)),
                                ),
                        ),
                )
                .child(action_btn);

            container = container.child(row);
        }

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(7.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(render_micro_section_header(
                        "NEEDS YOU",
                        items.len(),
                        Some(palette.hot),
                        &palette,
                    ))
                    .child(filters),
            )
            .child(container)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_quick_review_deck(
        &self,
        row: &SessionRow,
        project_color_index: u8,
        idx: usize,
        total: usize,
        now_ms: i64,
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let indigo = linear_indigo();
        let ctl_fill = home_ctl_fill(&palette);
        let ctl_fill_hi = home_ctl_fill_hi(&palette);
        let has_reply_text = !self.reply_input.read(cx).value().trim().is_empty();
        let expanded = self.review_expanded;

        let pop_machine = row.machine_id.clone();
        let pop_session = row.id.clone();
        let open_machine = row.machine_id.clone();
        let open_session = row.id.clone();
        let title_machine = row.machine_id.clone();
        let title_session = row.id.clone();

        let close_machine = row.machine_id.clone();
        let close_id = row.id.clone();
        let close_btn = div()
            .id("home-deck-close")
            .h(px(22.0))
            .px(px(7.0))
            .rounded(px(RADIUS_SM))
            .cursor_pointer()
            .hover(move |s| s.bg(ctl_fill).text_color(palette.fg))
            .flex()
            .items_center()
            .font_family(mono_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(11.5))
            .text_color(palette.muted)
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(HomeViewEvent::CloseSession {
                    machine_id: close_machine.clone(),
                    session_id: close_id.clone(),
                });
            }))
            .child("Close");

        let back_btn = div()
            .id("home-deck-back")
            .h(px(22.0))
            .px(px(8.0))
            .rounded(px(RADIUS_SM))
            .bg(ctl_fill)
            .cursor_pointer()
            .hover(move |s| s.bg(ctl_fill_hi))
            .flex()
            .items_center()
            .gap(px(6.0))
            .font_family(mono_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(11.5))
            .text_color(palette.fg)
            .on_click(cx.listener(|this, _, _, cx| {
                this.step_review(-1, cx);
            }))
            .child("Back")
            .child(render_deck_kbd("←", &palette));

        let next_btn = div()
            .id("home-deck-next")
            .h(px(22.0))
            .px(px(8.0))
            .rounded(px(RADIUS_SM))
            .bg(ctl_fill)
            .cursor_pointer()
            .hover(move |s| s.bg(ctl_fill_hi))
            .flex()
            .items_center()
            .gap(px(6.0))
            .font_family(mono_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(11.5))
            .text_color(palette.fg)
            .on_click(cx.listener(|this, _, _, cx| {
                this.step_review(1, cx);
            }))
            .child("Next")
            .child(render_deck_kbd("→", &palette));

        let expand_label = if expanded { "Collapse" } else { "Expand" };
        let expand_btn = div()
            .id("home-deck-expand")
            .h(px(22.0))
            .px(px(7.0))
            .rounded(px(RADIUS_SM))
            .cursor_pointer()
            .hover(move |s| s.bg(ctl_fill).text_color(palette.fg))
            .flex()
            .items_center()
            .gap(px(5.0))
            .font_family(mono_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(11.0))
            .text_color(palette.muted)
            .on_click(cx.listener(|this, _, _, cx| {
                this.review_expanded = !this.review_expanded;
                cx.notify();
            }))
            .child(expand_label)
            .child(render_deck_kbd("E", &palette));

        let pop_btn = div()
            .id("home-deck-popout")
            .w(px(22.0))
            .h(px(22.0))
            .rounded(px(RADIUS_SM))
            .cursor_pointer()
            .hover(move |s| s.bg(ctl_fill))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(move |_this, _, _, cx| {
                cx.emit(HomeViewEvent::OpenSession {
                    machine_id: pop_machine.clone(),
                    session_id: pop_session.clone(),
                });
            }))
            .child(icons::render_glyph(
                icons::UiGlyph::ExternalLink,
                12.0,
                palette.muted,
            ));

        let top_controls = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .child(close_btn)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(back_btn)
                    .child(next_btn)
                    .child(expand_btn)
                    .child(pop_btn),
            );

        let progress_ratio = if total == 0 {
            0.0
        } else {
            ((idx + 1) as f32 / total as f32).clamp(0.04, 1.0)
        };
        let progress_bar = div()
            .w_full()
            .h(px(2.0))
            .rounded(px(1.0))
            .bg(palette.fg.opacity(0.09))
            .child(
                div()
                    .h_full()
                    .w(gpui_kit::relative(progress_ratio))
                    .rounded(px(1.0))
                    .bg(indigo),
            );

        let project_label = row
            .project_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(row.machine_name.as_str());
        let project_swatch = home_swatch_color(project_color_index);

        let right_meta = if row.changed_files > 0 {
            format!(
                "{} changed · {}",
                row.changed_files,
                session_time_label(row, now_ms)
            )
        } else {
            session_time_label(row, now_ms)
        };

        let project_row = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .min_w_0()
                    .child(
                        div()
                            .w(px(14.0))
                            .h(px(10.0))
                            .rounded(px(2.0))
                            .flex_shrink_0()
                            .bg(project_swatch),
                    )
                    .child(
                        div()
                            .truncate()
                            .font_family(mono_font())
                            .font_weight(FontWeight::NORMAL)
                            .text_size(px(11.0))
                            .text_color(palette.muted)
                            .child(SharedString::from(project_label.to_owned())),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(right_meta)),
            );

        let title_el = div()
            .id("home-deck-title")
            .w_full()
            .cursor_pointer()
            .hover(move |s| s.text_color(palette.fg.opacity(0.86)))
            .font_family(sans_font())
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(if expanded { 18.0 } else { 16.0 }))
            .line_height(px(if expanded { 24.0 } else { 22.0 }))
            .text_color(palette.fg)
            .on_click(cx.listener(move |_this, _, _, cx| {
                cx.emit(HomeViewEvent::OpenSession {
                    machine_id: title_machine.clone(),
                    session_id: title_session.clone(),
                });
            }))
            .child(SharedString::from(row.overview_title()));

        let preview_raw = row
            .last_message_preview
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| row.doing.as_deref().filter(|s| !s.trim().is_empty()))
            .unwrap_or("Turn finished. Ready for your review or follow-up reply.");
        let preview_clamped = if expanded {
            clamp_preview_text(preview_raw, 1400, 14)
        } else {
            clamp_preview_text(preview_raw, 300, 4)
        };

        let mut preview_block = div()
            .w_full()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .w_full()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(13.5))
                    .line_height(px(20.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(preview_clamped)),
            );

        if expanded {
            let agent_name = friendly_agent_name(&row.agent);
            preview_block = preview_block.child(
                div()
                    .w_full()
                    .pt(px(4.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .font_family(mono_font())
                            .text_size(px(11.0))
                            .text_color(palette.dim)
                            .child(SharedString::from(format!("Last reply · {agent_name}"))),
                    )
                    .child(
                        div()
                            .id("home-deck-open-expanded")
                            .h(px(22.0))
                            .px(px(8.0))
                            .rounded(px(RADIUS_SM))
                            .bg(ctl_fill)
                            .cursor_pointer()
                            .hover(move |s| s.bg(ctl_fill_hi))
                            .flex()
                            .items_center()
                            .font_family(mono_font())
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(11.5))
                            .text_color(palette.fg)
                            .on_click(cx.listener(move |_this, _, _, cx| {
                                cx.emit(HomeViewEvent::OpenSession {
                                    machine_id: open_machine.clone(),
                                    session_id: open_session.clone(),
                                });
                            }))
                            .child("Open session"),
                    ),
            );
        }

        let send_bg = if has_reply_text {
            indigo
        } else {
            indigo.opacity(0.45)
        };
        let send_btn = div()
            .id("home-deck-send")
            .h(px(24.0))
            .px(px(9.0))
            .rounded(px(RADIUS_SM))
            .bg(send_bg)
            .cursor_pointer()
            .hover(move |s| {
                s.bg(if has_reply_text {
                    indigo.opacity(0.9)
                } else {
                    indigo.opacity(0.55)
                })
            })
            .flex_shrink_0()
            .flex()
            .items_center()
            .font_family(mono_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(11.5))
            .text_color(Hsla::from(rgb(0xFFFFFF)))
            .on_click(cx.listener(|this, _, window, cx| {
                this.submit_quick_reply(window, cx);
            }))
            .child("Send");

        let reply_footer = div()
            .w_full()
            .pt(px(2.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(CTL_HEIGHT_PX))
                    .px(px(8.0))
                    .rounded(px(RADIUS_SM))
                    .bg(palette.fg.opacity(0.05))
                    .flex()
                    .items_center()
                    .child(
                        Input::new(&self.reply_input)
                            .xsmall()
                            .appearance(false)
                            .cleanable(true)
                            .w_full()
                            .font_family(sans_font())
                            .text_size(px(12.5))
                            .text_color(palette.fg),
                    ),
            )
            .child(send_btn);

        let card = home_card(&palette)
            .w_full()
            .min_h(px(if expanded { 320.0 } else { 232.0 }))
            .px(px(if expanded { 20.0 } else { 16.0 }))
            .py(px(if expanded { 18.0 } else { 14.0 }))
            .flex()
            .flex_col()
            .gap(px(if expanded { 14.0 } else { 12.0 }))
            .child(top_controls)
            .child(progress_bar)
            .child(project_row)
            .child(title_el)
            .child(preview_block)
            .child(reply_footer);

        let header_title = format!("{} OF {}", idx + 1, total);

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(7.0))
            .child(
                div()
                    .font_family(mono_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(10.5))
                    .text_color(palette.dim)
                    .child(SharedString::from(header_title)),
            )
            .child(card)
            .into_any_element()
    }

    fn render_running_section(
        &self,
        running_indices: &[usize],
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = *palette;

        let mut list = div().w_full().flex().flex_col().gap(px(8.0));

        for &session_idx in running_indices {
            if let Some(row) = self.sessions.get(session_idx) {
                let color_idx = self
                    .cached_session_colors
                    .get(session_idx)
                    .copied()
                    .unwrap_or(0);
                list = list.child(self.render_running_card(row, color_idx, &palette, cx));
            }
        }

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(7.0))
            .child(render_micro_section_header(
                "RUNNING",
                running_indices.len(),
                None,
                &palette,
            ))
            .child(list)
            .into_any_element()
    }

    fn render_running_card(
        &self,
        row: &SessionRow,
        project_color_index: u8,
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let card_hover = home_card_hover_bg(&palette);
        let machine_id = row.machine_id.clone();
        let session_id = row.id.clone();
        let project_swatch = home_swatch_color(project_color_index);

        let mut meta_parts = Vec::with_capacity(3);
        if let Some(proj) = row.project_name.as_deref().filter(|s| !s.trim().is_empty()) {
            meta_parts.push(proj);
        }
        if let Some(branch) = row.branch.as_deref().filter(|s| !s.trim().is_empty()) {
            meta_parts.push(branch);
        }
        if !row.machine_name.trim().is_empty() {
            meta_parts.push(row.machine_name.as_str());
        }
        let meta_line = meta_parts.join(" · ");

        let line1 = div()
            .w_full()
            .truncate()
            .font_family(sans_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(13.0))
            .line_height(px(18.0))
            .text_color(palette.fg)
            .child(SharedString::from(row.overview_title()));

        let line2 = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.0))
            .min_w_0()
            .child(render_bare_harness_icon(&row.agent, &palette))
            .child(
                div()
                    .w(px(8.0))
                    .h(px(8.0))
                    .rounded(px(RADIUS_SM))
                    .flex_shrink_0()
                    .bg(project_swatch),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(meta_line)),
            );

        let activity_text = row
            .doing
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| row.last_command.as_deref().filter(|s| !s.trim().is_empty()))
            .unwrap_or("Working");

        let line3 = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .w(px(6.0))
                            .h(px(6.0))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(palette.accent),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(mono_font())
                            .font_weight(FontWeight::NORMAL)
                            .text_size(px(11.0))
                            .text_color(palette.accent)
                            .child(SharedString::from(activity_text.to_owned())),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child(SharedString::from(row.updated_label.clone())),
            );

        home_card(&palette)
            .id(ElementId::Name(SharedString::from(format!(
                "home-run-{}-{}",
                row.machine_id, row.id
            ))))
            .w_full()
            .px(px(12.0))
            .py(px(11.0))
            .cursor_pointer()
            .hover(move |s| s.bg(card_hover))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .on_click(cx.listener(move |_this, _, _, cx| {
                cx.emit(HomeViewEvent::OpenSession {
                    machine_id: machine_id.clone(),
                    session_id: session_id.clone(),
                });
            }))
            .child(line1)
            .child(line2)
            .child(line3)
            .into_any_element()
    }

    fn render_idle_column(
        &self,
        active_key: Option<(&str, &str)>,
        active_bucket: Option<TimeBucket>,
        now_ms: i64,
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let ctl_fill = home_ctl_fill(&palette);
        let ctl_fill_hi = home_ctl_fill_hi(&palette);
        let row_hover = home_row_hover_bg(&palette);
        let total_idle = self.cached_review_idle.len();

        let filter_label = match self.project_filter.as_deref() {
            Some(project) => project.to_owned(),
            None => "All projects".to_owned(),
        };

        let project_filter_btn = div()
            .id("home-idle-project-filter")
            .h(px(24.0))
            .px(px(8.0))
            .rounded(px(RADIUS_SM))
            .bg(ctl_fill)
            .cursor_pointer()
            .hover(move |s| s.bg(ctl_fill_hi))
            .flex()
            .items_center()
            .gap(px(5.0))
            .font_family(mono_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(11.5))
            .text_color(palette.fg)
            .on_click(cx.listener(|this, _, _, cx| {
                this.cycle_project_filter(cx);
            }))
            .child(SharedString::from(filter_label))
            .child(icons::chevron_down(palette.muted));

        let order_toggle = div()
            .h(px(24.0))
            .rounded(px(RADIUS_SM))
            .bg(ctl_fill)
            .flex()
            .items_center()
            .child(self.render_idle_order_pill(IdleOrder::Latest, &palette, cx))
            .child(self.render_idle_order_pill(IdleOrder::Oldest, &palette, cx));

        let mut right_tools = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(project_filter_btn)
            .child(order_toggle);

        if self.review_closed && total_idle > 0 {
            right_tools = right_tools.child(
                div()
                    .id("home-reopen-deck")
                    .h(px(24.0))
                    .px(px(8.0))
                    .rounded(px(RADIUS_SM))
                    .bg(ctl_fill)
                    .cursor_pointer()
                    .hover(move |s| s.bg(ctl_fill_hi))
                    .flex()
                    .items_center()
                    .font_family(mono_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(11.5))
                    .text_color(palette.fg)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.review_closed = false;
                        cx.notify();
                    }))
                    .child("Review"),
            );
        }

        let header = div()
            .w_full()
            .min_h(px(24.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(render_micro_section_header(
                "IDLE", total_idle, None, &palette,
            ))
            .child(right_tools);

        let mut panel = home_card(&palette)
            .w_full()
            .p(px(4.0))
            .flex()
            .flex_col()
            .gap(px(1.0));

        if self.cached_idle_buckets.is_empty() {
            panel = panel.child(
                div()
                    .px(px(12.0))
                    .py(px(14.0))
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .child("No idle sessions match this project."),
            );
        } else {
            for (bucket_ref, row_indices) in &self.cached_idle_buckets {
                let bucket = *bucket_ref;
                let expanded = self.is_bucket_expanded(bucket, active_bucket);
                let bucket_id = match bucket {
                    TimeBucket::LastHour => "home-bucket-hour",
                    TimeBucket::Today => "home-bucket-today",
                    TimeBucket::Yesterday => "home-bucket-yesterday",
                    TimeBucket::LastWeek => "home-bucket-week",
                    TimeBucket::Older => "home-bucket-older",
                };

                let bucket_head = div()
                    .id(bucket_id)
                    .w_full()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(RADIUS_SM))
                    .cursor_pointer()
                    .hover(move |s| s.bg(row_hover))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_bucket(bucket, active_bucket, cx);
                    }))
                    .child(icons::chevron(expanded, palette.dim))
                    .child(
                        div()
                            .font_family(mono_font())
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(10.5))
                            .text_color(palette.dim)
                            .child(bucket.label()),
                    )
                    .child(
                        div()
                            .font_family(mono_font())
                            .font_weight(FontWeight::NORMAL)
                            .text_size(px(10.5))
                            .text_color(palette.muted)
                            .child(SharedString::from(row_indices.len().to_string())),
                    );

                panel = panel.child(bucket_head);

                if expanded {
                    let limit = self
                        .idle_bucket_limits
                        .get(&bucket)
                        .copied()
                        .unwrap_or(DEFAULT_IDLE_BUCKET_LIMIT);
                    let visible_len = row_indices.len().min(limit);

                    for &session_idx in &row_indices[..visible_len] {
                        let Some(row) = self.sessions.get(session_idx) else {
                            continue;
                        };
                        let color_idx = self
                            .cached_session_colors
                            .get(session_idx)
                            .copied()
                            .unwrap_or(0);
                        let is_selected =
                            active_key == Some((row.machine_id.as_str(), row.id.as_str()));
                        panel = panel.child(self.render_idle_row(
                            row,
                            color_idx,
                            is_selected,
                            now_ms,
                            &palette,
                            cx,
                        ));
                    }

                    if row_indices.len() > visible_len {
                        let remaining = row_indices.len() - visible_len;
                        let next_limit = limit.saturating_add(IDLE_BUCKET_SHOW_MORE_STEP);
                        let more_id = match bucket {
                            TimeBucket::LastHour => "home-bucket-more-hour",
                            TimeBucket::Today => "home-bucket-more-today",
                            TimeBucket::Yesterday => "home-bucket-more-yesterday",
                            TimeBucket::LastWeek => "home-bucket-more-week",
                            TimeBucket::Older => "home-bucket-more-older",
                        };
                        let more_label = format!(
                            "Show {IDLE_BUCKET_SHOW_MORE_STEP} more ({remaining} remaining)"
                        );

                        panel = panel.child(
                            div()
                                .id(more_id)
                                .w_full()
                                .h(px(28.0))
                                .px(px(8.0))
                                .rounded(px(RADIUS_SM))
                                .cursor_pointer()
                                .hover(move |s| s.bg(row_hover))
                                .flex()
                                .items_center()
                                .font_family(mono_font())
                                .font_weight(FontWeight::NORMAL)
                                .text_size(px(11.0))
                                .text_color(palette.muted)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.idle_bucket_limits.insert(bucket, next_limit);
                                    cx.notify();
                                }))
                                .child(SharedString::from(more_label)),
                        );
                    }
                }
            }
        }

        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(7.0))
            .child(header)
            .child(panel)
            .into_any_element()
    }

    fn render_idle_order_pill(
        &self,
        order: IdleOrder,
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let active = self.idle_order == order;
        let id = match order {
            IdleOrder::Latest => "home-idle-order-latest",
            IdleOrder::Oldest => "home-idle-order-oldest",
        };

        let mut pill = div()
            .id(id)
            .h(px(24.0))
            .px(px(9.0))
            .rounded(px(RADIUS_SM))
            .cursor_pointer()
            .flex()
            .items_center()
            .font_family(mono_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(11.5))
            .text_color(if active { palette.fg } else { palette.muted })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_idle_order(order, cx);
            }))
            .child(order.label());

        if active {
            pill = pill
                .bg(home_ctl_fill_hi(&palette))
                .border_1()
                .border_color(palette.fg.opacity(0.24));
        } else {
            pill = pill.hover(move |s| s.text_color(palette.fg));
        }

        pill.into_any_element()
    }

    fn render_idle_row(
        &self,
        row: &SessionRow,
        project_color_index: u8,
        is_selected: bool,
        now_ms: i64,
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let selected_bg = home_idle_selected_bg(&palette);
        let hover_bg = home_row_hover_bg(&palette);
        let machine_id = row.machine_id.clone();
        let session_id = row.id.clone();
        let review_closed = self.review_closed;

        let project_label = row
            .project_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(row.machine_name.as_str());
        let project_swatch = home_swatch_color(project_color_index);

        let mut line = div()
            .id(ElementId::Name(SharedString::from(format!(
                "home-idle-row-{}-{}",
                row.machine_id, row.id
            ))))
            .w_full()
            .h(px(28.0))
            .rounded(px(RADIUS_SM))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .on_click(cx.listener(move |this, _, _, cx| {
                if is_selected || review_closed {
                    cx.emit(HomeViewEvent::OpenSession {
                        machine_id: machine_id.clone(),
                        session_id: session_id.clone(),
                    });
                } else {
                    this.selected_review_key = Some((machine_id.clone(), session_id.clone()));
                    this.reconcile_review_selection();
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(render_bare_harness_icon(&row.agent, &palette))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(sans_font())
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(13.0))
                            .line_height(px(18.0))
                            .text_color(if is_selected {
                                palette.fg
                            } else {
                                palette.fg.opacity(0.92)
                            })
                            .child(SharedString::from(row.overview_title())),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .w(px(HOME_IDLE_PROJECT_COL_WIDTH_PX))
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .w(px(14.0))
                                    .h(px(10.0))
                                    .rounded(px(2.0))
                                    .flex_shrink_0()
                                    .bg(project_swatch),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(mono_font())
                                    .font_weight(FontWeight::NORMAL)
                                    .text_size(px(11.0))
                                    .text_color(palette.muted)
                                    .child(SharedString::from(project_label.to_owned())),
                            ),
                    )
                    .child(
                        div()
                            .w(px(64.0))
                            .flex()
                            .justify_end()
                            .font_family(mono_font())
                            .font_weight(FontWeight::NORMAL)
                            .text_size(px(11.0))
                            .text_color(palette.muted)
                            .child(SharedString::from(session_time_label(row, now_ms))),
                    ),
            );

        if is_selected {
            line = line
                .pl(px(6.0))
                .pr(px(8.0))
                .border_l_2()
                .border_color(palette.accent)
                .bg(selected_bg);
        } else {
            line = line.px(px(8.0)).hover(move |s| s.bg(hover_bg));
        }

        line.into_any_element()
    }

    fn render_board_lanes(
        &self,
        now_ms: i64,
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let ctl_fill = home_ctl_fill(&palette);
        let ctl_fill_hi = home_ctl_fill_hi(&palette);

        if self.cached_lanes.is_empty() && self.cached_needs_you_items.is_empty() {
            return self.render_board_empty(&palette, cx);
        }

        let mut lanes_row = div()
            .id("home-lanes-horizontal-scroll")
            .w_full()
            .overflow_x_scrollbar()
            .pb(px(8.0))
            .flex()
            .flex_row()
            .items_start()
            .gap(px(14.0));

        for (lane_idx, lane) in self.cached_lanes.iter().enumerate() {
            let swatch = home_swatch_color(lane.color_index);

            let base_head_left = div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .child(
                    div()
                        .w(px(8.0))
                        .h(px(8.0))
                        .rounded(px(RADIUS_SM))
                        .flex_shrink_0()
                        .bg(swatch),
                )
                .child(
                    div()
                        .truncate()
                        .font_family(sans_font())
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(palette.fg)
                        .child(SharedString::from(lane.name.clone())),
                );

            let lane_header = div()
                .w_full()
                .h(px(32.0))
                .px(px(12.0))
                .border_b_1()
                .border_color(palette.fg.opacity(if palette.dark { 0.06 } else { 0.10 }))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(base_head_left)
                .child(
                    div()
                        .font_family(mono_font())
                        .text_size(px(11.0))
                        .text_color(palette.muted)
                        .child(SharedString::from(lane.row_indices.len().to_string())),
                );

            let limit = self
                .lane_limits
                .get(&lane.key)
                .copied()
                .unwrap_or(DEFAULT_LANE_CARDS_LIMIT);
            let visible_len = lane.row_indices.len().min(limit);

            let mut cards = div().w_full().p(px(8.0)).flex().flex_col().gap(px(6.0));
            for &session_idx in &lane.row_indices[..visible_len] {
                if let Some(row) = self.sessions.get(session_idx) {
                    cards = cards.child(self.render_lane_card(row, now_ms, &palette, cx));
                }
            }

            if lane.row_indices.len() > visible_len {
                let remaining = lane.row_indices.len() - visible_len;
                let next_limit = limit.saturating_add(LANE_CARDS_SHOW_MORE_STEP);
                let lane_key = lane.key.clone();
                let more_label =
                    format!("Show {LANE_CARDS_SHOW_MORE_STEP} more ({remaining} remaining)");

                cards = cards.child(
                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "home-lane-more-{lane_idx}"
                        ))))
                        .w_full()
                        .h(px(26.0))
                        .px(px(10.0))
                        .rounded(px(RADIUS_SM))
                        .bg(ctl_fill)
                        .cursor_pointer()
                        .hover(move |s| s.bg(ctl_fill_hi))
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(mono_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(11.0))
                        .text_color(palette.muted)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.lane_limits.insert(lane_key.clone(), next_limit);
                            cx.notify();
                        }))
                        .child(SharedString::from(more_label)),
                );
            }

            let lane_col = home_card(&palette)
                .w(px(HOME_LANE_WIDTH_PX))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .child(lane_header)
                .child(cards);

            lanes_row = lanes_row.child(lane_col);
        }

        let mut outer = div()
            .w_full()
            .px(px(16.0))
            .pt(px(8.0))
            .pb(px(18.0))
            .flex()
            .flex_col()
            .gap(px(16.0));

        if !self.cached_needs_you_items.is_empty() {
            outer = outer.child(self.render_needs_you_section(
                &self.cached_needs_you_items,
                &palette,
                cx,
            ));
        }
        outer = outer.child(lanes_row);

        div()
            .id("home-board-lanes-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .child(outer)
            .into_any_element()
    }

    fn render_lane_card(
        &self,
        row: &SessionRow,
        now_ms: i64,
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let machine_id = row.machine_id.clone();
        let session_id = row.id.clone();
        let item_fill = palette.fg.opacity(if palette.dark { 0.035 } else { 0.04 });
        let item_hover = home_ctl_fill(&palette);

        let status_color = if is_session_running(row) {
            palette.accent
        } else {
            match row.status {
                RowStatus::NeedsYou => palette.hot,
                RowStatus::Failed => palette.err,
                RowStatus::Working => palette.accent,
                RowStatus::Unread => linear_indigo(),
                RowStatus::Idle => palette.dim,
            }
        };

        let top = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(7.0))
            .child(render_bare_harness_icon(&row.agent, &palette))
            .child(
                div()
                    .w(px(6.0))
                    .h(px(6.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(status_color),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(palette.fg)
                    .child(SharedString::from(row.overview_title())),
            );

        let meta_left = match row.project_name.as_deref() {
            Some(project) => format!("{project} · {}", row.machine_name),
            None => row.machine_name.clone(),
        };

        let meta = div()
            .w_full()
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
                    .text_color(palette.muted)
                    .child(SharedString::from(meta_left)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child(SharedString::from(session_time_label(row, now_ms))),
            );

        let mut card = div()
            .id(ElementId::Name(SharedString::from(format!(
                "home-lane-card-{}-{}",
                row.machine_id, row.id
            ))))
            .w_full()
            .px(px(10.0))
            .py(px(9.0))
            .rounded(px(RADIUS_SM))
            .bg(item_fill)
            .cursor_pointer()
            .hover(move |s| s.bg(item_hover))
            .flex()
            .flex_col()
            .gap(px(5.0))
            .on_click(cx.listener(move |_this, _, _, cx| {
                cx.emit(HomeViewEvent::OpenSession {
                    machine_id: machine_id.clone(),
                    session_id: session_id.clone(),
                });
            }))
            .child(top)
            .child(meta);

        if let Some(snippet) = row
            .doing
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| row.last_command.as_deref().filter(|s| !s.trim().is_empty()))
            .or_else(|| {
                row.last_message_preview
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
            })
        {
            card = card.child(
                div()
                    .w_full()
                    .truncate()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(snippet.to_owned())),
            );
        }

        card.into_any_element()
    }

    fn render_board_empty(&self, palette: &BeepPalette, cx: &Context<Self>) -> AnyElement {
        let palette = *palette;
        let indigo = linear_indigo();
        let no_projects = self.projects.is_empty();
        let (headline, description, cta_label) = if no_projects {
            (
                "Add a project",
                "Point Beep at a Git folder to run agents on it and keep your machines in sync.",
                "Add project",
            )
        } else {
            (
                "Nothing running",
                "Pick a project to start a coding agent on any online machine.",
                "Start an agent",
            )
        };

        let card_bg = if palette.dark {
            Hsla::from(rgb(0x0F1011)).opacity(0.82)
        } else {
            palette.bg_surface.opacity(0.90)
        };

        let card = div()
            .relative()
            .overflow_hidden()
            .w(px(340.0))
            .max_w_full()
            .px(px(22.0))
            .py(px(20.0))
            .rounded(px(RADIUS_MD))
            .bg(card_bg)
            .border_1()
            .border_color(palette.fg.opacity(0.10))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.0))
            .child(render_lit_specular_edge(&palette))
            .child(
                div()
                    .font_family(sans_font())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(16.0))
                    .line_height(px(21.0))
                    .text_color(palette.fg)
                    .child(headline),
            )
            .child(
                div()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.5))
                    .line_height(px(17.5))
                    .text_color(palette.muted)
                    .child(description),
            )
            .child(
                div()
                    .id("home-board-empty-new")
                    .mt(px(4.0))
                    .h(px(24.0))
                    .px(px(10.0))
                    .rounded(px(RADIUS_SM))
                    .bg(indigo)
                    .cursor_pointer()
                    .hover(move |s| s.bg(indigo.opacity(0.9)))
                    .flex()
                    .items_center()
                    .font_family(mono_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(11.5))
                    .text_color(Hsla::from(rgb(0xFFFFFF)))
                    .on_click(cx.listener(|_this, _, _, cx| {
                        cx.emit(HomeViewEvent::NewSession { project_id: None });
                    }))
                    .child(cta_label),
            );

        div()
            .relative()
            .overflow_hidden()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .justify_center()
            .pl(px(52.0))
            .pr(px(32.0))
            .py(px(28.0))
            .child(painted_art::render_daily_backdrop(palette.dark))
            .child(card)
            .into_any_element()
    }

    fn render_prs_and_issues_tab(
        &self,
        now_ms: i64,
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let row_hover = home_row_hover_bg(&palette);
        let ctl_fill = home_ctl_fill(&palette);
        let ctl_fill_hi = home_ctl_fill_hi(&palette);
        let total_filtered = self.cached_filtered_notices.len();
        let visible_len = total_filtered.min(self.notices_limit);

        let mut filter_bar = div()
            .h(px(CTL_HEIGHT_PX))
            .rounded(px(RADIUS_SM))
            .bg(ctl_fill)
            .flex()
            .items_center();

        for f in NoticeFilter::ALL {
            let active = self.notice_filter == f;
            let count = self.cached_notice_counts[f.slot_index()];
            let id = match f {
                NoticeFilter::All => "home-git-filter-all",
                NoticeFilter::NeedsYou => "home-git-filter-needs",
                NoticeFilter::PullRequests => "home-git-filter-prs",
                NoticeFilter::Issues => "home-git-filter-issues",
            };

            let mut btn = div()
                .id(id)
                .h(px(CTL_HEIGHT_PX))
                .px(px(10.0))
                .rounded(px(RADIUS_SM))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(5.0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_notice_filter(f, cx);
                }))
                .child(
                    div()
                        .font_family(mono_font())
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(11.5))
                        .text_color(if active { palette.fg } else { palette.muted })
                        .child(f.label()),
                )
                .child(
                    div()
                        .font_family(mono_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(10.5))
                        .text_color(palette.dim)
                        .child(SharedString::from(count.to_string())),
                );

            if active {
                btn = btn
                    .bg(ctl_fill_hi)
                    .border_1()
                    .border_color(palette.fg.opacity(0.24));
            } else {
                btn = btn.hover(move |s| s.text_color(palette.fg));
            }
            filter_bar = filter_bar.child(btn);
        }

        let mut dates = div()
            .flex()
            .gap(px(14.))
            .items_center()
            .text_size(px(12.))
            .font_family(mono_font());
        for (label, range) in [
            ("All dates", NoticeRange::All),
            ("24 hours", NoticeRange::Day),
            ("7 days", NoticeRange::Week),
            ("30 days", NoticeRange::Month),
        ] {
            dates = dates.child(
                div()
                    .id(label)
                    .cursor_pointer()
                    .text_color(if self.notice_range == range {
                        palette.accent
                    } else {
                        palette.muted
                    })
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.notice_range = range;
                        this.refresh_notice_list(cx);
                    })),
            );
        }
        dates = dates.child(
            div()
                .id("sort-notices")
                .cursor_pointer()
                .text_color(palette.fg)
                .child(self.notice_order.label())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.notice_order = match this.notice_order {
                        IdleOrder::Latest => IdleOrder::Oldest,
                        IdleOrder::Oldest => IdleOrder::Latest,
                    };
                    this.refresh_notice_list(cx);
                })),
        );
        let toolbar = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .child(filter_bar);

        let mut column = div()
            .w_full()
            .px(px(16.0))
            .pt(px(8.0))
            .pb(px(18.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(toolbar)
            .child(dates);

        if visible_len == 0 {
            column = column.child(
                home_card(&palette)
                    .w_full()
                    .p(px(20.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .child("No open pull requests, issues, or approvals match this filter."),
            );
        } else {
            type RepoNoticeGroup<'a> = (&'a str, u8, Vec<(usize, &'a ForgeNotice)>);
            let mut repo_groups: Vec<RepoNoticeGroup<'_>> = Vec::new();
            for (idx, &notice_idx) in self.cached_filtered_notices[..visible_len]
                .iter()
                .enumerate()
            {
                let Some(notice) = self.forge_notices.get(notice_idx) else {
                    continue;
                };
                if let Some((_, _, items)) = repo_groups
                    .iter_mut()
                    .find(|(repo, _, _)| *repo == notice.project_name.as_str())
                {
                    items.push((idx, notice));
                } else {
                    repo_groups.push((
                        notice.project_name.as_str(),
                        notice.project_color_index,
                        vec![(idx, notice)],
                    ));
                }
            }

            for (repo_name, repo_color_idx, group_items) in repo_groups {
                let swatch = home_swatch_color(repo_color_idx);
                let repo_head = div()
                    .w_full()
                    .px(px(10.0))
                    .pt(px(6.0))
                    .pb(px(4.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .w(px(8.0))
                                    .h(px(8.0))
                                    .rounded(px(RADIUS_SM))
                                    .flex_shrink_0()
                                    .bg(swatch),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .font_family(sans_font())
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(13.0))
                                    .text_color(palette.fg)
                                    .child(SharedString::from(repo_name.to_owned())),
                            ),
                    )
                    .child(
                        div()
                            .font_family(mono_font())
                            .text_size(px(11.0))
                            .text_color(palette.muted)
                            .child(SharedString::from(group_items.len().to_string())),
                    );

                let mut panel = home_card(&palette)
                    .w_full()
                    .p(px(4.0))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(repo_head);

                for (idx, notice) in group_items {
                    let notice_id = notice.id.clone();
                    let url = notice.url.clone();
                    let machine_id = notice.machine_id.clone();
                    let session_id = notice.session_id.clone();

                    let row_notice_id = notice_id.clone();
                    let row_url = url.clone();
                    let row_machine = machine_id.clone();
                    let row_session = session_id.clone();

                    let (action_label, action_has_menu) = notice_button_spec(notice);

                    let mut title_row = div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .font_family(sans_font())
                                .font_weight(FontWeight::MEDIUM)
                                .text_size(px(13.0))
                                .line_height(px(18.0))
                                .text_color(palette.fg)
                                .child(SharedString::from(notice.title.clone())),
                        );

                    if notice.needs_you {
                        title_row = title_row.child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(palette.hot))
                                .child(
                                    div()
                                        .font_family(mono_font())
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_size(px(10.5))
                                        .text_color(palette.hot)
                                        .child("NEEDS YOU"),
                                ),
                        );
                    }

                    let mut sub_line = div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .min_w_0()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(mono_font())
                                .font_weight(FontWeight::NORMAL)
                                .text_size(px(11.0))
                                .text_color(palette.muted)
                                .child(SharedString::from(notice.subtitle.clone())),
                        );

                    if notice.updated_ms > 0 {
                        sub_line = sub_line.child(
                            div()
                                .flex_shrink_0()
                                .font_family(mono_font())
                                .font_weight(FontWeight::NORMAL)
                                .text_size(px(11.0))
                                .text_color(palette.dim)
                                .child(SharedString::from(format_relative_time(
                                    notice.updated_ms,
                                    now_ms,
                                ))),
                        );
                    }

                    let mut action_btn = div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "home-git-act-{idx}"
                        ))))
                        .h(px(CTL_HEIGHT_PX))
                        .px(px(10.0))
                        .rounded(px(RADIUS_SM))
                        .bg(ctl_fill)
                        .cursor_pointer()
                        .hover(move |s| s.bg(ctl_fill_hi))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .font_family(mono_font())
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(11.5))
                        .text_color(palette.fg)
                        .on_click(cx.listener(move |_this, _, _, cx| {
                            cx.stop_propagation();
                            cx.emit(HomeViewEvent::NoticeAction {
                                notice_id: notice_id.clone(),
                                url: url.clone(),
                                machine_id: machine_id.clone(),
                                session_id: session_id.clone(),
                            });
                        }))
                        .child(SharedString::from(action_label));

                    if action_has_menu {
                        action_btn = action_btn.child(icons::render_glyph(
                            icons::UiGlyph::ChevronDown,
                            9.0,
                            palette.muted,
                        ));
                    }

                    let row = div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "home-git-row-{idx}"
                        ))))
                        .w_full()
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(RADIUS_SM))
                        .cursor_pointer()
                        .hover(move |s| s.bg(row_hover))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .on_click(cx.listener(move |_this, _, _, cx| {
                            cx.emit(HomeViewEvent::NoticeAction {
                                notice_id: row_notice_id.clone(),
                                url: row_url.clone(),
                                machine_id: row_machine.clone(),
                                session_id: row_session.clone(),
                            });
                        }))
                        .child(render_notice_kind_glyph(notice.kind, &palette))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(title_row)
                                .child(sub_line),
                        )
                        .child(action_btn);

                    panel = panel.child(row);
                }

                column = column.child(panel);
            }

            if total_filtered > visible_len {
                let remaining = total_filtered - visible_len;
                let next_limit = self.notices_limit.saturating_add(NOTICES_SHOW_MORE_STEP);
                let more_label =
                    format!("Show {NOTICES_SHOW_MORE_STEP} more ({remaining} remaining)");

                column = column.child(
                    div()
                        .id("home-notices-show-more")
                        .self_start()
                        .h(px(CTL_HEIGHT_PX))
                        .px(px(11.0))
                        .rounded(px(RADIUS_SM))
                        .bg(ctl_fill)
                        .cursor_pointer()
                        .hover(move |s| s.bg(ctl_fill_hi))
                        .flex()
                        .items_center()
                        .font_family(mono_font())
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(11.5))
                        .text_color(palette.fg)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.notices_limit = next_limit;
                            cx.notify();
                        }))
                        .child(SharedString::from(more_label)),
                );
            }
        }

        div()
            .id("home-prs-issues-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .child(column)
            .into_any_element()
    }

    fn render_machines_tab(&self, palette: &BeepPalette, cx: &Context<Self>) -> AnyElement {
        let palette = *palette;

        let mut body = div()
            .w_full()
            .px(px(16.0))
            .pt(px(8.0))
            .pb(px(18.0))
            .flex()
            .flex_col()
            .gap(px(16.0));

        if self.machines.is_empty() {
            body = body.child(
                home_card(&palette)
                    .w_full()
                    .p(px(18.0))
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .child("No paired machines yet."),
            );
        } else {
            let mut grid = div().w_full().flex().flex_row().flex_wrap().gap(px(12.0));

            for machine in self.machines.iter() {
                grid = grid.child(self.render_machine_card(machine, &palette, cx));
            }

            body = body.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(7.0))
                    .child(render_micro_section_header(
                        "MACHINES",
                        self.machines.len(),
                        None,
                        &palette,
                    ))
                    .child(grid),
            );
        }

        body = body.child(self.render_pairing_card(&palette, cx));

        div()
            .id("home-machines-tab-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .child(body)
            .into_any_element()
    }

    fn render_machine_card(
        &self,
        machine: &MachineSummary,
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let card_hover = home_card_hover_bg(&palette);
        let ctl_fill = home_ctl_fill(&palette);
        let machine_id = machine.id.clone();
        let online = machine.online;
        let dot_color = if online { palette.ok } else { palette.dim };

        let mut title_left = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .min_w_0()
            .child(
                div()
                    .w(px(7.0))
                    .h(px(7.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(dot_color),
            )
            .child(
                div()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.0))
                    .line_height(px(19.0))
                    .text_color(if online { palette.fg } else { palette.muted })
                    .child(SharedString::from(machine.name.clone())),
            );

        if machine.is_local {
            title_left = title_left.child(
                div()
                    .flex_shrink_0()
                    .h(px(18.0))
                    .px(px(6.0))
                    .rounded(px(RADIUS_SM))
                    .bg(ctl_fill)
                    .flex()
                    .items_center()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(10.5))
                    .text_color(palette.muted)
                    .child("local"),
            );
        }

        let platform_label = machine
            .platform
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("node");
        let state_text = if !online {
            format!("{platform_label} · offline")
        } else {
            platform_label.to_owned()
        };

        let right_meta = div()
            .flex_shrink_0()
            .font_family(mono_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(11.0))
            .text_color(palette.muted)
            .child(SharedString::from(state_text));

        let agents_primary = if !online {
            "Offline".to_owned()
        } else {
            match machine.running_sessions {
                0 => "Idle".to_owned(),
                1 => "1 agent running".to_owned(),
                n => format!("{n} agents running"),
            }
        };
        let agents_color = if !online {
            palette.muted
        } else if machine.running_sessions > 0 {
            palette.ok
        } else {
            palette.fg
        };

        let status_cell = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(
                div()
                    .font_family(mono_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(10.5))
                    .text_color(palette.dim)
                    .child("ACTIVITY"),
            )
            .child(
                div()
                    .truncate()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.0))
                    .text_color(agents_color)
                    .child(SharedString::from(agents_primary)),
            );

        let mut metrics_row = div()
            .w_full()
            .pt(px(4.0))
            .flex()
            .items_start()
            .gap(px(16.0))
            .child(status_cell);

        if let Some(free) = machine.free_disk_bytes {
            let total = machine.total_disk_bytes.unwrap_or(0);
            let (disk_text, used_ratio, bar_color) = if total > 0 && total >= free {
                let used = total - free;
                let ratio = (used as f32 / total as f32).clamp(0.02, 1.0);
                let color = if ratio >= 0.92 {
                    palette.err
                } else if ratio >= 0.80 {
                    palette.hot
                } else {
                    palette.ok
                };
                (
                    format!(
                        "{} free of {}",
                        format_disk_bytes(free),
                        format_disk_bytes(total)
                    ),
                    ratio,
                    color,
                )
            } else {
                (
                    format!("{} free", format_disk_bytes(free)),
                    0.25,
                    palette.ok,
                )
            };

            let disk_cell = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(
                    div()
                        .font_family(mono_font())
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(10.5))
                        .text_color(palette.dim)
                        .child("DISK"),
                )
                .child(
                    div()
                        .truncate()
                        .font_family(mono_font())
                        .text_size(px(11.5))
                        .text_color(palette.fg)
                        .child(SharedString::from(disk_text)),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(3.0))
                        .rounded_full()
                        .bg(palette.fg.opacity(0.09))
                        .child(
                            div()
                                .h_full()
                                .w(gpui_kit::relative(used_ratio))
                                .rounded_full()
                                .bg(bar_color),
                        ),
                );
            metrics_row = metrics_row.child(disk_cell);
        }

        home_card(&palette)
            .id(ElementId::Name(SharedString::from(format!(
                "home-machine-card-{}",
                machine.id
            ))))
            .min_w(px(320.0))
            .flex_1()
            .p(px(14.0))
            .cursor_pointer()
            .hover(move |s| s.bg(card_hover))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .on_click(cx.listener(move |_this, _, _, cx| {
                cx.emit(HomeViewEvent::OpenMachine(machine_id.clone()));
            }))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(title_left)
                    .child(right_meta),
            )
            .child(metrics_row)
            .into_any_element()
    }

    fn render_pairing_card(&self, palette: &BeepPalette, cx: &Context<Self>) -> AnyElement {
        let palette = *palette;
        let ctl_fill = home_ctl_fill(&palette);
        let ctl_fill_hi = home_ctl_fill_hi(&palette);

        let mut details = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .font_family(sans_font())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.0))
                    .line_height(px(19.0))
                    .text_color(palette.fg)
                    .child("Pair a phone or node"),
            )
            .child(
                div()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.5))
                    .line_height(px(18.0))
                    .text_color(palette.muted)
                    .child(
                        "Scan this one-use mesh ticket from Beep on iOS or Android. Tickets expire after five minutes.",
                    ),
            );

        if let Some(ticket) = self
            .pairing_ticket
            .as_deref()
            .filter(|t| !t.trim().is_empty())
        {
            details = details.child(
                div()
                    .w_full()
                    .truncate()
                    .px(px(9.0))
                    .py(px(5.0))
                    .rounded(px(RADIUS_SM))
                    .bg(palette.fg.opacity(0.05))
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(ticket.to_owned())),
            );
        }

        details = details.child(
            div().pt(px(2.0)).flex().child(
                div()
                    .id("home-request-pairing-qr")
                    .h(px(CTL_HEIGHT_PX))
                    .px(px(10.0))
                    .rounded(px(RADIUS_SM))
                    .bg(ctl_fill)
                    .cursor_pointer()
                    .hover(move |s| s.bg(ctl_fill_hi))
                    .flex()
                    .items_center()
                    .font_family(mono_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(11.5))
                    .text_color(palette.fg)
                    .on_click(cx.listener(|_this, _, _, cx| {
                        cx.emit(HomeViewEvent::RequestPairing);
                    }))
                    .child("Show pairing QR"),
            ),
        );

        let qr_slot = match self.pairing_qr.clone() {
            Some(texture) => div()
                .w(px(HOME_PAIRING_QR_SLOT_PX))
                .h(px(HOME_PAIRING_QR_SLOT_PX))
                .flex_shrink_0()
                .rounded(px(RADIUS_MD))
                .bg(palette.fg.opacity(0.04))
                .flex()
                .items_center()
                .justify_center()
                .child(img(texture).w(px(132.0)).h(px(132.0)))
                .into_any_element(),
            None => div()
                .w(px(HOME_PAIRING_QR_SLOT_PX))
                .h(px(HOME_PAIRING_QR_SLOT_PX))
                .flex_shrink_0()
                .rounded(px(RADIUS_MD))
                .bg(palette.fg.opacity(0.04))
                .flex()
                .items_center()
                .justify_center()
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child("QR slot")
                .into_any_element(),
        };

        home_card(&palette)
            .w_full()
            .p(px(16.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(20.0))
            .child(details)
            .child(qr_slot)
            .into_any_element()
    }
}

impl Render for HomeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let now_ms = current_epoch_ms();

        if self.derived_dirty {
            self.ensure_derived_cache(now_ms);
        }

        // Keep the inline Quick Review placeholder synchronized with the active idle session's harness.
        let desired_placeholder = if self.review_closed || self.cached_review_idle.is_empty() {
            SharedString::from("Reply to agent...")
        } else {
            self.cached_active_reply_placeholder.clone()
        };

        if self.reply_placeholder != desired_placeholder {
            self.reply_placeholder = desired_placeholder.clone();
            self.reply_input.update(cx, |state, cx| {
                state.set_placeholder(desired_placeholder, window, cx);
            });
        }

        let header = self.render_top_header(&palette, cx);
        let machine_strip = self.render_machine_strip(&palette, cx);
        let tab_bar = self.render_sub_nav_bar(&palette, cx);

        let body = match self.tab {
            HomeTab::Board => match self.board_layout {
                BoardLayout::Review => self.render_board_review(now_ms, &palette, cx),
                BoardLayout::Lanes => self.render_board_lanes(now_ms, &palette, cx),
            },
            HomeTab::PrsAndIssues => self.render_prs_and_issues_tab(now_ms, &palette, cx),
            HomeTab::Machines => self.render_machines_tab(&palette, cx),
        };

        let top_haze = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(64.0))
            .overflow_hidden()
            .opacity(0.45)
            .child(painted_art::render_haze_backdrop(palette.dark));

        let view_box = div()
            .relative()
            .overflow_hidden()
            .flex_1()
            .min_h_0()
            .w_full()
            .bg(palette.bg_base)
            .flex()
            .flex_col()
            .child(top_haze)
            .child(render_lit_specular_edge(&palette))
            .child(machine_strip)
            .child(tab_bar)
            .child(body);

        div()
            .id("home-view-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(palette.bg_base)
            .flex()
            .flex_col()
            .child(header)
            .child(view_box)
    }
}

fn render_lit_specular_edge(palette: &BeepPalette) -> AnyElement {
    let edge = palette.fg.opacity(if palette.dark { 0.14 } else { 0.08 });
    let peak = if palette.dark {
        Hsla::from(rgb(0x9EA5E5)).opacity(0.42)
    } else {
        palette.accent.opacity(0.22)
    };
    let clear = edge.opacity(0.0);

    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(1.0))
        .flex()
        .child(div().flex_1().h_full().bg(linear_gradient(
            90.0,
            linear_color_stop(clear, 0.0),
            linear_color_stop(peak, 1.0),
        )))
        .child(div().flex_1().h_full().bg(linear_gradient(
            90.0,
            linear_color_stop(peak, 0.0),
            linear_color_stop(clear, 1.0),
        )))
        .into_any_element()
}

fn home_card(palette: &BeepPalette) -> gpui_kit::Div {
    let fill = if palette.dark {
        palette.fg.opacity(0.042)
    } else {
        palette.bg_surface
    };

    let mut card = div()
        .relative()
        .overflow_hidden()
        .rounded(px(RADIUS_MD))
        .bg(fill)
        .child(render_lit_specular_edge(palette));

    if !palette.dark {
        card = card.border_1().border_color(palette.border);
    }

    card
}

fn home_card_hover_bg(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        palette.fg.opacity(0.07)
    } else {
        palette.bg_hover
    }
}

fn home_ctl_fill(palette: &BeepPalette) -> Hsla {
    palette.fg.opacity(0.07)
}

fn home_ctl_fill_hi(palette: &BeepPalette) -> Hsla {
    palette.fg.opacity(0.13)
}

fn home_idle_selected_bg(palette: &BeepPalette) -> Hsla {
    palette.fg.opacity(0.08)
}

fn home_row_hover_bg(palette: &BeepPalette) -> Hsla {
    palette.fg.opacity(0.045)
}

fn render_deck_kbd(keys: &'static str, palette: &BeepPalette) -> AnyElement {
    div()
        .flex_shrink_0()
        .h(px(15.0))
        .px(px(4.0))
        .rounded(px(RADIUS_SM))
        .bg(palette.fg.opacity(0.09))
        .flex()
        .items_center()
        .justify_center()
        .font_family(mono_font())
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(10.5))
        .text_color(palette.muted)
        .child(keys)
        .into_any_element()
}

fn clamp_preview_text(raw: &str, max_chars: usize, max_lines: usize) -> String {
    let mut lines_out = Vec::with_capacity(max_lines);
    let mut total_chars = 0usize;
    let mut truncated = false;

    for (line_idx, line) in raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .enumerate()
    {
        if line_idx >= max_lines {
            truncated = true;
            break;
        }
        let mut collected = String::new();
        for ch in line.chars() {
            if total_chars >= max_chars {
                truncated = true;
                break;
            }
            collected.push(ch);
            total_chars += 1;
        }
        if !collected.is_empty() {
            lines_out.push(collected);
        }
        if truncated {
            break;
        }
    }

    let mut joined = lines_out.join("\n");
    if truncated && !joined.ends_with("...") {
        joined.push_str("...");
    }
    joined
}

fn render_micro_section_header(
    title: &str,
    count: usize,
    count_accent: Option<Hsla>,
    palette: &BeepPalette,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .font_family(mono_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(10.5))
                .text_color(palette.dim)
                .child(SharedString::from(title.to_owned())),
        )
        .child(
            div()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(10.5))
                .text_color(count_accent.unwrap_or(palette.muted))
                .child(SharedString::from(count.to_string())),
        )
        .into_any_element()
}

fn render_bare_harness_icon(agent: &str, palette: &BeepPalette) -> AnyElement {
    let mut bare = *palette;
    bare.bg_elevated = bare.bg_elevated.opacity(0.0);
    bare.border = bare.border.opacity(0.0);
    icons::render_harness_icon_sized(agent, 18.0, &bare)
}

// ---------------------------------------------------------------------------
// Preserved compatibility helpers so existing workspace callers compile cleanly
// ---------------------------------------------------------------------------

/// Callback invoked when opening a specific `(machine_id, session_id)` session.
pub type HomeOpenSessionCallback = Rc<dyn Fn(String, String, &mut Window, &mut App)>;

/// Callback invoked when starting a new session from Home.
pub type HomeNewSessionCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Interactive callbacks emitted by the stateless compatibility renderer.
pub struct HomeViewHandlers {
    pub on_open_session: HomeOpenSessionCallback,
    pub on_new_session: HomeNewSessionCallback,
}

impl HomeViewHandlers {
    /// No-op callbacks for static previews and tests.
    pub fn noop() -> Self {
        Self {
            on_open_session: Rc::new(|_, _, _, _| {}),
            on_new_session: Rc::new(|_, _| {}),
        }
    }
}

/// Snapshot props accepted by the stateless compatibility [`render_home_view`] function.
pub struct HomeViewProps<'a> {
    pub sessions: &'a [SessionRow],
    pub palette: &'a BeepPalette,
    pub handlers: HomeViewHandlers,
}

/// Partitioned active and unread sessions.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HomeSections<'a> {
    pub needs_you: Vec<&'a SessionRow>,
    pub working: Vec<&'a SessionRow>,
    pub unread_finished: Vec<&'a SessionRow>,
}

impl<'a> HomeSections<'a> {
    /// Returns true when no session requires attention, is running, or has unread output.
    pub fn is_empty(&self) -> bool {
        self.needs_you.is_empty() && self.working.is_empty() && self.unread_finished.is_empty()
    }

    /// Returns true when `Working` or `Unread finished` has rows to show.
    pub fn has_right_column(&self) -> bool {
        !self.working.is_empty() || !self.unread_finished.is_empty()
    }
}

/// Partitions `sessions` into `Needs you`, `Working`, and `Unread finished` groups.
pub fn partition_home_sessions(sessions: &[SessionRow]) -> HomeSections<'_> {
    let mut needs_you = Vec::new();
    let mut failed = Vec::new();
    let mut working = Vec::new();
    let mut unread_finished = Vec::new();

    for row in sessions {
        match row.status {
            RowStatus::NeedsYou => needs_you.push(row),
            RowStatus::Failed => failed.push(row),
            RowStatus::Working => working.push(row),
            RowStatus::Unread => unread_finished.push(row),
            RowStatus::Idle => {}
        }
    }

    needs_you.extend(failed);

    HomeSections {
        needs_you,
        working,
        unread_finished,
    }
}

/// Formats the secondary detail line under a session row.
pub fn format_home_row_secondary(row: &SessionRow) -> Option<String> {
    let project = row.project_name.as_deref().filter(|s| !s.trim().is_empty());
    let doing = row.doing.as_deref().filter(|s| !s.trim().is_empty());

    match (project, doing) {
        (Some(p), Some(d)) => Some(format!("{p} · {d}")),
        (Some(p), None) => Some(p.to_owned()),
        (None, Some(d)) => Some(d.to_owned()),
        (None, None) => None,
    }
}

/// Stateless compatibility renderer preserved while [`BeepWorkspace`] migrates to [`HomeView`].
pub fn render_home_view(props: HomeViewProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let row_hover = home_row_hover_bg(&palette);
    let now_ms = current_epoch_ms();
    let on_open = props.handlers.on_open_session;
    let on_new = props.handlers.on_new_session;

    let header = div()
        .h(px(HOME_TOP_HEADER_HEIGHT_PX))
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
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(px(8.0))
                .child(
                    div()
                        .font_family(sans_font())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(14.0))
                        .text_color(palette.fg)
                        .child("Home"),
                )
                .child(
                    div()
                        .font_family(mono_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(11.0))
                        .text_color(palette.muted)
                        .child(SharedString::from(format_today_date())),
                ),
        )
        .child(
            div()
                .id("home-compat-new-session")
                .h(px(26.0))
                .px(px(10.0))
                .rounded(px(RADIUS_XS))
                .bg(linear_indigo())
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(5.0))
                .font_family(sans_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(12.0))
                .text_color(Hsla::from(rgb(0xFFFFFF)))
                .on_click({
                    let on_new = Rc::clone(&on_new);
                    move |_, window, cx| on_new(window, cx)
                })
                .child(icons::plus(Hsla::from(rgb(0xFFFFFF))))
                .child("New session"),
        );

    let running: Vec<&SessionRow> = props
        .sessions
        .iter()
        .filter(|s| is_session_running(s))
        .collect();
    let raw_idle: Vec<&SessionRow> = props
        .sessions
        .iter()
        .filter(|s| is_session_reviewable_idle(s))
        .collect();
    let idle = sort_idle_sessions(&raw_idle, IdleOrder::Latest);

    let mut list = div()
        .w_full()
        .px(px(18.0))
        .py(px(16.0))
        .flex()
        .flex_col()
        .gap(px(4.0));

    if running.is_empty() && idle.is_empty() {
        return div()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(palette.bg_base)
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .relative()
                    .overflow_hidden()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(px(28.0))
                    .child(painted_art::render_daily_backdrop(palette.dark))
                    .child(
                        div()
                            .px(px(20.0))
                            .py(px(16.0))
                            .rounded(px(RADIUS_MD))
                            .bg(palette
                                .bg_surface
                                .opacity(if palette.dark { 0.88 } else { 0.92 }))
                            .border_1()
                            .border_color(palette.border)
                            .font_family(sans_font())
                            .text_size(px(12.5))
                            .text_color(palette.muted)
                            .child("No active sessions."),
                    ),
            )
            .into_any_element();
    }
    for row in running.into_iter().chain(idle) {
        let m_id = row.machine_id.clone();
        let s_id = row.id.clone();
        let open_cb = Rc::clone(&on_open);
        let proj = row
            .project_name
            .as_deref()
            .unwrap_or(row.machine_name.as_str());

        list = list.child(
            div()
                .id(ElementId::Name(SharedString::from(format!(
                    "home-compat-row-{}-{}",
                    row.machine_id, row.id
                ))))
                .w_full()
                .h(px(28.0))
                .px(px(10.0))
                .rounded(px(RADIUS_XS))
                .cursor_pointer()
                .hover(move |s| s.bg(row_hover))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .on_click(move |_, window, cx| open_cb(m_id.clone(), s_id.clone(), window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .child(render_bare_harness_icon(&row.agent, &palette))
                        .child(
                            div()
                                .truncate()
                                .font_family(sans_font())
                                .font_weight(FontWeight::MEDIUM)
                                .text_size(px(13.0))
                                .line_height(px(18.0))
                                .text_color(palette.fg.opacity(0.92))
                                .child(SharedString::from(row.overview_title())),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .font_family(sans_font())
                                .font_weight(FontWeight::NORMAL)
                                .text_size(px(11.5))
                                .text_color(palette.muted)
                                .child(SharedString::from(proj.to_owned())),
                        )
                        .child(
                            div()
                                .font_family(mono_font())
                                .font_weight(FontWeight::NORMAL)
                                .text_size(px(11.5))
                                .text_color(palette.dim)
                                .child(SharedString::from(session_time_label(row, now_ms))),
                        ),
                ),
        );
    }

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(palette.bg_base)
        .flex()
        .flex_col()
        .child(header)
        .child(
            div()
                .id("home-compat-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .child(list),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        BoardLayout, DEFAULT_IDLE_BUCKET_LIMIT, DEFAULT_NOTICES_LIMIT,
        HOME_MACHINE_STRIP_HEIGHT_PX, HOME_TAB_BAR_HEIGHT_PX, HOME_TOP_HEADER_HEIGHT_PX, HomeTab,
        HomeViewData, IDLE_BUCKET_SHOW_MORE_STEP, IdleOrder, NOTICES_SHOW_MORE_STEP, NoticeFilter,
        ONE_HOUR_MS, TimeBucket, clamp_review_index, classify_time_bucket,
        compute_derived_home_state, compute_filtered_notice_indices, filter_forge_notices,
        fingerprint_forge_notices, fingerprint_projects, fingerprint_sessions, format_disk_bytes,
        format_home_row_secondary, format_machine_strip_stats, format_relative_time,
        format_unix_date, group_idle_by_bucket, is_session_reviewable_idle, notice_button_spec,
        partition_home_sessions, pr_and_issue_count, sort_idle_sessions, step_review_index,
    };
    use beep_app::RowStatus;
    use beep_app::state::{
        AppSnapshot, ForgeNotice, ForgeNoticeKind, MachineSummary, ProjectSummary, SessionRow,
        UsageSnapshot,
    };
    use std::sync::Arc;
    use std::time::Instant;

    fn sample_session_at(
        id: &str,
        status: RowStatus,
        updated_ms: i64,
        doing: Option<&str>,
    ) -> SessionRow {
        SessionRow {
            is_idle: status == RowStatus::Idle,
            manager: false,
            id: id.to_owned(),
            machine_id: "m1".to_owned(),
            machine_name: "build-box".to_owned(),
            project_id: Some("p1".to_owned()),
            project_name: Some("acme/widget".to_owned()),
            parent_id: None,
            title: format!("Task {id}"),
            agent: "claude".to_owned(),
            model: None,
            status,
            doing: doing.map(str::to_owned),
            updated_label: "3m".to_owned(),
            updated_ms,
            changed_files: 0,
            cwd: None,
            branch: Some("main".to_owned()),
            last_message_preview: doing.map(str::to_owned),
            last_command: doing.map(str::to_owned),
            is_running: status == RowStatus::Working,
        }
    }

    #[test]
    fn notice_ranges_include_the_boundary_and_skip_unknown_updates() {
        use super::NoticeRange;
        let now = 40 * 86_400_000i64;
        assert!(NoticeRange::All.includes(0, now));
        assert!(!NoticeRange::Day.includes(0, now));
        assert!(NoticeRange::Day.includes(now - 86_400_000, now));
        assert!(!NoticeRange::Week.includes(now - 7 * 86_400_000 - 1, now));
        assert!(NoticeRange::Month.includes(now - 8 * 86_400_000, now));
    }

    #[test]
    fn home_lanes_group_by_status_and_keep_questions_in_the_queue() {
        let now = 172_800_100;
        let mut sessions = [
            RowStatus::Working,
            RowStatus::NeedsYou,
            RowStatus::Unread,
            RowStatus::Idle,
            RowStatus::Idle,
        ]
        .into_iter()
        .enumerate()
        .map(|(index, status)| {
            sample_session_at(
                &index.to_string(),
                status,
                if index == 4 { now - 1000 } else { now },
                None,
            )
        })
        .collect::<Vec<_>>();
        sessions[3].is_idle = false;
        sessions[4].is_idle = false;
        let home = super::compute_derived_home_state(
            &[],
            &sessions,
            &[],
            super::IdleOrder::Latest,
            None,
            super::NoticeFilter::All,
            now,
        );
        assert_eq!(home.needs_you_items.len(), 1);
        assert_eq!(
            home.lanes
                .iter()
                .map(|l| l.row_indices.clone())
                .collect::<Vec<_>>(),
            [vec![0], vec![2], vec![3]]
        );
    }

    #[test]
    fn classifies_local_days_and_excludes_closed_sessions() {
        use chrono::TimeZone;
        let now_ms = chrono::Local
            .with_ymd_and_hms(2026, 1, 14, 12, 0, 0)
            .unwrap()
            .timestamp_millis();
        let mut row = sample_session_at("closed", RowStatus::Idle, now_ms, None);
        assert!(is_session_reviewable_idle(&row));
        row.is_idle = false;
        assert!(!is_session_reviewable_idle(&row));

        assert_eq!(
            classify_time_bucket(now_ms - 15 * 60_000, now_ms),
            TimeBucket::LastHour
        );
        assert_eq!(
            TimeBucket::classify(now_ms - 59 * 60_000, now_ms),
            TimeBucket::LastHour
        );
        assert_eq!(
            classify_time_bucket(now_ms - 2 * ONE_HOUR_MS, now_ms),
            TimeBucket::Today
        );
        assert_eq!(
            classify_time_bucket(now_ms - 30 * ONE_HOUR_MS, now_ms),
            TimeBucket::Yesterday
        );
        assert_eq!(
            classify_time_bucket(now_ms - 4 * 24 * ONE_HOUR_MS, now_ms),
            TimeBucket::LastWeek
        );
        assert_eq!(
            classify_time_bucket(now_ms - 10 * 24 * ONE_HOUR_MS, now_ms),
            TimeBucket::Older
        );
        assert_eq!(classify_time_bucket(0, now_ms), TimeBucket::Older);
    }

    #[test]
    fn review_deck_navigation_wraps_and_clamps_cleanly() {
        // Wrap backward from 0 -> total - 1 and forward from total - 1 -> 0.
        assert_eq!(step_review_index(0, 5, -1), 4);
        assert_eq!(step_review_index(4, 5, 1), 0);
        assert_eq!(step_review_index(2, 5, 1), 3);
        assert_eq!(step_review_index(2, 5, -1), 1);

        // Single-item and empty decks stay at 0 without panicking.
        assert_eq!(step_review_index(0, 1, 1), 0);
        assert_eq!(step_review_index(0, 1, -1), 0);
        assert_eq!(step_review_index(3, 0, 1), 0);

        // Out-of-bounds current index clamps before stepping.
        assert_eq!(clamp_review_index(9, 4), 3);
        assert_eq!(clamp_review_index(2, 4), 2);
        assert_eq!(clamp_review_index(0, 0), 0);
        assert_eq!(step_review_index(99, 4, 1), 0);
    }

    #[test]
    fn idle_sorting_and_bucketing_respect_latest_and_oldest_orders() {
        let now_ms: i64 = 1_800_000_000_000;
        let s_recent = sample_session_at("recent", RowStatus::Idle, now_ms - 10 * 60_000, None);
        let s_yest = sample_session_at("yest", RowStatus::Unread, now_ms - 24 * ONE_HOUR_MS, None);
        let s_week =
            sample_session_at("week", RowStatus::Idle, now_ms - 4 * 24 * ONE_HOUR_MS, None);
        let s_old = sample_session_at("old", RowStatus::Idle, now_ms - 14 * 24 * ONE_HOUR_MS, None);

        let refs = vec![&s_week, &s_recent, &s_old, &s_yest];

        let latest = sort_idle_sessions(&refs, IdleOrder::Latest);
        let latest_ids: Vec<&str> = latest.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(latest_ids, vec!["recent", "yest", "week", "old"]);

        let oldest = sort_idle_sessions(&refs, IdleOrder::Oldest);
        let oldest_ids: Vec<&str> = oldest.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(oldest_ids, vec!["old", "week", "yest", "recent"]);

        let grouped_latest = group_idle_by_bucket(&refs, IdleOrder::Latest, now_ms);
        let latest_buckets: Vec<TimeBucket> = grouped_latest.iter().map(|(b, _)| *b).collect();
        assert_eq!(
            latest_buckets,
            vec![
                TimeBucket::LastHour,
                TimeBucket::Yesterday,
                TimeBucket::LastWeek,
                TimeBucket::Older
            ]
        );

        let grouped_oldest = group_idle_by_bucket(&refs, IdleOrder::Oldest, now_ms);
        let oldest_buckets: Vec<TimeBucket> = grouped_oldest.iter().map(|(b, _)| *b).collect();
        assert_eq!(
            oldest_buckets,
            vec![
                TimeBucket::Older,
                TimeBucket::LastWeek,
                TimeBucket::Yesterday,
                TimeBucket::LastHour
            ]
        );
    }

    #[test]
    fn machine_strip_date_disk_and_notice_helpers_match_spec() {
        assert_eq!(HOME_TOP_HEADER_HEIGHT_PX, 42.0);
        assert_eq!(HOME_MACHINE_STRIP_HEIGHT_PX, 30.0);
        assert_eq!(HOME_TAB_BAR_HEIGHT_PX, 36.0);

        // 2026-12-16 12:00:00 UTC -> Wednesday, December 16
        assert_eq!(format_unix_date(1_797_422_400), "Wednesday, December 16");
        assert_eq!(HomeTab::Board.label(), "BOARD");
        assert_eq!(HomeTab::PrsAndIssues.label(), "PRS AND ISSUES");
        assert_eq!(BoardLayout::Review.label(), "Review");
        assert_eq!(BoardLayout::Lanes.label(), "Lanes");

        assert_eq!(format_disk_bytes(54_000_000_000), "54 GB");
        assert_eq!(format_disk_bytes(6_500_000_000), "6.5 GB");
        assert_eq!(format_disk_bytes(1_100_000_000_000), "1.1 TB");

        let online_busy = MachineSummary {
            id: "m1".to_owned(),
            name: "build-box".to_owned(),
            online: true,
            is_local: true,
            running_sessions: 3,
            free_disk_bytes: Some(54_000_000_000),
            total_disk_bytes: Some(500_000_000_000),
            platform: Some("linux".to_owned()),
            color_index: 0,
        };
        assert_eq!(
            format_machine_strip_stats(&online_busy),
            "3 agents · 54 GB free"
        );

        let online_idle = MachineSummary {
            running_sessions: 0,
            free_disk_bytes: None,
            ..online_busy.clone()
        };
        assert_eq!(format_machine_strip_stats(&online_idle), "idle");

        let offline = MachineSummary {
            online: false,
            ..online_busy
        };
        assert_eq!(format_machine_strip_stats(&offline), "offline");

        let now_ms = 1_000_000_000;
        assert_eq!(format_relative_time(now_ms - 10_000, now_ms), "now");
        assert_eq!(format_relative_time(now_ms - 120_000, now_ms), "2m ago");
        assert_eq!(
            format_relative_time(now_ms - 15 * 3_600_000, now_ms),
            "15h ago"
        );

        let notices = vec![
            ForgeNotice {
                item_number: None,
                labels: vec![],
                id: "pr1".into(),
                kind: ForgeNoticeKind::PullRequest,
                title: "Add native GPUI home".into(),
                project_name: "acme/widget".into(),
                project_color_index: 0,
                subtitle: "#42 · Review requested".into(),
                action_label: "Review PR".into(),
                secondary_action: Some("Open in browser".into()),
                url: None,
                needs_you: true,
                machine_id: None,
                session_id: None,
                updated_ms: now_ms,
            },
            ForgeNotice {
                item_number: None,
                labels: vec![],
                id: "ap1".into(),
                kind: ForgeNoticeKind::Approval,
                title: "Approve migration".into(),
                project_name: "acme/widget".into(),
                project_color_index: 0,
                subtitle: "claude on build-box".into(),
                action_label: "Allow".into(),
                secondary_action: None,
                url: None,
                needs_you: true,
                machine_id: Some("m1".into()),
                session_id: Some("s1".into()),
                updated_ms: now_ms,
            },
        ];
        let sessions = [
            sample_session_at("s1", RowStatus::NeedsYou, now_ms, None),
            sample_session_at("s2", RowStatus::Failed, now_ms, None),
        ];
        let board = compute_derived_home_state(
            &[],
            &sessions,
            &notices,
            IdleOrder::Latest,
            None,
            NoticeFilter::All,
            now_ms,
        );
        // The approval covers s1. The failed session does not need a response.
        assert_eq!(board.needs_you_items.len(), 2);

        assert_eq!(pr_and_issue_count(&notices), 1);
        assert_eq!(
            notice_button_spec(&notices[0]),
            ("Review PR".to_owned(), true)
        );
        assert_eq!(notice_button_spec(&notices[1]), ("Allow".to_owned(), false));
        assert_eq!(filter_forge_notices(&notices, NoticeFilter::All).len(), 2);
        assert_eq!(
            filter_forge_notices(&notices, NoticeFilter::PullRequests).len(),
            1
        );
    }

    #[test]
    fn partitions_sessions_and_formats_secondary_for_compat_exports() {
        let rows = vec![
            sample_session_at("idle", RowStatus::Idle, 0, None),
            sample_session_at("work", RowStatus::Working, 0, Some("Running cargo test")),
            sample_session_at("fail", RowStatus::Failed, 0, Some("Build exited")),
            sample_session_at("need", RowStatus::NeedsYou, 0, Some("Approve plan?")),
            sample_session_at("done", RowStatus::Unread, 0, Some("Checks passed")),
        ];

        let sections = partition_home_sessions(&rows);
        assert!(!sections.is_empty());
        assert!(sections.has_right_column());
        assert_eq!(sections.needs_you.len(), 2);
        assert_eq!(sections.working.len(), 1);
        assert_eq!(sections.unread_finished.len(), 1);

        assert_eq!(
            format_home_row_secondary(&rows[1]).as_deref(),
            Some("acme/widget · Running cargo test")
        );
    }

    #[test]
    fn cached_derived_indices_match_bucketing_and_notices_across_1000_sessions() {
        assert_eq!(DEFAULT_IDLE_BUCKET_LIMIT, 30);
        assert_eq!(IDLE_BUCKET_SHOW_MORE_STEP, 40);
        assert_eq!(DEFAULT_NOTICES_LIMIT, 50);
        assert_eq!(NOTICES_SHOW_MORE_STEP, 50);

        let now_ms: i64 = 1_800_000_000_000;
        let project_names = ["acme/widget", "acme/router", "platform/engine", "infra/ops"];
        let projects: Vec<ProjectSummary> = project_names
            .iter()
            .enumerate()
            .map(|(idx, name)| ProjectSummary {
                last_activity_ms: 0,
                primary_machine_name: None,
                synced: false,
                id: format!("p{idx}"),
                name: (*name).to_owned(),
                local_path: None,
                group: None,
                active_count: 2,
                needs_you_count: 1,
                pinned: idx == 0,
                color_index: (idx as u8) % 8,
                machine_count: 1,
            })
            .collect();

        let mut sessions = Vec::with_capacity(1_000);
        for i in 0..1_000usize {
            let status = match i % 25 {
                0 => RowStatus::Working,
                1 => RowStatus::NeedsYou,
                2 => RowStatus::Failed,
                3..=6 => RowStatus::Unread,
                _ => RowStatus::Idle,
            };
            let age_ms = match i % 20 {
                0 => (i as i64 % 50) * 60_000,
                1 | 2 => (2 + (i as i64 % 40)) * ONE_HOUR_MS,
                3..=5 => (3 + (i as i64 % 4)) * 24 * ONE_HOUR_MS,
                _ => (10 + i as i64) * 24 * ONE_HOUR_MS,
            };
            let mut row =
                sample_session_at(&format!("s-{i:04}"), status, now_ms - age_ms, Some("step"));
            row.project_id = Some(format!("p{}", i % project_names.len()));
            row.project_name = Some(project_names[i % project_names.len()].to_owned());
            row.machine_id = format!("m{}", i % 3);
            sessions.push(row);
        }

        let mut notices = Vec::with_capacity(150);
        for i in 0..150usize {
            let kind = match i % 5 {
                0..=2 => ForgeNoticeKind::PullRequest,
                3 => ForgeNoticeKind::Issue,
                _ => ForgeNoticeKind::Approval,
            };
            notices.push(ForgeNotice {
                item_number: None,
                labels: vec![],
                id: format!("n-{i:03}"),
                kind,
                title: format!("Notice {i}"),
                project_name: project_names[i % project_names.len()].to_owned(),
                project_color_index: (i % 8) as u8,
                subtitle: format!("#{i}"),
                action_label: "Review".to_owned(),
                secondary_action: None,
                url: None,
                needs_you: i % 3 == 0,
                machine_id: None,
                session_id: None,
                updated_ms: now_ms - (i as i64) * 60_000,
            });
        }

        let start = Instant::now();
        let cached = compute_derived_home_state(
            &projects,
            &sessions,
            &notices,
            IdleOrder::Latest,
            None,
            NoticeFilter::All,
            now_ms,
        );
        let build_elapsed = start.elapsed();
        assert!(
            build_elapsed.as_millis() < 100,
            "1000-session derived cache rebuild took {build_elapsed:?}"
        );

        let uncached_idle_refs: Vec<&SessionRow> = sessions
            .iter()
            .filter(|s| is_session_reviewable_idle(s))
            .collect();
        let expected_sorted = sort_idle_sessions(&uncached_idle_refs, IdleOrder::Latest);
        let cached_sorted: Vec<&SessionRow> =
            cached.review_idle.iter().map(|&i| &sessions[i]).collect();
        assert_eq!(cached_sorted, expected_sorted);

        let expected_buckets = group_idle_by_bucket(&uncached_idle_refs, IdleOrder::Latest, now_ms);
        let cached_buckets: Vec<(TimeBucket, Vec<&SessionRow>)> = cached
            .idle_buckets
            .iter()
            .map(|(b, idxs)| (*b, idxs.iter().map(|&i| &sessions[i]).collect()))
            .collect();
        assert_eq!(cached_buckets, expected_buckets);

        // Verify Older bucket has > 500 sessions and bounding caps rendered items at 30 (+40 increments).
        let (_, older_indices) = cached
            .idle_buckets
            .iter()
            .find(|(b, _)| *b == TimeBucket::Older)
            .expect("Older bucket should exist");
        assert!(older_indices.len() > 500);
        assert_eq!(
            older_indices.len().min(DEFAULT_IDLE_BUCKET_LIMIT),
            DEFAULT_IDLE_BUCKET_LIMIT
        );

        // Verify Oldest ordering and project filtering also match uncached helpers.
        let filtered_cached = compute_derived_home_state(
            &projects,
            &sessions,
            &notices,
            IdleOrder::Oldest,
            Some("acme/router"),
            NoticeFilter::PullRequests,
            now_ms,
        );
        let uncached_filtered_refs: Vec<&SessionRow> = sessions
            .iter()
            .filter(|s| is_session_reviewable_idle(s))
            .filter(|s| s.project_name.as_deref() == Some("acme/router"))
            .collect();
        let expected_oldest_buckets =
            group_idle_by_bucket(&uncached_filtered_refs, IdleOrder::Oldest, now_ms);
        let actual_oldest_buckets: Vec<(TimeBucket, Vec<&SessionRow>)> = filtered_cached
            .idle_buckets
            .iter()
            .map(|(b, idxs)| (*b, idxs.iter().map(|&i| &sessions[i]).collect()))
            .collect();
        assert_eq!(actual_oldest_buckets, expected_oldest_buckets);

        // Verify all 4 notice filter counts and index lists match filter_forge_notices.
        assert_eq!(cached.pr_issue_total, pr_and_issue_count(&notices));
        for filter in NoticeFilter::ALL {
            let expected_notices = filter_forge_notices(&notices, filter);
            assert_eq!(
                cached.notice_counts[filter.slot_index()],
                expected_notices.len()
            );
            let idxs = compute_filtered_notice_indices(&notices, filter);
            let actual_notices: Vec<&ForgeNotice> = idxs.iter().map(|&i| &notices[i]).collect();
            assert_eq!(actual_notices, expected_notices);
        }

        // Verify fingerprints remain stable on identical clones and change on mutation.
        let fp_s1 = fingerprint_sessions(&sessions);
        let fp_s2 = fingerprint_sessions(&sessions.clone());
        assert_eq!(fp_s1, fp_s2);
        let mut mutated_sessions = sessions.clone();
        mutated_sessions[500].status = RowStatus::NeedsYou;
        assert_ne!(fp_s1, fingerprint_sessions(&mutated_sessions));
        assert_eq!(
            fingerprint_projects(&projects),
            fingerprint_projects(&projects.clone())
        );
        assert_eq!(
            fingerprint_forge_notices(&notices),
            fingerprint_forge_notices(&notices.clone())
        );
    }

    #[test]
    fn home_view_data_default_and_clones_share_arc_allocations() {
        let empty = HomeViewData::default();
        assert!(empty.machines.is_empty());
        assert!(empty.projects.is_empty());
        assert!(empty.sessions.is_empty());
        assert!(empty.forge_notices.is_empty());
        assert_eq!(*empty.usage, UsageSnapshot::default());

        let mut snap = AppSnapshot::default();
        snap.sessions
            .push(sample_session_at("s1", RowStatus::Idle, 1_000, None));
        let data = HomeViewData::from_snapshot(&snap, None, Some("ticket-1".to_owned()));
        let cloned = data.clone();

        assert_eq!(cloned.sessions.len(), 1);
        assert!(Arc::ptr_eq(&data.machines, &cloned.machines));
        assert!(Arc::ptr_eq(&data.projects, &cloned.projects));
        assert!(Arc::ptr_eq(&data.sessions, &cloned.sessions));
        assert!(Arc::ptr_eq(&data.forge_notices, &cloned.forge_notices));
        assert!(Arc::ptr_eq(&data.usage, &cloned.usage));
    }
}
