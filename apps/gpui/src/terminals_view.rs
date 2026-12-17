//! Native GPUI Terminals screen ported from `screens/terminals/page-view.tsx` and `machines-view.tsx`.
//!
//! Renders a `42px` top toolbar (`"Terminals"`, count, and `"+ New local terminal"`) above a split
//! layout: a `260px` left machine-grouped terminal rail and a `flex_1` live [`TerminalPane`] host
//! (or a clean empty state with `"Open terminal"` when no local pane is active).

use std::rc::Rc;

use beep_app::{MachineSummary, TerminalSummary, deterministic_color_index};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, ElementId, Entity, FontWeight, Hsla, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px, rgb,
};

use crate::icons::{self, UiGlyph};
use crate::terminal::TerminalPane;
use crate::theme::{BeepPalette, RADIUS_SM, RADIUS_XS, mono_font, sans_font};

/// Fixed height of the Terminals top page header (`42px`).
pub const TERMINALS_HEADER_HEIGHT_PX: f32 = 42.0;

/// Fixed width of the left machine-grouped terminal rail (`260px`).
pub const TERMINALS_LIST_WIDTH_PX: f32 = 260.0;

/// Deterministic 8-slot swatch palette shared across machine and project badges.
const SWATCH_HEX: [u32; 8] = [
    0x4CB782, 0xEB5757, 0xF2C94C, 0x5E6AD2, 0x56CCF2, 0xBB6BD9, 0xF2994A, 0x38B2AC,
];

/// Maps a `0..8` color slot index to its deterministic swatch [`Hsla`].
pub fn terminal_swatch_color(color_index: u8) -> Hsla {
    Hsla::from(rgb(SWATCH_HEX[(color_index as usize) % SWATCH_HEX.len()]))
}

/// Callback invoked when the user clicks a terminal row (`terminal_id`).
pub type SelectTerminalCallback = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Callback invoked when opening or spawning a local terminal.
pub type NewLocalTerminalCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Callback invoked when creating a new terminal on a specific `machine_id`.
pub type CreateMachineTerminalCallback = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Interactive callbacks emitted by [`render_terminals_view`].
pub struct TerminalsViewHandlers {
    pub on_select_terminal: SelectTerminalCallback,
    pub on_new_local_terminal: NewLocalTerminalCallback,
    pub on_create_machine_terminal: Option<CreateMachineTerminalCallback>,
}

impl TerminalsViewHandlers {
    /// No-op callbacks for read-only previews and unit tests.
    pub fn noop() -> Self {
        Self {
            on_select_terminal: Rc::new(|_, _, _| {}),
            on_new_local_terminal: Rc::new(|_, _| {}),
            on_create_machine_terminal: None,
        }
    }
}

/// Snapshot props required to render the Terminals split screen.
pub struct TerminalsViewProps<'a> {
    pub terminals: &'a [TerminalSummary],
    pub machines: &'a [MachineSummary],
    pub selected_terminal_id: Option<&'a str>,
    /// Live local terminal pane when open (`None` renders the empty state with `"Open terminal"`).
    pub terminal_pane: Option<Entity<TerminalPane>>,
    pub palette: &'a BeepPalette,
    pub handlers: TerminalsViewHandlers,
}

/// One machine section and its grouped [`TerminalSummary`] rows in the left `260px` rail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineTerminalGroup<'a> {
    pub machine_id: String,
    pub machine_name: String,
    pub online: bool,
    pub is_local: bool,
    pub color_index: u8,
    pub terminals: Vec<&'a TerminalSummary>,
}

/// Groups `terminals` under known `machines`, appending any unlisted machine IDs encountered in
/// `terminals` so remote sessions never disappear while mesh metadata catches up.
pub fn group_terminals_by_machine<'a>(
    machines: &'a [MachineSummary],
    terminals: &'a [TerminalSummary],
) -> Vec<MachineTerminalGroup<'a>> {
    let mut groups: Vec<MachineTerminalGroup<'a>> = machines
        .iter()
        .map(|m| MachineTerminalGroup {
            machine_id: m.id.clone(),
            machine_name: m.name.clone(),
            online: m.online,
            is_local: m.is_local,
            color_index: m.color_index,
            terminals: Vec::new(),
        })
        .collect();

    for terminal in terminals {
        if let Some(existing) = groups
            .iter_mut()
            .find(|g| g.machine_id == terminal.machine_id)
        {
            existing.terminals.push(terminal);
        } else {
            groups.push(MachineTerminalGroup {
                machine_id: terminal.machine_id.clone(),
                machine_name: terminal.machine_name.clone(),
                online: true,
                is_local: false,
                color_index: deterministic_color_index(&terminal.machine_name),
                terminals: vec![terminal],
            });
        }
    }

    groups
}

/// Formats the secondary subtitle line under a terminal row (`cwd · running/exited`).
pub fn format_terminal_subtitle(terminal: &TerminalSummary) -> String {
    let state_note = if terminal.running {
        "running"
    } else {
        "exited"
    };
    match terminal
        .cwd
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(cwd) => format!("{cwd} · {state_note}"),
        None => state_note.to_owned(),
    }
}

/// Renders the full Beep Terminals split view.
pub fn render_terminals_view(props: TerminalsViewProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let groups = group_terminals_by_machine(props.machines, props.terminals);

    let header = render_header(
        props.terminals.len(),
        &palette,
        Rc::clone(&props.handlers.on_new_local_terminal),
    );

    let left_rail = render_left_rail(
        &groups,
        props.selected_terminal_id,
        &palette,
        Rc::clone(&props.handlers.on_select_terminal),
        props.handlers.on_create_machine_terminal.clone(),
        Rc::clone(&props.handlers.on_new_local_terminal),
    );

    let selected_summary = props
        .selected_terminal_id
        .and_then(|id| props.terminals.iter().find(|t| t.id == id));

    let right_pane = render_right_pane(
        props.terminal_pane,
        selected_summary,
        &palette,
        Rc::clone(&props.handlers.on_new_local_terminal),
    );

    let split = div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .child(left_rail)
        .child(right_pane);

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(palette.sheet)
        .flex()
        .flex_col()
        .child(header)
        .child(split)
        .into_any_element()
}

fn render_quiet_button(
    id: &'static str,
    leading_glyph: Option<UiGlyph>,
    label: &'static str,
    palette: &BeepPalette,
    on_click: NewLocalTerminalCallback,
) -> AnyElement {
    let palette = *palette;

    let mut btn = div()
        .id(id)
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
        .gap(px(5.0))
        .font_family(sans_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(12.0))
        .text_color(palette.fg)
        .on_click(move |_, window, cx| on_click(window, cx));

    if let Some(glyph) = leading_glyph {
        btn = btn.child(icons::render_glyph(glyph, 12.0, palette.muted));
    }

    btn.child(label).into_any_element()
}

fn render_header(
    total_count: usize,
    palette: &BeepPalette,
    on_new_local: NewLocalTerminalCallback,
) -> AnyElement {
    let palette = *palette;

    let title_group = div()
        .flex()
        .items_baseline()
        .gap(px(8.0))
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(14.0))
                .text_color(palette.fg)
                .child("Terminals"),
        )
        .child(
            div()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(palette.muted)
                .child(SharedString::from(total_count.to_string())),
        );

    let new_button = render_quiet_button(
        "terminals-new-local-btn",
        Some(UiGlyph::Plus),
        "New local terminal",
        &palette,
        on_new_local,
    );

    div()
        .h(px(TERMINALS_HEADER_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(16.0))
        .bg(palette.sheet)
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(title_group)
        .child(new_button)
        .into_any_element()
}

fn render_left_rail(
    groups: &[MachineTerminalGroup<'_>],
    selected_terminal_id: Option<&str>,
    palette: &BeepPalette,
    on_select: SelectTerminalCallback,
    on_create_machine: Option<CreateMachineTerminalCallback>,
    on_new_local: NewLocalTerminalCallback,
) -> AnyElement {
    let palette = *palette;

    let mut content = div()
        .w_full()
        .py(px(10.0))
        .px(px(8.0))
        .flex()
        .flex_col()
        .gap(px(14.0));

    if groups.is_empty() {
        content = content.child(
            div()
                .px(px(8.0))
                .py(px(12.0))
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(palette.muted)
                .child("No terminals running on any machine."),
        );
    } else {
        for group in groups {
            content = content.child(render_machine_group(
                group,
                selected_terminal_id,
                &palette,
                Rc::clone(&on_select),
                on_create_machine.clone(),
                Rc::clone(&on_new_local),
            ));
        }
    }

    div()
        .w(px(TERMINALS_LIST_WIDTH_PX))
        .flex_shrink_0()
        .h_full()
        .bg(palette.frame)
        .border_r_1()
        .border_color(palette.border)
        .flex()
        .flex_col()
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .id("terminals-left-rail-scroll")
                .child(content),
        )
        .into_any_element()
}

fn render_machine_group(
    group: &MachineTerminalGroup<'_>,
    selected_terminal_id: Option<&str>,
    palette: &BeepPalette,
    on_select: SelectTerminalCallback,
    on_create_machine: Option<CreateMachineTerminalCallback>,
    on_new_local: NewLocalTerminalCallback,
) -> AnyElement {
    let palette = *palette;
    let swatch = terminal_swatch_color(group.color_index);
    let dot_color = if group.online {
        swatch
    } else {
        palette.dim.opacity(0.55)
    };
    let heading_label = if group.online {
        group.machine_name.clone()
    } else {
        format!("{} · offline", group.machine_name)
    };

    let mut header = div()
        .w_full()
        .px(px(8.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(7.0))
                .child(
                    div()
                        .w(px(6.0))
                        .h(px(6.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(dot_color),
                )
                .child(
                    div()
                        .truncate()
                        .font_family(sans_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(12.0))
                        .text_color(if group.online {
                            palette.muted
                        } else {
                            palette.dim
                        })
                        .child(SharedString::from(heading_label)),
                ),
        );

    if group.online && (on_create_machine.is_some() || group.is_local) {
        let btn_id = ElementId::Name(SharedString::from(format!(
            "term-new-machine-{}",
            group.machine_id
        )));
        let machine_id = group.machine_id.clone();
        let is_local = group.is_local;
        header = header.child(
            div()
                .id(btn_id)
                .h(px(20.0))
                .px(px(6.0))
                .rounded(px(RADIUS_XS))
                .bg(palette.bg_elevated)
                .border_1()
                .border_color(palette.border_strong)
                .cursor_pointer()
                .hover(move |s| s.bg(palette.bg_hover))
                .flex()
                .items_center()
                .gap(px(3.5))
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(palette.muted)
                .on_click(move |_, window, cx| {
                    if let Some(ref create_cb) = on_create_machine {
                        create_cb(machine_id.clone(), window, cx);
                    } else if is_local {
                        on_new_local(window, cx);
                    }
                })
                .child(icons::render_glyph(UiGlyph::Plus, 10.5, palette.muted))
                .child("New"),
        );
    }

    let mut section = div().w_full().flex().flex_col().gap(px(4.0)).child(header);

    if group.terminals.is_empty() {
        section = section.child(
            div()
                .px(px(8.0))
                .py(px(4.0))
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(palette.muted)
                .child("No terminals."),
        );
    } else {
        let mut rows = div().w_full().flex().flex_col().gap(px(2.0));
        for terminal in &group.terminals {
            let selected = selected_terminal_id == Some(terminal.id.as_str());
            rows = rows.child(render_terminal_row(
                terminal,
                selected,
                &palette,
                Rc::clone(&on_select),
            ));
        }
        section = section.child(rows);

        if !group.online {
            section = section.child(
                div()
                    .px(px(8.0))
                    .pt(px(2.0))
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.0))
                    .text_color(palette.muted)
                    .child("They keep running there and show again when it is back."),
            );
        }
    }

    section.into_any_element()
}

fn render_terminal_row(
    terminal: &TerminalSummary,
    selected: bool,
    palette: &BeepPalette,
    on_select: SelectTerminalCallback,
) -> AnyElement {
    let palette = *palette;
    let term_id = terminal.id.clone();
    let row_id = ElementId::Name(SharedString::from(format!("terminal-row-{}", terminal.id)));
    let running_color = if terminal.running {
        palette.ok
    } else {
        palette.dim.opacity(0.6)
    };
    let subtitle = format_terminal_subtitle(terminal);

    div()
        .id(row_id)
        .w_full()
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(RADIUS_SM))
        .bg(if selected {
            palette.bg_selected
        } else {
            palette.frame.opacity(0.0)
        })
        .cursor_pointer()
        .hover(move |s| if selected { s } else { s.bg(palette.bg_hover) })
        .flex()
        .items_start()
        .gap(px(8.0))
        .on_click(move |_, window, cx| on_select(term_id.clone(), window, cx))
        .child(
            div()
                .mt(px(5.0))
                .w(px(6.0))
                .h(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(running_color),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .truncate()
                        .font_family(sans_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(13.0))
                        .text_color(palette.fg)
                        .child(SharedString::from(terminal.title.clone())),
                )
                .child(
                    div()
                        .truncate()
                        .font_family(mono_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(11.5))
                        .text_color(palette.muted)
                        .child(SharedString::from(subtitle)),
                ),
        )
        .into_any_element()
}

fn render_right_pane(
    terminal_pane: Option<Entity<TerminalPane>>,
    selected_summary: Option<&TerminalSummary>,
    palette: &BeepPalette,
    on_open_terminal: NewLocalTerminalCallback,
) -> AnyElement {
    let palette = *palette;

    if let Some(pane) = terminal_pane {
        return div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .bg(palette.sheet)
            .flex()
            .flex_col()
            .child(pane)
            .into_any_element();
    }

    let heading = selected_summary
        .map(|t| format!("{} on {}", t.title, t.machine_name))
        .unwrap_or_else(|| "No local terminal open".to_owned());

    let detail = selected_summary
        .and_then(|t| t.cwd.as_deref())
        .map(|cwd| format!("Working directory: {cwd}"))
        .unwrap_or_else(|| {
            "Start an interactive local shell session in this workspace.".to_owned()
        });

    div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .bg(palette.sheet)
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
                .text_size(px(13.0))
                .text_color(palette.fg)
                .child(SharedString::from(heading)),
        )
        .child(
            div()
                .max_w(px(380.0))
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(palette.muted)
                .child(SharedString::from(detail)),
        )
        .child(div().mt(px(4.0)).child(render_quiet_button(
            "terminals-empty-open-btn",
            Some(UiGlyph::Plus),
            "Open terminal",
            &palette,
            on_open_terminal,
        )))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{format_terminal_subtitle, group_terminals_by_machine, terminal_swatch_color};
    use beep_app::{MachineSummary, TerminalSummary};

    #[test]
    fn groups_terminals_by_machine_and_appends_unknown_hosts() {
        let machines = vec![
            MachineSummary {
                id: "m-local".to_owned(),
                name: "build-box".to_owned(),
                online: true,
                is_local: true,
                running_sessions: 1,
                free_disk_bytes: None,
                total_disk_bytes: None,
                platform: Some("linux".to_owned()),
                color_index: 0,
            },
            MachineSummary {
                id: "m-air".to_owned(),
                name: "laptop-box".to_owned(),
                online: false,
                is_local: false,
                running_sessions: 0,
                free_disk_bytes: None,
                total_disk_bytes: None,
                platform: Some("macos".to_owned()),
                color_index: 2,
            },
        ];

        let terminals = vec![
            TerminalSummary {
                id: "t1".to_owned(),
                machine_id: "m-local".to_owned(),
                machine_name: "build-box".to_owned(),
                title: "cargo watch".to_owned(),
                cwd: Some("/srv/project".to_owned()),
                running: true,
            },
            TerminalSummary {
                id: "t2".to_owned(),
                machine_id: "m-gpu".to_owned(),
                machine_name: "gpu-box".to_owned(),
                title: "nvidia-smi".to_owned(),
                cwd: None,
                running: false,
            },
        ];

        let groups = group_terminals_by_machine(&machines, &terminals);
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].machine_id, "m-local");
        assert_eq!(groups[0].terminals.len(), 1);
        assert_eq!(groups[1].machine_id, "m-air");
        assert!(groups[1].terminals.is_empty());
        assert!(!groups[1].online);
        assert_eq!(groups[2].machine_id, "m-gpu");
        assert_eq!(groups[2].terminals.len(), 1);

        assert_eq!(
            format_terminal_subtitle(&terminals[0]),
            "/srv/project · running"
        );
        assert_eq!(format_terminal_subtitle(&terminals[1]), "exited");
        assert_eq!(terminal_swatch_color(0), terminal_swatch_color(8));
    }
}
