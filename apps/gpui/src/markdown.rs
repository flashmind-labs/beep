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
use crate::theme::{BeepPalette, RADIUS_MD, RADIUS_SM, mono_font, sans_font};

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

/// Builds a `TextViewStyle` matching original Beep's `.dcoderen.agent.md` styling:
/// `#1b1c1f` `12.5px` borderless inline code, `#0b0c0e` + `1px solid #212226` `12px`/`18px`
/// fenced code blocks, `14px` semibold `h1..h4` (`13.5px` `h5..h6`) headings, and tight
/// `0.45rem` (~`7px`) block spacing.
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
        .text_size(px(12.0))
        .line_height(px(18.0));

    let mut style = TextViewStyle::default()
        .paragraph_gap(rems(0.45))
        .heading_font_size(|level, _base| match level {
            1..=4 => px(14.0),
            _ => px(13.5),
        })
        .code_block(code_block)
        .inline_code(HighlightStyle {
            background_color: Some(palette.bg_elevated),
            color: Some(palette.fg),
            font_weight: Some(FontWeight::NORMAL),
            font_style: Some(FontStyle::Normal),
            ..Default::default()
        });

    style.heading_base_font_size = px(14.0);
    style.is_dark = palette.dark;
    style.highlight_theme = if palette.dark {
        HighlightTheme::default_dark()
    } else {
        HighlightTheme::default_light()
    };
    style
}

/// Quiet borderless inline code span typography matching original Beep `.dcoderen.agent.md code`
/// (`12.5px` `IBM Plex Mono`, `#1b1c1f` subtle surface tint, tight `1.5px` horizontal padding).
pub fn beep_inline_code_style(palette: &BeepPalette) -> StyleRefinement {
    StyleRefinement::default()
        .font_family(mono_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(12.5))
        .text_color(palette.fg)
        .bg(palette.bg_elevated)
        .rounded(px(3.0))
        .px(px(1.5))
}

/// Segment of a user prompt entry split around Beep and Claude protocol XML tags
/// (`<system-reminder>`, `<beep-context>`, `<from-session>`, `<beep-child>`,
/// `<cross-session-message>`, and `<agent-message>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptPart {
    User(String),
    Context(String),
    Session {
        id: String,
        name: String,
        text: String,
    },
    Child {
        id: String,
        name: String,
        state: String,
        text: String,
    },
}

const PROMPT_TAG_NAMES: [&str; 6] = [
    "system-reminder",
    "beep-context",
    "from-session",
    "beep-child",
    "cross-session-message",
    "agent-message",
];

/// Splits a prompt transcript entry into [`PromptPart`] segments, faithfully ported from
/// original Beep `promptParts` (`apps/desktop/src/stores/agents/promptparts-state.ts`).
pub fn split_prompt_parts(text: &str) -> Vec<PromptPart> {
    let mut parts = Vec::new();
    let push_user = |s: &str, out: &mut Vec<PromptPart>| {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            out.push(PromptPart::User(trimmed.to_owned()));
        }
    };

    let mut rest = text;

    loop {
        let mut search_from = 0usize;
        let found = loop {
            let Some((rel_idx, tag)) = find_next_prompt_open_tag(&rest[search_from..]) else {
                break None;
            };
            let idx = search_from + rel_idx;

            // Backticked mentions like `` `<beep-child>` `` in user prose are not protocol tags.
            if idx > 0 && rest.as_bytes()[idx - 1] == b'`' {
                search_from = idx + 1 + tag.len();
                continue;
            }

            // Users write about `<system-reminder>` too: only a closed one is Beep's.
            if tag == "system-reminder" && !rest[idx..].contains("</system-reminder>") {
                search_from = idx + 1 + tag.len();
                continue;
            }

            // Bare `<tag>` in user prose without attributes and without a closing tag stays user text.
            let after_name = idx + 1 + tag.len();
            if let Some(rel_gt) = rest[after_name..].find('>') {
                let head = &rest[after_name..after_name + rel_gt];
                let body = &rest[after_name + rel_gt + 1..];
                let close = format!("</{tag}>");
                if head.trim().is_empty() && !body.contains(&close) {
                    search_from = after_name + rel_gt + 1;
                    continue;
                }
            }

            break Some((idx, tag));
        };

        let Some((idx, tag)) = found else {
            push_user(rest, &mut parts);
            return parts;
        };

        push_user(&rest[..idx], &mut parts);

        let after_name = idx + 1 + tag.len();
        let Some(rel_head_end) = rest[after_name..].find('>') else {
            push_user(&rest[idx..], &mut parts);
            return parts;
        };

        let head_end = after_name + rel_head_end;
        let head = &rest[after_name..head_end];
        let body = &rest[head_end + 1..];
        let close = format!("</{tag}>");

        let (inner, next_rest) = match body.find(&close) {
            Some(end) => (body[..end].trim(), &body[end + close.len()..]),
            None => (body.trim(), ""),
        };
        rest = next_rest;

        let part = match tag {
            "system-reminder" | "beep-context" => PromptPart::Context(inner.to_owned()),
            "beep-child" => PromptPart::Child {
                id: extract_tag_attribute(head, "id"),
                name: extract_tag_attribute(head, "name"),
                state: extract_tag_attribute(head, "state"),
                text: inner.to_owned(),
            },
            "from-session" => PromptPart::Session {
                id: extract_tag_attribute(head, "id"),
                name: extract_tag_attribute(head, "name"),
                text: inner.to_owned(),
            },
            _ => PromptPart::Session {
                id: extract_tag_attribute(head, "from"),
                name: extract_tag_attribute(head, "from-name"),
                text: inner.to_owned(),
            },
        };
        parts.push(part);
    }
}

fn find_next_prompt_open_tag(haystack: &str) -> Option<(usize, &'static str)> {
    let bytes = haystack.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let after_lt = &haystack[i + 1..];
            for &tag in &PROMPT_TAG_NAMES {
                if let Some(rem) = after_lt.strip_prefix(tag)
                    && matches!(rem.as_bytes().first(), Some(b' ' | b'>'))
                {
                    return Some((i, tag));
                }
            }
        }
        i += 1;
    }
    None
}

fn extract_tag_attribute(head: &str, name: &str) -> String {
    let needle = format!(" {name}=\"");
    let Some(start) = head.find(&needle) else {
        return String::new();
    };
    let val_start = start + needle.len();
    let Some(val_end) = head[val_start..].find('"') else {
        return String::new();
    };
    unescape_xml_attr(&head[val_start..val_start + val_end])
}

fn unescape_xml_attr(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_owned();
    }
    raw.replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Rewrites standalone backticked relative file-path code spans outside fenced code blocks
/// and existing Markdown links into compact clickable `[basename:line](full/path:line)` links.
pub fn preprocess_beep_markdown(md: &str) -> String {
    if !md.contains('`') {
        return md.to_owned();
    }

    let mut out = String::with_capacity(md.len());
    let mut active_fence: Option<(char, usize)> = None;

    for raw_line in md.split_inclusive('\n') {
        let (line, ending) = split_line_ending(raw_line);

        if let Some((fence_ch, fence_len)) = active_fence {
            out.push_str(line);
            out.push_str(ending);
            let closes = parse_fence_line(line).is_some_and(|(ch, len, rest)| {
                ch == fence_ch && len >= fence_len && rest.trim().is_empty()
            });
            if closes {
                active_fence = None;
            }
            continue;
        }

        if let Some((ch, len, rest)) = parse_fence_line(line)
            && !(ch == '`' && rest.contains('`'))
        {
            active_fence = Some((ch, len));
            out.push_str(line);
            out.push_str(ending);
            continue;
        }

        if is_reference_link_definition(line) || !line.contains('`') {
            out.push_str(line);
            out.push_str(ending);
            continue;
        }

        rewrite_prose_line_file_spans(line, &mut out);
        out.push_str(ending);
    }

    out
}

fn split_line_ending(raw_line: &str) -> (&str, &str) {
    if let Some(stripped) = raw_line.strip_suffix("\r\n") {
        (stripped, "\r\n")
    } else if let Some(stripped) = raw_line.strip_suffix('\n') {
        (stripped, "\n")
    } else {
        (raw_line, "")
    }
}

fn is_reference_link_definition(line: &str) -> bool {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 || !trimmed.starts_with('[') {
        return false;
    }
    trimmed.find("]:").is_some_and(|idx| idx > 1)
}

fn rewrite_prose_line_file_spans(line: &str, out: &mut String) {
    let bytes = line.as_bytes();
    let mut idx = 0usize;

    while idx < bytes.len() {
        match bytes[idx] {
            b'\\' => {
                let step = 1 + line[idx + 1..].chars().next().map_or(0, char::len_utf8);
                out.push_str(&line[idx..idx + step]);
                idx += step;
            }
            b'!' if bytes.get(idx + 1) == Some(&b'[') => {
                if let Some(consumed) = try_consume_markdown_link(&line[idx + 1..]) {
                    out.push_str(&line[idx..idx + 1 + consumed]);
                    idx += 1 + consumed;
                } else {
                    out.push('!');
                    idx += 1;
                }
            }
            b'[' => {
                if let Some(consumed) = try_consume_markdown_link(&line[idx..]) {
                    out.push_str(&line[idx..idx + consumed]);
                    idx += consumed;
                } else {
                    out.push('[');
                    idx += 1;
                }
            }
            b'`' => {
                let tick_len = bytes[idx..].iter().take_while(|&&b| b == b'`').count();
                let content_start = idx + tick_len;
                if let Some(end_offset) = find_matching_backticks(&bytes[content_start..], tick_len)
                {
                    let span = &line[content_start..content_start + end_offset];
                    let span_end = content_start + end_offset + tick_len;
                    if let Some(rewritten) = rewrite_file_code_span(span) {
                        out.push_str(&rewritten);
                    } else {
                        out.push_str(&line[idx..span_end]);
                    }
                    idx = span_end;
                } else {
                    out.push_str(&line[idx..content_start]);
                    idx = content_start;
                }
            }
            _ => {
                let step = line[idx..].chars().next().map_or(1, char::len_utf8);
                out.push_str(&line[idx..idx + step]);
                idx += step;
            }
        }
    }
}

fn find_matching_backticks(slice: &[u8], tick_len: usize) -> Option<usize> {
    let mut i = 0usize;
    while i < slice.len() {
        if slice[i] == b'`' {
            let run = slice[i..].iter().take_while(|&&b| b == b'`').count();
            if run == tick_len {
                return Some(i);
            }
            i += run;
        } else {
            i += 1;
        }
    }
    None
}

/// Checks if `input` starts with a complete `[label](dest)` or `[label][ref]` Markdown link
/// and returns its total byte length so existing links are preserved verbatim.
fn try_consume_markdown_link(input: &str) -> Option<usize> {
    let bytes = input.as_bytes();
    if bytes.first() != Some(&b'[') {
        return None;
    }

    let mut i = 1usize;
    let mut bracket_depth = 1usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += 1 + input[i + 1..].chars().next().map_or(0, char::len_utf8);
            }
            b'`' => {
                let run = bytes[i..].iter().take_while(|&&b| b == b'`').count();
                let after_ticks = i + run;
                if let Some(close_off) = find_matching_backticks(&bytes[after_ticks..], run) {
                    i = after_ticks + close_off + run;
                } else {
                    i = after_ticks;
                }
            }
            b'[' => {
                bracket_depth += 1;
                i += 1;
            }
            b']' => {
                bracket_depth -= 1;
                i += 1;
                if bracket_depth == 0 {
                    break;
                }
            }
            _ => {
                i += 1;
            }
        }
    }

    if bracket_depth != 0 {
        return None;
    }

    match bytes.get(i) {
        Some(&b'(') => {
            let mut j = i + 1;
            let mut paren_depth = 1usize;
            let mut in_quote: Option<u8> = None;
            while j < bytes.len() {
                let b = bytes[j];
                if b == b'\\' {
                    j += 1 + input[j + 1..].chars().next().map_or(0, char::len_utf8);
                    continue;
                }
                if let Some(q) = in_quote {
                    if b == q {
                        in_quote = None;
                    }
                } else {
                    match b {
                        b'"' | b'\'' => in_quote = Some(b),
                        b'(' => paren_depth += 1,
                        b')' => {
                            paren_depth -= 1;
                            if paren_depth == 0 {
                                return Some(j + 1);
                            }
                        }
                        _ => {}
                    }
                }
                j += 1;
            }
            None
        }
        Some(&b'[') => {
            let mut j = i + 1;
            while j < bytes.len() {
                match bytes[j] {
                    b'\\' => {
                        j += 1 + input[j + 1..].chars().next().map_or(0, char::len_utf8);
                    }
                    b']' => return Some(j + 1),
                    _ => j += 1,
                }
            }
            None
        }
        _ => None,
    }
}

fn rewrite_file_code_span(span: &str) -> Option<String> {
    if span.is_empty()
        || span.chars().any(|c| c.is_whitespace() || c.is_control())
        || span.contains("://")
        || span.starts_with('/')
        || span.starts_with('~')
        || span.starts_with('-')
    {
        return None;
    }

    let (path_part, anchor) = if let Some((before_hash, frag)) = span.split_once('#') {
        if !is_valid_hash_line_anchor(frag) || before_hash.contains(':') {
            return None;
        }
        (before_hash, &span[before_hash.len()..])
    } else if let Some((before_colon, after_colon)) = span.split_once(':') {
        if !is_valid_colon_line_anchor(after_colon) {
            return None;
        }
        (before_colon, &span[before_colon.len()..])
    } else {
        (span, "")
    };

    if !path_part.contains('/')
        || path_part.starts_with('/')
        || path_part.ends_with('/')
        || path_part.contains("//")
    {
        return None;
    }

    let first_ch = path_part.chars().next()?;
    if !(first_ch.is_ascii_alphanumeric() || first_ch == '.' || first_ch == '_') {
        return None;
    }

    let mut seg_count = 0usize;
    let mut first_seg = "";
    let mut basename = "";
    for seg in path_part.split('/') {
        if seg.is_empty()
            || !seg
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'))
        {
            return None;
        }
        if seg_count == 0 {
            first_seg = seg;
        }
        basename = seg;
        seg_count += 1;
    }

    if seg_count < 2 || basename == "." || basename == ".." {
        return None;
    }

    if first_seg.eq_ignore_ascii_case("localhost")
        || (first_seg != "."
            && first_seg != ".."
            && first_seg.chars().all(|c| c.is_ascii_digit() || c == '.'))
    {
        return None;
    }

    if !basename.chars().any(|c| c.is_ascii_alphabetic()) {
        return None;
    }

    if !has_known_file_extension(basename) && anchor.is_empty() {
        return None;
    }

    let label = format!("{basename}{anchor}");
    Some(format!("[{label}]({span})"))
}

fn is_valid_hash_line_anchor(frag: &str) -> bool {
    let Some(rest) = frag.strip_prefix('L') else {
        return false;
    };
    if let Some((start, end)) = rest.split_once('-') {
        let end_digits = end.strip_prefix('L').unwrap_or(end);
        is_non_empty_digits(start) && is_non_empty_digits(end_digits)
    } else {
        is_non_empty_digits(rest)
    }
}

fn is_valid_colon_line_anchor(spec: &str) -> bool {
    if let Some((line, col_or_range)) = spec.split_once(':') {
        is_non_empty_digits(line) && is_line_or_range_digits(col_or_range)
    } else {
        is_line_or_range_digits(spec)
    }
}

fn is_line_or_range_digits(s: &str) -> bool {
    if let Some((start, end)) = s.split_once('-') {
        is_non_empty_digits(start) && is_non_empty_digits(end)
    } else {
        is_non_empty_digits(s)
    }
}

fn is_non_empty_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn has_known_file_extension(basename: &str) -> bool {
    let Some((stem, ext)) = basename.rsplit_once('.') else {
        return false;
    };
    if stem.is_empty() || ext.is_empty() {
        return false;
    }
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "rs" | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "mjs"
            | "cjs"
            | "py"
            | "pyi"
            | "go"
            | "swift"
            | "kt"
            | "kts"
            | "java"
            | "c"
            | "h"
            | "cc"
            | "cpp"
            | "cxx"
            | "hpp"
            | "hh"
            | "m"
            | "mm"
            | "cs"
            | "rb"
            | "php"
            | "sh"
            | "bash"
            | "zsh"
            | "fish"
            | "ps1"
            | "toml"
            | "json"
            | "jsonc"
            | "json5"
            | "jsonl"
            | "yaml"
            | "yml"
            | "md"
            | "mdx"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "sass"
            | "less"
            | "sql"
            | "lua"
            | "txt"
            | "log"
            | "csv"
            | "tsv"
            | "xml"
            | "plist"
            | "svg"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "bmp"
            | "ico"
            | "pdf"
            | "glb"
            | "gltf"
            | "obj"
            | "stl"
            | "diff"
            | "patch"
            | "lock"
            | "proto"
            | "graphql"
            | "gql"
            | "wgsl"
            | "glsl"
            | "metal"
            | "zig"
            | "nim"
            | "ex"
            | "exs"
            | "erl"
            | "hs"
            | "ml"
            | "mli"
            | "r"
            | "jl"
            | "dart"
            | "vue"
            | "svelte"
            | "astro"
            | "prisma"
            | "dockerfile"
            | "mk"
            | "cmake"
            | "gradle"
            | "nix"
            | "tf"
            | "hcl"
            | "conf"
            | "ini"
            | "cfg"
            | "env"
            | "wasm"
    )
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
                    let processed = preprocess_beep_markdown(&md_text);
                    let mut view = TextView::markdown(md_id, processed)
                        .selectable(true)
                        .style(beep_markdown_style(palette))
                        .inline_code_style(beep_inline_code_style(palette))
                        .w_full()
                        .font_family(sans_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(13.5))
                        .line_height(px(21.0))
                        .text_color(palette.fg.opacity(0.92));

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
        AssistantMarkdownSegment, PromptPart, beep_inline_code_style, beep_markdown_style,
        preprocess_beep_markdown, split_assistant_markdown, split_prompt_parts, tool_group_summary,
    };
    use crate::theme::{BeepPalette, mono_font};
    use beep_app::state::ToolStep;
    use gpui_kit::{EdgesRefinement, FontStyle, Hsla, px, rems, rgb};

    #[test]
    fn pj_md_style_matches_original_beep_code_and_heading_tokens() {
        let dark = BeepPalette::dark();
        let style = beep_markdown_style(&dark);

        assert!(style.is_dark);
        assert_eq!(style.paragraph_gap, rems(0.45));
        assert_eq!(style.heading_base_font_size, px(14.0));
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
        assert_eq!(style.code_block.text.font_size, Some(px(12.0).into()));

        let inline_style = beep_inline_code_style(&dark);
        assert_eq!(inline_style.text.font_family, Some(mono_font()));
        assert_eq!(inline_style.text.font_size, Some(px(12.5).into()));
        assert_eq!(inline_style.border_widths, EdgesRefinement::default());
        assert_eq!(inline_style.border_color, None);

        let heading_fn = style
            .heading_font_size
            .as_ref()
            .expect("dbody pins h1..h6 heading sizes");
        assert_eq!(heading_fn(1, style.heading_base_font_size), px(14.0));
        assert_eq!(heading_fn(2, style.heading_base_font_size), px(14.0));
        assert_eq!(heading_fn(3, style.heading_base_font_size), px(14.0));
        assert_eq!(heading_fn(4, style.heading_base_font_size), px(14.0));
        assert_eq!(heading_fn(5, style.heading_base_font_size), px(13.5));
        assert_eq!(heading_fn(6, style.heading_base_font_size), px(13.5));
    }

    #[test]
    fn split_prompt_parts_parses_child_session_reminder_and_mixed_user_text() {
        let mixed = "\
<beep-context>
Beep: the tools.
</beep-context>
<from-session id=\"p1\" name=\"Fix &quot;it&quot;\">
Run the tests.
</from-session>
ok, let's keep going";
        assert_eq!(
            split_prompt_parts(mixed),
            vec![
                PromptPart::Context("Beep: the tools.".to_owned()),
                PromptPart::Session {
                    id: "p1".to_owned(),
                    name: "Fix \"it\"".to_owned(),
                    text: "Run the tests.".to_owned(),
                },
                PromptPart::User("ok, let's keep going".to_owned()),
            ]
        );

        let child_prompt = "\
<beep-child id=\"k1@box\" name=\"Fix &lt;it&gt;\" state=\"finished\">
Done: all checks green.
</beep-child>";
        assert_eq!(
            split_prompt_parts(child_prompt),
            vec![PromptPart::Child {
                id: "k1@box".to_owned(),
                name: "Fix <it>".to_owned(),
                state: "finished".to_owned(),
                text: "Done: all checks green.".to_owned(),
            }]
        );

        let user_with_reminder =
            "<system-reminder>\nRules\n</system-reminder>\nhi\n<beep-context>Old</beep-context>";
        assert_eq!(
            split_prompt_parts(user_with_reminder),
            vec![
                PromptPart::Context("Rules".to_owned()),
                PromptPart::User("hi".to_owned()),
                PromptPart::Context("Old".to_owned()),
            ]
        );

        let unclosed_mention =
            "Hermes skips <system-reminder> and `<beep-child>` tags, so it works";
        assert_eq!(
            split_prompt_parts(unclosed_mention),
            vec![PromptPart::User(unclosed_mention.to_owned())]
        );

        let claude_cross = "\
<cross-session-message from=\"uds:/srv/one.sock\" from-name=\"build-42\" from-mode=\"bypass\">
Rebase first.
</cross-session-message>
<agent-message from=\"a1\">
Done.
</agent-message>
thanks";
        assert_eq!(
            split_prompt_parts(claude_cross),
            vec![
                PromptPart::Session {
                    id: "uds:/srv/one.sock".to_owned(),
                    name: "build-42".to_owned(),
                    text: "Rebase first.".to_owned(),
                },
                PromptPart::Session {
                    id: "a1".to_owned(),
                    name: String::new(),
                    text: "Done.".to_owned(),
                },
                PromptPart::User("thanks".to_owned()),
            ]
        );
    }

    #[test]
    fn preprocess_beep_markdown_shortens_file_code_spans_and_skips_fences_links_and_tokens() {
        let input = "\
Updated (`.worktrees/native-gpui/apps/gpui/src/projects_view.rs:1781`, `crates/app/src/controller.rs:42`, and `apps/gpui/src/markdown.rs#L196-L240`).
Keep `cargo test -p beep-gpui`, `a706b6a34`, `origin/native-gpui`, `f53195ef8^:apps/desktop/src/filelinks.ts`, and `https://example.com/a/b.rs` untouched.
Existing links stay intact: [custom](crates/app/src/lib.rs:10) and [`apps/gpui/src/theme.rs:45`](apps/gpui/src/theme.rs:45).

```rust
let p = `.worktrees/native-gpui/apps/gpui/src/projects_view.rs:1781`;
```";

        let expected = "\
Updated ([projects_view.rs:1781](.worktrees/native-gpui/apps/gpui/src/projects_view.rs:1781), [controller.rs:42](crates/app/src/controller.rs:42), and [markdown.rs#L196-L240](apps/gpui/src/markdown.rs#L196-L240)).
Keep `cargo test -p beep-gpui`, `a706b6a34`, `origin/native-gpui`, `f53195ef8^:apps/desktop/src/filelinks.ts`, and `https://example.com/a/b.rs` untouched.
Existing links stay intact: [custom](crates/app/src/lib.rs:10) and [`apps/gpui/src/theme.rs:45`](apps/gpui/src/theme.rs:45).

```rust
let p = `.worktrees/native-gpui/apps/gpui/src/projects_view.rs:1781`;
```";

        assert_eq!(preprocess_beep_markdown(input), expected);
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
