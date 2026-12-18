//! Machine-grouped terminals and the active local shell.

use std::rc::Rc;

use beep_app::{MachineSummary, TerminalSummary, deterministic_color_index};
use gpui_kit::component::{scroll::ScrollableElement as _, tooltip::Tooltip};
use gpui_kit::{
    AnyElement, App, ElementId, Entity, FontWeight, Hsla, InteractiveElement as _,
    IntoElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window,
    WindowControlArea, div, px, rgb, svg,
};

use crate::icons;
use crate::painted_art;
use crate::terminal::{TERMINAL_HEADER_HEIGHT_PX, TerminalPane};
use crate::theme::{BeepPalette, CTL_HEIGHT_PX, RADIUS_MD, RADIUS_XS, mono_font, sans_font};

/// Fixed height of the Terminals top page header (`40px`).
pub const TERMINALS_HEADER_HEIGHT_PX: f32 = 40.0;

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
    /// Live local terminal pane when open (`None` renders the empty state with `"New terminal"`).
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

    let selected = props
        .selected_terminal_id
        .and_then(|id| props.terminals.iter().find(|t| t.id == id));
    let local = groups.iter().find(|group| group.is_local);
    let local_selection = selected
        .filter(|terminal| local.is_some_and(|group| group.machine_id == terminal.machine_id));
    let running_count = props.terminals.iter().filter(|t| t.running).count();
    let header = render_header(
        props.terminals.len(),
        running_count,
        groups
            .iter()
            .filter(|group| !group.terminals.is_empty())
            .count(),
        &palette,
        Rc::clone(&props.handlers.on_new_local_terminal),
    );

    let left_rail = render_left_rail(&groups, &props);
    let right_pane = render_right_pane(
        props.terminal_pane,
        local_selection,
        !props.terminals.is_empty(),
        local
            .map(|group| group.machine_name.as_str())
            .unwrap_or("Local"),
        &palette,
        props.handlers.on_new_local_terminal,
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
        .child(
            div()
                .w_full()
                .h(px(1.0))
                .flex_shrink_0()
                .bg(palette.dark_tint(0.08, palette.border)),
        )
        .child(header)
        .child(split)
        .into_any_element()
}

fn new_terminal_button(
    id: &'static str,
    primary: bool,
    full_width: bool,
    palette: &BeepPalette,
    on_click: NewLocalTerminalCallback,
) -> AnyElement {
    let palette = *palette;
    let (fill, hover, text, weight) = if primary {
        (
            palette.accent,
            palette.accent.opacity(0.88),
            Hsla::from(rgb(0xFFFFFF)),
            FontWeight::SEMIBOLD,
        )
    } else {
        (
            palette.bg_hover,
            palette.bg_selected,
            palette.fg,
            FontWeight::MEDIUM,
        )
    };
    let mut btn = div()
        .id(id)
        .h(px(CTL_HEIGHT_PX))
        .flex_shrink_0()
        .px(px(10.0))
        .rounded(px(RADIUS_XS))
        .bg(fill)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .flex()
        .items_center()
        .gap(px(6.0))
        .font_family(sans_font())
        .font_weight(weight)
        .text_size(px(12.0))
        .text_color(text)
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(icons::plus(text))
        .child("New terminal");

    if full_width {
        btn = btn.w_full().justify_center();
    }

    btn.into_any_element()
}

fn render_header(
    total_count: usize,
    running_count: usize,
    machine_count: usize,
    palette: &BeepPalette,
    on_new_local: NewLocalTerminalCallback,
) -> AnyElement {
    let palette = *palette;

    let count = match machine_count {
        0 => "None open".to_owned(),
        1 => format!("{running_count} running · {total_count} on 1 machine"),
        _ => format!("{running_count} running · {total_count} on {machine_count} machines"),
    };
    let title_group = div()
        .min_w_0()
        .flex()
        .items_baseline()
        .gap(px(9.0))
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(14.0))
                .flex_shrink_0()
                .text_color(palette.primary_text())
                .child("Terminals"),
        )
        .child(
            div()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.0))
                .truncate()
                .text_color(palette.muted)
                .child(count),
        );

    let new_button = new_terminal_button(
        "terminals-new-local-btn",
        true,
        false,
        &palette,
        on_new_local,
    );

    div()
        .h(px(TERMINALS_HEADER_HEIGHT_PX))
        .window_control_area(WindowControlArea::Drag)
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
    props: &TerminalsViewProps<'_>,
) -> AnyElement {
    let palette = *props.palette;
    let rail_top = div()
        .w_full()
        .px(px(12.0))
        .pt(px(12.0))
        .pb(px(4.0))
        .flex_shrink_0()
        .child(new_terminal_button(
            "terminals-rail-new-btn",
            false,
            true,
            &palette,
            Rc::clone(&props.handlers.on_new_local_terminal),
        ));

    let mut content = div()
        .w_full()
        .py(px(10.0))
        .px(px(12.0))
        .flex()
        .flex_col()
        .gap(px(14.0));

    if groups.is_empty() {
        content = content.child(
            div()
                .px(px(9.0))
                .py(px(8.0))
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.muted)
                .child("No machines linked yet."),
        );
    } else {
        for group in groups {
            content = content.child(render_machine_group(group, props));
        }
    }

    div()
        .w(px(TERMINALS_LIST_WIDTH_PX))
        .flex_shrink_0()
        .h_full()
        .bg(palette.sheet)
        .border_r_1()
        .border_color(palette.fg.opacity(0.06))
        .flex()
        .flex_col()
        .child(rail_top)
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
    props: &TerminalsViewProps<'_>,
) -> AnyElement {
    let palette = *props.palette;
    let dot_color = if group.online {
        palette.ok
    } else {
        palette.dim.opacity(0.45)
    };
    let heading_label = if group.online {
        group.machine_name.clone()
    } else {
        format!("{} · offline", group.machine_name)
    };

    let mut header = div()
        .w_full()
        .min_h(px(22.0))
        .px(px(4.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .size(px(7.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(dot_color),
                )
                .child(
                    div()
                        .truncate()
                        .font_family(mono_font())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(11.0))
                        .text_color(if group.online {
                            palette.muted
                        } else {
                            palette.dim
                        })
                        .child(heading_label),
                ),
        );

    if group.online && (props.handlers.on_create_machine_terminal.is_some() || group.is_local) {
        let machine_id = group.machine_id.clone();
        let create = props.handlers.on_create_machine_terminal.clone();
        let on_new_local = Rc::clone(&props.handlers.on_new_local_terminal);
        header = header.child(
            div()
                .id(ElementId::Name(
                    format!("term-new-machine-{machine_id}").into(),
                ))
                .flex_shrink_0()
                .h(px(20.0))
                .px(px(7.0))
                .rounded(px(RADIUS_XS))
                .bg(palette.bg_hover)
                .cursor_pointer()
                .hover(move |s| s.bg(palette.bg_selected).text_color(palette.fg))
                .flex()
                .items_center()
                .justify_center()
                .font_family(mono_font())
                .text_size(px(10.5))
                .text_color(palette.muted)
                .tooltip(|window, cx| {
                    Tooltip::new("New terminal on this machine").build(window, cx)
                })
                .on_click(move |_, window, cx| {
                    if let Some(create) = &create {
                        create(machine_id.clone(), window, cx);
                    } else {
                        on_new_local(window, cx);
                    }
                })
                .child("New"),
        );
    }

    let mut section = div().w_full().flex().flex_col().gap(px(4.0)).child(header);

    if group.terminals.is_empty() {
        section = section.child(
            div()
                .px(px(9.0))
                .py(px(4.0))
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child("No terminals."),
        );
    } else {
        let mut rows = div().w_full().flex().flex_col().gap(px(2.0));
        for terminal in &group.terminals {
            let selected = props.terminal_pane.is_some()
                && props.selected_terminal_id == Some(terminal.id.as_str());
            rows = rows.child(render_terminal_row(
                terminal,
                group.online,
                selected,
                &palette,
                Rc::clone(&props.handlers.on_select_terminal),
                props
                    .terminal_pane
                    .as_ref()
                    .filter(|_| selected && group.is_local),
            ));
        }
        section = section.child(rows);

        if !group.online {
            section = section.child(
                div()
                    .px(px(9.0))
                    .pt(px(2.0))
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .line_height(px(15.0))
                    .text_color(palette.muted)
                    .child("They keep running there and show again when it is back."),
            );
        }
    }

    section.into_any_element()
}

fn render_terminal_row(
    terminal: &TerminalSummary,
    machine_online: bool,
    selected: bool,
    palette: &BeepPalette,
    on_select: SelectTerminalCallback,
    active_pane: Option<&Entity<TerminalPane>>,
) -> AnyElement {
    let palette = *palette;
    let term_id = terminal.id.clone();
    let is_live = terminal.running && machine_online;
    let dot_color = if is_live {
        palette.ok
    } else {
        palette.dim.opacity(0.45)
    };
    let (badge_text, badge_fg, badge_bg) = if terminal.running {
        ("running", palette.ok, palette.ok.opacity(0.14))
    } else {
        ("exited", palette.dim, palette.bg_hover)
    };
    let where_line = terminal
        .cwd
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("~");

    let mut top_line = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .size(px(7.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(dot_color),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .font_family(mono_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(12.5))
                .text_color(palette.fg)
                .child(terminal.title.clone()),
        )
        .child(
            div()
                .flex_shrink_0()
                .px(px(5.0))
                .py(px(1.0))
                .rounded(px(3.0))
                .bg(badge_bg)
                .font_family(mono_font())
                .text_size(px(10.0))
                .line_height(px(13.0))
                .text_color(badge_fg)
                .child(badge_text),
        );

    if let Some(pane) = active_pane {
        top_line = top_line.child(terminal_action(TerminalAction::Close, pane, true, &palette));
    }

    let sub_line = div()
        .pl(px(15.0))
        .w_full()
        .truncate()
        .font_family(mono_font())
        .text_size(px(11.0))
        .text_color(palette.muted)
        .child(where_line.to_owned());

    let mut row = div()
        .id(ElementId::Name(format!("terminal-row-{term_id}").into()))
        .group("terminal-row")
        .relative()
        .w_full()
        .flex_shrink_0()
        .px(px(9.0))
        .py(px(7.0))
        .rounded(px(RADIUS_XS))
        .cursor_pointer()
        .hover(move |s| {
            if selected {
                s
            } else {
                s.bg(palette.fg.opacity(0.04))
            }
        })
        .flex()
        .flex_col()
        .gap(px(2.0))
        .on_click(move |_, window, cx| on_select(term_id.clone(), window, cx))
        .child(top_line)
        .child(sub_line);

    if selected {
        row = row.bg(palette.bg_selected).child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(2.0))
                .bg(palette.accent),
        );
    }

    row.into_any_element()
}

#[derive(Clone, Copy)]
enum TerminalAction {
    Restart,
    Clear,
    Close,
}

fn terminal_action(
    action: TerminalAction,
    pane: &Entity<TerminalPane>,
    in_row: bool,
    palette: &BeepPalette,
) -> AnyElement {
    let pane = pane.clone();
    let palette = *palette;
    const ERASER: &[u8] =
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16">
        <path d="M7 13H4L1.5 10.5 10 2l4 4-7 7Zm-2-6 4 4m-2 2h7" fill="none" stroke="black"
              stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>
    </svg>"#;
    let is_close = matches!(action, TerminalAction::Close);
    let (id, label, hint, icon) = match action {
        TerminalAction::Restart => (
            "terminal-stage-restart",
            None,
            "Restart local shell",
            icons::refresh(palette.muted),
        ),
        TerminalAction::Clear => (
            "terminal-stage-clear",
            Some("Clear"),
            "Clear screen (Ctrl+L)",
            svg()
                .data(ERASER)
                .size(px(13.0))
                .text_color(palette.muted)
                .into_any_element(),
        ),
        TerminalAction::Close => (
            if in_row {
                "terminal-row-close"
            } else {
                "terminal-stage-close"
            },
            if in_row { None } else { Some("Close") },
            "Close local shell",
            icons::close(if in_row { palette.muted } else { palette.err }),
        ),
    };
    let mut button = div()
        .id(id)
        .h(px(if in_row { 18.0 } else { 22.0 }))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .rounded(px(RADIUS_XS))
        .cursor_pointer()
        .tooltip(move |window, cx| Tooltip::new(hint).build(window, cx))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            pane.update(cx, |term, cx| {
                match action {
                    TerminalAction::Restart => term.restart(cx),
                    TerminalAction::Clear => {
                        term.scroll_to_bottom(cx);
                        term.write_input(b"\x0c");
                    }
                    TerminalAction::Close => {
                        term.close(cx);
                        return;
                    }
                }
                term.focus(window, cx);
            });
            if matches!(action, TerminalAction::Close) {
                window.refresh();
            }
        })
        .child(icon);

    if let Some(text) = label {
        button = button
            .px(px(7.0))
            .bg(palette.bg_hover)
            .hover(move |s| s.bg(palette.bg_selected))
            .font_family(sans_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(11.5))
            .text_color(if is_close { palette.err } else { palette.fg })
            .child(text);
    } else {
        button = button
            .w(px(if in_row { 18.0 } else { 22.0 }))
            .hover(move |s| s.bg(palette.bg_selected));
    }

    if in_row {
        button = button
            .opacity(0.0)
            .group_hover("terminal-row", |s| s.opacity(1.0));
    }
    button.into_any_element()
}

fn render_split_button(palette: &BeepPalette, on_split: NewLocalTerminalCallback) -> AnyElement {
    let palette = *palette;
    const SPLIT_SVG: &[u8] =
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16">
        <rect x="2" y="2.5" width="12" height="11" rx="1.5" fill="none" stroke="black" stroke-width="1.4"/>
        <path d="M8 2.5v11" fill="none" stroke="black" stroke-width="1.4"/>
    </svg>"#;

    div()
        .id("terminal-stage-split")
        .h(px(22.0))
        .px(px(7.0))
        .rounded(px(RADIUS_XS))
        .bg(palette.bg_hover)
        .cursor_pointer()
        .hover(move |s| s.bg(palette.bg_selected))
        .flex()
        .items_center()
        .gap(px(4.5))
        .font_family(sans_font())
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(11.5))
        .text_color(palette.fg)
        .tooltip(|window, cx| Tooltip::new("Open or focus split shell").build(window, cx))
        .on_click(move |_, window, cx| on_split(window, cx))
        .child(
            svg()
                .data(SPLIT_SVG)
                .size(px(13.0))
                .text_color(palette.muted),
        )
        .child("Split")
        .into_any_element()
}

fn render_right_pane(
    terminal_pane: Option<Entity<TerminalPane>>,
    selected_summary: Option<&TerminalSummary>,
    has_any_terminals: bool,
    local_machine: &str,
    palette: &BeepPalette,
    on_open_terminal: NewLocalTerminalCallback,
) -> AnyElement {
    let palette = *palette;
    let stage = div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .bg(palette.code_background())
        .overflow_hidden()
        .flex()
        .flex_col();

    if let Some(pane) = terminal_pane {
        let shell_name = selected_summary
            .map(|t| t.title.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("shell");
        let cwd_label = selected_summary
            .and_then(|t| t.cwd.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("~");
        let is_running = selected_summary.is_none_or(|t| t.running);

        let left_meta = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(7.0))
            .child(icons::terminals(palette.muted))
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(12.5))
                    .text_color(palette.fg)
                    .child(shell_name.to_owned()),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(mono_font())
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .child(format!("{local_machine} · {cwd_label}")),
            );

        let state_chip = div()
            .flex_shrink_0()
            .px(px(6.0))
            .py(px(1.5))
            .rounded(px(3.0))
            .bg(if is_running {
                palette.ok.opacity(0.14)
            } else {
                palette.bg_hover
            })
            .font_family(mono_font())
            .text_size(px(10.5))
            .text_color(if is_running {
                palette.ok
            } else {
                palette.muted
            })
            .child(if is_running { "running" } else { "exited" });

        let controls = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(5.0))
            .child(state_chip)
            .child(render_split_button(&palette, Rc::clone(&on_open_terminal)))
            .child(terminal_action(
                TerminalAction::Clear,
                &pane,
                false,
                &palette,
            ))
            .child(terminal_action(
                TerminalAction::Restart,
                &pane,
                false,
                &palette,
            ))
            .child(terminal_action(
                TerminalAction::Close,
                &pane,
                false,
                &palette,
            ));

        let toolbar = div()
            .h(px(38.0))
            .flex_shrink_0()
            .px(px(12.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .border_b_1()
            .border_color(palette.border)
            .bg(palette.sheet)
            .child(left_meta)
            .child(controls);

        // Keep the dock's built-in toolbar outside the page viewport. The live
        // grid still measures its own space and handles input and scrolling.
        let viewport = div()
            .mx(px(3.0))
            .my(px(3.0))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .mt(px(-TERMINAL_HEADER_HEIGHT_PX))
                    .child(pane),
            );

        let footer = div()
            .h(px(28.0))
            .flex_shrink_0()
            .px(px(12.0))
            .bg(palette.sheet)
            .border_t_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .font_family(mono_font())
            .text_size(px(11.0))
            .text_color(palette.muted)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(div().size(px(7.0)).rounded_full().bg(if is_running {
                        palette.ok
                    } else {
                        palette.dim
                    }))
                    .child(format!("Attached to {local_machine}")),
            )
            .child(
                div()
                    .text_color(palette.dim)
                    .child("Ctrl+L clear · Shift+Esc focus"),
            );

        return stage
            .child(toolbar)
            .child(viewport)
            .child(footer)
            .into_any_element();
    }

    let empty_title = if has_any_terminals {
        "Pick a terminal"
    } else {
        "No terminals yet"
    };
    let empty_sub = if has_any_terminals {
        "Select a terminal in the machine list or start a fresh local shell."
    } else {
        "Open an interactive shell on this machine or run commands across your mesh."
    };

    let painting = div()
        .relative()
        .w_full()
        .max_w(px(440.0))
        .h(px(164.0))
        .rounded(px(RADIUS_MD))
        .border_1()
        .border_color(palette.border)
        .overflow_hidden()
        .bg(palette.sheet)
        .child(painted_art::render_daily_backdrop(palette.dark));

    stage
        .bg(palette.sheet)
        .items_center()
        .justify_center()
        .gap(px(12.0))
        .p(px(28.0))
        .child(painting)
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(5.0))
                .child(
                    div()
                        .font_family(sans_font())
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(14.0))
                        .text_color(palette.fg)
                        .child(empty_title),
                )
                .child(
                    div()
                        .font_family(sans_font())
                        .text_size(px(12.5))
                        .text_color(palette.muted)
                        .child(empty_sub),
                ),
        )
        .child(div().mt(px(2.0)).child(new_terminal_button(
            "terminals-empty-open-btn",
            true,
            false,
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
