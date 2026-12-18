//! Paired machines, their resource summaries, and phone pairing.

use std::rc::Rc;
use std::sync::Arc;

use beep_app::state::MeshBanner;
use beep_app::{MachineSummary, RowStatus};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, RenderImage, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, img, px, rgb,
};

use crate::icons::{self, UiGlyph, format_bytes_compact};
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

    let mut header = div()
        .h(px(MACHINES_HEADER_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(20.0))
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .gap(px(12.0))
        .child(render_header(online_count, props.banner, &palette));

    if let Some(request) = props.on_request_pairing.clone() {
        header = header.child(
            pairing_button("machines-request-pairing-qr", request, &palette)
                .child(icons::render_glyph(UiGlyph::Plus, 12.0, palette.muted))
                .child("Pair phone"),
        );
    }

    let mut column = div()
        .w_full()
        .max_w(px(MACHINES_MAX_WIDTH_PX))
        .mx_auto()
        .px(px(24.0))
        .py(px(18.0))
        .flex()
        .flex_col()
        .gap(px(20.0));

    if props.pairing_qr.is_some() || props.pairing_ticket.is_some() {
        column = column.child(render_pairing_section(
            props.pairing_qr,
            props.pairing_ticket,
            props.on_request_pairing,
            &palette,
        ));
    }

    if props.machines.is_empty() {
        column = column.child(
            machine_card(&palette)
                .font_family(sans_font())
                .text_size(px(13.0))
                .text_color(palette.muted)
                .child("No paired machines yet."),
        );
    } else {
        column = column.child(render_machines_section(props.machines, &palette));
    }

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
    let left = div()
        .flex()
        .items_baseline()
        .gap(px(8.0))
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(14.0))
                .text_color(palette.fg)
                .child("Machines"),
        )
        .child(
            div()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(SharedString::from(format!("{online_count} online"))),
        );

    let banner_note = match banner {
        Some(MeshBanner::Opening) => Some(("Connecting to mesh...", palette.needs_you)),
        Some(MeshBanner::Unpaired) => Some(("Unpaired", palette.needs_you)),
        Some(MeshBanner::Failed(_)) => Some(("Mesh offline", palette.err)),
        Some(MeshBanner::Ready { .. }) | None => None,
    };

    let mut header = div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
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

    let mut list = div().w_full().flex().flex_col();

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
    let mut identity = div().flex().items_center().gap(px(8.0)).min_w_0().child(
        div()
            .min_w_0()
            .truncate()
            .font_family(sans_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(14.0))
            .text_color(if machine.online {
                palette.fg
            } else {
                palette.muted
            })
            .child(SharedString::from(machine.name.clone())),
    );

    if let Some(platform) = platform_label(machine.platform.as_deref(), machine.is_local) {
        identity = identity.child(
            div()
                .flex_shrink_0()
                .px(px(6.0))
                .rounded(px(4.0))
                .bg(palette.dark_tint(0.045, palette.bg_elevated))
                .border_1()
                .border_color(palette.border)
                .font_family(mono_font())
                .text_size(px(10.5))
                .line_height(px(16.0))
                .text_color(palette.muted)
                .child(SharedString::from(platform)),
        );
    }

    let mut metrics = vec![if machine.is_local { "Local" } else { "Remote" }.to_owned()];
    if let Some(free) = machine.free_disk_bytes {
        metrics.push(format!("{} free", format_bytes_compact(free)));
    }
    if let Some(running) = format_running_sessions(machine.running_sessions) {
        metrics.push(format!(
            "{running} {}",
            if machine.running_sessions == 1 {
                "session"
            } else {
                "sessions"
            }
        ));
    }

    let mut card = machine_card(palette);
    if !is_last {
        card = card.mb(px(8.0));
    }
    card.flex()
        .items_center()
        .gap(px(10.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(identity)
                .child(
                    div()
                        .font_family(mono_font())
                        .text_size(px(11.0))
                        .text_color(palette.muted)
                        .child(SharedString::from(metrics.join("  ·  "))),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(3.0))
                .font_family(sans_font())
                .text_size(px(12.0))
                .text_color(if machine.online {
                    palette.muted
                } else {
                    palette.dim
                })
                .child(render_machine_indicator(machine.online, palette))
                .child(if machine.online { "Online" } else { "Offline" }),
        )
        .into_any_element()
}

fn platform_label(platform: Option<&str>, local: bool) -> Option<String> {
    let platform = platform.map(str::trim).filter(|name| !name.is_empty());
    let name = match platform.or(local.then_some(std::env::consts::OS))? {
        "linux" => "Linux",
        "macos" => "macOS",
        "windows" => "Windows",
        "ios" => "iOS",
        "android" => "Android",
        other => other,
    };
    Some(if local {
        format!("{name} / {}", std::env::consts::ARCH)
    } else {
        name.to_owned()
    })
}

fn machine_card(palette: &BeepPalette) -> Div {
    div()
        .w_full()
        .rounded(px(9.0))
        .bg(if palette.dark {
            Hsla::from(rgb(0x141519)).opacity(0.86)
        } else {
            palette.bg_surface
        })
        .border_1()
        .border_color(palette.border)
        .p(px(14.0))
}

fn pairing_button(
    id: &'static str,
    request: MachineActionCallback,
    palette: &BeepPalette,
) -> gpui_kit::Stateful<Div> {
    let palette = *palette;
    div()
        .id(id)
        .debug_selector(|| id.into())
        .flex_shrink_0()
        .h(px(26.0))
        .px(px(10.0))
        .rounded(px(RADIUS_SM))
        .bg(palette.dark_tint(0.045, palette.bg_elevated))
        .border_1()
        .border_color(palette.border_strong)
        .cursor_pointer()
        .hover(move |s| s.bg(palette.dark_tint(0.085, palette.bg_hover)))
        .flex()
        .items_center()
        .gap(px(5.0))
        .font_family(sans_font())
        .text_size(px(12.0))
        .text_color(palette.fg)
        .on_click(move |_, window, cx| request(window, cx))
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
                .child("Pair a phone"),
        )
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(palette.muted)
                .child(
                    "In Beep on your phone, open Linked devices and tap Link workspace. This ticket works once and expires in five minutes.",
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
                .bg(palette.code_background())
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
        details = details.child(
            div().pt(px(4.0)).flex().child(
                pairing_button("machines-refresh-pairing-qr", on_request, &palette)
                    .child("New pairing ticket"),
            ),
        );
    }

    let mut panel = machine_card(&palette)
        .flex()
        .items_center()
        .gap(px(20.0))
        .child(details);
    if let Some(texture) = pairing_qr {
        panel = panel.child(
            div()
                .w(px(PAIRING_QR_SLOT_PX))
                .h(px(PAIRING_QR_SLOT_PX))
                .flex_shrink_0()
                .rounded(px(8.0))
                .bg(palette.dark_tint(0.035, palette.bg_base))
                .border_1()
                .border_color(palette.border)
                .flex()
                .items_center()
                .justify_center()
                .child(img(texture).w(px(132.0)).h(px(132.0))),
        );
    }

    panel.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{format_running_sessions, machine_row_status, platform_label};
    use beep_app::RowStatus;

    #[cfg(debug_assertions)]
    #[gpui_kit::test]
    fn header_pairing_action_reveals_ticket_controls(cx: &mut gpui_kit::TestAppContext) {
        use super::{BeepPalette, MachinesViewProps, render_machines_view};
        use gpui_kit::{Context, IntoElement, Modifiers, Render, Window, px};
        use std::rc::Rc;

        struct Preview(bool);
        impl Render for Preview {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let view = cx.entity().downgrade();
                render_machines_view(MachinesViewProps {
                    machines: &[],
                    banner: None,
                    pairing_qr: None,
                    pairing_ticket: self.0.then_some("test-ticket"),
                    on_request_pairing: Some(Rc::new(move |_, cx| {
                        let _ = view.update(cx, |preview, cx| {
                            preview.0 = true;
                            cx.notify();
                        });
                    })),
                    palette: &BeepPalette::dark(),
                })
            }
        }

        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply_beep_theme(true, cx);
        });
        let (_view, cx) = cx.add_window_view(|_, _| Preview(false));
        let button = cx
            .debug_bounds("machines-request-pairing-qr")
            .expect("pairing action");
        assert_eq!(button.size.height, px(26.0));
        assert!(cx.debug_bounds("machines-refresh-pairing-qr").is_none());
        cx.simulate_click(button.center(), Modifiers::default());
        assert!(cx.debug_bounds("machines-refresh-pairing-qr").is_some());
    }

    #[test]
    fn only_local_badges_include_the_host_architecture() {
        assert_eq!(platform_label(None, false), None);
        assert_eq!(
            platform_label(Some("macos"), false).as_deref(),
            Some("macOS")
        );
        assert!(
            platform_label(None, true).is_some_and(|label| label.ends_with(std::env::consts::ARCH))
        );
    }

    #[test]
    fn maps_online_state_and_suppresses_zero_running_counts() {
        assert_eq!(machine_row_status(true), RowStatus::Unread);
        assert_eq!(machine_row_status(false), RowStatus::Idle);

        assert_eq!(format_running_sessions(0), None);
        assert_eq!(format_running_sessions(1).as_deref(), Some("1 running"));
        assert_eq!(format_running_sessions(4).as_deref(), Some("4 running"));
    }
}
