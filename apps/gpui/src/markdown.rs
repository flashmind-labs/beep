//! Transcript message rendering with native GPUI Markdown and compact tool steps.

use beep_app::state::ToolStep;
use beep_app::{ChatEntry, ChatEntryKind};
use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::{
    AnyElement, App, ElementId, HighlightStyle, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, StyleRefinement,
    Styled as _, Window, div, px, rems,
};

use crate::theme::{BeepPalette, FONT_MONO, FONT_SANS, RADIUS_LG, RADIUS_MD, RADIUS_SM};

/// Renders a single transcript entry according to its kind.
pub fn render_chat_entry(entry: &ChatEntry, palette: &BeepPalette) -> AnyElement {
    match &entry.kind {
        ChatEntryKind::User => render_user_entry(entry, palette),
        ChatEntryKind::Assistant {
            agent,
            model,
            tools,
        } => render_assistant_entry(entry, agent, model.as_deref(), tools, palette),
        ChatEntryKind::SystemNote => render_system_note(entry, palette),
        ChatEntryKind::Error => render_error_entry(entry, palette),
    }
}

/// Builds a `TextViewStyle` tuned to the active Calm + Diri palette.
pub fn beep_markdown_style(palette: &BeepPalette) -> TextViewStyle {
    let code_block = StyleRefinement::default()
        .bg(palette.elevated)
        .border_1()
        .border_color(palette.border)
        .rounded(px(RADIUS_MD))
        .p(px(10.0));

    let mut style = TextViewStyle::default()
        .paragraph_gap(rems(0.65))
        .code_block(code_block)
        .inline_code(HighlightStyle {
            background_color: Some(palette.active_pill),
            ..Default::default()
        });

    style.is_dark = palette.dark;
    style.highlight_theme = if palette.dark {
        HighlightTheme::default_dark()
    } else {
        HighlightTheme::default_light()
    };
    style
}

fn render_user_entry(entry: &ChatEntry, palette: &BeepPalette) -> AnyElement {
    let mut bubble = div()
        .max_w(px(560.0))
        .rounded(px(RADIUS_LG))
        .bg(palette.elevated)
        .px(px(14.0))
        .py(px(10.0))
        .font_family(FONT_SANS)
        .text_size(px(14.5))
        .line_height(px(21.5))
        .text_color(palette.fg)
        .child(SharedString::from(entry.markdown.clone()));

    if !palette.dark {
        bubble = bubble.border_1().border_color(palette.border);
    }

    let mut column = div()
        .flex()
        .flex_col()
        .items_end()
        .gap(px(4.0))
        .child(bubble);

    if let Some(ts) = &entry.timestamp_label {
        column = column.child(
            div()
                .pr(px(4.0))
                .font_family(FONT_MONO)
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child(SharedString::from(ts.clone())),
        );
    }

    div()
        .w_full()
        .flex()
        .justify_end()
        .child(column)
        .into_any_element()
}

fn render_assistant_entry(
    entry: &ChatEntry,
    agent: &str,
    model: Option<&str>,
    tools: &[ToolStep],
    palette: &BeepPalette,
) -> AnyElement {
    let mut meta_left = div().flex().items_center().gap(px(6.0)).min_w_0().child(
        div()
            .font_family(FONT_SANS)
            .text_size(px(12.0))
            .text_color(palette.muted)
            .child(SharedString::from(agent.to_owned())),
    );

    if let Some(model_name) = model.filter(|m| !m.is_empty()) {
        meta_left = meta_left.child(
            div()
                .min_w_0()
                .truncate()
                .font_family(FONT_MONO)
                .text_size(px(11.5))
                .text_color(palette.dim)
                .child(SharedString::from(model_name.to_owned())),
        );
    }

    let mut header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(meta_left);

    if let Some(ts) = &entry.timestamp_label {
        header = header.child(
            div()
                .flex_shrink_0()
                .font_family(FONT_MONO)
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child(SharedString::from(ts.clone())),
        );
    }

    // Full-width plain prose: no outer card border or fill.
    let mut root = div().w_full().flex().flex_col().gap(px(8.0)).child(header);

    if !tools.is_empty() {
        root = root.child(ToolStepsBlock {
            id: ElementId::Name(SharedString::from(format!("tools-{}", entry.id))),
            steps: tools.to_vec(),
            palette: *palette,
        });
    }

    if !entry.markdown.trim().is_empty() {
        let md_id = ElementId::Name(SharedString::from(format!("chat-md-{}", entry.id)));
        let view = TextView::markdown(md_id, entry.markdown.clone())
            .selectable(true)
            .style(beep_markdown_style(palette))
            .w_full()
            .font_family(FONT_SANS)
            .text_size(px(14.5))
            .line_height(px(22.0))
            .text_color(palette.fg);
        root = root.child(view);
    }

    root.into_any_element()
}

fn render_system_note(entry: &ChatEntry, palette: &BeepPalette) -> AnyElement {
    let mut row = div()
        .w_full()
        .py(px(4.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(FONT_SANS)
                .text_size(px(12.5))
                .text_color(palette.muted)
                .child(SharedString::from(entry.markdown.clone())),
        );

    if let Some(ts) = &entry.timestamp_label {
        row = row.child(
            div()
                .flex_shrink_0()
                .font_family(FONT_MONO)
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child(SharedString::from(ts.clone())),
        );
    }

    row.into_any_element()
}

fn render_error_entry(entry: &ChatEntry, palette: &BeepPalette) -> AnyElement {
    div()
        .w_full()
        .rounded(px(RADIUS_MD))
        .bg(palette.diff_del_bg)
        .border_1()
        .border_color(palette.err.opacity(0.35))
        .px(px(12.0))
        .py(px(8.0))
        .flex()
        .items_start()
        .gap(px(8.0))
        .child(
            div()
                .mt(px(5.0))
                .w(px(7.0))
                .h(px(7.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(palette.err),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(FONT_SANS)
                .text_size(px(13.0))
                .line_height(px(19.0))
                .text_color(palette.err)
                .child(SharedString::from(entry.markdown.clone())),
        )
        .into_any_element()
}

/// Compact collapsible group of `ToolStep` rows inside an assistant turn.
#[derive(IntoElement)]
struct ToolStepsBlock {
    id: ElementId,
    steps: Vec<ToolStep>,
    palette: BeepPalette,
}

impl RenderOnce for ToolStepsBlock {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        if self.steps.len() == 1 {
            return render_tool_step_row(&self.steps[0], &palette);
        }

        let default_open = self.steps.iter().any(|step| step.running || step.failed);
        let open_state = window.use_keyed_state(self.id.clone(), cx, |_, _| default_open);
        let is_open = *open_state.read(cx);

        let summary = tool_group_summary(&self.steps);
        let indicator = if is_open { "v" } else { ">" };
        let summary_dot_color = if self.steps.iter().any(|s| s.failed) {
            palette.err
        } else if self.steps.iter().any(|s| s.running) {
            palette.ok
        } else {
            palette.dim
        };

        let toggle_id = ElementId::Name(SharedString::from(format!("{}-toggle", self.id)));
        let toggle_state = open_state.clone();
        let header = div()
            .id(toggle_id)
            .w_full()
            .h(px(24.0))
            .px(px(8.0))
            .rounded(px(RADIUS_SM))
            .cursor_pointer()
            .hover(move |s| s.bg(palette.hover))
            .flex()
            .items_center()
            .gap(px(8.0))
            .on_click(move |_, _, cx| {
                toggle_state.update(cx, |open, cx| {
                    *open = !*open;
                    cx.notify();
                });
            })
            .child(
                div()
                    .w(px(10.0))
                    .flex_shrink_0()
                    .font_family(FONT_MONO)
                    .text_size(px(10.5))
                    .text_color(palette.dim)
                    .child(indicator),
            )
            .child(
                div()
                    .w(px(6.0))
                    .h(px(6.0))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(summary_dot_color),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(FONT_SANS)
                    .text_size(px(12.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(summary)),
            );

        let mut container = div().w_full().flex().flex_col().gap(px(2.0)).child(header);

        if is_open {
            let mut list = div()
                .w_full()
                .pl(px(14.0))
                .border_l_1()
                .border_color(palette.border)
                .flex()
                .flex_col()
                .gap(px(2.0));

            for step in &self.steps {
                list = list.child(render_tool_step_row(step, &palette));
            }
            container = container.child(list);
        }

        container.into_any_element()
    }
}

fn render_tool_step_row(step: &ToolStep, palette: &BeepPalette) -> AnyElement {
    let dot_color = if step.failed {
        palette.err
    } else if step.running {
        palette.ok
    } else {
        palette.dim
    };

    let mut row = div()
        .w_full()
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(RADIUS_SM))
        .flex()
        .items_center()
        .gap(px(8.0))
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
                .flex_shrink_0()
                .font_family(FONT_SANS)
                .text_size(px(12.0))
                .text_color(if step.failed {
                    palette.err
                } else {
                    palette.muted
                })
                .child(SharedString::from(step.label.clone())),
        );

    if let Some(detail) = step.detail.as_deref().filter(|d| !d.is_empty()) {
        row = row.child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(FONT_MONO)
                .text_size(px(11.5))
                .text_color(palette.dim)
                .child(SharedString::from(detail.to_owned())),
        );
    }

    row.into_any_element()
}

fn tool_group_summary(steps: &[ToolStep]) -> String {
    let count = steps.len();
    if let Some(active) = steps.iter().rev().find(|s| s.running) {
        return format!("{count} steps: {}", active.label);
    }
    if let Some(failed) = steps.iter().rev().find(|s| s.failed) {
        return format!("{count} steps: {} failed", failed.label);
    }
    match steps.last() {
        Some(last) => format!("{count} steps: {}", last.label),
        None => "0 steps".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::tool_group_summary;
    use beep_app::state::ToolStep;

    #[test]
    fn summarizes_tool_groups_by_running_failed_or_last() {
        let done = vec![
            ToolStep {
                id: "1".into(),
                label: "Read file".into(),
                detail: Some("src/main.rs".into()),
                running: false,
                failed: false,
            },
            ToolStep {
                id: "2".into(),
                label: "Run tests".into(),
                detail: None,
                running: false,
                failed: false,
            },
        ];
        assert_eq!(tool_group_summary(&done), "2 steps: Run tests");

        let running = vec![ToolStep {
            id: "1".into(),
            label: "Search repo".into(),
            detail: None,
            running: true,
            failed: false,
        }];
        assert_eq!(tool_group_summary(&running), "1 steps: Search repo");
    }
}
