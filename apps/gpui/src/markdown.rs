//! Transcript message rendering with native GPUI Markdown, native OpenUI blocks,
//! and compact collapsible tool steps.

use std::rc::Rc;
use std::sync::Arc;

use beep_app::state::ToolStep;
use beep_app::{ChatEntry, ChatEntryKind};
use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::{
    AnyElement, App, ElementId, FontStyle, FontWeight, HighlightStyle, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, Window, div, px, rems, rgb,
};

use crate::openui_view::{OpenUiActionCallback, OpenUiDoc, parse_openui_block, render_openui_doc};
use crate::theme::{BeepPalette, RADIUS_MD, RADIUS_SM, RADIUS_XS, mono_font, sans_font};

/// Original Beep `--deep` (`#0b0c0e`) fenced code block surface in dark mode (`.pj-md pre`).
const FENCED_CODE_DARK_BG_HEX: u32 = 0x0B0C0E;

/// Optional callback invoked when a Markdown hyperlink is clicked inside an assistant turn.
pub type MarkdownLinkCallback = Arc<dyn Fn(&str, &mut Window, &mut App) + Send + Sync>;

/// Contiguous segment of an assistant message: standard Markdown prose/code or a validated
/// declarative [`OpenUiDoc`] parsed from a fenced ```` ```openui ```` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssistantMarkdownSegment {
    Markdown(String),
    OpenUi(OpenUiDoc),
}

enum ActiveFence<'a> {
    Other {
        ch: char,
        len: usize,
    },
    OpenUi {
        ch: char,
        len: usize,
        raw_lines: Vec<&'a str>,
        body_lines: Vec<&'a str>,
    },
}

/// Splits assistant Markdown around top-level ```` ```openui ```` fenced blocks.
///
/// Valid `openui` blocks produce [`AssistantMarkdownSegment::OpenUi`]; malformed or unclosed
/// `openui` blocks fall back gracefully into [`AssistantMarkdownSegment::Markdown`] so
/// `TextView::markdown` renders the raw code block without losing output.
pub fn split_assistant_markdown(markdown: &str) -> Vec<AssistantMarkdownSegment> {
    if markdown.trim().is_empty() {
        return Vec::new();
    }

    let mut segments = Vec::new();
    let mut prose_lines: Vec<&str> = Vec::new();
    let mut active_fence: Option<ActiveFence<'_>> = None;

    for line in markdown.lines() {
        match active_fence.take() {
            None => {
                if let Some((ch, len, rest)) = parse_fence_line(line)
                    && !(ch == '`' && rest.contains('`'))
                {
                    let lang = rest.split_whitespace().next().unwrap_or("");
                    if lang.eq_ignore_ascii_case("openui") {
                        active_fence = Some(ActiveFence::OpenUi {
                            ch,
                            len,
                            raw_lines: vec![line],
                            body_lines: Vec::new(),
                        });
                        continue;
                    }
                    prose_lines.push(line);
                    active_fence = Some(ActiveFence::Other { ch, len });
                    continue;
                }
                prose_lines.push(line);
            }
            Some(ActiveFence::Other { ch, len }) => {
                prose_lines.push(line);
                let closes = parse_fence_line(line)
                    .is_some_and(|(c, l, rest)| c == ch && l >= len && rest.trim().is_empty());
                if !closes {
                    active_fence = Some(ActiveFence::Other { ch, len });
                }
            }
            Some(ActiveFence::OpenUi {
                ch,
                len,
                mut raw_lines,
                mut body_lines,
            }) => {
                let closes = parse_fence_line(line)
                    .is_some_and(|(c, l, rest)| c == ch && l >= len && rest.trim().is_empty());
                if closes {
                    raw_lines.push(line);
                    let inner = body_lines.join("\n");
                    match parse_openui_block(&inner) {
                        Ok(doc) => {
                            flush_prose_segment(&mut prose_lines, &mut segments);
                            segments.push(AssistantMarkdownSegment::OpenUi(doc));
                        }
                        Err(_) => {
                            prose_lines.extend(raw_lines);
                        }
                    }
                } else {
                    raw_lines.push(line);
                    body_lines.push(line);
                    active_fence = Some(ActiveFence::OpenUi {
                        ch,
                        len,
                        raw_lines,
                        body_lines,
                    });
                }
            }
        }
    }

    if let Some(ActiveFence::OpenUi { raw_lines, .. }) = active_fence {
        prose_lines.extend(raw_lines);
    }
    flush_prose_segment(&mut prose_lines, &mut segments);

    segments
}

fn parse_fence_line(line: &str) -> Option<(char, usize, &str)> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == first).count();
    if count < 3 {
        return None;
    }
    Some((first, count, &trimmed[count..]))
}

fn flush_prose_segment(prose_lines: &mut Vec<&str>, segments: &mut Vec<AssistantMarkdownSegment>) {
    if prose_lines.is_empty() {
        return;
    }
    let joined = prose_lines.join("\n");
    prose_lines.clear();
    if !joined.trim().is_empty() {
        segments.push(AssistantMarkdownSegment::Markdown(joined));
    }
}

/// Renders a single transcript entry according to its kind.
pub fn render_chat_entry(entry: &ChatEntry, palette: &BeepPalette) -> AnyElement {
    render_chat_entry_interactive(entry, palette, None, None)
}

/// Renders a transcript entry with optional interactive callbacks for native OpenUI action buttons
/// and Markdown hyperlinks.
pub fn render_chat_entry_interactive(
    entry: &ChatEntry,
    palette: &BeepPalette,
    on_openui_action: Option<OpenUiActionCallback>,
    on_link_click: Option<MarkdownLinkCallback>,
) -> AnyElement {
    match &entry.kind {
        ChatEntryKind::User => render_user_entry(entry, palette),
        ChatEntryKind::Assistant {
            agent,
            model,
            tools,
        } => render_assistant_entry(
            entry,
            agent,
            model.as_deref(),
            tools,
            palette,
            on_openui_action,
            on_link_click,
        ),
        ChatEntryKind::SystemNote => render_system_note(entry, palette),
        ChatEntryKind::Error => render_error_entry(entry, palette),
    }
}

/// Builds a `TextViewStyle` matching original Beep's `.dbody` and `.pj-md` styling:
/// `#1b1c1f` `12.5px` inline code, `#0b0c0e` + `1px solid #212226` `12.5px` fenced code blocks,
/// `15px` semibold `h1..h4` headings (`style.css:37`), and crisp `8px` (`0.5rem`) block spacing.
pub fn beep_markdown_style(palette: &BeepPalette) -> TextViewStyle {
    let fenced_bg = if palette.dark {
        Hsla::from(rgb(FENCED_CODE_DARK_BG_HEX))
    } else {
        palette.bg_elevated
    };

    let code_block = StyleRefinement::default()
        .bg(fenced_bg)
        .border_1()
        .border_color(palette.border)
        .rounded(px(RADIUS_SM))
        .px(px(10.0))
        .py(px(8.0))
        .font_family(mono_font())
        .text_size(px(12.5))
        .line_height(px(19.0));

    let mut style = TextViewStyle::default()
        .paragraph_gap(rems(0.5))
        .heading_font_size(|level, _base| match level {
            1..=4 => px(15.0),
            _ => px(14.0),
        })
        .code_block(code_block)
        .inline_code(HighlightStyle {
            background_color: Some(palette.bg_elevated),
            color: Some(palette.fg),
            font_weight: Some(FontWeight::NORMAL),
            font_style: Some(FontStyle::Normal),
            ..Default::default()
        });

    style.heading_base_font_size = px(15.0);
    style.is_dark = palette.dark;
    style.highlight_theme = if palette.dark {
        HighlightTheme::default_dark()
    } else {
        HighlightTheme::default_light()
    };
    style
}

/// Explicit inline code span typography and pill box matching `style.css:31`
/// (`font-family: var(--mono); font-size: 12.5px; background: var(--elev); border: 1px solid var(--border)`).
pub fn beep_inline_code_style(palette: &BeepPalette) -> StyleRefinement {
    StyleRefinement::default()
        .font_family(mono_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(12.5))
        .text_color(palette.fg)
        .bg(palette.bg_elevated)
        .border_1()
        .border_color(palette.border)
        .rounded(px(RADIUS_XS))
        .px(px(4.0))
}

fn render_user_entry(entry: &ChatEntry, palette: &BeepPalette) -> AnyElement {
    let bubble = div()
        .max_w(px(560.0))
        .rounded(px(RADIUS_SM))
        .bg(palette.bg_surface)
        .border_1()
        .border_color(palette.border)
        .px(px(12.0))
        .py(px(8.0))
        .font_family(sans_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(14.0))
        .line_height(px(21.0))
        .text_color(palette.fg)
        .child(SharedString::from(entry.markdown.clone()));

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
                .font_family(mono_font())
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

#[allow(clippy::too_many_arguments)]
fn render_assistant_entry(
    entry: &ChatEntry,
    agent: &str,
    model: Option<&str>,
    tools: &[ToolStep],
    palette: &BeepPalette,
    on_openui_action: Option<OpenUiActionCallback>,
    on_link_click: Option<MarkdownLinkCallback>,
) -> AnyElement {
    let mut meta_left = div().flex().items_center().gap(px(6.0)).min_w_0().child(
        div()
            .font_family(sans_font())
            .text_size(px(12.0))
            .text_color(palette.muted)
            .child(SharedString::from(agent.to_owned())),
    );

    if let Some(model_name) = model.filter(|m| !m.is_empty()) {
        meta_left = meta_left.child(
            div()
                .min_w_0()
                .truncate()
                .font_family(mono_font())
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
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child(SharedString::from(ts.clone())),
        );
    }

    // Full-width plain prose: no outer card border or fill.
    let mut root = div().w_full().flex().flex_col().gap(px(6.0)).child(header);

    if !tools.is_empty() {
        root = root.child(ToolStepsBlock {
            id: ElementId::Name(SharedString::from(format!("tools-{}", entry.id))),
            steps: tools.to_vec(),
            palette: *palette,
        });
    }

    let segments = split_assistant_markdown(&entry.markdown);
    if !segments.is_empty() {
        let openui_cb: OpenUiActionCallback = on_openui_action.unwrap_or_else(|| {
            Rc::new(|_: crate::openui_view::OpenUiAction, _: &mut Window, _: &mut App| {})
        });

        for (seg_idx, segment) in segments.into_iter().enumerate() {
            match segment {
                AssistantMarkdownSegment::Markdown(md_text) => {
                    let md_id = ElementId::Name(SharedString::from(format!(
                        "chat-md-{}-{seg_idx}",
                        entry.id
                    )));
                    let mut view = TextView::markdown(md_id, md_text)
                        .selectable(true)
                        .style(beep_markdown_style(palette))
                        .inline_code_style(beep_inline_code_style(palette))
                        .w_full()
                        .font_family(sans_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(14.0))
                        .line_height(px(23.0))
                        .text_color(palette.fg);

                    if let Some(link_cb) = on_link_click.clone() {
                        view = view.on_link_click(move |url, _event, window, cx| {
                            link_cb(url.as_ref(), window, cx);
                        });
                    }
                    root = root.child(view);
                }
                AssistantMarkdownSegment::OpenUi(doc) => {
                    root = root.child(render_openui_doc(&doc, palette, Rc::clone(&openui_cb)));
                }
            }
        }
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
                .font_family(sans_font())
                .text_size(px(12.5))
                .text_color(palette.muted)
                .child(SharedString::from(entry.markdown.clone())),
        );

    if let Some(ts) = &entry.timestamp_label {
        row = row.child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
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
                .font_family(sans_font())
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
                    .font_family(mono_font())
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
                    .font_family(sans_font())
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
                .font_family(sans_font())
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
                .font_family(mono_font())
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
    use super::{
        AssistantMarkdownSegment, beep_inline_code_style, beep_markdown_style,
        split_assistant_markdown, tool_group_summary,
    };
    use crate::theme::{BeepPalette, mono_font};
    use beep_app::state::ToolStep;
    use gpui_kit::{FontStyle, Hsla, px, rems, rgb};

    #[test]
    fn pj_md_style_matches_original_beep_code_and_heading_tokens() {
        let dark = BeepPalette::dark();
        let style = beep_markdown_style(&dark);

        assert!(style.is_dark);
        assert_eq!(style.paragraph_gap, rems(0.5));
        assert_eq!(
            style.inline_code.background_color,
            Some(Hsla::from(rgb(0x1B1C1F)))
        );
        assert_eq!(style.inline_code.font_style, Some(FontStyle::Normal));
        assert_eq!(
            style.code_block.background,
            Some(Hsla::from(rgb(0x0B0C0E)).into())
        );
        assert_eq!(
            style.code_block.border_color,
            Some(Hsla::from(rgb(0x212226)))
        );

        assert_eq!(style.code_block.text.font_family, Some(mono_font()));
        assert_eq!(style.code_block.text.font_size, Some(px(12.5).into()));

        let inline_style = beep_inline_code_style(&dark);
        assert_eq!(inline_style.text.font_family, Some(mono_font()));
        assert_eq!(inline_style.text.font_size, Some(px(12.5).into()));

        let heading_fn = style
            .heading_font_size
            .as_ref()
            .expect("dbody pins h1..h4 heading sizes");
        assert_eq!(heading_fn(1, style.heading_base_font_size), px(15.0));
        assert_eq!(heading_fn(2, style.heading_base_font_size), px(15.0));
        assert_eq!(heading_fn(3, style.heading_base_font_size), px(15.0));
        assert_eq!(heading_fn(4, style.heading_base_font_size), px(15.0));
    }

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

    #[test]
    fn splits_valid_openui_fences_and_falls_back_cleanly_on_invalid_blocks() {
        let valid = "Build report:\n```openui\nroot = Callout(\"All checks green\", \"ok\")\n```\nReady to merge.";
        let segments = split_assistant_markdown(valid);
        assert_eq!(segments.len(), 3);
        assert!(
            matches!(&segments[0], AssistantMarkdownSegment::Markdown(s) if s == "Build report:")
        );
        assert!(matches!(&segments[1], AssistantMarkdownSegment::OpenUi(_)));
        assert!(
            matches!(&segments[2], AssistantMarkdownSegment::Markdown(s) if s == "Ready to merge.")
        );

        let malformed = "Intro\n```openui\n{{{not valid openui\n```\nOutro";
        let fallback = split_assistant_markdown(malformed);
        assert_eq!(fallback.len(), 1);
        assert!(matches!(
            &fallback[0],
            AssistantMarkdownSegment::Markdown(s) if s.contains("```openui") && s.contains("Outro")
        ));

        let nested_in_four_backticks =
            "````markdown\n```openui\nroot = Callout(\"Example\", \"ok\")\n```\n````";
        let nested = split_assistant_markdown(nested_in_four_backticks);
        assert_eq!(nested.len(), 1);
        assert!(matches!(&nested[0], AssistantMarkdownSegment::Markdown(_)));
    }
}
