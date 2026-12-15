//! Calm Home B overview screen: two-column layout with `Needs you` cards on the left
//! and `1px` hairline-separated `Working` and `Unread finished` rows on the right.

use std::rc::Rc;

use beep_app::{RowStatus, SessionRow};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, ElementId, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};

use crate::status::render_status_indicator;
use crate::theme::{BeepPalette, RADIUS_LG, RADIUS_MD, mono_font, sans_font};

/// Fixed height of the Home top page header.
pub const HOME_HEADER_HEIGHT_PX: f32 = 40.0;

/// Maximum width of the centered two-column Home B overview.
pub const HOME_MAX_WIDTH_PX: f32 = 1080.0;

/// Callback invoked when opening a specific `(machine_id, session_id)` session.
pub type HomeOpenSessionCallback = Rc<dyn Fn(String, String, &mut Window, &mut App)>;

/// Callback invoked when starting a new session from Home.
pub type HomeNewSessionCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Interactive callbacks emitted by the Home B overview.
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

/// Snapshot props required to render the Home B overview.
pub struct HomeViewProps<'a> {
    pub sessions: &'a [SessionRow],
    pub palette: &'a BeepPalette,
    pub handlers: HomeViewHandlers,
}

/// Partitioned active and unread sessions displayed on Home B.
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

    /// Returns true when the right column (`Working` or `Unread finished`) has rows to show.
    pub fn has_right_column(&self) -> bool {
        !self.working.is_empty() || !self.unread_finished.is_empty()
    }
}

/// Partitions `sessions` into `Needs you`, `Working`, and `Unread finished` groups.
///
/// Idle read sessions are excluded so Home omits quiet history instead of showing `(0)` sections.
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

/// Formats the secondary detail line under a `Working` or `Unread finished` row.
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

/// Renders the Home B two-column Calm overview screen.
pub fn render_home_view(props: HomeViewProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let sections = partition_home_sessions(props.sessions);

    let header = render_header(&palette, Rc::clone(&props.handlers.on_new_session));

    let body = if sections.is_empty() {
        render_empty_state(&palette, Rc::clone(&props.handlers.on_new_session))
    } else {
        render_active_columns(&sections, &palette, &props.handlers)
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

fn render_header(palette: &BeepPalette, on_new_session: HomeNewSessionCallback) -> AnyElement {
    let palette = *palette;

    let new_btn = div()
        .id("home-header-new-session")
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
        .on_click(move |_, window, cx| on_new_session(window, cx))
        .child("+ New session");

    div()
        .h(px(HOME_HEADER_HEIGHT_PX))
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
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(14.5))
                .text_color(palette.fg)
                .child("Home"),
        )
        .child(new_btn)
        .into_any_element()
}

fn render_empty_state(palette: &BeepPalette, on_new_session: HomeNewSessionCallback) -> AnyElement {
    let palette = *palette;

    let action = div()
        .id("home-empty-new-session")
        .mt(px(6.0))
        .h(px(32.0))
        .px(px(14.0))
        .rounded(px(RADIUS_MD))
        .bg(palette.fg)
        .cursor_pointer()
        .hover(move |s| s.bg(palette.fg.opacity(0.9)))
        .flex()
        .items_center()
        .font_family(sans_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(13.0))
        .text_color(palette.frame)
        .on_click(move |_, window, cx| on_new_session(window, cx))
        .child("+ New session");

    div()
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
                .font_weight(FontWeight::NORMAL)
                .text_size(px(15.0))
                .text_color(palette.fg)
                .child("No active sessions"),
        )
        .child(
            div()
                .font_family(sans_font())
                .text_size(px(12.5))
                .text_color(palette.muted)
                .child("Start a session to work on a project across your machines."),
        )
        .child(action)
        .into_any_element()
}

fn render_active_columns(
    sections: &HomeSections<'_>,
    palette: &BeepPalette,
    handlers: &HomeViewHandlers,
) -> AnyElement {
    let mut columns = div()
        .w_full()
        .max_w(px(HOME_MAX_WIDTH_PX))
        .mx_auto()
        .px(px(24.0))
        .py(px(22.0))
        .flex()
        .flex_row()
        .items_start()
        .gap(px(28.0));

    if !sections.needs_you.is_empty() {
        let mut left_col = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(render_section_heading(
                "Needs you",
                sections.needs_you.len(),
                palette,
            ));

        for row in &sections.needs_you {
            left_col = left_col.child(render_needs_you_card(
                row,
                palette,
                Rc::clone(&handlers.on_open_session),
            ));
        }

        columns = columns.child(left_col);
    }

    if sections.has_right_column() {
        let mut right_col = div().flex_1().min_w_0().flex().flex_col().gap(px(24.0));

        if !sections.working.is_empty() {
            right_col = right_col.child(render_hairline_section(
                "home-working",
                "Working",
                &sections.working,
                palette,
                Rc::clone(&handlers.on_open_session),
            ));
        }

        if !sections.unread_finished.is_empty() {
            right_col = right_col.child(render_hairline_section(
                "home-unread",
                "Unread finished",
                &sections.unread_finished,
                palette,
                Rc::clone(&handlers.on_open_session),
            ));
        }

        columns = columns.child(right_col);
    }

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .id("home-overview-scroll")
        .child(columns)
        .into_any_element()
}

fn render_section_heading(title: &str, count: usize, palette: &BeepPalette) -> AnyElement {
    let mut head = div().w_full().flex().items_center().gap(px(8.0)).child(
        div()
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(13.5))
            .text_color(palette.fg)
            .child(SharedString::from(title.to_owned())),
    );

    if count > 0 {
        head = head.child(
            div()
                .font_family(mono_font())
                .text_size(px(12.0))
                .text_color(palette.muted)
                .child(SharedString::from(count.to_string())),
        );
    }

    head.into_any_element()
}

fn render_needs_you_card(
    row: &SessionRow,
    palette: &BeepPalette,
    on_open: HomeOpenSessionCallback,
) -> AnyElement {
    let palette = *palette;
    let card_id = ElementId::Name(SharedString::from(format!(
        "home-needs-card-{}-{}",
        row.machine_id, row.id
    )));
    let btn_id = ElementId::Name(SharedString::from(format!(
        "home-needs-open-{}-{}",
        row.machine_id, row.id
    )));

    let card_machine = row.machine_id.clone();
    let card_session = row.id.clone();
    let card_open = Rc::clone(&on_open);

    let btn_machine = row.machine_id.clone();
    let btn_session = row.id.clone();

    let top_row = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.0))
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
        )
        .child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(palette.dim)
                .child(SharedString::from(row.updated_label.clone())),
        );

    let mut card = div()
        .id(card_id)
        .w_full()
        .rounded(px(RADIUS_LG))
        .border_1()
        .border_color(palette.border)
        .p(px(16.0))
        .cursor_pointer()
        .hover(move |s| s.border_color(palette.border_strong))
        .on_click(move |_, window, cx| {
            card_open(card_machine.clone(), card_session.clone(), window, cx);
        })
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(top_row);

    let project_label = row
        .project_name
        .as_deref()
        .filter(|p| !p.trim().is_empty())
        .unwrap_or(row.machine_name.as_str());

    let mut meta_row = div().pl(px(22.0)).flex().items_center().gap(px(8.0)).child(
        div()
            .font_family(sans_font())
            .text_size(px(12.5))
            .text_color(palette.muted)
            .child(SharedString::from(project_label.to_owned())),
    );

    if let Some(branch) = row.branch.as_deref().filter(|b| !b.is_empty()) {
        meta_row = meta_row.child(
            div()
                .min_w_0()
                .truncate()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(palette.dim)
                .child(SharedString::from(branch.to_owned())),
        );
    }

    card = card.child(meta_row);

    if let Some(snippet) = row.doing.as_deref().filter(|d| !d.trim().is_empty()) {
        card = card.child(
            div()
                .pl(px(22.0))
                .font_family(sans_font())
                .text_size(px(13.0))
                .line_height(px(19.5))
                .text_color(palette.fg.opacity(0.88))
                .child(SharedString::from(snippet.to_owned())),
        );
    }

    let open_btn = div()
        .id(btn_id)
        .h(px(32.0))
        .px(px(12.0))
        .rounded(px(RADIUS_MD))
        .bg(palette.elevated)
        .border_1()
        .border_color(palette.border)
        .cursor_pointer()
        .hover(move |s| {
            s.bg(palette.active_pill)
                .border_color(palette.border_strong)
        })
        .flex()
        .items_center()
        .font_family(sans_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(12.5))
        .text_color(palette.fg)
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_open(btn_machine.clone(), btn_session.clone(), window, cx);
        })
        .child("Open");

    card.child(
        div()
            .pl(px(22.0))
            .pt(px(4.0))
            .flex()
            .items_center()
            .justify_between()
            .child(open_btn),
    )
    .into_any_element()
}

fn render_hairline_section(
    prefix: &str,
    title: &str,
    rows: &[&SessionRow],
    palette: &BeepPalette,
    on_open: HomeOpenSessionCallback,
) -> AnyElement {
    let mut list = div()
        .w_full()
        .border_t_1()
        .border_color(palette.border)
        .flex()
        .flex_col();

    for row in rows {
        list = list.child(render_hairline_row(
            prefix,
            row,
            palette,
            Rc::clone(&on_open),
        ));
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(render_section_heading(title, rows.len(), palette))
        .child(list)
        .into_any_element()
}

fn render_hairline_row(
    prefix: &str,
    row: &SessionRow,
    palette: &BeepPalette,
    on_open: HomeOpenSessionCallback,
) -> AnyElement {
    let palette = *palette;
    let row_id = ElementId::Name(SharedString::from(format!(
        "{prefix}-{}-{}",
        row.machine_id, row.id
    )));
    let machine_id = row.machine_id.clone();
    let session_id = row.id.clone();

    let mut text_col = div()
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
                .font_weight(FontWeight::NORMAL)
                .text_size(px(14.5))
                .text_color(palette.fg)
                .child(SharedString::from(row.title.clone())),
        );

    if let Some(secondary) = format_home_row_secondary(row) {
        text_col = text_col.child(
            div()
                .w_full()
                .truncate()
                .font_family(sans_font())
                .text_size(px(12.5))
                .text_color(palette.muted)
                .child(SharedString::from(secondary)),
        );
    }

    div()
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
            on_open(machine_id.clone(), session_id.clone(), window, cx);
        })
        .child(render_status_indicator(row.status, &palette))
        .child(text_col)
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

#[cfg(test)]
mod tests {
    use super::{format_home_row_secondary, partition_home_sessions};
    use beep_app::{RowStatus, SessionRow};

    fn sample_session(id: &str, status: RowStatus, doing: Option<&str>) -> SessionRow {
        SessionRow {
            id: id.to_owned(),
            machine_id: "m1".to_owned(),
            machine_name: "local-box".to_owned(),
            project_id: Some("p1".to_owned()),
            project_name: Some("acme/widget".to_owned()),
            parent_id: None,
            title: format!("Task {id}"),
            agent: "claude".to_owned(),
            model: None,
            status,
            doing: doing.map(str::to_owned),
            updated_label: "3m".to_owned(),
            updated_ms: 0,
            changed_files: 0,
            cwd: None,
            branch: Some("main".to_owned()),
        }
    }

    #[test]
    fn partitions_sessions_and_omits_idle_history() {
        let rows = vec![
            sample_session("idle", RowStatus::Idle, None),
            sample_session("work", RowStatus::Working, Some("Running cargo test")),
            sample_session("fail", RowStatus::Failed, Some("Build exited with code 1")),
            sample_session("need", RowStatus::NeedsYou, Some("Approve migration plan?")),
            sample_session("done", RowStatus::Unread, Some("All checks passed")),
        ];

        let sections = partition_home_sessions(&rows);
        assert!(!sections.is_empty());
        assert!(sections.has_right_column());

        let needs_ids: Vec<&str> = sections.needs_you.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(needs_ids, vec!["need", "fail"]);

        let work_ids: Vec<&str> = sections.working.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(work_ids, vec!["work"]);

        let unread_ids: Vec<&str> = sections
            .unread_finished
            .iter()
            .map(|r| r.id.as_str())
            .collect();
        assert_eq!(unread_ids, vec!["done"]);
    }

    #[test]
    fn reports_empty_when_only_idle_sessions_exist() {
        let rows = vec![sample_session("idle-1", RowStatus::Idle, None)];
        let sections = partition_home_sessions(&rows);
        assert!(sections.is_empty());
        assert!(!sections.has_right_column());
    }

    #[test]
    fn formats_secondary_detail_cleanly() {
        let both = sample_session("1", RowStatus::Working, Some("Checking types"));
        assert_eq!(
            format_home_row_secondary(&both).as_deref(),
            Some("acme/widget · Checking types")
        );

        let project_only = sample_session("2", RowStatus::Working, None);
        assert_eq!(
            format_home_row_secondary(&project_only).as_deref(),
            Some("acme/widget")
        );
    }
}
