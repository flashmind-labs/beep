//! Paired machines, installed agent harnesses, resource summaries, and phone/desktop pairing
//! ported from `screens/machines/list-view.tsx` and `screens/machines/home-machines-view.tsx`.

use std::rc::Rc;
use std::sync::Arc;

use beep_controller::machines::{BeepNode, InstalledAgent, NodeUpdate};
use beep_controller::state::MeshBanner;
use beep_controller::{MachineSummary, RowStatus};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    AnyElement, App, Div, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderImage, RenderOnce, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, img, px, relative, rgb,
};

use crate::icons::{self, UiGlyph, format_bytes_compact};
use crate::status::STATUS_SLOT_PX;
use crate::theme::{
    BeepPalette, CTL_HEIGHT_PX, RADIUS_SM, RADIUS_XS, chrome_font, label, mono_font, sans_font,
};

/// Fixed height of the Machines top page header (`42px`).
pub const MACHINES_HEADER_HEIGHT_PX: f32 = 42.0;

/// Maximum width of the centered Machines content column (`840px`).
pub const MACHINES_MAX_WIDTH_PX: f32 = 840.0;

/// Side length of the Pairing QR container slot (`148px`).
pub const PAIRING_QR_SLOT_PX: f32 = 148.0;

/// Crisp status dot diameter (`7px`) inside the `14px` single-slot machine indicator.
const MACHINE_STATUS_DOT_PX: f32 = 7.0;

/// Callback invoked when requesting or refreshing a one-use pairing ticket.
pub type McpCallback = Rc<dyn Fn(String, &mut Window, &mut App)>;
pub type RemoveMachineCallback = Rc<dyn Fn(String)>;
pub type UpdateMachineCallback = Rc<dyn Fn(String)>;
pub type MachineActionCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Props required to render the Machines view.
pub struct MachinesViewProps<'a> {
    pub target: beep_controller::PairingTarget,
    pub invite_desktop: MachineActionCallback,
    pub invite_node: MachineActionCallback,
    pub machines: &'a [MachineSummary],
    pub sessions: &'a [beep_controller::SessionRow],
    pub banner: Option<&'a MeshBanner>,
    pub pairing_qr: Option<Arc<RenderImage>>,
    pub pairing_ticket: Option<&'a str>,
    pub on_mcp: McpCallback,
    pub on_remove: RemoveMachineCallback,
    pub on_update: UpdateMachineCallback,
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

/// Formats the header summary matching `MachineList` in `list-view.tsx`:
/// `"{on} online, {off} offline"`, `"{on} online"`, `"{off} offline"`, or the empty subtitle.
pub fn format_machines_summary(total: usize, online: usize) -> String {
    if total == 0 {
        return "Where Beep runs commands and coding agents".to_owned();
    }
    let offline = total.saturating_sub(online);
    match (online, offline) {
        (on, 0) => format!("{on} online"),
        (0, off) => format!("{off} offline"),
        (on, off) => format!("{on} online, {off} offline"),
    }
}

/// Returns whether a machine platform represents a mobile controller rather than an agent compute host.
fn is_mobile_controller(platform: Option<&str>) -> bool {
    matches!(
        platform.map(str::trim),
        Some(p) if p.eq_ignore_ascii_case("ios") || p.eq_ignore_ascii_case("android")
    )
}

/// Role label for a paired machine (`"This computer"`, `"Controller"`, or `"Node"`).
fn machine_role_label(machine: &MachineSummary) -> &'static str {
    if machine.is_local {
        "This computer"
    } else if is_mobile_controller(machine.platform.as_deref()) {
        "Phone · Controller"
    } else {
        "Node"
    }
}

/// Renders the single 14px machine connectivity indicator:
/// crisp `7px` emerald dot when online (`RowStatus::Unread`), or dim `7px` dot when offline.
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

/// Renders the Machines screen matching `screens/machines/list-view.tsx` and `home-machines-view.tsx`.
pub fn render_machines_view(props: MachinesViewProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let online_count = props.machines.iter().filter(|m| m.online).count();
    let summary = format_machines_summary(props.machines.len(), online_count);

    let mut header = div()
        .min_h(px(MACHINES_HEADER_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(20.0))
        .py(px(8.0))
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(render_header(&summary, props.banner, &palette));

    if let Some(request) = props.on_request_pairing.clone() {
        let link_request = props.invite_desktop.clone();
        header = header.child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    quiet_button("machines-link-desktop", link_request, &palette)
                        .child("Link another desktop"),
                )
                .child(
                    quiet_button("machines-add-node", props.invite_node.clone(), &palette)
                        .child("Add node"),
                )
                .child(
                    pairing_button("machines-request-pairing-qr", request, &palette)
                        .child(icons::render_glyph(UiGlyph::Plus, 12.0, palette.muted))
                        .child("Pair phone"),
                ),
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
        .gap(px(16.0));

    if props.pairing_qr.is_some() || props.pairing_ticket.is_some() {
        column = column.child(render_pairing_section(
            props.target,
            props.pairing_qr,
            props.pairing_ticket,
            match props.target {
                beep_controller::PairingTarget::Phone => props.on_request_pairing.clone(),
                beep_controller::PairingTarget::Desktop => Some(props.invite_desktop.clone()),
                beep_controller::PairingTarget::Node => Some(props.invite_node.clone()),
            },
            &palette,
        ));
    }

    if props.machines.is_empty() {
        column = column.child(render_empty_machines_state(
            Some(props.invite_node),
            &palette,
        ));
    } else {
        column = column.child(render_machines_section(
            props.machines,
            props.sessions,
            props.on_mcp,
            props.on_remove,
            props.on_update,
            props.on_request_pairing,
            &palette,
        ));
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

fn render_header(summary: &str, banner: Option<&MeshBanner>, palette: &BeepPalette) -> AnyElement {
    let left = div()
        .min_w_0()
        .flex()
        .items_baseline()
        .gap(px(10.0))
        .child(
            div()
                .flex_shrink_0()
                .font_family(sans_font())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(15.0))
                .text_color(palette.fg)
                .child("Machines"),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(palette.muted)
                .child(SharedString::from(summary.to_owned())),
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
                .flex_shrink_0()
                .px(px(7.0))
                .py(px(1.5))
                .rounded(px(RADIUS_XS))
                .border_1()
                .border_color(color.opacity(0.35))
                .bg(color.opacity(0.10))
                .font_family(chrome_font())
                .text_size(px(11.0))
                .text_color(color)
                .child(label),
        );
    }

    header.into_any_element()
}

fn render_empty_machines_state(
    on_request_pairing: Option<MachineActionCallback>,
    palette: &BeepPalette,
) -> AnyElement {
    let mut empty = machine_card(palette)
        .py(px(28.0))
        .px(px(20.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .w(px(32.0))
                .h(px(32.0))
                .mb(px(2.0))
                .rounded(px(RADIUS_SM))
                .border_1()
                .border_color(palette.border)
                .bg(palette.bg_elevated)
                .flex()
                .items_center()
                .justify_center()
                .child(icons::render_glyph(UiGlyph::Terminals, 16.0, palette.dim)),
        )
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(14.0))
                .text_color(palette.fg)
                .child("No machines yet."),
        )
        .child(
            div()
                .font_family(sans_font())
                .text_size(px(12.5))
                .text_color(palette.muted)
                .child("Add one to run commands and coding agents on it."),
        );

    if let Some(request) = on_request_pairing {
        empty = empty.child(
            div().pt(px(6.0)).child(
                pairing_button("machines-empty-add", request, palette)
                    .child(icons::render_glyph(UiGlyph::Plus, 12.0, palette.muted))
                    .child("Add a machine"),
            ),
        );
    }

    empty.into_any_element()
}

fn render_machines_section(
    machines: &[MachineSummary],
    sessions: &[beep_controller::SessionRow],
    on_mcp: McpCallback,
    on_remove: RemoveMachineCallback,
    on_update: UpdateMachineCallback,
    on_request_pairing: Option<MachineActionCallback>,
    palette: &BeepPalette,
) -> AnyElement {
    let heading = div()
        .w_full()
        .px(px(2.0))
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .font_family(chrome_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(10.5))
                .text_color(palette.dim)
                .child(label("Paired machines")),
        )
        .child(
            div()
                .font_family(chrome_font())
                .text_size(px(10.5))
                .text_color(palette.muted)
                .child(SharedString::from(machines.len().to_string())),
        );

    let mut list = div().w_full().flex().flex_col().gap(px(10.0));
    for machine in machines {
        list = list.child(MachineCardRow {
            machine: machine.clone(),
            agents: sessions
                .iter()
                .filter(|row| row.machine_id == machine.id && !row.agent.is_empty())
                .map(|row| row.agent.clone())
                .collect(),
            on_mcp: on_mcp.clone(),
            on_remove: on_remove.clone(),
            on_update: on_update.clone(),
            on_request_pairing: on_request_pairing.clone(),
            palette: *palette,
        });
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

#[derive(IntoElement)]
struct MachineCardRow {
    agents: std::collections::BTreeSet<String>,
    on_mcp: McpCallback,
    on_remove: RemoveMachineCallback,
    on_update: UpdateMachineCallback,
    machine: MachineSummary,
    on_request_pairing: Option<MachineActionCallback>,
    palette: BeepPalette,
}

impl RenderOnce for MachineCardRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            machine,
            agents,
            on_mcp,
            on_remove,
            on_update,
            on_request_pairing,
            palette,
        } = self;

        let ask_key = SharedString::from(format!("machines-remove-ask-{}", machine.id));
        let asking_remove = window.use_keyed_state(ask_key, cx, |_, _| false);
        let is_asking = *asking_remove.read(cx);

        let role = machine_role_label(&machine);
        let mobile_only = is_mobile_controller(machine.platform.as_deref());

        // Top line (`l1` / `mtop`): online dot, host name, OS/role badges, active sessions, Pair/Remove.
        let mut identity = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(render_machine_indicator(machine.online, &palette))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.0))
                    .text_color(if machine.online {
                        palette.fg
                    } else {
                        palette.muted
                    })
                    .child(SharedString::from(machine.name.clone())),
            )
            .child(render_badge_pill(role, &palette));

        if let Some(platform) = platform_label(machine.platform.as_deref(), machine.is_local) {
            identity = identity.child(
                div()
                    .flex_shrink_0()
                    .font_family(chrome_font())
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .child(SharedString::from(platform)),
            );
        }

        if let Some(node) = machine
            .node
            .as_ref()
            .filter(|node| !mobile_only && !node.version.is_empty())
        {
            let mut tag = render_tag(&node.label(), palette.muted, &palette);
            if node.behind.is_some() {
                tag = tag.child(div().text_color(palette.accent).child("update"));
            }
            identity = identity.child(tag);
        }

        let mut right_controls = div().flex_shrink_0().flex().items_center().gap(px(8.0));

        if let Some(running) = format_running_sessions(machine.running_sessions) {
            let label = format!(
                "{running} {}",
                if machine.running_sessions == 1 {
                    "session"
                } else {
                    "sessions"
                }
            );
            right_controls = right_controls.child(
                div()
                    .px(px(7.0))
                    .py(px(2.0))
                    .rounded(px(RADIUS_XS))
                    .border_1()
                    .border_color(palette.ok.opacity(0.32))
                    .bg(palette.ok.opacity(0.10))
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .child(div().w(px(5.0)).h(px(5.0)).rounded_full().bg(palette.ok))
                    .child(
                        div()
                            .font_family(chrome_font())
                            .text_size(px(11.0))
                            .text_color(palette.fg)
                            .child(SharedString::from(label)),
                    ),
            );
        } else {
            right_controls = right_controls.child(
                div()
                    .font_family(chrome_font())
                    .text_size(px(11.0))
                    .text_color(if machine.online {
                        palette.muted
                    } else {
                        palette.dim
                    })
                    .child(if machine.online {
                        "Online · 0 active"
                    } else {
                        "Offline"
                    }),
            );
        }

        if machine.is_local {
            if let Some(pair_cb) = on_request_pairing {
                let pair_id =
                    ElementId::Name(SharedString::from(format!("machine-pair-{}", machine.id)));
                right_controls = right_controls.child(
                    div()
                        .id(pair_id)
                        .h(px(22.0))
                        .px(px(9.0))
                        .rounded(px(RADIUS_XS))
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.dark_tint(0.035, palette.bg_elevated))
                        .cursor_pointer()
                        .hover(move |s| s.bg(palette.bg_hover))
                        .flex()
                        .items_center()
                        .font_family(sans_font())
                        .text_size(px(11.5))
                        .text_color(palette.fg)
                        .on_click(move |_, window, cx| pair_cb(window, cx))
                        .child("Pair…"),
                );
            }
        } else if !is_asking {
            let ask_state = asking_remove.clone();
            let rm_id = ElementId::Name(SharedString::from(format!(
                "machine-ask-remove-{}",
                machine.id
            )));
            right_controls = right_controls.child(
                div()
                    .id(rm_id)
                    .h(px(22.0))
                    .px(px(9.0))
                    .rounded(px(RADIUS_XS))
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.frame.opacity(0.0))
                    .cursor_pointer()
                    .hover(move |s| {
                        s.bg(palette.err.opacity(0.10))
                            .border_color(palette.err.opacity(0.35))
                    })
                    .flex()
                    .items_center()
                    .font_family(sans_font())
                    .text_size(px(11.5))
                    .text_color(palette.err)
                    .on_click(move |_, _, cx| {
                        ask_state.update(cx, |v, cx| {
                            *v = true;
                            cx.notify();
                        });
                    })
                    .child("Remove…"),
            );
        }

        let top_row = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(identity)
            .child(right_controls);

        let mut card = machine_card(&palette)
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(top_row);

        if let Some(node) = machine.node.as_ref().filter(|_| !mobile_only)
            && let Some(row) = render_node_update(&machine, node, on_update, &palette)
        {
            card = card.child(row);
        }

        if let Some(installed) = machine.agents.as_ref().filter(|_| !mobile_only) {
            card = card.child(render_installed_agents(&machine.id, installed, &palette));
        }

        if !mobile_only && !agents.is_empty() {
            let mut harnesses_row = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.0));

            harnesses_row = harnesses_row.child(
                div()
                    .text_size(px(11.))
                    .text_color(palette.dim)
                    .child("Sessions"),
            );
            for agent_label in agents {
                let chip = div()
                    .h(px(22.0))
                    .pl(px(5.0))
                    .pr(px(7.0))
                    .rounded(px(RADIUS_XS))
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.dark_tint(0.025, palette.bg_elevated))
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .child(icons::render_harness_icon_sized(
                        &agent_label,
                        13.0,
                        &palette,
                    ))
                    .child(
                        div()
                            .font_family(chrome_font())
                            .text_size(px(11.0))
                            .text_color(if machine.online {
                                palette.fg
                            } else {
                                palette.muted
                            })
                            .child(agent_label),
                    );

                harnesses_row = harnesses_row.child(chip);
            }

            let mut bottom_row = div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(harnesses_row);

            if let Some(disk_el) = render_disk_stat(&machine, &palette) {
                bottom_row = bottom_row.child(disk_el);
            }

            card = card.child(bottom_row);
        } else if let Some(disk_el) = render_disk_stat(&machine, &palette) {
            card = card.child(disk_el);
        }

        if machine.online && !mobile_only {
            let id = machine.id.clone();
            card = card.child(
                div()
                    .id(SharedString::from(format!("mcp-{}", id)))
                    .cursor_pointer()
                    .text_color(palette.accent)
                    .text_size(px(12.))
                    .child("Manage MCP servers")
                    .on_click(move |_, window, cx| on_mcp(id.clone(), window, cx)),
            );
        }

        // Inline `RemoveAsk` confirmation bar matching `RemoveAsk` in `list-view.tsx`.
        if is_asking {
            let cancel_state = asking_remove.clone();
            let remove_id = machine.id.clone();
            let confirm_state = asking_remove;
            let reconnect_note = if mobile_only {
                "To reconnect, pair it again."
            } else {
                "To use it again, add it with a new setup command."
            };
            let confirm_id = ElementId::Name(SharedString::from(format!(
                "machine-confirm-remove-{}",
                machine.id
            )));
            let cancel_id = ElementId::Name(SharedString::from(format!(
                "machine-cancel-remove-{}",
                machine.id
            )));

            card = card.child(
                div()
                    .w_full()
                    .p(px(10.0))
                    .rounded(px(RADIUS_XS))
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.code_background())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(sans_font())
                            .text_size(px(12.5))
                            .text_color(palette.fg)
                            .child(SharedString::from(format!(
                                "Remove {} from the mesh? {reconnect_note}",
                                machine.name
                            ))),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id(confirm_id)
                                    .h(px(24.0))
                                    .px(px(10.0))
                                    .rounded(px(RADIUS_XS))
                                    .border_1()
                                    .border_color(palette.err.opacity(0.45))
                                    .bg(palette.err.opacity(0.14))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(palette.err.opacity(0.22)))
                                    .flex()
                                    .items_center()
                                    .font_family(sans_font())
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_size(px(12.0))
                                    .text_color(palette.err)
                                    .on_click(move |_, _, cx| {
                                        on_remove(remove_id.clone());
                                        confirm_state.update(cx, |v, cx| {
                                            *v = false;
                                            cx.notify();
                                        });
                                    })
                                    .child("Remove"),
                            )
                            .child(
                                div()
                                    .id(cancel_id)
                                    .h(px(24.0))
                                    .px(px(10.0))
                                    .rounded(px(RADIUS_XS))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(palette.bg_hover))
                                    .flex()
                                    .items_center()
                                    .font_family(sans_font())
                                    .text_size(px(12.0))
                                    .text_color(palette.muted)
                                    .on_click(move |_, _, cx| {
                                        cancel_state.update(cx, |v, cx| {
                                            *v = false;
                                            cx.notify();
                                        });
                                    })
                                    .child("Cancel"),
                            ),
                    ),
            );
        }

        card
    }
}

/// A small bordered label.
fn render_tag(label: &str, color: Hsla, palette: &BeepPalette) -> Div {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(6.0))
        .px(px(6.0))
        .rounded(px(RADIUS_XS))
        .border_1()
        .border_color(palette.border)
        .font_family(chrome_font())
        .text_size(px(11.0))
        .line_height(px(17.0))
        .text_color(color)
        .child(SharedString::from(label.to_owned()))
}

/// The newer beep-node, the Update button and where an update stands. `None` when the machine
/// is up to date and was asked for nothing.
fn render_node_update(
    machine: &MachineSummary,
    node: &BeepNode,
    on_update: UpdateMachineCallback,
    palette: &BeepPalette,
) -> Option<AnyElement> {
    if node.behind.is_none() && node.update.is_none() {
        return None;
    }

    let text = |value: String, color: Hsla| {
        div()
            .font_family(sans_font())
            .text_size(px(12.0))
            .text_color(color)
            .child(SharedString::from(value))
    };
    let mut row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.0));
    if let Some(newest) = &node.behind {
        row = row.child(render_tag(
            &format!("{newest} is out"),
            palette.needs_you,
            palette,
        ));
    }

    let offered = node.behind.is_some() && machine.online;
    let button = |label: &'static str| {
        let id = machine.id.clone();
        let on_update = on_update.clone();
        quiet_button(
            SharedString::from(format!("machine-update-{}", machine.id)),
            Rc::new(move |_, _| on_update(id.clone())),
            palette,
        )
        .child(label)
        .into_any_element()
    };
    match &node.update {
        Some(NodeUpdate::Updating) => {
            row = row.child(render_tag("Updating…", palette.needs_you, palette));
        }
        Some(NodeUpdate::Restarting { to, .. }) => {
            let label = format!("Restarting on {to}…");
            row = row.child(render_tag(&label, palette.needs_you, palette));
        }
        update if offered && node.updatable => {
            let failed = matches!(update, Some(NodeUpdate::Failed(_)));
            row = row.child(button(if failed { "Try again" } else { "Update" }));
        }
        _ if offered => {
            row = row.child(text(
                "Run beep-node update on the machine".to_owned(),
                palette.muted,
            ));
        }
        _ => {}
    }

    let below = match &node.update {
        Some(NodeUpdate::Failed(error)) => Some(text(error.clone(), palette.err)),
        Some(NodeUpdate::Note(note)) => Some(text(note.clone(), palette.muted)),
        Some(NodeUpdate::Restarting { note, .. }) if !note.is_empty() => {
            Some(text(note.clone(), palette.muted))
        }
        _ => None,
    };
    let mut column = div().w_full().flex().flex_col().gap(px(4.0)).child(row);
    if let Some(below) = below {
        column = column.child(below);
    }

    Some(column.into_any_element())
}

/// The coding agents installed on a machine, each with its version and sign-in dot.
fn render_installed_agents(
    machine: &str,
    agents: &[InstalledAgent],
    palette: &BeepPalette,
) -> AnyElement {
    if agents.is_empty() {
        return div()
            .font_family(sans_font())
            .text_size(px(12.0))
            .text_color(palette.dim)
            .child("No coding agents")
            .into_any_element();
    }

    let mut row = div().w_full().flex().flex_wrap().gap(px(6.0));
    for agent in agents {
        let title = SharedString::from(agent.title());
        let mut chip = div()
            .id(SharedString::from(format!(
                "agent-{machine}-{}",
                agent.name
            )))
            .h(px(22.0))
            .pl(px(5.0))
            .pr(px(7.0))
            .rounded(px(RADIUS_XS))
            .bg(palette.dark_tint(0.045, palette.bg_elevated))
            .flex()
            .items_center()
            .gap(px(5.0))
            .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx))
            .child(icons::render_harness_icon_sized(&agent.name, 13.0, palette))
            .child(
                div()
                    .font_family(chrome_font())
                    .text_size(px(11.0))
                    .text_color(palette.fg)
                    .child(SharedString::from(agent.version.clone())),
            );
        if let Some(signed_in) = agent.signed_in {
            let dot = if signed_in {
                palette.accent
            } else {
                palette.err
            };
            chip = chip.child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(dot));
        }
        row = row.child(chip);
    }

    row.into_any_element()
}

fn render_badge_pill(label: &str, palette: &BeepPalette) -> AnyElement {
    div()
        .flex_shrink_0()
        .px(px(6.0))
        .rounded(px(RADIUS_XS))
        .bg(palette.dark_tint(0.045, palette.bg_elevated))
        .border_1()
        .border_color(palette.border)
        .font_family(chrome_font())
        .text_size(px(10.5))
        .line_height(px(17.0))
        .text_color(palette.muted)
        .child(SharedString::from(label.to_owned()))
        .into_any_element()
}

fn render_disk_stat(machine: &MachineSummary, palette: &BeepPalette) -> Option<AnyElement> {
    let free = machine.free_disk_bytes?;
    let free_label = format!("{} free", format_bytes_compact(free));

    let mut stat = div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .font_family(chrome_font())
                .text_size(px(11.0))
                .text_color(palette.muted)
                .child(SharedString::from(free_label)),
        );

    if let Some(total) = machine.total_disk_bytes.filter(|&t| t > 0) {
        let used_ratio = (1.0 - (free as f32 / total as f32)).clamp(0.0, 1.0);
        let low_free = (free as f32 / total as f32) < 0.10;
        let fill = if low_free {
            palette.warn
        } else {
            palette.fg.opacity(0.45)
        };
        stat = stat.child(
            div()
                .w(px(52.0))
                .h(px(3.0))
                .rounded(px(2.0))
                .bg(palette.dark_tint(0.08, palette.border))
                .overflow_hidden()
                .child(div().h_full().w(relative(used_ratio)).bg(fill)),
        );
    }

    Some(stat.into_any_element())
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
        .rounded(px(RADIUS_SM))
        .bg(palette.bg_surface)
        .border_1()
        .border_color(palette.card_border())
        .p(px(14.0))
}

fn quiet_button(
    id: impl Into<ElementId>,
    request: MachineActionCallback,
    palette: &BeepPalette,
) -> gpui_kit::Stateful<Div> {
    let palette = *palette;
    div()
        .id(id)
        .flex_shrink_0()
        .h(px(CTL_HEIGHT_PX))
        .px(px(10.0))
        .rounded(px(RADIUS_SM))
        .cursor_pointer()
        .hover(move |s| s.bg(palette.bg_hover).text_color(palette.fg))
        .flex()
        .items_center()
        .font_family(sans_font())
        .text_size(px(12.0))
        .text_color(palette.muted)
        .on_click(move |_, window, cx| request(window, cx))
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
        .h(px(CTL_HEIGHT_PX))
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
    target: beep_controller::PairingTarget,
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
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(13.5))
                .text_color(palette.fg)
                .child(match target {beep_controller::PairingTarget::Phone=>"Pair phone",beep_controller::PairingTarget::Desktop=>"Link desktop",beep_controller::PairingTarget::Node=>"Add node"}),
        )
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(palette.muted)
                .child(
                    match target {
                        beep_controller::PairingTarget::Phone=>"Scan in Linked devices on your phone. Expires in five minutes.",
                        beep_controller::PairingTarget::Desktop=>"Use this ticket on the other desktop. It grants controller access and expires in five minutes.",
                        beep_controller::PairingTarget::Node=>"Use this ticket to join a compute node. Expires in five minutes.",
                    },
                ),
        );

    if let Some(ticket) = pairing_ticket.filter(|t| !t.trim().is_empty()) {
        let code = ticket.to_owned();
        details = details.child(
            div()
                .id("copy-invitation")
                .cursor_pointer()
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(code.clone()))
                })
                .w_full()
                .truncate()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(RADIUS_XS))
                .bg(palette.code_background())
                .border_1()
                .border_color(palette.border)
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(SharedString::from(format!("Copy ticket · {ticket}"))),
        );
    }

    if let Some(on_request) = on_request_pairing {
        details = details.child(
            div().pt(px(4.0)).flex().child(
                pairing_button("machines-refresh-pairing-qr", on_request, &palette)
                    .child(icons::render_glyph(UiGlyph::Refresh, 12.0, palette.muted))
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
        // High-contrast light quiet zone (`#F4F8F5`) from `sheets.css` `.am-phone-qr`.
        panel = panel.child(
            div()
                .w(px(PAIRING_QR_SLOT_PX))
                .h(px(PAIRING_QR_SLOT_PX))
                .flex_shrink_0()
                .rounded(px(RADIUS_SM))
                .bg(Hsla::from(rgb(0xF4F8F5)))
                .border_1()
                .border_color(palette.border)
                .flex()
                .items_center()
                .justify_center()
                .child(img(texture).w(px(128.0)).h(px(128.0))),
        );
    }

    panel.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        format_machines_summary, format_running_sessions, machine_role_label, machine_row_status,
        platform_label,
    };
    use beep_controller::{MachineSummary, RowStatus};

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
                    target: beep_controller::PairingTarget::Phone,
                    invite_desktop: Rc::new(|_, _| {}),
                    invite_node: Rc::new(|_, _| {}),
                    sessions: &[],
                    machines: &[],
                    on_mcp: Rc::new(|_, _, _| {}),
                    on_remove: Rc::new(|_| {}),
                    on_update: Rc::new(|_| {}),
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
    fn maps_online_state_summary_roles_and_running_counts() {
        assert_eq!(machine_row_status(true), RowStatus::Unread);
        assert_eq!(machine_row_status(false), RowStatus::Idle);

        assert_eq!(format_running_sessions(0), None);
        assert_eq!(format_running_sessions(1).as_deref(), Some("1 running"));
        assert_eq!(format_running_sessions(4).as_deref(), Some("4 running"));

        assert_eq!(
            format_machines_summary(0, 0),
            "Where Beep runs commands and coding agents"
        );
        assert_eq!(format_machines_summary(2, 2), "2 online");
        assert_eq!(format_machines_summary(3, 2), "2 online, 1 offline");
        assert_eq!(format_machines_summary(1, 0), "1 offline");

        let phone = MachineSummary {
            id: "m-phone".to_owned(),
            name: "Pocket".to_owned(),
            online: true,
            is_local: false,
            running_sessions: 0,
            free_disk_bytes: None,
            total_disk_bytes: None,
            platform: Some("ios".to_owned()),
            color_index: 1,
            agents: None,
            node: None,
        };
        assert_eq!(machine_role_label(&phone), "Phone · Controller");
    }
}
