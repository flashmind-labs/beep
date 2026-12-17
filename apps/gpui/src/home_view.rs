//! Native GPUI port of the original Beep Home screen:
//! - Top header bar (`40px`, draggable) with date, live inline `UsageSnapshot` items, and bell badge
//! - Machine health strip (`30px`) across paired nodes
//! - Sub-navigation tabs (`BOARD`, `PRS AND ISSUES`, `MACHINES`) with `Review | Lanes` switch
//! - `BOARD` `Review` mode: `NEEDS YOU` queue, `{idx+1} OF {total}` inline Quick Review deck with
//!   `gpui_kit::component::input::Input` reply field, `RUNNING` cards, and collapsible time-bucketed
//!   `IDLE` rows (`LAST HOUR`, `YESTERDAY`, `LAST WEEK`, `OLDER`)
//! - `BOARD` `Lanes` mode: horizontal project columns (`300px`)
//! - `PRS AND ISSUES` filterable forge notice list and `MACHINES` grid with phone pairing QR slot.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use beep_app::RowStatus;
use beep_app::state::{
    AppSnapshot, ForgeNotice, ForgeNoticeKind, MachineSummary, MeshBanner, ProjectSummary,
    SessionRow, UsagePill, UsageSnapshot, UsageTone, deterministic_color_index,
};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Render, RenderImage, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, WindowControlArea, div, img, px, rgb,
};

use crate::icons::{self, UiGlyph};
use crate::painted_art;
use crate::theme::{BeepPalette, RADIUS_MD, RADIUS_SM, RADIUS_XS, mono_font, sans_font};

/// Height of the top Home window header bar (`40px`).
pub const HOME_TOP_HEADER_HEIGHT_PX: f32 = 40.0;

/// Legacy alias kept so existing workspace callers compile without changes.
pub const HOME_HEADER_HEIGHT_PX: f32 = HOME_TOP_HEADER_HEIGHT_PX;

/// Height of the horizontal machine health strip (`30px`).
pub const HOME_MACHINE_STRIP_HEIGHT_PX: f32 = 30.0;

/// Height of the sub-navigation tab bar (`36px`).
pub const HOME_TAB_BAR_HEIGHT_PX: f32 = 36.0;

/// Fixed width of the left column (`Quick Review` + `RUNNING`) in `BOARD -> Review` mode (`370px`).
pub const HOME_REVIEW_LEFT_WIDTH_PX: f32 = 370.0;

/// Aligned width of the project swatch + project name column in `IDLE` rows (`160px`).
pub const HOME_IDLE_PROJECT_COL_WIDTH_PX: f32 = 160.0;

/// Fixed width of each project column in `BOARD -> Lanes` mode (`300px`).
pub const HOME_LANE_WIDTH_PX: f32 = 300.0;

/// Side length of the phone pairing QR frame on the `MACHINES` tab (`148px`).
pub const HOME_PAIRING_QR_SLOT_PX: f32 = 148.0;

/// Maximum width constant preserved for legacy callers.
pub const HOME_MAX_WIDTH_PX: f32 = 1080.0;

const LINEAR_INDIGO_HEX: u32 = 0x5E6AD2;
const MACHINE_STRIP_DARK_HEX: u32 = 0x121315;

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
const FORTY_EIGHT_HOURS_MS: i64 = 48 * ONE_HOUR_MS;
const ONE_WEEK_MS: i64 = 7 * 24 * ONE_HOUR_MS;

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
    Yesterday,
    LastWeek,
    Older,
}

impl TimeBucket {
    /// Ordered from most recent to oldest.
    pub const ALL: [Self; 4] = [Self::LastHour, Self::Yesterday, Self::LastWeek, Self::Older];

    /// Ordered from oldest to most recent (used when `IdleOrder::Oldest` is active).
    pub const ALL_OLDEST: [Self; 4] =
        [Self::Older, Self::LastWeek, Self::Yesterday, Self::LastHour];

    /// Uppercase micro-mono section title.
    pub const fn label(self) -> &'static str {
        match self {
            Self::LastHour => "LAST HOUR",
            Self::Yesterday => "YESTERDAY",
            Self::LastWeek => "LAST WEEK",
            Self::Older => "OLDER",
        }
    }

    /// Default expansion state before user overrides (`LAST HOUR` and `YESTERDAY` start open;
    /// `LAST WEEK` and `OLDER` start folded unless they hold the active review session).
    pub const fn default_expanded(self) -> bool {
        matches!(self, Self::LastHour | Self::Yesterday)
    }

    /// Classifies an idle session timestamp (`updated_ms`) relative to `now_ms`.
    pub fn classify(updated_ms: i64, now_ms: i64) -> Self {
        classify_time_bucket(updated_ms, now_ms)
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
#[derive(Clone, Default)]
pub struct HomeViewData {
    pub banner: MeshBanner,
    pub machines: Vec<MachineSummary>,
    pub projects: Vec<ProjectSummary>,
    pub sessions: Vec<SessionRow>,
    pub usage: UsageSnapshot,
    pub forge_notices: Vec<ForgeNotice>,
    pub pairing_qr: Option<Arc<RenderImage>>,
    pub pairing_ticket: Option<String>,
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
            machines: snapshot.machines.clone(),
            projects: snapshot.projects.clone(),
            sessions: snapshot.sessions.clone(),
            usage: snapshot.usage.clone(),
            forge_notices: snapshot.forge_notices.clone(),
            pairing_qr,
            pairing_ticket,
        }
    }
}

/// Classifies `updated_ms` relative to `now_ms` into one of the four Home idle [`TimeBucket`]s.
pub fn classify_time_bucket(updated_ms: i64, now_ms: i64) -> TimeBucket {
    if updated_ms <= 0 {
        return TimeBucket::Older;
    }
    let elapsed = (now_ms - updated_ms).max(0);
    if elapsed < ONE_HOUR_MS {
        TimeBucket::LastHour
    } else if elapsed < FORTY_EIGHT_HOURS_MS {
        TimeBucket::Yesterday
    } else if elapsed < ONE_WEEK_MS {
        TimeBucket::LastWeek
    } else {
        TimeBucket::Older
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

/// True when a session belongs in the `IDLE` list and Quick Review deck (finished/idle sessions
/// that are not actively running and not waiting in the `NEEDS YOU` approval queue).
pub fn is_session_reviewable_idle(row: &SessionRow) -> bool {
    !is_session_running(row) && row.status != RowStatus::NeedsYou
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
struct CachedProjectLane {
    key: String,
    project_id: Option<String>,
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
        h.write_str(&s.agent);
        h.write_u8(row_status_tag(s.status));
        h.write_bool(s.is_running);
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
    needs_you: Vec<usize>,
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
    lanes: Vec<CachedProjectLane>,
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

    let mut per_bucket: [Vec<usize>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    for &idx in &review_idle {
        let slot = match classify_time_bucket(sessions[idx].updated_ms, now_ms) {
            TimeBucket::LastHour => 0,
            TimeBucket::Yesterday => 1,
            TimeBucket::LastWeek => 2,
            TimeBucket::Older => 3,
        };
        per_bucket[slot].push(idx);
    }

    let bucket_order = match idle_order {
        IdleOrder::Latest => TimeBucket::ALL,
        IdleOrder::Oldest => TimeBucket::ALL_OLDEST,
    };

    let mut idle_buckets = Vec::with_capacity(bucket_order.len());
    for bucket in bucket_order {
        let slot = match bucket {
            TimeBucket::LastHour => 0,
            TimeBucket::Yesterday => 1,
            TimeBucket::LastWeek => 2,
            TimeBucket::Older => 3,
        };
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
    let mut lanes: Vec<CachedProjectLane> = Vec::with_capacity(projects.len() + 1);
    let mut lane_index_by_name: HashMap<String, usize> = HashMap::with_capacity(projects.len());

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

        let lane_key = proj.name.to_ascii_lowercase();
        if !lane_index_by_name.contains_key(&lane_key) {
            let idx = lanes.len();
            lane_index_by_name.insert(lane_key.clone(), idx);
            lanes.push(CachedProjectLane {
                key: lane_key,
                project_id: Some(proj.id.clone()),
                name: proj.name.clone(),
                color_index: proj.color_index,
                row_indices: Vec::new(),
            });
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
    let mut covered_sessions: HashSet<(&str, &str)> = HashSet::new();
    let mut needs_you_items = Vec::new();

    for notice in forge_notices {
        notice_counts[NoticeFilter::All.slot_index()] += 1;
        if notice.needs_you {
            notice_counts[NoticeFilter::NeedsYou.slot_index()] += 1;
            if let (Some(m), Some(s)) = (notice.machine_id.as_deref(), notice.session_id.as_deref())
            {
                covered_sessions.insert((m, s));
            }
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

    let mut needs_you = Vec::new();
    let mut running = Vec::new();
    let mut has_any_idle = false;
    let mut session_colors = Vec::with_capacity(sessions.len());
    let mut unassigned_lane_rows = Vec::new();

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
        } else if row.status != RowStatus::NeedsYou {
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

        if row.status == RowStatus::NeedsYou {
            needs_you.push(idx);
            if !covered_sessions.contains(&(row.machine_id.as_str(), row.id.as_str())) {
                let project_name = project_label.to_owned();
                let prompt = row
                    .doing
                    .as_deref()
                    .or(row.last_message_preview.as_deref())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("Waiting for approval");

                needs_you_items.push(NeedsYouItem {
                    id: format!("approval:{}:{}", row.machine_id, row.id),
                    kind: ForgeNoticeKind::Approval,
                    title: row.title.clone(),
                    project_name,
                    project_color_index: swatch_idx,
                    subtitle: format!(
                        "{} on {} · {prompt}",
                        friendly_agent_name(&row.agent),
                        row.machine_name
                    ),
                    action_label: "Allow once".to_owned(),
                    action_has_menu: false,
                    url: None,
                    machine_id: Some(row.machine_id.clone()),
                    session_id: Some(row.id.clone()),
                });
            }
        }

        if let Some(proj_name) = row
            .project_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let lane_key = proj_name.to_ascii_lowercase();
            if let Some(&lane_idx) = lane_index_by_name.get(&lane_key) {
                lanes[lane_idx].row_indices.push(idx);
            } else {
                let lane_idx = lanes.len();
                lane_index_by_name.insert(lane_key.clone(), lane_idx);
                lanes.push(CachedProjectLane {
                    key: lane_key,
                    project_id: row.project_id.clone(),
                    name: proj_name.to_owned(),
                    color_index: deterministic_color_index(proj_name),
                    row_indices: vec![idx],
                });
            }
        } else {
            unassigned_lane_rows.push(idx);
        }
    }

    lanes.retain(|lane| !lane.row_indices.is_empty());
    if !unassigned_lane_rows.is_empty() {
        lanes.push(CachedProjectLane {
            key: "__unassigned__".to_owned(),
            project_id: None,
            name: "Other folders".to_owned(),
            color_index: 7,
            row_indices: unassigned_lane_rows,
        });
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
        needs_you,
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
    machines: Vec<MachineSummary>,
    projects: Vec<ProjectSummary>,
    sessions: Vec<SessionRow>,
    usage: UsageSnapshot,
    forge_notices: Vec<ForgeNotice>,
    pairing_qr: Option<Arc<RenderImage>>,
    pairing_ticket: Option<String>,
    projects_fingerprint: u64,
    sessions_fingerprint: u64,
    notices_fingerprint: u64,
    derived_dirty: bool,
    #[allow(dead_code)]
    cached_needs_you: Vec<usize>,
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
    cached_lanes: Vec<CachedProjectLane>,
    cached_active_reply_placeholder: SharedString,
    idle_bucket_limits: HashMap<TimeBucket, usize>,
    notices_limit: usize,
    lane_limits: HashMap<String, usize>,
    tab: HomeTab,
    board_layout: BoardLayout,
    idle_order: IdleOrder,
    project_filter: Option<String>,
    notice_filter: NoticeFilter,
    bucket_overrides: HashMap<TimeBucket, bool>,
    selected_review_key: Option<(String, String)>,
    review_index: usize,
    review_closed: bool,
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
            machines: Vec::new(),
            projects: Vec::new(),
            sessions: Vec::new(),
            usage: UsageSnapshot::default(),
            forge_notices: Vec::new(),
            pairing_qr: None,
            pairing_ticket: None,
            projects_fingerprint: fingerprint_projects(&[]),
            sessions_fingerprint: fingerprint_sessions(&[]),
            notices_fingerprint: fingerprint_forge_notices(&[]),
            derived_dirty: false,
            cached_needs_you: Vec::new(),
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
            bucket_overrides: HashMap::new(),
            selected_review_key: None,
            review_index: 0,
            review_closed: false,
            reply_input,
            reply_placeholder: initial_placeholder,
            focus_handle: cx.focus_handle(),
            _subscriptions: vec![reply_sub],
        }
    }

    /// Synchronizes domain state into [`HomeView`], calling `cx.notify()` strictly when values change.
    pub fn sync_data(&mut self, data: HomeViewData, cx: &mut Context<Self>) {
        let qr_changed = !opt_arc_ptr_eq(&self.pairing_qr, &data.pairing_qr);
        let new_projects_fp = fingerprint_projects(&data.projects);
        let new_sessions_fp = fingerprint_sessions(&data.sessions);
        let new_notices_fp = fingerprint_forge_notices(&data.forge_notices);

        let projects_changed =
            new_projects_fp != self.projects_fingerprint || self.projects != data.projects;
        let sessions_changed =
            new_sessions_fp != self.sessions_fingerprint || self.sessions != data.sessions;
        let notices_changed =
            new_notices_fp != self.notices_fingerprint || self.forge_notices != data.forge_notices;
        let derived_inputs_changed = projects_changed || sessions_changed || notices_changed;

        let chrome_changed = qr_changed
            || self.banner != data.banner
            || self.machines != data.machines
            || self.usage != data.usage
            || self.pairing_ticket != data.pairing_ticket;

        if !derived_inputs_changed && !chrome_changed {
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

        let projects_changed =
            new_projects_fp != self.projects_fingerprint || self.projects != snapshot.projects;
        let sessions_changed =
            new_sessions_fp != self.sessions_fingerprint || self.sessions != snapshot.sessions;
        let notices_changed = new_notices_fp != self.notices_fingerprint
            || self.forge_notices != snapshot.forge_notices;
        let derived_inputs_changed = projects_changed || sessions_changed || notices_changed;

        let banner_changed = self.banner != snapshot.banner;
        let machines_changed = self.machines != snapshot.machines;
        let usage_changed = self.usage != snapshot.usage;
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
            self.machines = snapshot.machines.clone();
        }
        if projects_changed {
            self.projects = snapshot.projects.clone();
            self.projects_fingerprint = new_projects_fp;
        }
        if sessions_changed {
            self.sessions = snapshot.sessions.clone();
            self.sessions_fingerprint = new_sessions_fp;
        }
        if usage_changed {
            self.usage = snapshot.usage.clone();
        }
        if notices_changed {
            self.forge_notices = snapshot.forge_notices.clone();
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

    /// Active filter on the `PRS AND ISSUES` tab.
    pub const fn notice_filter(&self) -> NoticeFilter {
        self.notice_filter
    }

    /// Switches the active `PRS AND ISSUES` notice filter and resets the visible notice limit.
    pub fn set_notice_filter(&mut self, filter: NoticeFilter, cx: &mut Context<Self>) {
        if self.notice_filter != filter {
            self.notice_filter = filter;
            self.notices_limit = DEFAULT_NOTICES_LIMIT;
            if self.derived_dirty {
                self.ensure_derived_cache(current_epoch_ms());
            } else {
                self.cached_filtered_notices =
                    compute_filtered_notice_indices(&self.forge_notices, self.notice_filter);
            }
            cx.notify();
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
        self.cached_needs_you = computed.needs_you;
        self.cached_needs_you_items = computed.needs_you_items;
        self.cached_running = computed.running;
        self.cached_has_any_idle = computed.has_any_idle;
        self.cached_review_idle = computed.review_idle;
        self.cached_idle_buckets = computed.idle_buckets;
        self.cached_notice_counts = computed.notice_counts;
        self.cached_pr_issue_total = computed.pr_issue_total;
        self.cached_filtered_notices = computed.filtered_notices;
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
        if m.platform || m.control || m.alt || m.shift {
            return;
        }
        match event.keystroke.key.as_str() {
            "left" => self.step_review(-1, cx),
            "right" => self.step_review(1, cx),
            _ => {}
        }
    }

    fn render_top_header(
        &self,
        needs_you_count: usize,
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let hover_bg = home_row_hover_bg(&palette);
        let date_str = format_today_date();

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
                    .child("Home"),
            )
            .child(
                div()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(date_str)),
            );

        let mut right = div().flex().items_center().gap(px(12.0)).flex_shrink_0();

        if !self.usage.pills.is_empty() {
            let mut strip = div()
                .id("home-usage-pill-strip")
                .flex()
                .items_center()
                .gap(px(12.0));

            for pill in &self.usage.pills {
                strip = strip.child(render_usage_pill_item(pill, &palette));
            }
            right = right.child(strip);
        } else if let Some(cost) = self.usage.today_cost_usd {
            right = right.child(
                div()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(format!("${cost:.2} today"))),
            );
        }

        let mut bell = div()
            .id("home-header-bell")
            .relative()
            .w(px(26.0))
            .h(px(26.0))
            .rounded(px(RADIUS_XS))
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.tab = HomeTab::Board;
                cx.notify();
            }))
            .child(crate::icons::render_glyph(
                UiGlyph::Bell,
                14.0,
                palette.muted,
            ));

        if needs_you_count > 0 {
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
            .id("home-top-header")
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
            .gap(px(12.0))
            .child(left)
            .child(right)
            .into_any_element()
    }

    fn render_machine_strip(&self, palette: &BeepPalette, cx: &Context<Self>) -> AnyElement {
        let palette = *palette;
        let hover_bg = home_row_hover_bg(&palette);
        let strip_bg = if palette.dark {
            Hsla::from(rgb(MACHINE_STRIP_DARK_HEX))
        } else {
            palette.bg_sidebar
        };

        let mut row = div()
            .id("home-machine-strip")
            .h(px(HOME_MACHINE_STRIP_HEIGHT_PX))
            .flex_shrink_0()
            .w_full()
            .px(px(16.0))
            .bg(strip_bg)
            .border_b_1()
            .border_color(palette.border)
            .overflow_x_hidden()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(14.0));

        if self.machines.is_empty() {
            let banner_text = match &self.banner {
                MeshBanner::Opening => "Connecting to your machines...",
                MeshBanner::Unpaired => "Unpaired desktop controller",
                MeshBanner::Failed(err) => err.as_str(),
                MeshBanner::Ready { .. } => "No paired machines",
            };
            return row
                .child(
                    div()
                        .whitespace_nowrap()
                        .font_family(mono_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(12.0))
                        .text_color(palette.muted)
                        .child(SharedString::from(banner_text.to_owned())),
                )
                .into_any_element();
        }

        for machine in &self.machines {
            let machine_id = machine.id.clone();
            let online = machine.online;
            let dot_color = if online {
                home_swatch_color(machine.color_index)
            } else {
                palette.dim.opacity(0.5)
            };
            let stats_label = format_machine_strip_stats(machine);

            let item = div()
                .id(ElementId::Name(SharedString::from(format!(
                    "home-mstrip-{}",
                    machine.id
                ))))
                .h(px(HOME_MACHINE_STRIP_HEIGHT_PX))
                .px(px(4.0))
                .flex_shrink_0()
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .flex()
                .items_center()
                .gap(px(6.0))
                .on_click(cx.listener(move |_this, _, _, cx| {
                    cx.emit(HomeViewEvent::OpenMachine(machine_id.clone()));
                }))
                .child(
                    div()
                        .w(px(6.0))
                        .h(px(6.0))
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
                        .text_color(if online {
                            palette.fg.opacity(0.9)
                        } else {
                            palette.muted
                        })
                        .child(SharedString::from(machine.name.clone())),
                )
                .child(
                    div()
                        .whitespace_nowrap()
                        .font_family(mono_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(12.0))
                        .text_color(if online { palette.muted } else { palette.dim })
                        .child(SharedString::from(stats_label)),
                );

            row = row.child(item);
        }

        row.into_any_element()
    }

    fn render_sub_nav_bar(&self, palette: &BeepPalette, cx: &Context<Self>) -> AnyElement {
        let palette = *palette;
        let pr_issue_total = self.cached_pr_issue_total;

        let tabs_spec: [(HomeTab, Option<usize>); 3] = [
            (HomeTab::Board, None),
            (HomeTab::PrsAndIssues, Some(pr_issue_total)),
            (HomeTab::Machines, None),
        ];

        let mut left_tabs = div().h_full().flex().items_center().gap(px(18.0));

        for (tab_variant, count_opt) in tabs_spec {
            let active = self.tab == tab_variant;
            let tab_id = match tab_variant {
                HomeTab::Board => "home-tab-board",
                HomeTab::PrsAndIssues => "home-tab-prs",
                HomeTab::Machines => "home-tab-machines",
            };

            let mut btn = div()
                .id(tab_id)
                .relative()
                .h_full()
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(5.0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_tab(tab_variant, cx);
                }))
                .child(
                    div()
                        .font_family(sans_font())
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_size(px(12.5))
                        .text_color(if active { palette.fg } else { palette.muted })
                        .hover(move |s| s.text_color(palette.fg))
                        .child(tab_variant.label()),
                );

            if let Some(count) = count_opt {
                btn = btn.child(
                    div()
                        .font_family(mono_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(11.0))
                        .text_color(if active { palette.muted } else { palette.dim })
                        .child(SharedString::from(count.to_string())),
                );
            }

            if active {
                btn = btn.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(px(1.5))
                        .bg(palette.accent),
                );
            }

            left_tabs = left_tabs.child(btn);
        }

        let mut bar = div()
            .h(px(HOME_TAB_BAR_HEIGHT_PX))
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
            .child(left_tabs);

        if self.tab == HomeTab::Board {
            let toggle = div()
                .h(px(24.0))
                .p(px(2.0))
                .rounded(px(5.0))
                .bg(home_running_card_bg(&palette))
                .border_1()
                .border_color(palette.border)
                .flex()
                .items_center()
                .gap(px(2.0))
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
            .h(px(18.0))
            .px(px(8.0))
            .rounded(px(3.5))
            .cursor_pointer()
            .flex()
            .items_center()
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(11.5))
            .text_color(if active { palette.fg } else { palette.muted })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_board_layout(mode, cx);
            }))
            .child(mode.label());

        if active {
            pill = pill.bg(home_segment_pill_active_bg(&palette));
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
            .px(px(18.0))
            .py(px(16.0))
            .flex()
            .flex_col()
            .gap(px(18.0));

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

        let mut left_col = div()
            .w(px(HOME_REVIEW_LEFT_WIDTH_PX))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(18.0));

        if let (Some(session_idx), Some(review_row)) = (active_review_session_idx, active_review) {
            let color_idx = self
                .cached_session_colors
                .get(session_idx)
                .copied()
                .unwrap_or(0);
            left_col = left_col.child(self.render_quick_review_deck(
                review_row,
                color_idx,
                active_idx,
                self.cached_review_idle.len(),
                now_ms,
                &palette,
                cx,
            ));
        }

        left_col = left_col.child(self.render_running_section(&self.cached_running, &palette, cx));

        let right_col = self.render_idle_column(
            active_review.map(|r| (r.machine_id.as_str(), r.id.as_str())),
            active_bucket,
            now_ms,
            &palette,
            cx,
        );

        let columns = div()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(20.0))
            .child(left_col)
            .child(right_col);

        content = content.child(columns);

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
        let btn_bg = home_action_btn_bg(&palette);
        let btn_border = home_action_btn_border(&palette);

        let mut container = div()
            .w_full()
            .rounded(px(RADIUS_SM))
            .bg(home_deck_bg(&palette))
            .border_1()
            .border_color(palette.border)
            .flex()
            .flex_col();

        for (idx, item) in items.iter().enumerate() {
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

            let mut action_btn = div()
                .id(ElementId::Name(SharedString::from(format!(
                    "home-needs-act-{idx}"
                ))))
                .h(px(24.0))
                .px(px(9.0))
                .rounded(px(RADIUS_XS))
                .bg(btn_bg)
                .border_1()
                .border_color(btn_border)
                .cursor_pointer()
                .hover(move |s| s.bg(palette.bg_hover).border_color(palette.border_strong))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(4.5))
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(palette.fg.opacity(0.92))
                .on_click(cx.listener(move |_this, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(HomeViewEvent::NoticeAction {
                        notice_id: notice_id.clone(),
                        url: url.clone(),
                        machine_id: machine_id.clone(),
                        session_id: session_id.clone(),
                    });
                }))
                .child(SharedString::from(item.action_label.clone()));

            if item.action_has_menu {
                action_btn = action_btn.child(icons::render_glyph(
                    icons::UiGlyph::ChevronDown,
                    9.0,
                    palette.muted,
                ));
            }

            let mut row = div()
                .id(ElementId::Name(SharedString::from(format!(
                    "home-needs-row-{idx}"
                ))))
                .w_full()
                .px(px(12.0))
                .py(px(8.0))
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
                        .gap(px(1.5))
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .font_family(sans_font())
                                .font_weight(FontWeight::MEDIUM)
                                .text_size(px(13.0))
                                .line_height(px(18.0))
                                .text_color(palette.fg.opacity(0.94))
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
                                        .w(px(6.0))
                                        .h(px(6.0))
                                        .rounded_full()
                                        .flex_shrink_0()
                                        .bg(swatch),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(sans_font())
                                        .font_weight(FontWeight::NORMAL)
                                        .text_size(px(11.5))
                                        .text_color(palette.muted)
                                        .child(SharedString::from(sub_text)),
                                ),
                        ),
                )
                .child(action_btn);

            if idx + 1 < items.len() {
                row = row.border_b_1().border_color(palette.border.opacity(0.6));
            }
            container = container.child(row);
        }

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(render_micro_section_header(
                "NEEDS YOU",
                items.len(),
                None,
                &palette,
            ))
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
        let btn_bg = home_action_btn_bg(&palette);
        let btn_border = home_action_btn_border(&palette);
        let hover_bg = home_row_hover_bg(&palette);
        let has_reply_text = !self.reply_input.read(cx).value().trim().is_empty();

        let pop_machine = row.machine_id.clone();
        let pop_session = row.id.clone();
        let title_machine = row.machine_id.clone();
        let title_session = row.id.clone();

        let close_btn = div()
            .id("home-deck-close")
            .h(px(24.0))
            .px(px(6.0))
            .rounded(px(RADIUS_XS))
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg).text_color(palette.fg))
            .flex()
            .items_center()
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(12.0))
            .text_color(palette.muted)
            .on_click(cx.listener(|this, _, _, cx| {
                this.review_closed = true;
                cx.notify();
            }))
            .child("Close");

        let back_btn = div()
            .id("home-deck-back")
            .h(px(24.0))
            .px(px(8.0))
            .rounded(px(RADIUS_XS))
            .bg(btn_bg)
            .border_1()
            .border_color(btn_border)
            .cursor_pointer()
            .hover(move |s| s.bg(palette.bg_hover).border_color(palette.border_strong))
            .flex()
            .items_center()
            .gap(px(4.0))
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(12.0))
            .text_color(palette.fg.opacity(0.92))
            .on_click(cx.listener(|this, _, _, cx| {
                this.step_review(-1, cx);
            }))
            .child(icons::chevron_left(palette.dim))
            .child("Back");

        let next_btn = div()
            .id("home-deck-next")
            .h(px(24.0))
            .px(px(8.0))
            .rounded(px(RADIUS_XS))
            .bg(btn_bg)
            .border_1()
            .border_color(btn_border)
            .cursor_pointer()
            .hover(move |s| s.bg(palette.bg_hover).border_color(palette.border_strong))
            .flex()
            .items_center()
            .gap(px(4.0))
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(12.0))
            .text_color(palette.fg.opacity(0.92))
            .on_click(cx.listener(|this, _, _, cx| {
                this.step_review(1, cx);
            }))
            .child("Next")
            .child(icons::render_glyph(
                icons::UiGlyph::ChevronRight,
                11.0,
                palette.dim,
            ));

        let pop_btn = div()
            .id("home-deck-popout")
            .w(px(24.0))
            .h(px(24.0))
            .rounded(px(RADIUS_XS))
            .bg(btn_bg)
            .border_1()
            .border_color(btn_border)
            .cursor_pointer()
            .hover(move |s| s.bg(palette.bg_hover).border_color(palette.border_strong))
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
                11.5,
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
                    .gap(px(5.0))
                    .child(back_btn)
                    .child(next_btn)
                    .child(pop_btn),
            );

        let progress_ratio = if total == 0 {
            0.0
        } else {
            ((idx + 1) as f32 / total as f32).clamp(0.04, 1.0)
        };
        let progress_bar = div()
            .w_full()
            .h(px(1.5))
            .rounded_full()
            .bg(palette.border)
            .child(
                div()
                    .h_full()
                    .w(gpui_kit::relative(progress_ratio))
                    .rounded_full()
                    .bg(indigo),
            );

        let project_label = row
            .project_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(row.machine_name.as_str());
        let project_swatch = home_swatch_color(project_color_index);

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
                            .w(px(7.0))
                            .h(px(7.0))
                            .rounded(px(2.0))
                            .flex_shrink_0()
                            .bg(project_swatch),
                    )
                    .child(
                        div()
                            .truncate()
                            .font_family(sans_font())
                            .font_weight(FontWeight::NORMAL)
                            .text_size(px(11.5))
                            .text_color(palette.muted)
                            .child(SharedString::from(project_label.to_owned())),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.5))
                    .text_color(palette.dim)
                    .child(SharedString::from(session_time_label(row, now_ms))),
            );

        let title_el = div()
            .id("home-deck-title")
            .w_full()
            .cursor_pointer()
            .hover(move |s| s.text_color(palette.fg.opacity(0.85)))
            .font_family(sans_font())
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(14.0))
            .line_height(px(20.0))
            .text_color(palette.fg)
            .on_click(cx.listener(move |_this, _, _, cx| {
                cx.emit(HomeViewEvent::OpenSession {
                    machine_id: title_machine.clone(),
                    session_id: title_session.clone(),
                });
            }))
            .child(SharedString::from(row.title.clone()));

        let preview_raw = row
            .last_message_preview
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| row.doing.as_deref().filter(|s| !s.trim().is_empty()))
            .unwrap_or("Turn finished. Ready for your review or follow-up reply.");
        let preview_clamped = clamp_preview_text(preview_raw, 220, 3);

        let preview_el = div()
            .w_full()
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(13.0))
            .line_height(px(19.0))
            .text_color(palette.muted)
            .child(SharedString::from(preview_clamped));

        let send_bg = if has_reply_text {
            indigo
        } else {
            indigo.opacity(0.55)
        };
        let send_btn = div()
            .id("home-deck-send")
            .h(px(26.0))
            .px(px(10.0))
            .rounded(px(RADIUS_XS))
            .bg(send_bg)
            .cursor_pointer()
            .hover(move |s| {
                s.bg(if has_reply_text {
                    indigo.opacity(0.9)
                } else {
                    indigo.opacity(0.65)
                })
            })
            .flex_shrink_0()
            .flex()
            .items_center()
            .font_family(sans_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(12.0))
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
                    .h(px(28.0))
                    .px(px(8.0))
                    .rounded(px(RADIUS_XS))
                    .bg(palette.bg_base)
                    .border_1()
                    .border_color(palette.border)
                    .flex()
                    .items_center()
                    .child(
                        Input::new(&self.reply_input)
                            .xsmall()
                            .appearance(false)
                            .cleanable(true)
                            .w_full()
                            .font_family(sans_font())
                            .text_size(px(13.0))
                            .text_color(palette.fg),
                    ),
            )
            .child(send_btn);

        let card = div()
            .w_full()
            .rounded(px(RADIUS_SM))
            .bg(home_deck_bg(&palette))
            .border_1()
            .border_color(palette.border)
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(9.0))
            .child(top_controls)
            .child(progress_bar)
            .child(project_row)
            .child(title_el)
            .child(preview_el)
            .child(reply_footer);

        let header_title = format!("{} OF {}", idx + 1, total);

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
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

        let mut list = div().w_full().flex().flex_col().gap(px(6.0));

        if running_indices.is_empty() {
            list = list.child(
                div()
                    .w_full()
                    .rounded(px(RADIUS_SM))
                    .bg(home_running_card_bg(&palette))
                    .border_1()
                    .border_color(palette.border)
                    .px(px(12.0))
                    .py(px(9.0))
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.0))
                    .text_color(palette.dim)
                    .child("No sessions running right now."),
            );
        } else {
            for &session_idx in running_indices {
                if let Some(row) = self.sessions.get(session_idx) {
                    list = list.child(self.render_running_card(row, &palette, cx));
                }
            }
        }

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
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
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let machine_id = row.machine_id.clone();
        let session_id = row.id.clone();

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
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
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
                    .child(SharedString::from(row.title.clone())),
            )
            .child(icons::render_glyph(
                icons::UiGlyph::ExternalLink,
                11.5,
                palette.dim,
            ));

        let line2 = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.0))
            .min_w_0()
            .child(render_bare_harness_icon(&row.agent, &palette))
            .child(
                div()
                    .w(px(6.0))
                    .h(px(6.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(palette.ok),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .child(SharedString::from(meta_line)),
            );

        let mut card = div()
            .id(ElementId::Name(SharedString::from(format!(
                "home-run-{}-{}",
                row.machine_id, row.id
            ))))
            .w_full()
            .rounded(px(RADIUS_SM))
            .bg(home_running_card_bg(&palette))
            .border_1()
            .border_color(palette.border)
            .px(px(12.0))
            .py(px(9.0))
            .cursor_pointer()
            .hover(move |s| s.bg(palette.bg_surface).border_color(palette.border_strong))
            .flex()
            .flex_col()
            .gap(px(5.0))
            .on_click(cx.listener(move |_this, _, _, cx| {
                cx.emit(HomeViewEvent::OpenSession {
                    machine_id: machine_id.clone(),
                    session_id: session_id.clone(),
                });
            }))
            .child(line1)
            .child(line2);

        if let Some(cmd) = row
            .last_command
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| row.doing.as_deref().filter(|s| !s.trim().is_empty()))
        {
            card = card.child(
                div()
                    .w_full()
                    .truncate()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .child(SharedString::from(cmd.to_owned())),
            );
        }

        card.into_any_element()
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
        let ctl_bg = home_running_card_bg(&palette);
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
            .rounded(px(RADIUS_XS))
            .bg(ctl_bg)
            .border_1()
            .border_color(palette.border)
            .cursor_pointer()
            .hover(move |s| s.bg(palette.bg_hover).border_color(palette.border_strong))
            .flex()
            .items_center()
            .gap(px(5.0))
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(12.0))
            .text_color(palette.fg.opacity(0.9))
            .on_click(cx.listener(|this, _, _, cx| {
                this.cycle_project_filter(cx);
            }))
            .child(SharedString::from(filter_label))
            .child(icons::chevron_down(palette.muted));

        let order_toggle = div()
            .h(px(24.0))
            .p(px(2.0))
            .rounded(px(5.0))
            .bg(ctl_bg)
            .border_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .gap(px(2.0))
            .child(self.render_idle_order_pill(IdleOrder::Latest, &palette, cx))
            .child(self.render_idle_order_pill(IdleOrder::Oldest, &palette, cx));

        let mut left_head =
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(render_micro_section_header(
                    "IDLE", total_idle, None, &palette,
                ));

        if self.review_closed && total_idle > 0 {
            left_head = left_head.child(
                div()
                    .id("home-reopen-deck")
                    .h(px(24.0))
                    .px(px(8.0))
                    .rounded(px(RADIUS_XS))
                    .bg(ctl_bg)
                    .border_1()
                    .border_color(palette.border)
                    .cursor_pointer()
                    .hover(move |s| s.bg(palette.bg_hover))
                    .flex()
                    .items_center()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.0))
                    .text_color(palette.fg.opacity(0.9))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.review_closed = false;
                        cx.notify();
                    }))
                    .child("Show deck"),
            );
        }

        let header = div()
            .w_full()
            .min_h(px(24.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(left_head)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(project_filter_btn)
                    .child(order_toggle),
            );

        let mut panel = div()
            .w_full()
            .rounded(px(RADIUS_SM))
            .bg(home_deck_bg(&palette))
            .border_1()
            .border_color(palette.border)
            .py(px(3.0))
            .flex()
            .flex_col();

        if self.cached_idle_buckets.is_empty() {
            panel = panel.child(
                div()
                    .px(px(12.0))
                    .py(px(14.0))
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.0))
                    .text_color(palette.dim)
                    .child("No idle sessions match the current filter."),
            );
        } else {
            for (bucket_ref, row_indices) in &self.cached_idle_buckets {
                let bucket = *bucket_ref;
                let expanded = self.is_bucket_expanded(bucket, active_bucket);
                let bucket_id = match bucket {
                    TimeBucket::LastHour => "home-bucket-hour",
                    TimeBucket::Yesterday => "home-bucket-yesterday",
                    TimeBucket::LastWeek => "home-bucket-week",
                    TimeBucket::Older => "home-bucket-older",
                };

                let bucket_head = div()
                    .id(bucket_id)
                    .w_full()
                    .px(px(10.0))
                    .py(px(5.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(row_hover))
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_bucket(bucket, active_bucket, cx);
                    }))
                    .child(icons::chevron(expanded, palette.dim))
                    .child(
                        div()
                            .font_family(mono_font())
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(10.0))
                            .text_color(palette.dim)
                            .child(bucket.label()),
                    )
                    .child(
                        div()
                            .font_family(mono_font())
                            .font_weight(FontWeight::NORMAL)
                            .text_size(px(10.0))
                            .text_color(palette.dim)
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
                                .px(px(10.0))
                                .cursor_pointer()
                                .hover(move |s| s.bg(row_hover))
                                .flex()
                                .items_center()
                                .font_family(mono_font())
                                .font_weight(FontWeight::NORMAL)
                                .text_size(px(11.5))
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
            .gap(px(6.0))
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
            .h(px(18.0))
            .px(px(7.5))
            .rounded(px(3.5))
            .cursor_pointer()
            .flex()
            .items_center()
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(11.5))
            .text_color(if active { palette.fg } else { palette.muted })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_idle_order(order, cx);
            }))
            .child(order.label());

        if active {
            pill = pill.bg(home_segment_pill_active_bg(&palette));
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
            .px(px(10.0))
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
                    .gap(px(7.0))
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
                            .child(SharedString::from(row.title.clone())),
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
                            .max_w(px(HOME_IDLE_PROJECT_COL_WIDTH_PX))
                            .min_w_0()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .w(px(7.0))
                                    .h(px(7.0))
                                    .rounded(px(2.0))
                                    .flex_shrink_0()
                                    .bg(project_swatch),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(sans_font())
                                    .font_weight(FontWeight::NORMAL)
                                    .text_size(px(11.5))
                                    .text_color(palette.muted)
                                    .child(SharedString::from(project_label.to_owned())),
                            ),
                    )
                    .child(
                        div()
                            .min_w(px(50.0))
                            .flex()
                            .justify_end()
                            .font_family(mono_font())
                            .font_weight(FontWeight::NORMAL)
                            .text_size(px(11.5))
                            .text_color(palette.dim)
                            .child(SharedString::from(session_time_label(row, now_ms))),
                    ),
            );

        if is_selected {
            line = line.bg(selected_bg);
        } else {
            line = line.hover(move |s| s.bg(hover_bg));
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
        let btn_bg = home_action_btn_bg(&palette);
        let btn_border = home_action_btn_border(&palette);

        if self.sessions.is_empty() && self.cached_needs_you_items.is_empty() {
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
            let proj_id = lane.project_id.clone();

            let base_head_left = div()
                .flex()
                .items_center()
                .gap(px(7.0))
                .min_w_0()
                .child(
                    div()
                        .w(px(7.0))
                        .h(px(7.0))
                        .rounded(px(2.0))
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

            let lane_head_left: AnyElement = if let Some(pid) = proj_id {
                base_head_left
                    .id(ElementId::Name(SharedString::from(format!(
                        "home-lane-proj-{lane_idx}"
                    ))))
                    .cursor_pointer()
                    .on_click(cx.listener(move |_this, _, _, cx| {
                        cx.emit(HomeViewEvent::OpenProject {
                            project_id: pid.clone(),
                        });
                    }))
                    .into_any_element()
            } else {
                base_head_left.into_any_element()
            };

            let lane_header = div()
                .w_full()
                .h(px(32.0))
                .px(px(12.0))
                .border_b_1()
                .border_color(palette.border)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(lane_head_left)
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
                        .rounded(px(RADIUS_XS))
                        .bg(btn_bg)
                        .border_1()
                        .border_color(btn_border)
                        .cursor_pointer()
                        .hover(move |s| s.bg(palette.bg_hover).border_color(palette.border_strong))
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

            let lane_col = div()
                .w(px(HOME_LANE_WIDTH_PX))
                .flex_shrink_0()
                .rounded(px(RADIUS_SM))
                .bg(home_deck_bg(&palette))
                .border_1()
                .border_color(palette.border)
                .flex()
                .flex_col()
                .child(lane_header)
                .child(cards);

            lanes_row = lanes_row.child(lane_col);
        }

        let mut outer = div()
            .w_full()
            .px(px(18.0))
            .py(px(16.0))
            .flex()
            .flex_col()
            .gap(px(18.0));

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

        let status_color = if is_session_running(row) {
            palette.ok
        } else {
            match row.status {
                RowStatus::NeedsYou => palette.needs_you,
                RowStatus::Failed => palette.err,
                RowStatus::Working => palette.ok,
                RowStatus::Unread => linear_indigo(),
                RowStatus::Idle => palette.dim,
            }
        };

        let top = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.0))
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
                    .child(SharedString::from(row.title.clone())),
            );

        let meta_left = match row.branch.as_deref().filter(|b| !b.trim().is_empty()) {
            Some(branch) => format!("{} · {branch}", row.machine_name),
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
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .child(SharedString::from(meta_left)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .text_size(px(11.5))
                    .text_color(palette.dim)
                    .child(SharedString::from(session_time_label(row, now_ms))),
            );

        let mut card = div()
            .id(ElementId::Name(SharedString::from(format!(
                "home-lane-card-{}-{}",
                row.machine_id, row.id
            ))))
            .w_full()
            .rounded(px(RADIUS_SM))
            .bg(home_running_card_bg(&palette))
            .border_1()
            .border_color(palette.border)
            .px(px(10.0))
            .py(px(8.0))
            .cursor_pointer()
            .hover(move |s| s.bg(palette.bg_surface).border_color(palette.border_strong))
            .flex()
            .flex_col()
            .gap(px(4.5))
            .on_click(cx.listener(move |_this, _, _, cx| {
                cx.emit(HomeViewEvent::OpenSession {
                    machine_id: machine_id.clone(),
                    session_id: session_id.clone(),
                });
            }))
            .child(top)
            .child(meta);

        if let Some(snippet) = row
            .last_command
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| row.doing.as_deref().filter(|s| !s.trim().is_empty()))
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
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .child(SharedString::from(snippet.to_owned())),
            );
        }

        card.into_any_element()
    }

    fn render_board_empty(&self, palette: &BeepPalette, cx: &Context<Self>) -> AnyElement {
        let palette = *palette;
        let indigo = linear_indigo();

        let card = div()
            .px(px(22.0))
            .py(px(18.0))
            .rounded(px(RADIUS_MD))
            .bg(home_running_card_bg(&palette).opacity(if palette.dark { 0.88 } else { 0.92 }))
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
                    .text_size(px(14.0))
                    .text_color(palette.fg)
                    .child("Nothing running yet"),
            )
            .child(
                div()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.0))
                    .text_color(palette.muted)
                    .child("Start an agent session across any of your paired machines."),
            )
            .child(
                div()
                    .id("home-board-empty-new")
                    .mt(px(6.0))
                    .h(px(26.0))
                    .px(px(12.0))
                    .rounded(px(RADIUS_XS))
                    .bg(indigo)
                    .cursor_pointer()
                    .hover(move |s| s.bg(indigo.opacity(0.9)))
                    .flex()
                    .items_center()
                    .font_family(sans_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(12.0))
                    .text_color(Hsla::from(rgb(0xFFFFFF)))
                    .on_click(cx.listener(|_this, _, _, cx| {
                        cx.emit(HomeViewEvent::NewSession { project_id: None });
                    }))
                    .child("Start an agent"),
            );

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
        let btn_bg = home_action_btn_bg(&palette);
        let btn_border = home_action_btn_border(&palette);
        let total_filtered = self.cached_filtered_notices.len();
        let visible_len = total_filtered.min(self.notices_limit);

        let mut filter_bar = div()
            .h(px(24.0))
            .p(px(2.0))
            .rounded(px(5.0))
            .bg(home_running_card_bg(&palette))
            .border_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .gap(px(2.0));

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
                .h(px(18.0))
                .px(px(8.5))
                .rounded(px(3.5))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(5.0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_notice_filter(f, cx);
                }))
                .child(
                    div()
                        .font_family(sans_font())
                        .font_weight(FontWeight::NORMAL)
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
                btn = btn.bg(home_segment_pill_active_bg(&palette));
            } else {
                btn = btn.hover(move |s| s.text_color(palette.fg));
            }
            filter_bar = filter_bar.child(btn);
        }

        let toolbar = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .child(filter_bar);

        let mut column = div()
            .w_full()
            .px(px(18.0))
            .py(px(16.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(toolbar);

        if visible_len == 0 {
            column = column.child(
                div()
                    .w_full()
                    .rounded(px(RADIUS_SM))
                    .bg(home_deck_bg(&palette))
                    .border_1()
                    .border_color(palette.border)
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
            let mut panel = div()
                .w_full()
                .rounded(px(RADIUS_SM))
                .bg(home_deck_bg(&palette))
                .border_1()
                .border_color(palette.border)
                .flex()
                .flex_col();

            for (idx, &notice_idx) in self.cached_filtered_notices[..visible_len]
                .iter()
                .enumerate()
            {
                let Some(notice) = self.forge_notices.get(notice_idx) else {
                    continue;
                };
                let notice_id = notice.id.clone();
                let url = notice.url.clone();
                let machine_id = notice.machine_id.clone();
                let session_id = notice.session_id.clone();

                let row_notice_id = notice_id.clone();
                let row_url = url.clone();
                let row_machine = machine_id.clone();
                let row_session = session_id.clone();

                let swatch = home_swatch_color(notice.project_color_index);
                let (action_label, action_has_menu) = notice_button_spec(notice);
                let sub_text = if notice.subtitle.trim().is_empty() {
                    notice.project_name.clone()
                } else {
                    format!("{} · {}", notice.project_name, notice.subtitle)
                };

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
                            .text_color(palette.fg.opacity(0.94))
                            .child(SharedString::from(notice.title.clone())),
                    );

                if notice.needs_you {
                    title_row = title_row.child(
                        div()
                            .flex_shrink_0()
                            .font_family(mono_font())
                            .font_weight(FontWeight::NORMAL)
                            .text_size(px(10.0))
                            .text_color(palette.needs_you)
                            .child("needs you"),
                    );
                }

                let mut sub_line = div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .min_w_0()
                    .child(
                        div()
                            .w(px(6.0))
                            .h(px(6.0))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(swatch),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(sans_font())
                            .font_weight(FontWeight::NORMAL)
                            .text_size(px(11.5))
                            .text_color(palette.muted)
                            .child(SharedString::from(sub_text)),
                    );

                if notice.updated_ms > 0 {
                    sub_line = sub_line.child(
                        div()
                            .flex_shrink_0()
                            .font_family(mono_font())
                            .font_weight(FontWeight::NORMAL)
                            .text_size(px(11.5))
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
                    .h(px(24.0))
                    .px(px(9.0))
                    .rounded(px(RADIUS_XS))
                    .bg(btn_bg)
                    .border_1()
                    .border_color(btn_border)
                    .cursor_pointer()
                    .hover(move |s| s.bg(palette.bg_hover).border_color(palette.border_strong))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(4.5))
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.0))
                    .text_color(palette.fg.opacity(0.92))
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

                let mut row = div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "home-git-row-{idx}"
                    ))))
                    .w_full()
                    .px(px(12.0))
                    .py(px(8.0))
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
                            .gap(px(1.5))
                            .child(title_row)
                            .child(sub_line),
                    )
                    .child(action_btn);

                if idx + 1 < visible_len {
                    row = row.border_b_1().border_color(palette.border.opacity(0.6));
                }
                panel = panel.child(row);
            }

            column = column.child(panel);

            if total_filtered > visible_len {
                let remaining = total_filtered - visible_len;
                let next_limit = self.notices_limit.saturating_add(NOTICES_SHOW_MORE_STEP);
                let more_label =
                    format!("Show {NOTICES_SHOW_MORE_STEP} more ({remaining} remaining)");

                column = column.child(
                    div()
                        .id("home-notices-show-more")
                        .self_start()
                        .h(px(26.0))
                        .px(px(11.0))
                        .rounded(px(RADIUS_XS))
                        .bg(btn_bg)
                        .border_1()
                        .border_color(btn_border)
                        .cursor_pointer()
                        .hover(move |s| s.bg(palette.bg_hover).border_color(palette.border_strong))
                        .flex()
                        .items_center()
                        .font_family(sans_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(12.0))
                        .text_color(palette.fg.opacity(0.92))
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
            .px(px(18.0))
            .py(px(16.0))
            .flex()
            .flex_col()
            .gap(px(18.0));

        if self.machines.is_empty() {
            body = body.child(
                div()
                    .w_full()
                    .rounded(px(RADIUS_SM))
                    .bg(home_deck_bg(&palette))
                    .border_1()
                    .border_color(palette.border)
                    .p(px(18.0))
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .child("No paired machines yet."),
            );
        } else {
            let mut grid = div().w_full().flex().flex_row().flex_wrap().gap(px(12.0));

            for machine in &self.machines {
                grid = grid.child(self.render_machine_card(machine, &palette, cx));
            }

            body = body.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(render_micro_section_header(
                        "PAIRED MACHINES",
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
        let machine_id = machine.id.clone();
        let online = machine.online;
        let dot_color = if online {
            home_swatch_color(machine.color_index)
        } else {
            palette.dim.opacity(0.55)
        };

        let mut title_left = div()
            .flex()
            .items_center()
            .gap(px(7.0))
            .min_w_0()
            .child(
                div()
                    .w(px(6.0))
                    .h(px(6.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(dot_color),
            )
            .child(
                div()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(if online { palette.fg } else { palette.muted })
                    .child(SharedString::from(machine.name.clone())),
            );

        if machine.is_local {
            title_left = title_left.child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(10.5))
                    .text_color(palette.dim)
                    .child("local"),
            );
        }

        let badge = div()
            .flex_shrink_0()
            .font_family(mono_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(10.5))
            .text_color(if online { palette.ok } else { palette.dim })
            .child(if online { "online" } else { "offline" });

        let platform_label = machine
            .platform
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("node");
        let agents_label = match machine.running_sessions {
            0 => "0 running".to_owned(),
            1 => "1 agent running".to_owned(),
            n => format!("{n} agents running"),
        };

        let stats_row = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .font_family(mono_font())
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .child(SharedString::from(platform_label.to_owned())),
            )
            .child(
                div()
                    .font_family(mono_font())
                    .text_size(px(11.5))
                    .text_color(if machine.running_sessions > 0 {
                        palette.ok
                    } else {
                        palette.dim
                    })
                    .child(SharedString::from(agents_label)),
            );

        let mut card = div()
            .id(ElementId::Name(SharedString::from(format!(
                "home-machine-card-{}",
                machine.id
            ))))
            .min_w(px(300.0))
            .flex_1()
            .rounded(px(RADIUS_SM))
            .bg(home_running_card_bg(&palette))
            .border_1()
            .border_color(palette.border)
            .p(px(13.0))
            .cursor_pointer()
            .hover(move |s| s.bg(palette.bg_surface).border_color(palette.border_strong))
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
                    .child(badge),
            )
            .child(stats_row);

        if let Some(free) = machine.free_disk_bytes {
            let total = machine.total_disk_bytes.unwrap_or(0);
            let (disk_text, used_ratio, bar_color) = if total > 0 && total >= free {
                let used = total - free;
                let ratio = (used as f32 / total as f32).clamp(0.02, 1.0);
                let color = if ratio >= 0.92 {
                    palette.err
                } else if ratio >= 0.80 {
                    palette.needs_you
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

            let disk_section = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .font_family(mono_font())
                        .text_size(px(11.5))
                        .text_color(palette.muted)
                        .child(SharedString::from(disk_text)),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(3.0))
                        .rounded_full()
                        .bg(palette.border)
                        .child(
                            div()
                                .h_full()
                                .w(gpui_kit::relative(used_ratio))
                                .rounded_full()
                                .bg(bar_color),
                        ),
                );
            card = card.child(disk_section);
        }

        card.into_any_element()
    }

    fn render_pairing_card(&self, palette: &BeepPalette, cx: &Context<Self>) -> AnyElement {
        let palette = *palette;
        let btn_bg = home_action_btn_bg(&palette);
        let btn_border = home_action_btn_border(&palette);

        let mut details = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .font_family(sans_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(palette.fg)
                    .child("Pair a phone or node"),
            )
            .child(
                div()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.0))
                    .line_height(px(17.5))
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
                    .rounded(px(RADIUS_XS))
                    .bg(palette.bg_base)
                    .border_1()
                    .border_color(palette.border)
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
                    .h(px(26.0))
                    .px(px(10.0))
                    .rounded(px(RADIUS_XS))
                    .bg(btn_bg)
                    .border_1()
                    .border_color(btn_border)
                    .cursor_pointer()
                    .hover(move |s| s.bg(palette.bg_hover).border_color(palette.border_strong))
                    .flex()
                    .items_center()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.0))
                    .text_color(palette.fg.opacity(0.92))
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
                .rounded(px(RADIUS_SM))
                .bg(palette.bg_base)
                .border_1()
                .border_color(palette.border)
                .flex()
                .items_center()
                .justify_center()
                .child(img(texture).w(px(132.0)).h(px(132.0)))
                .into_any_element(),
            None => div()
                .w(px(HOME_PAIRING_QR_SLOT_PX))
                .h(px(HOME_PAIRING_QR_SLOT_PX))
                .flex_shrink_0()
                .rounded(px(RADIUS_SM))
                .bg(palette.bg_base)
                .border_1()
                .border_color(palette.border)
                .flex()
                .items_center()
                .justify_center()
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child("QR slot")
                .into_any_element(),
        };

        div()
            .w_full()
            .rounded(px(RADIUS_SM))
            .bg(home_deck_bg(&palette))
            .border_1()
            .border_color(palette.border)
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

        let header = self.render_top_header(self.cached_needs_you_items.len(), &palette, cx);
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
            .child(machine_strip)
            .child(tab_bar)
            .child(body)
    }
}

fn home_deck_bg(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        Hsla::from(rgb(0x121315))
    } else {
        palette.bg_surface
    }
}

fn home_running_card_bg(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        Hsla::from(rgb(0x131416))
    } else {
        palette.bg_surface
    }
}

fn home_action_btn_bg(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        Hsla::from(rgb(0x18191C))
    } else {
        palette.bg_elevated
    }
}

fn home_action_btn_border(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        Hsla::from(rgb(0x27292E))
    } else {
        palette.border_strong
    }
}

fn home_idle_selected_bg(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        Hsla::from(rgb(0x1B1D23))
    } else {
        palette.bg_selected
    }
}

fn home_row_hover_bg(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        Hsla::from(rgb(0xFFFFFF)).opacity(0.035)
    } else {
        palette.bg_hover
    }
}

fn home_segment_pill_active_bg(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        Hsla::from(rgb(0x1E2025))
    } else {
        palette.bg_selected
    }
}

fn notice_button_spec(notice: &ForgeNotice) -> (String, bool) {
    let trimmed = notice.action_label.trim();
    let cleaned = trimmed.trim_end_matches(" v").trim_end_matches(" ⌄").trim();
    if cleaned.is_empty() {
        return match notice.kind {
            ForgeNoticeKind::PullRequest => ("Review".to_owned(), true),
            ForgeNoticeKind::Issue => ("Open".to_owned(), false),
            ForgeNoticeKind::Approval => ("Allow once".to_owned(), false),
        };
    }
    let has_menu = notice.kind == ForgeNoticeKind::PullRequest
        && (notice.secondary_action.is_some()
            || trimmed.ends_with(" v")
            || trimmed.ends_with(" ⌄"));
    (cleaned.to_owned(), has_menu)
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

fn render_usage_pill_item(pill: &UsagePill, palette: &BeepPalette) -> AnyElement {
    let value_color = match pill.tone {
        UsageTone::Normal => palette.muted,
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

fn usage_provider_mark(
    id: &str,
    label: &str,
    palette: &BeepPalette,
) -> (AnyElement, Option<String>) {
    let lower = format!("{} {}", id.to_ascii_lowercase(), label.to_ascii_lowercase());
    let account = label
        .split_once('(')
        .and_then(|(_, rest)| rest.strip_suffix(')'))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    if lower.contains("claude") || lower.contains("anthropic") {
        (
            icons::render_harness_icon_sized("claude", 12.0, palette),
            account,
        )
    } else if lower.contains("agy") || lower.contains("antigravity") || lower.contains("gemini") {
        (
            icons::render_harness_icon_sized("agy", 12.0, palette),
            account,
        )
    } else if lower.contains("codex") || lower.contains("openai") {
        (
            icons::render_harness_icon_sized("codex", 12.0, palette),
            account,
        )
    } else if lower.contains("hermes") {
        (
            icons::render_harness_icon_sized("hermes", 12.0, palette),
            account,
        )
    } else if lower.contains("opencode") || lower.contains("open-code") {
        (
            icons::render_harness_icon_sized("opencode", 12.0, palette),
            account,
        )
    } else if lower.contains("openrouter") {
        (
            icons::render_glyph(UiGlyph::Subagents, 12.0, Hsla::from(rgb(0xBB6BD9))),
            account,
        )
    } else if lower.contains("eleven") || lower.contains("voice") {
        (
            icons::render_glyph(UiGlyph::Mic, 12.0, Hsla::from(rgb(0xF2994A))),
            account,
        )
    } else if lower.contains("flsh") || lower.contains("flashmind") {
        (
            icons::render_harness_icon_sized("flsh", 12.0, palette),
            account,
        )
    } else if lower.contains(" pi ") || id.eq_ignore_ascii_case("pi") {
        (
            icons::render_harness_icon_sized("pi", 12.0, palette),
            account,
        )
    } else {
        let custom = (!label.trim().is_empty() && !pill_label_matches_value_kind(label))
            .then(|| label.trim().to_owned());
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

fn pill_label_matches_value_kind(label: &str) -> bool {
    matches!(
        label.trim().to_ascii_lowercase().as_str(),
        "agent" | "plan" | "credits" | "balance" | "spend" | "today"
    )
}

fn render_bare_harness_icon(agent: &str, palette: &BeepPalette) -> AnyElement {
    let mut bare = *palette;
    bare.bg_elevated = bare.bg_elevated.opacity(0.0);
    bare.border = bare.border.opacity(0.0);
    icons::render_harness_icon_sized(agent, 13.0, &bare)
}

fn render_notice_kind_glyph(kind: ForgeNoticeKind, palette: &BeepPalette) -> AnyElement {
    match kind {
        ForgeNoticeKind::PullRequest => {
            icons::render_glyph(icons::UiGlyph::PullRequest, 13.0, palette.muted)
        }
        ForgeNoticeKind::Approval => icons::render_glyph(icons::UiGlyph::Bell, 13.0, palette.muted),
        ForgeNoticeKind::Issue => div()
            .w(px(13.0))
            .h(px(13.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(9.5))
                    .h(px(9.5))
                    .rounded_full()
                    .border_1()
                    .border_color(palette.muted)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().w(px(2.5)).h(px(2.5)).rounded_full().bg(palette.muted)),
            )
            .into_any_element(),
    }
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
                        .font_family(sans_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(12.0))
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
                            .bg(home_running_card_bg(&palette).opacity(if palette.dark {
                                0.88
                            } else {
                                0.92
                            }))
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
                                .child(SharedString::from(row.title.clone())),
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
        IDLE_BUCKET_SHOW_MORE_STEP, IdleOrder, NOTICES_SHOW_MORE_STEP, NoticeFilter, ONE_HOUR_MS,
        TimeBucket, clamp_review_index, classify_time_bucket, compute_derived_home_state,
        compute_filtered_notice_indices, filter_forge_notices, fingerprint_forge_notices,
        fingerprint_projects, fingerprint_sessions, format_disk_bytes, format_home_row_secondary,
        format_machine_strip_stats, format_relative_time, format_unix_date, group_idle_by_bucket,
        is_session_reviewable_idle, notice_button_spec, partition_home_sessions,
        pr_and_issue_count, sort_idle_sessions, step_review_index,
    };
    use beep_app::RowStatus;
    use beep_app::state::{
        ForgeNotice, ForgeNoticeKind, MachineSummary, ProjectSummary, SessionRow,
    };
    use std::time::Instant;

    fn sample_session_at(
        id: &str,
        status: RowStatus,
        updated_ms: i64,
        doing: Option<&str>,
    ) -> SessionRow {
        SessionRow {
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
    fn classifies_all_four_time_buckets_accurately() {
        let now_ms: i64 = 1_800_000_000_000;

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
            TimeBucket::Yesterday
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
        let s_yest = sample_session_at("yest", RowStatus::Unread, now_ms - 20 * ONE_HOUR_MS, None);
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
        assert_eq!(HOME_TOP_HEADER_HEIGHT_PX, 40.0);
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
}
