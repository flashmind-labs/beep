//! Calm Machines screen: mesh peer rows with single-slot online/offline indicator,
//! local machine label, mono running session counts, and decoupled Pairing QR slot.

use std::rc::Rc;
use std::sync::Arc;

use beep_app::state::MeshBanner;
use beep_app::{MachineSummary, RowStatus};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    RenderImage, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, img, px,
};

use crate::status::STATUS_SLOT_PX;
use crate::theme::{BeepPalette, RADIUS_SM, mono_font, sans_font};

/// Fixed height of the Machines top page header.
pub const MACHINES_HEADER_HEIGHT_PX: f32 = 40.0;

/// Maximum width of the centered Machines content column.
pub const MACHINES_MAX_WIDTH_PX: f32 = 820.0;

/// Side length of the Pairing QR container slot.
pub const PAIRING_QR_SLOT_PX: f32 = 148.0;

/// Crisp status dot diameter (`6px`) inside the `14px` single-slot machine indicator.
const MACHINE_STATUS_DOT_PX: f32 = 6.0;

/// Callback invoked when requesting or refreshing a one-use pairing ticket.
pub type MachineActionCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Props required to render the Calm Machines view.
pub struct MachinesViewProps<'a> {
    pub machines: &'a [MachineSummary],
    pub banner: Option<&'a MeshBanner>,
    pub pairing_qr: Option<Arc<RenderImage>>,
    pub pairing_ticket: Option<&'a str>,
    pub on_request_pairing: Option<MachineActionCallback>,
    pub palette: &'a BeepPalette,
}

/// Maps a machine's connectivity state to its single-slot `RowStatus`.
pub fn machine_row_status(online: bool) -> RowStatus {
    if online {
        RowStatus::Unread
    } else {
        RowStatus::Idle
    }
}

/// Formats non-zero running session counts in mono, returning `None` for zero
/// so idle machines never show `(0)` clutter.
pub fn format_running_sessions(running_sessions: usize) -> Option<String> {
    match running_sessions {
        0 => None,
        1 => Some("1 running".to_owned()),
        n => Some(format!("{n} running")),
    }
}

/// Renders the single 14px machine connectivity indicator:
/// crisp `6px` emerald dot when online (`RowStatus::Unread`), or dim `6px` dot when offline.
pub fn render_machine_indicator(online: bool, palette: &BeepPalette) -> AnyElement {
    let dot_color = match machine_row_status(online) {
        RowStatus::Unread | RowStatus::Working => palette.ok,
        RowStatus::NeedsYou => palette.needs_you,
        RowStatus::Failed => palette.err,
        RowStatus::Idle => palette.dim.opacity(0.55),
    };

    div()
        .w(px(STATUS_SLOT_PX))
        .h(px(STATUS_SLOT_PX))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(MACHINE_STATUS_DOT_PX))
                .h(px(MACHINE_STATUS_DOT_PX))
                .rounded_full()
                .bg(dot_color),
        )
        .into_any_element()
}

/// Renders the Calm Machines screen.
pub fn render_machines_view(props: MachinesViewProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let online_count = props.machines.iter().filter(|m| m.online).count();

    let header = render_header(online_count, props.banner, &palette);

    let mut column = div()
        .w_full()
        .max_w(px(MACHINES_MAX_WIDTH_PX))
        .mx_auto()
        .px(px(24.0))
        .py(px(18.0))
        .flex()
        .flex_col()
        .gap(px(20.0));

    if props.machines.is_empty() {
        column = column.child(
            div()
                .w_full()
                .rounded(px(RADIUS_SM))
                .bg(palette.bg_surface)
                .border_1()
                .border_color(palette.border)
                .px(px(14.0))
                .py(px(12.0))
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.5))
                .text_color(palette.muted)
                .child("No paired machines yet."),
        );
    } else {
        column = column.child(render_machines_section(props.machines, &palette));
    }

    column = column.child(render_pairing_section(
        props.pairing_qr,
        props.pairing_ticket,
        props.on_request_pairing,
        &palette,
    ));

    let scroll = div()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .id("machines-view-scroll")
        .child(column);

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(palette.sheet)
        .flex()
        .flex_col()
        .child(header)
        .child(scroll)
        .into_any_element()
}

fn render_header(
    online_count: usize,
    banner: Option<&MeshBanner>,
    palette: &BeepPalette,
) -> AnyElement {
    let mut left = div().flex().items_baseline().gap(px(8.0)).child(
        div()
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(13.5))
            .text_color(palette.fg)
            .child("Machines"),
    );

    if online_count > 0 {
        left = left.child(
            div()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(SharedString::from(format!("{online_count} online"))),
        );
    }

    let banner_note = match banner {
        Some(MeshBanner::Opening) => Some(("Connecting to mesh...", palette.needs_you)),
        Some(MeshBanner::Unpaired) => Some(("Unpaired", palette.needs_you)),
        Some(MeshBanner::Failed(_)) => Some(("Mesh offline", palette.err)),
        Some(MeshBanner::Ready { .. }) | None => None,
    };

    let mut header = div()
        .h(px(MACHINES_HEADER_HEIGHT_PX))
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
        .child(left);

    if let Some((label, color)) = banner_note {
        header = header.child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(color)
                .child(label),
        );
    }

    header.into_any_element()
}

fn render_machines_section(machines: &[MachineSummary], palette: &BeepPalette) -> AnyElement {
    let heading = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(10.0))
                .text_color(palette.dim)
                .child("PAIRED DEVICES"),
        )
        .child(
            div()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(10.0))
                .text_color(palette.muted)
                .child(SharedString::from(machines.len().to_string())),
        );

    let mut list = div()
        .w_full()
        .rounded(px(RADIUS_SM))
        .bg(palette.bg_surface)
        .border_1()
        .border_color(palette.border)
        .overflow_hidden()
        .flex()
        .flex_col();

    let last_idx = machines.len().saturating_sub(1);
    for (idx, machine) in machines.iter().enumerate() {
        list = list.child(render_machine_row(machine, idx == last_idx, palette));
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(heading)
        .child(list)
        .into_any_element()
}

fn render_machine_row(
    machine: &MachineSummary,
    is_last: bool,
    palette: &BeepPalette,
) -> AnyElement {
    let mut name_row = div().flex().items_baseline().gap(px(8.0)).min_w_0().child(
        div()
            .truncate()
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(13.0))
            .text_color(if machine.online {
                palette.fg
            } else {
                palette.muted
            })
            .child(SharedString::from(machine.name.clone())),
    );

    if machine.is_local {
        name_row = name_row.child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child("local"),
        );
    }

    let state_label = if machine.online { "Online" } else { "Offline" };

    let mut trailing = div().flex().items_center().gap(px(12.0)).flex_shrink_0();

    if let Some(running) = format_running_sessions(machine.running_sessions) {
        trailing = trailing.child(
            div()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(SharedString::from(running)),
        );
    }

    trailing = trailing.child(
        div()
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(12.0))
            .text_color(if machine.online {
                palette.muted
            } else {
                palette.dim
            })
            .child(state_label),
    );

    let mut row = div()
        .w_full()
        .px(px(12.0))
        .py(px(10.0))
        .bg(palette.bg_surface)
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(render_machine_indicator(machine.online, palette))
        .child(div().flex_1().min_w_0().child(name_row))
        .child(trailing);

    if !is_last {
        row = row.border_b_1().border_color(palette.border);
    }

    row.into_any_element()
}

fn render_pairing_section(
    pairing_qr: Option<Arc<RenderImage>>,
    pairing_ticket: Option<&str>,
    on_request_pairing: Option<MachineActionCallback>,
    palette: &BeepPalette,
) -> AnyElement {
    let palette = *palette;

    let mut details = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(13.0))
                .text_color(palette.fg)
                .child("Pair a phone or node"),
        )
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(palette.muted)
                .child(
                    "Scan this one-use mesh ticket from Beep on iOS or Android. Tickets expire after five minutes.",
                ),
        );

    if let Some(ticket) = pairing_ticket.filter(|t| !t.trim().is_empty()) {
        details = details.child(
            div()
                .w_full()
                .truncate()
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(RADIUS_SM))
                .bg(palette.bg_base)
                .border_1()
                .border_color(palette.border)
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.0))
                .text_color(palette.muted)
                .child(SharedString::from(ticket.to_owned())),
        );
    }

    if let Some(on_request) = on_request_pairing {
        let btn_label = if pairing_qr.is_some() {
            "New pairing ticket"
        } else {
            "Show pairing QR"
        };
        details = details.child(
            div().pt(px(4.0)).flex().child(
                div()
                    .id("machines-request-pairing-qr")
                    .h(px(26.0))
                    .px(px(10.0))
                    .rounded(px(RADIUS_SM))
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
                    .on_click(move |_, window, cx| on_request(window, cx))
                    .child(btn_label),
            ),
        );
    }

    let qr_slot = match pairing_qr {
        Some(texture) => div()
            .w(px(PAIRING_QR_SLOT_PX))
            .h(px(PAIRING_QR_SLOT_PX))
            .flex_shrink_0()
            .rounded(px(RADIUS_SM))
            .bg(palette.bg_elevated)
            .border_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .justify_center()
            .child(img(texture).w(px(132.0)).h(px(132.0)))
            .into_any_element(),
        None => div()
            .w(px(PAIRING_QR_SLOT_PX))
            .h(px(PAIRING_QR_SLOT_PX))
            .flex_shrink_0()
            .rounded(px(RADIUS_SM))
            .bg(palette.bg_base)
            .border_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .justify_center()
            .p(px(12.0))
            .child(
                div()
                    .text_center()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child("QR slot"),
            )
            .into_any_element(),
    };

    div()
        .w_full()
        .rounded(px(RADIUS_SM))
        .bg(palette.bg_surface)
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

#[cfg(test)]
mod tests {
    use super::{format_running_sessions, machine_row_status};
    use beep_app::RowStatus;

    #[test]
    fn maps_online_state_and_suppresses_zero_running_counts() {
        assert_eq!(machine_row_status(true), RowStatus::Unread);
        assert_eq!(machine_row_status(false), RowStatus::Idle);

        assert_eq!(format_running_sessions(0), None);
        assert_eq!(format_running_sessions(1).as_deref(), Some("1 running"));
        assert_eq!(format_running_sessions(4).as_deref(), Some("4 running"));
    }
}
