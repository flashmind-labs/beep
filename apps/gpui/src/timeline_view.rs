//! Native GPUI Timeline screen ported from Beep's chronological activity timeline.
//!
//! Renders a `42px` top header with total event count and machine filter chips (`All` + online
//! machines), followed by chronological [`TimelineEntry`] rows grouped by day (`Today`,
//! `Yesterday`, `Earlier`) along a vertical `1px` hairline rail with deterministic 8-color
//! project square swatches, harness badges, titles, muted subtitles, and mono timestamps.

use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use beep_app::{MachineSummary, TimelineEntry};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px, rgb,
};

use crate::theme::{BeepPalette, RADIUS_SM, mono_font, sans_font};

/// Fixed height of the Timeline top page header (`42px`).
pub const TIMELINE_HEADER_HEIGHT_PX: f32 = 42.0;

/// Maximum width of the centered Timeline stream column.
pub const TIMELINE_MAX_WIDTH_PX: f32 = 960.0;

/// Milliseconds in one UTC calendar day.
pub const TIMELINE_DAY_MS: i64 = 86_400_000;

/// Deterministic 8-slot swatch palette shared across machine and project squares.
const SWATCH_HEX: [u32; 8] = [
    0x4CB782, 0xEB5757, 0xF2C94C, 0x5E6AD2, 0x56CCF2, 0xBB6BD9, 0xF2994A, 0x38B2AC,
];

/// Maps a `0..8` color slot index to its deterministic swatch [`Hsla`].
pub fn timeline_swatch_color(color_index: u8) -> Hsla {
    Hsla::from(rgb(SWATCH_HEX[(color_index as usize) % SWATCH_HEX.len()]))
}

/// Day bucket used to partition chronological [`TimelineEntry`] items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimelineDayBucket {
    Today,
    Yesterday,
    Earlier,
}

impl TimelineDayBucket {
    /// Ordered sequence of timeline day buckets from newest to oldest.
    pub const ALL: [Self; 3] = [Self::Today, Self::Yesterday, Self::Earlier];

    /// Display heading for this day bucket.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::Yesterday => "Yesterday",
            Self::Earlier => "Earlier",
        }
    }
}

/// One non-empty day group of chronological timeline entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineDaySection<'a> {
    pub bucket: TimelineDayBucket,
    pub entries: Vec<&'a TimelineEntry>,
}

/// Callback invoked when selecting a machine filter chip (`None` selects `All`).
pub type TimelineMachineFilterCallback = Rc<dyn Fn(Option<String>, &mut Window, &mut App)>;

/// Callback invoked when clicking a timeline entry backed by `(machine_id, session_id)`.
pub type TimelineOpenSessionCallback = Rc<dyn Fn(String, String, &mut Window, &mut App)>;

/// Interactive callbacks emitted by [`render_timeline_view`].
pub struct TimelineViewHandlers {
    pub on_select_machine: TimelineMachineFilterCallback,
    pub on_open_session: TimelineOpenSessionCallback,
}

impl TimelineViewHandlers {
    /// No-op callbacks for read-only previews and unit tests.
    pub fn noop() -> Self {
        Self {
            on_select_machine: Rc::new(|_, _, _| {}),
            on_open_session: Rc::new(|_, _, _, _| {}),
        }
    }
}

/// Snapshot props required to render the Beep Timeline screen.
pub struct TimelineViewProps<'a> {
    pub entries: &'a [TimelineEntry],
    pub machines: &'a [MachineSummary],
    /// Active machine filter (`None` shows `All`).
    pub selected_machine_id: Option<&'a str>,
    /// Optional reference epoch timestamp in milliseconds (`None` uses current wall clock).
    pub now_ms: Option<i64>,
    pub palette: &'a BeepPalette,
    pub handlers: TimelineViewHandlers,
}

/// Classifies `updated_ms` relative to `now_ms` into `Today`, `Yesterday`, or `Earlier`
/// using UTC calendar days. Non-positive timestamps fall into `Earlier`.
pub fn bucket_timeline_day(updated_ms: i64, now_ms: i64) -> TimelineDayBucket {
    if updated_ms <= 0 || now_ms <= 0 {
        return TimelineDayBucket::Earlier;
    }

    let now_day = now_ms.div_euclid(TIMELINE_DAY_MS);
    let entry_day = updated_ms.div_euclid(TIMELINE_DAY_MS);

    if entry_day >= now_day {
        TimelineDayBucket::Today
    } else if entry_day == now_day - 1 {
        TimelineDayBucket::Yesterday
    } else {
        TimelineDayBucket::Earlier
    }
}

/// Filters `entries` by `selected_machine_id` (`None` returns all entries) and sorts them
/// newest-first by `updated_ms`.
pub fn filter_timeline_entries<'a>(
    entries: &'a [TimelineEntry],
    selected_machine_id: Option<&str>,
    machines: &[MachineSummary],
) -> Vec<&'a TimelineEntry> {
    let selected_name = selected_machine_id.and_then(|id| {
        machines
            .iter()
            .find(|m| m.id == id)
            .map(|m| m.name.as_str())
    });

    let mut filtered: Vec<&'a TimelineEntry> = entries
        .iter()
        .filter(|entry| match selected_machine_id {
            None => true,
            Some(target_id) => {
                entry.machine_id.as_deref() == Some(target_id)
                    || (entry.machine_id.is_none()
                        && selected_name.is_some_and(|name| entry.machine_name == name))
            }
        })
        .collect();

    filtered.sort_by(|a, b| {
        b.updated_ms
            .cmp(&a.updated_ms)
            .then_with(|| a.id.cmp(&b.id))
    });
    filtered
}

/// Partitions pre-filtered timeline entries into non-empty `Today`, `Yesterday`, and `Earlier`
/// sections ordered newest-first.
pub fn group_timeline_by_day<'a>(
    entries: &[&'a TimelineEntry],
    now_ms: i64,
) -> Vec<TimelineDaySection<'a>> {
    let mut today = Vec::new();
    let mut yesterday = Vec::new();
    let mut earlier = Vec::new();

    for &entry in entries {
        match bucket_timeline_day(entry.updated_ms, now_ms) {
            TimelineDayBucket::Today => today.push(entry),
            TimelineDayBucket::Yesterday => yesterday.push(entry),
            TimelineDayBucket::Earlier => earlier.push(entry),
        }
    }

    let mut sections = Vec::with_capacity(3);
    if !today.is_empty() {
        sections.push(TimelineDaySection {
            bucket: TimelineDayBucket::Today,
            entries: today,
        });
    }
    if !yesterday.is_empty() {
        sections.push(TimelineDaySection {
            bucket: TimelineDayBucket::Yesterday,
            entries: yesterday,
        });
    }
    if !earlier.is_empty() {
        sections.push(TimelineDaySection {
            bucket: TimelineDayBucket::Earlier,
            entries: earlier,
        });
    }
    sections
}

/// Formats the muted secondary line (`machine_name · project · branch/status`) for an entry.
pub fn format_timeline_subtitle(entry: &TimelineEntry) -> String {
    let mut parts: Vec<&str> = Vec::with_capacity(3);
    let machine = entry.machine_name.trim();
    if !machine.is_empty() {
        parts.push(machine);
    }
    if let Some(project) = entry
        .project_name
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        parts.push(project);
    }
    let sub = entry.subtitle.trim();
    if !sub.is_empty() && sub != machine {
        parts.push(sub);
    }
    parts.join(" · ")
}

fn current_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// Renders the Beep chronological Timeline screen.
pub fn render_timeline_view(props: TimelineViewProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let now_ms = props.now_ms.unwrap_or_else(current_epoch_ms);
    let filtered =
        filter_timeline_entries(props.entries, props.selected_machine_id, props.machines);
    let sections = group_timeline_by_day(&filtered, now_ms);

    let header = render_header(
        filtered.len(),
        props.machines,
        props.selected_machine_id,
        &palette,
        Rc::clone(&props.handlers.on_select_machine),
    );

    let body = if sections.is_empty() {
        div()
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
                    .child("No timeline activity yet"),
            )
            .child(
                div()
                    .font_family(sans_font())
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .child("Agent turns, sessions, and forge updates appear here chronologically."),
            )
            .into_any_element()
    } else {
        let mut column = div()
            .w_full()
            .max_w(px(TIMELINE_MAX_WIDTH_PX))
            .mx_auto()
            .px(px(24.0))
            .py(px(20.0))
            .flex()
            .flex_col()
            .gap(px(24.0));

        for section in &sections {
            column = column.child(render_day_section(
                section,
                &palette,
                Rc::clone(&props.handlers.on_open_session),
            ));
        }

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .id("timeline-view-scroll")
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

fn render_header(
    total_events: usize,
    machines: &[MachineSummary],
    selected_machine_id: Option<&str>,
    palette: &BeepPalette,
    on_select_machine: TimelineMachineFilterCallback,
) -> AnyElement {
    let palette = *palette;

    let left = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .flex_shrink_0()
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(14.5))
                .text_color(palette.fg)
                .child("Timeline"),
        )
        .child(
            div()
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(RADIUS_SM))
                .bg(palette.active_pill)
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(SharedString::from(total_events.to_string())),
        );

    let all_active = selected_machine_id.is_none();
    let on_all = Rc::clone(&on_select_machine);
    let mut chips = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .min_w_0()
        .child(render_filter_chip(
            ElementId::Name(SharedString::from("timeline-chip-all")),
            "All",
            None,
            all_active,
            &palette,
            Rc::new(move |window, cx| on_all(None, window, cx)),
        ));

    for machine in machines.iter().filter(|m| m.online) {
        let active = selected_machine_id == Some(machine.id.as_str());
        let machine_id = machine.id.clone();
        let cb = Rc::clone(&on_select_machine);
        let chip_id = ElementId::Name(SharedString::from(format!("timeline-chip-{}", machine.id)));
        let dot = timeline_swatch_color(machine.color_index);

        chips = chips.child(render_filter_chip(
            chip_id,
            &machine.name,
            Some(dot),
            active,
            &palette,
            Rc::new(move |window, cx| cb(Some(machine_id.clone()), window, cx)),
        ));
    }

    div()
        .h(px(TIMELINE_HEADER_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(20.0))
        .bg(palette.sheet)
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(14.0))
        .child(left)
        .child(chips)
        .into_any_element()
}

type ChipClickAction = Rc<dyn Fn(&mut Window, &mut App)>;

fn render_filter_chip(
    id: ElementId,
    label: &str,
    dot: Option<Hsla>,
    active: bool,
    palette: &BeepPalette,
    on_click: ChipClickAction,
) -> AnyElement {
    let palette = *palette;

    let mut chip = div()
        .id(id)
        .h(px(26.0))
        .px(px(10.0))
        .rounded(px(RADIUS_SM))
        .bg(if active {
            palette.active_pill
        } else {
            palette.elevated
        })
        .border_1()
        .border_color(if active {
            palette.border_strong
        } else {
            palette.border
        })
        .cursor_pointer()
        .hover(move |s| {
            if active {
                s
            } else {
                s.bg(palette.hover).border_color(palette.border_strong)
            }
        })
        .flex()
        .items_center()
        .gap(px(6.0))
        .on_click(move |_, window, cx| on_click(window, cx));

    if let Some(color) = dot {
        chip = chip.child(
            div()
                .w(px(6.0))
                .h(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(color),
        );
    }

    chip.child(
        div()
            .font_family(sans_font())
            .font_weight(if active {
                FontWeight::MEDIUM
            } else {
                FontWeight::NORMAL
            })
            .text_size(px(12.0))
            .text_color(if active { palette.fg } else { palette.muted })
            .child(SharedString::from(label.to_owned())),
    )
    .into_any_element()
}

fn render_day_section(
    section: &TimelineDaySection<'_>,
    palette: &BeepPalette,
    on_open_session: TimelineOpenSessionCallback,
) -> AnyElement {
    let palette = *palette;

    let heading = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(12.5))
                .text_color(palette.fg)
                .child(section.bucket.label()),
        )
        .child(
            div()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(palette.dim)
                .child(SharedString::from(section.entries.len().to_string())),
        );

    let mut rail_list = div()
        .w_full()
        .ml(px(7.0))
        .pl(px(16.0))
        .border_l_1()
        .border_color(palette.border)
        .flex()
        .flex_col()
        .gap(px(2.0));

    for entry in &section.entries {
        rail_list = rail_list.child(render_timeline_row(
            entry,
            &palette,
            Rc::clone(&on_open_session),
        ));
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(heading)
        .child(rail_list)
        .into_any_element()
}

fn render_timeline_row(
    entry: &TimelineEntry,
    palette: &BeepPalette,
    on_open_session: TimelineOpenSessionCallback,
) -> AnyElement {
    let palette = *palette;
    let swatch = timeline_swatch_color(entry.project_color_index);
    let subtitle = format_timeline_subtitle(entry);
    let row_id = ElementId::Name(SharedString::from(format!("timeline-entry-{}", entry.id)));
    let session_target = match (&entry.machine_id, &entry.session_id) {
        (Some(m), Some(s)) if !m.is_empty() && !s.is_empty() => Some((m.clone(), s.clone())),
        _ => None,
    };
    let clickable = session_target.is_some();

    let mut top_line = div().flex().items_center().gap(px(8.0)).min_w_0();

    if let Some(agent) = entry
        .agent
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty())
    {
        top_line = top_line.child(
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
                .text_color(palette.muted)
                .child(SharedString::from(agent.to_owned())),
        );
    }

    top_line = top_line.child(
        div()
            .truncate()
            .font_family(sans_font())
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(13.5))
            .text_color(palette.fg)
            .child(SharedString::from(entry.title.clone())),
    );

    let center = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(top_line)
        .child(
            div()
                .truncate()
                .font_family(sans_font())
                .text_size(px(12.0))
                .text_color(palette.muted)
                .child(SharedString::from(subtitle)),
        );

    let mut row = div()
        .id(row_id)
        .w_full()
        .px(px(10.0))
        .py(px(9.0))
        .rounded(px(RADIUS_SM))
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(
            div()
                .w(px(12.0))
                .h(px(12.0))
                .flex_shrink_0()
                .rounded(px(3.0))
                .bg(swatch),
        )
        .child(center)
        .child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(palette.dim)
                .child(SharedString::from(entry.updated_label.clone())),
        );

    if clickable {
        row = row
            .cursor_pointer()
            .hover(move |s| s.bg(palette.hover))
            .on_click(move |_, window, cx| {
                if let Some((ref machine_id, ref session_id)) = session_target {
                    on_open_session(machine_id.clone(), session_id.clone(), window, cx);
                }
            });
    }

    row.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        TIMELINE_DAY_MS, TimelineDayBucket, bucket_timeline_day, filter_timeline_entries,
        format_timeline_subtitle, group_timeline_by_day,
    };
    use beep_app::{MachineSummary, TimelineEntry};

    fn sample_entry(
        id: &str,
        machine_id: Option<&str>,
        machine_name: &str,
        updated_ms: i64,
    ) -> TimelineEntry {
        TimelineEntry {
            id: id.to_owned(),
            title: format!("Task {id}"),
            subtitle: "Branch main".to_owned(),
            project_name: Some("acme/core".to_owned()),
            project_color_index: 1,
            agent: Some("claude".to_owned()),
            machine_name: machine_name.to_owned(),
            updated_ms,
            updated_label: "10m".to_owned(),
            machine_id: machine_id.map(str::to_owned),
            session_id: Some(format!("s-{id}")),
        }
    }

    #[test]
    fn buckets_timeline_entries_into_today_yesterday_and_earlier() {
        let day_ten_noon = 10 * TIMELINE_DAY_MS + 12 * 3_600_000;
        let today_morning = 10 * TIMELINE_DAY_MS + 3_600_000;
        let yesterday_evening = 9 * TIMELINE_DAY_MS + 20 * 3_600_000;
        let two_days_ago = 8 * TIMELINE_DAY_MS + 18 * 3_600_000;

        assert_eq!(
            bucket_timeline_day(today_morning, day_ten_noon),
            TimelineDayBucket::Today
        );
        assert_eq!(
            bucket_timeline_day(yesterday_evening, day_ten_noon),
            TimelineDayBucket::Yesterday
        );
        assert_eq!(
            bucket_timeline_day(two_days_ago, day_ten_noon),
            TimelineDayBucket::Earlier
        );
        assert_eq!(
            bucket_timeline_day(0, day_ten_noon),
            TimelineDayBucket::Earlier
        );

        let entries = vec![
            sample_entry("old", Some("m1"), "build-box", two_days_ago),
            sample_entry("now", Some("m1"), "build-box", today_morning),
            sample_entry("yest", Some("m2"), "gpu-box", yesterday_evening),
        ];
        let machines = vec![MachineSummary {
            id: "m1".to_owned(),
            name: "build-box".to_owned(),
            online: true,
            is_local: true,
            running_sessions: 1,
            free_disk_bytes: None,
            total_disk_bytes: None,
            platform: Some("linux".to_owned()),
            color_index: 0,
        }];

        let all = filter_timeline_entries(&entries, None, &machines);
        let grouped = group_timeline_by_day(&all, day_ten_noon);
        assert_eq!(grouped.len(), 3);
        assert_eq!(grouped[0].bucket, TimelineDayBucket::Today);
        assert_eq!(grouped[0].entries[0].id, "now");
        assert_eq!(grouped[1].bucket, TimelineDayBucket::Yesterday);
        assert_eq!(grouped[1].entries[0].id, "yest");
        assert_eq!(grouped[2].bucket, TimelineDayBucket::Earlier);
        assert_eq!(grouped[2].entries[0].id, "old");

        let m1_only = filter_timeline_entries(&entries, Some("m1"), &machines);
        assert_eq!(m1_only.len(), 2);
        assert_eq!(
            format_timeline_subtitle(&entries[1]),
            "build-box · acme/core · Branch main"
        );
    }
}
