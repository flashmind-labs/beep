//! Center session conversation column: 44px Beep session header, bounded scrollable
//! transcript with full-width user prompt cards, collapsible thought/tool summaries,
//! single-line todo dock, and bottom composer anchor.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use beep_app::state::{TodoItem, TodoStatus, ToolStep};
use beep_app::{
    ChatEntry, ChatEntryKind, RowStatus, SessionDetail, TranscriptLoad, UsagePill, UsageSnapshot,
    UsageTone,
};
use gpui_kit::base::TextViewStyle;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, WindowControlArea, div, px, rgb,
};

use crate::approval_card::{ApprovalAnswerCallback, ApprovalCardData, render_approval_card};
use crate::icons;
use crate::markdown::{
    AssistantMarkdownSegment, MarkdownLinkCallback, PromptPart, beep_markdown_style,
    cached_assistant_segments, cached_preprocessed_markdown, cached_prompt_parts,
    transcript_markdown,
};
use crate::openui_view::{OpenUiActionCallback, render_openui_doc};
use crate::theme::{BeepPalette, RADIUS_MD, RADIUS_SM, RADIUS_XS, mono_font, sans_font};

/// Fixed height of the Beep session header (`44px`).
pub const CHAT_HEADER_HEIGHT_PX: f32 = 44.0;

/// Fixed height of the unified full-width Beep session top bar (`42px`).
pub const SESSION_TOP_BAR_HEIGHT_PX: f32 = 42.0;

/// Maximum reading column width for prose legibility (`900px`).
pub const CHAT_COLUMN_MAX_WIDTH_PX: f32 = 900.0;

/// Default tail window rendered for very large transcripts before expanding history.
pub const MAX_INITIAL_VISIBLE_ENTRIES: usize = 36;

/// Width of the subtle context meter bar in the session header (`46px`).
const CONTEXT_METER_WIDTH_PX: f32 = 46.0;

/// Height of the subtle context meter bar in the session header (`3px`).
const CONTEXT_METER_HEIGHT_PX: f32 = 3.0;

/// Maximum cached sessions retained in the thread-local context meter MRU cache.
const CONTEXT_METER_CACHE_CAPACITY: usize = 32;

/// Maximum prepared transcript entries retained per thread-local render cache.
const PREPARED_ENTRY_CACHE_CAPACITY: usize = 128;

/// Callback invoked by chat pane header, banner, and dock buttons.
pub type ChatAction = Rc<dyn Fn(&mut Window, &mut App)>;

/// Callbacks invoked by interactive controls inside the chat pane.
pub struct ChatPaneHandlers {
    pub on_reopen_dock: ChatAction,
    pub on_toggle_diff: ChatAction,
    pub on_toggle_files: ChatAction,
    pub on_toggle_devices: ChatAction,
    pub on_toggle_terminal: ChatAction,
    pub on_toggle_preview: ChatAction,
    pub on_toggle_todos: ChatAction,
    pub on_show_all_entries: ChatAction,
    pub on_dismiss_error: ChatAction,
    pub on_answer_question: Option<ApprovalAnswerCallback>,
    pub on_openui_action: Option<OpenUiActionCallback>,
    pub on_link_click: Option<MarkdownLinkCallback>,
}

/// Imperative fold override broadcast to session tool/thought blocks (`⌘U`, `⌘Y`, `⇧⌘Y`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolFoldOverride {
    ExpandAll,
    CollapseAll,
    ToggleLast,
}

/// Applies an optional `(generation, ToolFoldOverride)` to a tool/thought block's
/// `(is_open, last_applied_generation)` state, returning the updated pair.
pub fn resolve_tool_fold_override(
    current_open: bool,
    last_applied_gen: u64,
    override_req: Option<(u64, ToolFoldOverride)>,
    is_last_block: bool,
) -> (bool, u64) {
    let Some((generation, mode)) = override_req else {
        return (current_open, last_applied_gen);
    };
    if generation == 0 || generation == last_applied_gen {
        return (current_open, last_applied_gen);
    }
    let next_open = match mode {
        ToolFoldOverride::ExpandAll => true,
        ToolFoldOverride::CollapseAll => false,
        ToolFoldOverride::ToggleLast => {
            if is_last_block {
                !current_open
            } else {
                current_open
            }
        }
    };
    (next_open, generation)
}

/// Returns `true` when a transcript entry matches a non-empty case-insensitive find query
/// across its markdown body or tool step labels/details.
pub fn chat_entry_matches_query(entry: &ChatEntry, query: &str) -> bool {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return false;
    }
    let needle_lower = trimmed.to_lowercase();
    entry_matches_lower_query(entry, &needle_lower)
}

fn entry_matches_lower_query(entry: &ChatEntry, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return false;
    }
    if entry.markdown.to_lowercase().contains(needle_lower) {
        return true;
    }
    if let ChatEntryKind::Assistant { tools, .. } = &entry.kind {
        return tools.iter().any(|step| {
            step.label.to_lowercase().contains(needle_lower)
                || step
                    .detail
                    .as_deref()
                    .is_some_and(|d| d.to_lowercase().contains(needle_lower))
        });
    }
    false
}

/// Props for the unified full-width `42px` Beep session top bar spanning Chat + Right Dock.
pub struct SessionTopBarProps<'a> {
    pub detail: Option<&'a SessionDetail>,
    pub draft_project_name: Option<&'a str>,
    pub draft_machine_name: Option<&'a str>,
    pub draft_agent: Option<&'a str>,
    pub new_session_mode: bool,
    pub dock_open: bool,
    pub usage: Option<&'a UsageSnapshot>,
    pub bell_count: usize,
    pub palette: &'a BeepPalette,
    pub on_reopen_dock: ChatAction,
    pub on_toggle_diff: ChatAction,
    pub on_open_notifications: ChatAction,
}

/// Snapshot props needed to render the main chat pane.
pub struct ChatPaneProps<'a> {
    pub detail: Option<&'a SessionDetail>,
    pub draft_project_name: Option<&'a str>,
    pub draft_machine_name: Option<&'a str>,
    pub draft_agent: Option<&'a str>,
    pub new_session_mode: bool,
    pub dock_open: bool,
    pub diff_open: bool,
    pub files_open: bool,
    pub devices_open: bool,
    pub terminal_open: bool,
    pub preview_open: bool,
    pub todos_expanded: bool,
    pub show_all_entries: bool,
    pub show_header: bool,
    pub find_bar: Option<AnyElement>,
    pub find_query: Option<&'a str>,
    pub tool_fold_override: Option<(u64, ToolFoldOverride)>,
    pub last_error: Option<&'a str>,
    pub scroll_handle: &'a ScrollHandle,
    pub composer_element: AnyElement,
    pub palette: &'a BeepPalette,
    pub handlers: ChatPaneHandlers,
}

/// Summary shown inside the single-line collapsible todo dock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoDockSummary {
    pub completed: usize,
    pub total: usize,
    pub active_text: String,
}

/// Computes the todo dock summary, returning `None` when the dock should auto-hide
/// (empty list, or every item completed while the session is idle).
pub fn todo_dock_summary(todos: &[TodoItem], status: RowStatus) -> Option<TodoDockSummary> {
    if todos.is_empty() {
        return None;
    }

    let total = todos.len();
    let completed = todos
        .iter()
        .filter(|item| item.status == TodoStatus::Completed)
        .count();

    let session_active = matches!(status, RowStatus::Working | RowStatus::NeedsYou);
    if completed == total && !session_active {
        return None;
    }

    let active_text = todos
        .iter()
        .find(|item| item.status == TodoStatus::InProgress)
        .or_else(|| todos.iter().find(|item| item.status == TodoStatus::Pending))
        .map(|item| item.text.clone())
        .unwrap_or_else(|| "All items completed".to_owned());

    Some(TodoDockSummary {
        completed,
        total,
        active_text,
    })
}

/// Maximum character budget for human-readable secondary tool step details.
const MAX_CLEAN_TOOL_DETAIL_CHARS: usize = 48;

/// Formats the muted second line of the session header:
/// `"{project} · {branch} @ {machine}"` (omitting absent segments cleanly).
pub fn format_session_location(
    project: Option<&str>,
    branch: Option<&str>,
    machine: Option<&str>,
) -> String {
    let proj = project.map(str::trim).filter(|s| !s.is_empty());
    let br = branch.map(str::trim).filter(|s| !s.is_empty());
    let mach = machine
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("local");

    match (proj, br) {
        (Some(p), Some(b)) => format!("{p} · {b} @ {mach}"),
        (Some(p), None) => format!("{p} @ {mach}"),
        (None, Some(b)) => format!("{b} @ {mach}"),
        (None, None) => format!("@ {mach}"),
    }
}

/// Infers a worktree branch name when a session's `cwd` sits under `.worktrees/<branch>`.
pub fn infer_worktree_branch(cwd: Option<&Path>) -> Option<String> {
    let path = cwd?;
    let raw = path.to_string_lossy();
    let normalized: Cow<'_, str> = if raw.contains('\\') {
        Cow::Owned(raw.replace('\\', "/"))
    } else {
        raw
    };
    for marker in ["/.worktrees/", "/.claude/worktrees/"] {
        if let Some((_, after)) = normalized.split_once(marker) {
            let segment = after.split('/').next().unwrap_or("").trim();
            if !segment.is_empty() {
                return Some(segment.to_owned());
            }
        }
    }
    None
}

/// Keep the running command on its own row, outside the count of finished calls.
pub fn format_thought_tool_summary(steps: &[ToolStep]) -> String {
    let count = steps.iter().filter(|step| !step.running).count();
    if count == 0 {
        return "Thought".to_owned();
    }
    let noun = if count == 1 { "command" } else { "commands" };
    format!("Thought · Ran {count} {noun}")
}

/// Cleans a tool step label, collapsing multi-line whitespace, stripping raw JSON blobs,
/// and shortening long `.worktrees/<branch>/...` or deep host prefixes to crisp relative paths.
pub fn clean_tool_label(label: &str) -> String {
    let first_line = label
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if first_line.is_empty() {
        return "Tool".to_owned();
    }
    if is_json_like_blob(first_line) {
        return extract_human_value_from_json(first_line, None)
            .unwrap_or_else(|| "Tool".to_owned());
    }
    clean_tool_text(first_line)
}

/// Formats an optional tool step detail string into a single crisp human value (up to 48 chars),
/// stripping raw `{...}` / `[...]` JSON argument blobs and omitting details redundant with `label`.
pub fn format_clean_tool_detail(label: &str, detail: Option<&str>) -> Option<String> {
    let raw = detail?.trim();
    if raw.is_empty() {
        return None;
    }

    let cleaned_label = clean_tool_label(label);

    if is_json_like_blob(raw) {
        return extract_human_value_from_json(raw, Some(&cleaned_label));
    }

    let first_line = raw.lines().map(str::trim).find(|line| !line.is_empty())?;
    if is_json_like_blob(first_line) {
        return extract_human_value_from_json(first_line, Some(&cleaned_label));
    }

    let cleaned = clean_tool_text(first_line);
    if cleaned.is_empty() || is_redundant_with_label(&cleaned_label, &cleaned) {
        return None;
    }
    sanitize_final_tool_detail(&cleaned)
}

fn is_json_like_blob(text: &str) -> bool {
    let trimmed = text.trim_start();
    trimmed.starts_with('{')
        || trimmed.starts_with('[')
        || trimmed.contains("\"Path\":")
        || trimmed.contains("\"path\":")
        || trimmed.contains("\"file_path\":")
        || trimmed.contains("\"filePath\":")
        || trimmed.contains("\"CommandLine\":")
        || trimmed.contains("\"command\":")
        || trimmed.contains("\"Edits\":")
        || trimmed.contains("\"Replacement\":")
        || trimmed.contains("\"Target\":")
        || trimmed.contains("\"EndLine\":")
        || trimmed.contains("\"StartLine\":")
        || trimmed.contains("\":\"")
        || trimmed.contains("\": ")
}

fn extract_human_value_from_json(raw: &str, cleaned_label: Option<&str>) -> Option<String> {
    const COMMAND_KEYS: [&str; 6] = [
        "CommandLine",
        "command",
        "cmd",
        "toolSummary",
        "description",
        "ScriptPath",
    ];
    const PATH_KEYS: [&str; 8] = [
        "Path",
        "path",
        "file_path",
        "filePath",
        "notebook_path",
        "Directory",
        "cwd",
        "Cwd",
    ];
    const QUERY_KEYS: [&str; 9] = [
        "query",
        "Query",
        "pattern",
        "Pattern",
        "url",
        "Url",
        "Uri",
        "Role",
        "Description",
    ];

    let parsed = serde_json::from_str::<serde_json::Value>(raw).ok();
    let lookup_str = |keys: &[&str]| -> Option<String> {
        if let Some(serde_json::Value::Object(map)) = &parsed {
            for key in keys {
                if let Some(val) = map.get(*key).and_then(|v| v.as_str()) {
                    let trimmed = val.trim();
                    if !trimmed.is_empty() {
                        return Some(trimmed.to_owned());
                    }
                }
            }
        }
        for key in keys {
            if let Some(val) = extract_json_string_field_lenient(raw, key) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_owned());
                }
            }
        }
        None
    };

    let lookup_u64 = |keys: &[&str]| -> Option<u64> {
        if let Some(serde_json::Value::Object(map)) = &parsed {
            for key in keys {
                if let Some(num) = map.get(*key).and_then(|v| v.as_u64()) {
                    return Some(num);
                }
            }
        }
        for key in keys {
            if let Some(num) = extract_json_u64_field_lenient(raw, key) {
                return Some(num);
            }
        }
        None
    };

    if let Some(cmd) = lookup_str(&COMMAND_KEYS) {
        let cleaned = clean_tool_text(&cmd);
        if cleaned.is_empty() {
            return None;
        }
        if let Some(lbl) = cleaned_label
            && is_redundant_with_label(lbl, &cleaned)
        {
            return None;
        }
        return sanitize_final_tool_detail(&cleaned);
    }

    if let Some(path_val) = lookup_str(&PATH_KEYS) {
        let shortened = shorten_tool_path_str(&path_val);
        let basename = path_basename(&shortened);
        let start_line = lookup_u64(&["StartLine", "start_line", "offset"]);
        let end_line = lookup_u64(&["EndLine", "end_line"]);

        if let Some(lbl) = cleaned_label
            && !basename.is_empty()
            && contains_ascii_case_insensitive(lbl, basename)
        {
            return None;
        }

        let target = if shortened.chars().count() <= 36 {
            shortened
        } else {
            basename.to_owned()
        };
        if target.is_empty() {
            return None;
        }

        let formatted = match (start_line, end_line) {
            (Some(s), Some(e)) if !target.contains(':') => format!("{target}:{s}-{e}"),
            (None, Some(e)) if !target.contains(':') => format!("{target}:1-{e}"),
            (Some(s), None) if !target.contains(':') => format!("{target}:{s}"),
            _ => target,
        };
        return sanitize_final_tool_detail(&formatted);
    }

    if let Some(query_val) = lookup_str(&QUERY_KEYS) {
        let cleaned = clean_tool_text(&query_val);
        if cleaned.is_empty() {
            return None;
        }
        if let Some(lbl) = cleaned_label
            && is_redundant_with_label(lbl, &cleaned)
        {
            return None;
        }
        return sanitize_final_tool_detail(&cleaned);
    }

    None
}

fn extract_json_string_field_lenient(raw: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let mut search_from = 0usize;
    while let Some(rel) = raw[search_from..].find(&needle) {
        let after_key = search_from + rel + needle.len();
        let rest = raw[after_key..].trim_start();
        if let Some(after_colon) = rest.strip_prefix(':') {
            let val_rest = after_colon.trim_start();
            if let Some(str_body) = val_rest.strip_prefix('"') {
                let mut out = String::new();
                let mut chars = str_body.chars();
                while let Some(ch) = chars.next() {
                    if ch == '"' {
                        break;
                    }
                    if ch == '\\' {
                        match chars.next() {
                            Some('n' | 'r' | 't') => out.push(' '),
                            Some(escaped) => out.push(escaped),
                            None => break,
                        }
                    } else {
                        out.push(ch);
                    }
                }
                return Some(out);
            }
        }
        search_from = after_key;
    }
    None
}

fn extract_json_u64_field_lenient(raw: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{key}\"");
    let mut search_from = 0usize;
    while let Some(rel) = raw[search_from..].find(&needle) {
        let after_key = search_from + rel + needle.len();
        let rest = raw[after_key..].trim_start();
        if let Some(after_colon) = rest.strip_prefix(':') {
            let val_rest = after_colon.trim_start();
            let digits: String = val_rest
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if !digits.is_empty()
                && let Ok(num) = digits.parse::<u64>()
            {
                return Some(num);
            }
        }
        search_from = after_key;
    }
    None
}

fn clean_tool_text(input: &str) -> String {
    let mut tokens = Vec::new();
    for raw_tok in input.split_whitespace() {
        tokens.push(shorten_tool_token(raw_tok));
    }
    tokens.join(" ")
}

fn shorten_tool_token(token: &str) -> String {
    if token.contains("://") || (!token.contains('/') && !token.contains('\\')) {
        return token.to_owned();
    }
    let start = token
        .find(|c: char| !matches!(c, '(' | '[' | '"' | '\'' | '`'))
        .unwrap_or(0);
    let end = token
        .rfind(|c: char| !matches!(c, ')' | ']' | '"' | '\'' | '`' | ',' | ';'))
        .map(|idx| idx + token[idx..].chars().next().map_or(0, char::len_utf8))
        .unwrap_or(token.len());
    if start >= end {
        return token.to_owned();
    }
    let prefix = &token[..start];
    let core = &token[start..end];
    let suffix = &token[end..];
    format!("{prefix}{}{suffix}", shorten_tool_path_str(core))
}

fn shorten_tool_path_str(path: &str) -> String {
    if path.contains("://") {
        return path.to_owned();
    }
    let normalized: Cow<'_, str> = if path.contains('\\') {
        Cow::Owned(path.replace('\\', "/"))
    } else {
        Cow::Borrowed(path)
    };

    for marker in [
        "/.worktrees/",
        ".worktrees/",
        "/.claude/worktrees/",
        ".claude/worktrees/",
    ] {
        if let Some((before, after)) = normalized.split_once(marker)
            && (marker.starts_with('/') || before.is_empty())
            && let Some((_, rel)) = after.split_once('/')
        {
            let trimmed_rel = rel.trim_matches('/');
            if !trimmed_rel.is_empty() {
                return trimmed_rel.to_owned();
            }
        }
    }

    if normalized.starts_with('/') {
        let segs: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();
        if segs.len() >= 4 && matches!(segs[0], "home" | "Users") {
            return segs[3..].join("/");
        }
        if segs.len() == 3 && matches!(segs[0], "home" | "Users") {
            return segs[2].to_owned();
        }
        if segs.len() >= 3 && segs[0] == "srv" {
            return segs[2..].join("/");
        }
        if segs.len() > 3 {
            return segs[segs.len() - 3..].join("/");
        }
    }

    normalized.into_owned()
}

fn path_basename(path: &str) -> &str {
    let without_anchor = path
        .split_once('#')
        .map_or(path, |(p, _)| p)
        .split_once(':')
        .map_or(path, |(p, _)| p);
    without_anchor
        .rsplit('/')
        .find(|s| !s.is_empty())
        .unwrap_or(without_anchor)
}

fn contains_ascii_case_insensitive(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack
        .to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

fn is_redundant_with_label(cleaned_label: &str, candidate: &str) -> bool {
    cleaned_label.eq_ignore_ascii_case(candidate)
        || contains_ascii_case_insensitive(cleaned_label, candidate)
}

fn sanitize_final_tool_detail(candidate: &str) -> Option<String> {
    let trimmed = candidate.trim();
    if trimmed.is_empty() || is_json_like_blob(trimmed) {
        return None;
    }
    Some(truncate_clean_chars(trimmed, MAX_CLEAN_TOOL_DETAIL_CHARS))
}

fn truncate_clean_chars(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    let keep = max_chars.saturating_sub(3);
    let prefix: String = text.chars().take(keep).collect();
    format!("{prefix}...")
}

/// Returns `true` when a transcript entry's trimmed text is a `[conversation compacted]` marker.
pub fn is_conversation_compacted_text(text: &str) -> bool {
    let trimmed = text.trim();
    trimmed.eq_ignore_ascii_case("[conversation compacted]")
}

/// Renders the center session conversation pane.
pub fn render_chat_pane(props: ChatPaneProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let detail = if props.new_session_mode {
        None
    } else {
        props.detail
    };

    let mut root = div()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(palette.sheet)
        .flex()
        .flex_col();

    if props.show_header {
        root = root.child(render_header(
            detail,
            props.draft_project_name,
            props.draft_machine_name,
            props.draft_agent,
            props.new_session_mode,
            props.dock_open,
            &palette,
            &props.handlers,
        ));
    }

    if let Some(find_bar) = props.find_bar {
        root = root.child(div().flex_shrink_0().w_full().child(find_bar));
    }

    if let Some(error_text) = props.last_error {
        root = root.child(render_error_banner(
            error_text,
            &palette,
            Rc::clone(&props.handlers.on_dismiss_error),
        ));
    }

    let transcript = render_transcript_area(
        detail,
        props.draft_project_name,
        props.new_session_mode,
        props.show_all_entries,
        props.find_query,
        props.tool_fold_override,
        props.scroll_handle,
        &palette,
        Rc::clone(&props.handlers.on_show_all_entries),
        props.handlers.on_answer_question.clone(),
        props.handlers.on_openui_action.clone(),
        props.handlers.on_link_click.clone(),
    );
    root = root.child(transcript);

    let mut bottom_inner = div()
        .w_full()
        .max_w(px(CHAT_COLUMN_MAX_WIDTH_PX))
        .px(px(20.0))
        .pt(px(4.0))
        .pb(px(8.0))
        .flex()
        .flex_col();

    if detail.is_some_and(|open| open.row.status == RowStatus::Working) {
        let grid = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .children([[1.0, 0.6], [0.6, 1.0]].map(|row| {
                div().flex().gap(px(2.0)).children(
                    row.map(|opacity| div().size(px(4.0)).bg(palette.accent.opacity(opacity))),
                )
            }));
        bottom_inner = bottom_inner.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .mb(px(10.0))
                .font_family(sans_font())
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(palette.muted)
                .child(grid)
                .child("Working"),
        );
    }

    if let Some(open) = detail
        && let Some(summary) = todo_dock_summary(&open.todos, open.row.status)
    {
        bottom_inner = bottom_inner.child(render_todo_dock(
            &open.todos,
            &summary,
            props.todos_expanded,
            &palette,
            Rc::clone(&props.handlers.on_toggle_todos),
        ));
    }

    bottom_inner = bottom_inner.child(div().w_full().child(props.composer_element));

    let bottom_stack = div().flex_shrink_0().w_full().child(bottom_inner);

    root.child(bottom_stack).into_any_element()
}

struct SessionHeaderMeta<'a> {
    agent: &'a str,
    title_label: SharedString,
    location_label: SharedString,
    status: RowStatus,
    changed_files: usize,
    meter_ratio: f32,
    token_label: Option<SharedString>,
}

fn resolve_session_header_meta<'a>(
    detail: Option<&'a SessionDetail>,
    draft_project_name: Option<&str>,
    draft_machine_name: Option<&str>,
    draft_agent: Option<&'a str>,
    new_session_mode: bool,
) -> SessionHeaderMeta<'a> {
    match detail {
        Some(open) => {
            let project = open.row.project_name.as_deref().or_else(|| {
                open.row
                    .cwd
                    .as_deref()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
            });
            let explicit_branch = open.row.branch.as_deref().filter(|b| !b.is_empty());
            let inferred_branch = if explicit_branch.is_none() {
                infer_worktree_branch(open.row.cwd.as_deref())
            } else {
                None
            };
            let branch = explicit_branch.or(inferred_branch.as_deref());
            let location = format_session_location(project, branch, Some(&open.row.machine_name));
            let (meter_ratio, token_label) = cached_context_meter(&open.row.id, &open.entries);
            SessionHeaderMeta {
                agent: open.row.agent.as_str(),
                title_label: SharedString::from(open.row.title.clone()),
                location_label: SharedString::from(location),
                status: open.row.status,
                changed_files: open.row.changed_files,
                meter_ratio,
                token_label,
            }
        }
        None if new_session_mode => SessionHeaderMeta {
            agent: draft_agent.unwrap_or("claude"),
            title_label: SharedString::from("New session"),
            location_label: SharedString::from(format_session_location(
                draft_project_name,
                None,
                draft_machine_name,
            )),
            status: RowStatus::Idle,
            changed_files: 0,
            meter_ratio: 0.0,
            token_label: None,
        },
        None => SessionHeaderMeta {
            agent: "claude",
            title_label: SharedString::from("Beep"),
            location_label: SharedString::from(format_session_location(
                draft_project_name,
                None,
                draft_machine_name,
            )),
            status: RowStatus::Idle,
            changed_files: 0,
            meter_ratio: 0.0,
            token_label: None,
        },
    }
}

fn session_identity(meta: &SessionHeaderMeta<'_>, palette: &BeepPalette) -> gpui_kit::Div {
    div()
        .flex()
        .items_center()
        .gap(px(9.0))
        .min_w(px(138.0))
        .flex_auto()
        .flex_basis(px(168.0))
        .overflow_hidden()
        .child(icons::render_harness_icon_sized(meta.agent, 16.0, palette))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(1.0))
                .child(
                    div()
                        .truncate()
                        .font_family(sans_font())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(13.5))
                        .line_height(px(16.0))
                        .text_color(palette.primary_text())
                        .child(meta.title_label.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .font_family(mono_font())
                        .text_size(px(11.5))
                        .line_height(px(14.0))
                        .text_color(if palette.dark {
                            rgb(0x727782).into()
                        } else {
                            palette.muted
                        })
                        .child(meta.location_label.clone()),
                ),
        )
}

fn session_stats(
    meta: &SessionHeaderMeta<'_>,
    palette: BeepPalette,
    files_id: &'static str,
    on_toggle_diff: ChatAction,
) -> gpui_kit::Div {
    let (label, color) = match meta.status {
        RowStatus::Working => ("WORKING", palette.accent),
        RowStatus::NeedsYou => ("NEEDS YOU", palette.hot),
        RowStatus::Failed => ("FAILED", palette.err),
        RowStatus::Unread | RowStatus::Idle => ("READY", palette.ok),
    };
    let meter = div()
        .w(px(CONTEXT_METER_WIDTH_PX))
        .h(px(CONTEXT_METER_HEIGHT_PX))
        .flex_shrink_0()
        .rounded_full()
        .bg(palette.dark_tint(0.10, palette.border_strong))
        .overflow_hidden()
        .child(
            div()
                .w(px(if meta.meter_ratio > 0.0 {
                    (meta.meter_ratio * CONTEXT_METER_WIDTH_PX).max(1.0)
                } else {
                    0.0
                }))
                .h_full()
                .rounded_full()
                .bg(palette.accent),
        );
    let mut stats = div()
        .flex()
        .min_w_0()
        .flex_shrink_0()
        .max_w(gpui_kit::relative(0.39))
        .items_center()
        .gap(px(8.0))
        .font_family(mono_font())
        .text_size(px(11.0))
        .text_color(palette.muted)
        .child(meter);

    if let Some(tokens) = &meta.token_label {
        stats = stats.child(div().min_w_0().truncate().child(tokens.clone()));
    }
    if meta.changed_files > 0 {
        stats = stats.child(
            div()
                .id(files_id)
                .px(px(4.0))
                .py(px(1.0))
                .whitespace_nowrap()
                .rounded(px(RADIUS_XS))
                .cursor_pointer()
                .hover(move |s| s.bg(palette.hover).text_color(palette.fg))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    on_toggle_diff(window, cx);
                })
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(icons::changes(palette.muted))
                .child(meta.changed_files.to_string()),
        );
    }

    stats
        .child(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .whitespace_nowrap()
                .gap(px(5.0))
                .text_color(color)
                .child(div().size(px(5.0)).rounded_full().bg(color))
                .child(label),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(1.5))
                .mx(px(8.0))
                .children(
                    [4.0, 8.0, 12.0, 7.0, 4.0]
                        .map(|h| div().w(px(1.5)).h(px(h)).rounded_full().bg(palette.muted)),
                ),
        )
}

/// Renders the unified full-width `42px` Beep Session Top Bar (`#0f1011`, `1px` bottom border,
/// draggable) with left harness/title/location + context meter/files/status, and right live
/// inline `UsageSnapshot` pills + notification bell badge + reopen-dock button.
pub fn render_session_top_bar(props: SessionTopBarProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let detail = if props.new_session_mode {
        None
    } else {
        props.detail
    };
    let meta = resolve_session_header_meta(
        detail,
        props.draft_project_name,
        props.draft_machine_name,
        props.draft_agent,
        props.new_session_mode,
    );

    let left = session_identity(&meta, &palette);
    let stats = session_stats(
        &meta,
        palette,
        "session-top-bar-changed-files",
        props.on_toggle_diff,
    );

    let mut right = div()
        .flex()
        .items_center()
        .justify_end()
        .min_w_0()
        .max_w(gpui_kit::relative(0.5))
        .gap(px(12.0));

    if let Some(usage) = props.usage {
        if !usage.pills.is_empty() {
            let mut strip = div()
                .id("session-usage-pill-strip")
                .min_w_0()
                .overflow_x_scroll()
                .overflow_y_hidden()
                .whitespace_nowrap()
                .rounded(px(RADIUS_XS))
                .border_1()
                .border_color(palette.border)
                .px(px(10.0))
                .h(px(26.0))
                .flex()
                .items_center()
                .gap(px(12.0));
            let mut pills = usage.pills.iter().peekable();
            while let Some(pill) = pills.next() {
                let window = extract_short_usage_window(pill.detail.as_deref());
                let next_window = pills
                    .peek()
                    .and_then(|next| extract_short_usage_window(next.detail.as_deref()));
                strip = strip.child(render_session_usage_pill(
                    pill,
                    &palette,
                    window.filter(|w| Some(w) != next_window.as_ref()),
                ));
            }
            right = right.child(strip);
        } else if let Some(cost) = usage.today_cost_usd {
            right = right.child(
                div()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .child(SharedString::from(format!("${cost:.2} today"))),
            );
        }
    }

    let on_open_notifications = props.on_open_notifications;
    let hover_bg = palette.hover;
    let mut bell = div()
        .id("session-top-bar-bell")
        .debug_selector(|| "session-bell".into())
        .relative()
        .size(px(26.0))
        .flex_shrink_0()
        .rounded(px(RADIUS_XS))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .flex()
        .items_center()
        .justify_center()
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_open_notifications(window, cx);
        })
        .child(icons::bell(palette.muted));

    if props.bell_count > 0 {
        let count = if props.bell_count > 99 {
            "99+".to_owned()
        } else {
            props.bell_count.to_string()
        };
        bell = bell.child(
            div()
                .absolute()
                .debug_selector(|| "session-unread".into())
                .top(px(-1.0))
                .right(px(-2.0))
                .size(px(14.0))
                .rounded_full()
                .bg(rgb(0xE09F3E))
                .flex()
                .items_center()
                .justify_center()
                .font_family(sans_font())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(match count.len() {
                    1 => 10.0,
                    2 => 9.0,
                    _ => 7.0,
                }))
                .line_height(px(14.0))
                .text_color(rgb(0x0F1011))
                .child(count),
        );
    }

    if !props.dock_open {
        let on_reopen = props.on_reopen_dock;
        right = right.child(
            div()
                .id("session-top-bar-reopen-dock-btn")
                .w(px(26.0))
                .h(px(26.0))
                .flex_shrink_0()
                .rounded(px(RADIUS_XS))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .hover(move |s| s.bg(hover_bg))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    on_reopen(window, cx);
                })
                .child(icons::sidebar_toggle(palette.muted)),
        );
    }

    div()
        .id("session-top-bar")
        .h(px(SESSION_TOP_BAR_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(14.0))
        .bg(palette.bg_base)
        .border_b_1()
        .border_color(palette.dark_tint(0.06, palette.border))
        .window_control_area(WindowControlArea::Drag)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(left)
        .child(stats)
        .child(right.child(bell))
        .into_any_element()
}

fn render_session_usage_pill(
    pill: &UsagePill,
    palette: &BeepPalette,
    window: Option<String>,
) -> AnyElement {
    let value_color = match pill.tone {
        UsageTone::Normal | UsageTone::Ok => palette.fg,
        UsageTone::Warn => palette.warn,
        UsageTone::Err => palette.hot,
    };

    let mut row = div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(4.0))
        .font_family(mono_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(11.5));

    if pill.id != "today-spend" && !pill.label.eq_ignore_ascii_case("today") {
        let (mark_el, account_tag) = session_usage_provider_mark(&pill.id, &pill.label, palette);
        row = row.child(mark_el);
        if let Some(tag) = account_tag {
            row = row.child(div().text_color(palette.dim).child(SharedString::from(tag)));
        }
    }

    row = row.child(
        div()
            .text_color(value_color)
            .child(SharedString::from(pill.value.clone())),
    );

    if let Some(window_tag) = window {
        row = row.child(
            div()
                .text_color(palette.dim)
                .child(SharedString::from(window_tag)),
        );
    }

    row.into_any_element()
}

fn extract_short_usage_window(detail: Option<&str>) -> Option<String> {
    let raw = detail?.trim();
    if raw.is_empty() {
        return None;
    }
    for seg in raw.split('·').map(str::trim) {
        if let Some(win) = seg.strip_suffix(" window") {
            let trimmed = win.trim();
            if !trimmed.is_empty() && trimmed.len() <= 6 {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

fn session_usage_provider_mark(
    id: &str,
    label: &str,
    palette: &BeepPalette,
) -> (AnyElement, Option<String>) {
    let lower = format!("{} {}", id.to_ascii_lowercase(), label.to_ascii_lowercase());
    let account = label
        .split_once('(')
        .and_then(|(_, rest)| rest.strip_suffix(')'))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    if lower.contains("claude") || lower.contains("anthropic") {
        (
            icons::render_harness_icon_sized("claude", 12.0, palette),
            account,
        )
    } else if lower.contains("agy") || lower.contains("antigravity") || lower.contains("gemini") {
        (
            icons::render_harness_icon_sized("agy", 12.0, palette),
            account,
        )
    } else if lower.contains("codex") || lower.contains("openai") {
        (
            icons::render_harness_icon_sized("codex", 12.0, palette),
            account,
        )
    } else if lower.contains("hermes") {
        (
            icons::render_harness_icon_sized("hermes", 12.0, palette),
            account,
        )
    } else if lower.contains("opencode") || lower.contains("open-code") {
        (
            icons::render_harness_icon_sized("opencode", 12.0, palette),
            account,
        )
    } else if lower.contains("openrouter") {
        (
            icons::render_glyph(icons::UiGlyph::Subagents, 12.0, Hsla::from(rgb(0xBB6BD9))),
            account,
        )
    } else if id == "credit:ai-credits" {
        (
            div()
                .flex()
                .gap(px(2.0))
                .children([0, 1].map(|_| div().w(px(2.0)).h(px(10.0)).bg(palette.muted)))
                .into_any_element(),
            account,
        )
    } else if lower.contains("eleven") || lower.contains("voice") {
        (
            icons::render_glyph(icons::UiGlyph::Mic, 12.0, Hsla::from(rgb(0xF2994A))),
            account,
        )
    } else if lower.contains("flsh") || lower.contains("flashmind") {
        (
            icons::render_harness_icon_sized("flsh", 12.0, palette),
            account,
        )
    } else if lower.contains(" pi ") || id.eq_ignore_ascii_case("pi") {
        (
            icons::render_harness_icon_sized("pi", 12.0, palette),
            account,
        )
    } else {
        let is_generic = matches!(
            label.trim().to_ascii_lowercase().as_str(),
            "agent" | "plan" | "credits" | "balance" | "spend" | "today"
        );
        let custom = (!label.trim().is_empty() && !is_generic).then(|| label.trim().to_owned());
        (
            div()
                .w(px(5.0))
                .h(px(5.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(palette.muted)
                .into_any_element(),
            custom,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn render_header(
    detail: Option<&SessionDetail>,
    draft_project_name: Option<&str>,
    draft_machine_name: Option<&str>,
    draft_agent: Option<&str>,
    new_session_mode: bool,
    dock_open: bool,
    palette: &BeepPalette,
    handlers: &ChatPaneHandlers,
) -> AnyElement {
    let palette = *palette;
    let meta = resolve_session_header_meta(
        detail,
        draft_project_name,
        draft_machine_name,
        draft_agent,
        new_session_mode,
    );
    let left = session_identity(&meta, &palette);
    let mut right = session_stats(
        &meta,
        palette,
        "chat-header-changed-files",
        Rc::clone(&handlers.on_toggle_diff),
    );

    if !dock_open {
        let on_reopen = Rc::clone(&handlers.on_reopen_dock);
        right = right.child(
            div()
                .id("chat-header-reopen-dock-btn")
                .w(px(24.0))
                .h(px(24.0))
                .flex_shrink_0()
                .rounded(px(RADIUS_XS))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .hover(move |s| s.bg(palette.hover))
                .on_click(move |_, window, cx| on_reopen(window, cx))
                .child(icons::sidebar_toggle(palette.muted)),
        );
    }

    div()
        .h(px(CHAT_HEADER_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(14.0))
        .bg(palette.sheet)
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(left)
        .child(right)
        .into_any_element()
}

struct ContextMeterCacheSlot {
    session_id: String,
    entry_count: usize,
    last_entry_id: String,
    last_entry_markdown_len: usize,
    value: (f32, Option<SharedString>),
}

thread_local! {
    static CONTEXT_METER_CACHE: RefCell<Vec<ContextMeterCacheSlot>> =
        RefCell::new(Vec::with_capacity(CONTEXT_METER_CACHE_CAPACITY));
    #[cfg(test)]
    static CONTEXT_METER_COMPUTE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn cached_context_meter(session_id: &str, entries: &[ChatEntry]) -> (f32, Option<SharedString>) {
    let Some(last) = entries.last() else {
        return (0.0, None);
    };

    let entry_count = entries.len();
    let last_id = last.id.as_str();
    let last_len = last.markdown.len();

    if let Some(hit) = CONTEXT_METER_CACHE.with(|cache| {
        let mut slots = cache.borrow_mut();
        let idx = slots.iter().rposition(|slot| {
            slot.entry_count == entry_count
                && slot.last_entry_markdown_len == last_len
                && slot.session_id == session_id
                && slot.last_entry_id == last_id
        })?;
        let last_slot_idx = slots.len() - 1;
        if idx == last_slot_idx {
            Some(slots[idx].value.clone())
        } else {
            let slot = slots.remove(idx);
            let value = slot.value.clone();
            slots.push(slot);
            Some(value)
        }
    }) {
        return hit;
    }

    #[cfg(test)]
    CONTEXT_METER_COMPUTE_COUNT.with(|c| c.set(c.get() + 1));

    let computed = estimate_context_meter(entries);
    CONTEXT_METER_CACHE.with(|cache| {
        let mut slots = cache.borrow_mut();
        if slots.len() >= CONTEXT_METER_CACHE_CAPACITY {
            slots.remove(0);
        }
        slots.push(ContextMeterCacheSlot {
            session_id: session_id.to_owned(),
            entry_count,
            last_entry_id: last_id.to_owned(),
            last_entry_markdown_len: last_len,
            value: computed.clone(),
        });
    });
    computed
}

fn estimate_context_meter(entries: &[ChatEntry]) -> (f32, Option<SharedString>) {
    if entries.is_empty() {
        return (0.0, None);
    }
    let total_chars: usize = entries.iter().map(|e| e.markdown.len()).sum();
    let est_tokens = (total_chars / 4).max(entries.len() * 24);
    // SessionDetail has no provider context limit or usage total.
    let ratio = (est_tokens as f32 / 128_000.0).min(1.0);
    let tokens = if est_tokens >= 1_000_000 {
        format!("{:.1}M", est_tokens as f64 / 1_000_000.0)
    } else if est_tokens >= 1_000 {
        format!("{:.1}k", est_tokens as f64 / 1_000.0)
    } else {
        est_tokens.to_string()
    };
    let label = if ratio < 0.01 {
        format!("<1% of 128k  ~{tokens} tokens")
    } else {
        format!("~{:.0}% of 128k  {tokens} tokens", ratio * 100.0)
    };
    (ratio, Some(label.into()))
}

fn render_error_banner(
    error_text: &str,
    palette: &BeepPalette,
    on_dismiss: ChatAction,
) -> AnyElement {
    let palette = *palette;

    div()
        .flex_shrink_0()
        .w_full()
        .px(px(16.0))
        .py(px(7.0))
        .bg(palette.diff_del_bg)
        .border_b_1()
        .border_color(palette.err.opacity(0.35))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(icons::alert(palette.err))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(sans_font())
                .text_size(px(12.5))
                .text_color(palette.err)
                .child(SharedString::from(error_text.to_owned())),
        )
        .child(
            div()
                .id("chat-error-dismiss")
                .w(px(22.0))
                .h(px(22.0))
                .flex_shrink_0()
                .rounded(px(RADIUS_XS))
                .cursor_pointer()
                .hover(move |s| s.bg(palette.hover))
                .flex()
                .items_center()
                .justify_center()
                .on_click(move |_, window, cx| on_dismiss(window, cx))
                .child(icons::close(palette.err)),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_transcript_area(
    detail: Option<&SessionDetail>,
    draft_project_name: Option<&str>,
    new_session_mode: bool,
    show_all_entries: bool,
    find_query: Option<&str>,
    tool_fold_override: Option<(u64, ToolFoldOverride)>,
    scroll_handle: &ScrollHandle,
    palette: &BeepPalette,
    on_show_all_entries: ChatAction,
    on_answer_question: Option<ApprovalAnswerCallback>,
    on_openui_action: Option<OpenUiActionCallback>,
    on_link_click: Option<MarkdownLinkCallback>,
) -> AnyElement {
    let palette = *palette;

    let Some(open) = detail else {
        let heading = if new_session_mode {
            match draft_project_name {
                Some(name) => SharedString::from(format!("New session in {name}")),
                None => SharedString::from("Start a new session"),
            }
        } else {
            SharedString::from("No session selected")
        };
        let subtitle = if new_session_mode {
            "Type a prompt below. Prewarming starts as soon as you begin typing."
        } else {
            "Pick a session from the sidebar or start a new session."
        };

        return div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .p(px(24.0))
            .child(
                div()
                    .font_family(sans_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(14.5))
                    .text_color(palette.fg)
                    .child(heading),
            )
            .child(
                div()
                    .font_family(sans_font())
                    .text_size(px(13.5))
                    .text_color(palette.muted)
                    .child(subtitle),
            )
            .into_any_element();
    };

    if open.entries.is_empty() && open.pending_question.is_none() {
        let (title, tone) = match &open.load {
            TranscriptLoad::Loading => (SharedString::from("Loading transcript..."), palette.muted),
            TranscriptLoad::Failed(err) => (
                SharedString::from(format!("Failed to load transcript: {err}")),
                palette.err,
            ),
            TranscriptLoad::Idle | TranscriptLoad::Loaded => (
                SharedString::from("No messages yet. Send a prompt below."),
                palette.muted,
            ),
        };

        return div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.0))
            .child(
                div()
                    .font_family(sans_font())
                    .text_size(px(13.5))
                    .text_color(tone)
                    .child(title),
            )
            .into_any_element();
    }

    let hidden_count = hidden_transcript_entry_count(open.entries.len(), show_all_entries);
    let visible_entries = &open.entries[hidden_count..];

    let mut column = div()
        .w_full()
        .max_w(px(CHAT_COLUMN_MAX_WIDTH_PX))
        .px(px(20.0))
        .py(px(14.0))
        .flex()
        .flex_col()
        .gap(px(14.0));

    if hidden_count > 0 {
        column = column.child(
            div().w_full().flex().justify_start().child(
                div()
                    .id("chat-show-earlier-entries")
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(RADIUS_SM))
                    .bg(palette.elevated)
                    .border_1()
                    .border_color(palette.border)
                    .cursor_pointer()
                    .hover(move |s| s.bg(palette.active_pill))
                    .font_family(sans_font())
                    .text_size(px(12.0))
                    .text_color(palette.muted)
                    .on_click(move |_, window, cx| on_show_all_entries(window, cx))
                    .child(SharedString::from(format!(
                        "Show {hidden_count} earlier messages"
                    ))),
            ),
        );
    }

    let md_styles = beep_markdown_style(&palette);

    let find_needle_lower = find_query
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(str::to_lowercase);
    let last_tool_entry_idx = visible_entries.iter().rposition(
        |entry| matches!(&entry.kind, ChatEntryKind::Assistant { tools, .. } if !tools.is_empty()),
    );

    for (idx, entry) in visible_entries.iter().enumerate() {
        let is_last_tool_block = last_tool_entry_idx == Some(idx);
        let rendered = render_beep_transcript_entry(
            entry,
            tool_fold_override,
            is_last_tool_block,
            &palette,
            &md_styles,
            &on_openui_action,
            &on_link_click,
        );
        let matches_find = find_needle_lower
            .as_deref()
            .is_some_and(|needle| entry_matches_lower_query(entry, needle));
        if matches_find {
            column = column.child(
                div()
                    .w_full()
                    .min_w_0()
                    .pl(px(10.0))
                    .py(px(2.0))
                    .border_l_2()
                    .border_color(palette.accent)
                    .bg(palette.accent.opacity(0.05))
                    .child(rendered),
            );
        } else {
            column = column.child(rendered);
        }
    }

    if let Some(question) = &open.pending_question {
        let card_data = ApprovalCardData::from(question);
        let answer_cb: ApprovalAnswerCallback =
            on_answer_question.unwrap_or_else(|| Rc::new(|_, _, _, _| {}));
        column = column.child(render_approval_card(&card_data, &palette, answer_cb));
    }

    if matches!(open.load, TranscriptLoad::Loading) {
        column = column.child(
            div()
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child("Syncing latest updates..."),
        );
    }

    let scroll_inner = div()
        .id("chat-transcript-scroll")
        .size_full()
        .overflow_y_scroll()
        .track_scroll(scroll_handle)
        .child(column);

    div()
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(scroll_inner)
        .vertical_scrollbar(scroll_handle)
        .into_any_element()
}

const fn hidden_transcript_entry_count(total: usize, show_all_entries: bool) -> usize {
    if show_all_entries || total <= MAX_INITIAL_VISIBLE_ENTRIES {
        0
    } else {
        total - MAX_INITIAL_VISIBLE_ENTRIES
    }
}

fn hash_str_u64(value: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn hash_tool_steps_u64(steps: &[ToolStep]) -> u64 {
    let mut hasher = DefaultHasher::new();
    steps.len().hash(&mut hasher);
    for step in steps {
        step.id.hash(&mut hasher);
        step.label.hash(&mut hasher);
        step.detail.hash(&mut hasher);
        step.running.hash(&mut hasher);
        step.failed.hash(&mut hasher);
    }
    hasher.finish()
}

struct SimpleLru<K, V> {
    capacity: usize,
    clock: u64,
    map: HashMap<K, (V, u64)>,
}

impl<K, V> SimpleLru<K, V>
where
    K: Copy + Eq + Hash,
{
    fn with_capacity(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            capacity: cap,
            clock: 0,
            map: HashMap::with_capacity(cap),
        }
    }

    fn next_tick(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    fn get_if(&mut self, key: &K, matches: impl FnOnce(&V) -> bool) -> Option<&V> {
        let tick = self.next_tick();
        let slot = self.map.get_mut(key)?;
        if !matches(&slot.0) {
            return None;
        }
        slot.1 = tick;
        Some(&slot.0)
    }

    fn insert(&mut self, key: K, value: V) {
        let tick = self.next_tick();
        if let Some(slot) = self.map.get_mut(&key) {
            slot.0 = value;
            slot.1 = tick;
            return;
        }
        if self.map.len() >= self.capacity
            && let Some(evict_key) = self
                .map
                .iter()
                .min_by_key(|(_, (_, ts))| *ts)
                .map(|(k, _)| *k)
        {
            self.map.remove(&evict_key);
        }
        self.map.insert(key, (value, tick));
    }
}

#[derive(Clone, Copy)]
enum PromptBadgeTone {
    Warn,
    Err,
    Ok,
    Muted,
}

impl PromptBadgeTone {
    fn from_state(state_trimmed: &str) -> Self {
        if state_trimmed.eq_ignore_ascii_case("asking") {
            Self::Warn
        } else if state_trimmed.eq_ignore_ascii_case("failed")
            || state_trimmed.eq_ignore_ascii_case("error")
        {
            Self::Err
        } else if state_trimmed.eq_ignore_ascii_case("running")
            || state_trimmed.eq_ignore_ascii_case("working")
        {
            Self::Ok
        } else {
            Self::Muted
        }
    }

    const fn resolve(self, palette: &BeepPalette) -> Hsla {
        match self {
            Self::Warn => palette.warn,
            Self::Err => palette.err,
            Self::Ok => palette.ok,
            Self::Muted => palette.muted,
        }
    }
}

struct PreparedChildPrompt {
    id: ElementId,
    toggle_id: ElementId,
    md_cache_id: SharedString,
    md_id: ElementId,
    default_open: bool,
    display_name: SharedString,
    state_badge: Option<(SharedString, PromptBadgeTone)>,
    text: SharedString,
}

struct PreparedSessionPrompt {
    id: ElementId,
    toggle_id: ElementId,
    md_cache_id: SharedString,
    md_id: ElementId,
    label: SharedString,
    text: SharedString,
}

struct PreparedContextPrompt {
    id: ElementId,
    toggle_id: ElementId,
    text: SharedString,
}

enum PreparedPromptItem {
    User(SharedString),
    Child(Arc<PreparedChildPrompt>),
    Session(Arc<PreparedSessionPrompt>),
    Context(Arc<PreparedContextPrompt>),
}

struct PreparedPromptSlot {
    entry_id: String,
    source: Arc<[PromptPart]>,
    items: Arc<[PreparedPromptItem]>,
}

enum PreparedAssistantItem {
    Markdown {
        id: ElementId,
        markdown: SharedString,
    },
    OpenUi(usize),
}

struct PreparedAssistantSlot {
    entry_id: String,
    source: Arc<[AssistantMarkdownSegment]>,
    items: Arc<[PreparedAssistantItem]>,
}

struct PreparedToolLine {
    label: SharedString,
    detail: Option<SharedString>,
    running: bool,
    failed: bool,
}

struct PreparedToolSteps {
    entry_id: String,
    block_id: ElementId,
    override_gen_id: ElementId,
    toggle_id: ElementId,
    active: Option<usize>,
    summary: SharedString,
    steps: Box<[PreparedToolLine]>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ToolStepsCacheKey {
    entry_id_hash: u64,
    step_count: usize,
    steps_hash: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct SharedTextCacheKey {
    entry_id_hash: u64,
    text_len: usize,
    text_hash: u64,
}

thread_local! {
    static PREPARED_PROMPT_CACHE: RefCell<SimpleLru<usize, PreparedPromptSlot>> =
        RefCell::new(SimpleLru::with_capacity(PREPARED_ENTRY_CACHE_CAPACITY));
    static PREPARED_ASSISTANT_CACHE: RefCell<SimpleLru<usize, PreparedAssistantSlot>> =
        RefCell::new(SimpleLru::with_capacity(PREPARED_ENTRY_CACHE_CAPACITY));
    static PREPARED_TOOLS_CACHE: RefCell<SimpleLru<ToolStepsCacheKey, Arc<PreparedToolSteps>>> =
        RefCell::new(SimpleLru::with_capacity(PREPARED_ENTRY_CACHE_CAPACITY));
    static ENTRY_SHARED_TEXT_CACHE: RefCell<SimpleLru<SharedTextCacheKey, SharedString>> =
        RefCell::new(SimpleLru::with_capacity(64));
}

fn cached_entry_shared_text(entry_id: &str, text: &str) -> SharedString {
    let key = SharedTextCacheKey {
        entry_id_hash: hash_str_u64(entry_id),
        text_len: text.len(),
        text_hash: hash_str_u64(text),
    };
    if let Some(hit) =
        ENTRY_SHARED_TEXT_CACHE.with(|cache| cache.borrow_mut().get_if(&key, |_| true).cloned())
    {
        return hit;
    }
    let shared = SharedString::from(text.to_owned());
    ENTRY_SHARED_TEXT_CACHE.with(|cache| cache.borrow_mut().insert(key, shared.clone()));
    shared
}

fn prepared_prompt_items(
    entry_id: &str,
    cached_parts: &Arc<[PromptPart]>,
) -> Arc<[PreparedPromptItem]> {
    let ptr_key = Arc::as_ptr(cached_parts) as *const () as usize;
    if let Some(hit) = PREPARED_PROMPT_CACHE.with(|cache| {
        cache
            .borrow_mut()
            .get_if(&ptr_key, |slot| {
                Arc::ptr_eq(&slot.source, cached_parts) && slot.entry_id == entry_id
            })
            .map(|slot| Arc::clone(&slot.items))
    }) {
        return hit;
    }

    let visible = visible_prompt_parts_slice(cached_parts);
    let mut items = Vec::with_capacity(visible.len());
    for (idx, part) in visible.into_iter().enumerate() {
        let item = match part {
            PromptPart::User(text) => PreparedPromptItem::User(SharedString::from(text.clone())),
            PromptPart::Child {
                id,
                name,
                state,
                text,
            } => {
                let base = format!("prompt-child-{entry_id}-{idx}");
                let toggle = SharedString::from(format!("{base}-toggle"));
                let md_cache_id = SharedString::from(format!("{base}-md"));
                let state_trimmed = state.trim();
                let default_open = state_trimmed.eq_ignore_ascii_case("asking");
                let display_name = if !name.trim().is_empty() {
                    SharedString::from(name.trim().to_owned())
                } else if !id.trim().is_empty() {
                    SharedString::from(id.trim().to_owned())
                } else {
                    SharedString::from("Subagent")
                };
                let state_badge = (!state_trimmed.is_empty()).then(|| {
                    (
                        SharedString::from(state_trimmed.to_owned()),
                        PromptBadgeTone::from_state(state_trimmed),
                    )
                });
                PreparedPromptItem::Child(Arc::new(PreparedChildPrompt {
                    id: ElementId::Name(SharedString::from(base)),
                    toggle_id: ElementId::Name(toggle),
                    md_id: ElementId::Name(md_cache_id.clone()),
                    md_cache_id,
                    default_open,
                    display_name,
                    state_badge,
                    text: SharedString::from(text.clone()),
                }))
            }
            PromptPart::Session { id, name, text } => {
                let base = format!("prompt-session-{entry_id}-{idx}");
                let toggle = SharedString::from(format!("{base}-toggle"));
                let md_cache_id = SharedString::from(format!("{base}-md"));
                let source_name = if !name.trim().is_empty() {
                    name.trim()
                } else if !id.trim().is_empty() {
                    id.trim()
                } else {
                    "another session"
                };
                PreparedPromptItem::Session(Arc::new(PreparedSessionPrompt {
                    id: ElementId::Name(SharedString::from(base)),
                    toggle_id: ElementId::Name(toggle),
                    md_id: ElementId::Name(md_cache_id.clone()),
                    md_cache_id,
                    label: SharedString::from(format!("From {source_name}")),
                    text: SharedString::from(text.clone()),
                }))
            }
            PromptPart::Context(text) => {
                let base = format!("prompt-ctx-{entry_id}-{idx}");
                let toggle = SharedString::from(format!("{base}-toggle"));
                PreparedPromptItem::Context(Arc::new(PreparedContextPrompt {
                    id: ElementId::Name(SharedString::from(base)),
                    toggle_id: ElementId::Name(toggle),
                    text: SharedString::from(text.clone()),
                }))
            }
        };
        items.push(item);
    }

    let items: Arc<[PreparedPromptItem]> = items.into();
    PREPARED_PROMPT_CACHE.with(|cache| {
        cache.borrow_mut().insert(
            ptr_key,
            PreparedPromptSlot {
                entry_id: entry_id.to_owned(),
                source: Arc::clone(cached_parts),
                items: Arc::clone(&items),
            },
        );
    });
    items
}

fn prepared_assistant_items(
    entry_id: &str,
    segments: &Arc<[AssistantMarkdownSegment]>,
) -> Arc<[PreparedAssistantItem]> {
    let ptr_key = Arc::as_ptr(segments) as *const () as usize;
    if let Some(hit) = PREPARED_ASSISTANT_CACHE.with(|cache| {
        cache
            .borrow_mut()
            .get_if(&ptr_key, |slot| {
                Arc::ptr_eq(&slot.source, segments) && slot.entry_id == entry_id
            })
            .map(|slot| Arc::clone(&slot.items))
    }) {
        return hit;
    }

    let items: Arc<[PreparedAssistantItem]> = segments
        .iter()
        .enumerate()
        .map(|(seg_idx, segment)| match segment {
            AssistantMarkdownSegment::Markdown(processed) => PreparedAssistantItem::Markdown {
                id: ElementId::Name(SharedString::from(format!("chat-md-{entry_id}-{seg_idx}"))),
                markdown: SharedString::from(processed.clone()),
            },
            AssistantMarkdownSegment::OpenUi(_) => PreparedAssistantItem::OpenUi(seg_idx),
        })
        .collect::<Vec<_>>()
        .into();

    PREPARED_ASSISTANT_CACHE.with(|cache| {
        cache.borrow_mut().insert(
            ptr_key,
            PreparedAssistantSlot {
                entry_id: entry_id.to_owned(),
                source: Arc::clone(segments),
                items: Arc::clone(&items),
            },
        );
    });
    items
}

fn prepared_tool_steps(entry_id: &str, tools: &[ToolStep]) -> Arc<PreparedToolSteps> {
    let key = ToolStepsCacheKey {
        entry_id_hash: hash_str_u64(entry_id),
        step_count: tools.len(),
        steps_hash: hash_tool_steps_u64(tools),
    };
    if let Some(hit) = PREPARED_TOOLS_CACHE.with(|cache| {
        cache
            .borrow_mut()
            .get_if(&key, |slot| slot.entry_id == entry_id)
            .cloned()
    }) {
        return hit;
    }

    let base = format!("turn-tools-{entry_id}");
    let override_gen = SharedString::from(format!("{base}-override-gen"));
    let toggle = SharedString::from(format!("{base}-toggle"));
    let active = tools.iter().rposition(|step| step.running);
    let summary = SharedString::from(format_thought_tool_summary(tools));
    let lines: Box<[PreparedToolLine]> = tools
        .iter()
        .map(|step| {
            let clean_label = clean_tool_label(&step.label);
            let clean_detail = match step.detail.as_deref().map(str::trim) {
                Some(raw) if raw.contains('\n') && !raw.lines().any(is_json_like_blob) => Some(
                    raw.lines()
                        .map(clean_tool_text)
                        .collect::<Vec<_>>()
                        .join("\n"),
                ),
                detail => format_clean_tool_detail(&step.label, detail),
            };
            PreparedToolLine {
                label: SharedString::from(clean_label),
                detail: clean_detail.map(SharedString::from),
                running: step.running,
                failed: step.failed,
            }
        })
        .collect::<Vec<_>>()
        .into_boxed_slice();

    let prepared = Arc::new(PreparedToolSteps {
        entry_id: entry_id.to_owned(),
        block_id: ElementId::Name(SharedString::from(base)),
        override_gen_id: ElementId::Name(override_gen),
        toggle_id: ElementId::Name(toggle),
        active,
        summary,
        steps: lines,
    });
    PREPARED_TOOLS_CACHE.with(|cache| {
        cache.borrow_mut().insert(key, Arc::clone(&prepared));
    });
    prepared
}

/// Renders one transcript entry with original Beep styling:
/// - Full-width prompt cards
/// - Collapsible hairline rows for `<beep-child>` and `<from-session>` protocol parts
/// - Collapsible `Thought · Ran N commands` and `14.5px` / `23px` prose for assistant replies
fn render_beep_transcript_entry(
    entry: &ChatEntry,
    tool_fold_override: Option<(u64, ToolFoldOverride)>,
    is_last_tool_block: bool,
    palette: &BeepPalette,
    md_styles: &TextViewStyle,
    on_openui_action: &Option<OpenUiActionCallback>,
    on_link_click: &Option<MarkdownLinkCallback>,
) -> AnyElement {
    if is_conversation_compacted_text(&entry.markdown)
        && !matches!(&entry.kind, ChatEntryKind::Assistant { tools, .. } if !tools.is_empty())
        && !matches!(entry.kind, ChatEntryKind::Error)
    {
        return render_compacted_divider(palette);
    }

    match &entry.kind {
        ChatEntryKind::User => render_beep_user_card(entry, palette, md_styles, on_link_click),
        ChatEntryKind::Assistant { tools, .. } => render_beep_assistant_turn(
            entry,
            tools,
            tool_fold_override,
            is_last_tool_block,
            palette,
            md_styles,
            on_openui_action,
            on_link_click,
        ),
        ChatEntryKind::SystemNote => render_beep_system_note(entry, palette),
        ChatEntryKind::Error => render_beep_error_card(entry, palette),
    }
}

/// Filters parsed [`PromptPart`] items for display: omits `<system-reminder>` / `<beep-context>`
/// whenever the entry contains any user, child, or cross-session content (matching original Beep),
/// while preserving standalone context entries behind a dim collapsible fold.
fn visible_prompt_parts_slice(parts: &[PromptPart]) -> Vec<&PromptPart> {
    let has_non_context = parts
        .iter()
        .any(|part| !matches!(part, PromptPart::Context(_)));
    if has_non_context {
        parts
            .iter()
            .filter(|part| !matches!(part, PromptPart::Context(_)))
            .collect()
    } else {
        parts.iter().collect()
    }
}

#[cfg(test)]
fn visible_prompt_parts(parts: Vec<PromptPart>) -> Vec<PromptPart> {
    visible_prompt_parts_slice(&parts)
        .into_iter()
        .cloned()
        .collect()
}

fn render_beep_user_card(
    entry: &ChatEntry,
    palette: &BeepPalette,
    md_styles: &TextViewStyle,
    on_link_click: &Option<MarkdownLinkCallback>,
) -> AnyElement {
    let cached_parts = cached_prompt_parts(&entry.id, &entry.markdown);
    let parts = prepared_prompt_items(&entry.id, &cached_parts);
    if parts.is_empty() {
        let fallback = entry.markdown.trim();
        if fallback.is_empty() {
            return div().into_any_element();
        }
        return render_user_prompt_bubble(cached_entry_shared_text(&entry.id, fallback), palette);
    }

    let mut elements = Vec::with_capacity(parts.len());
    for part in parts.iter() {
        let el = match part {
            PreparedPromptItem::User(text) => render_user_prompt_bubble(text.clone(), palette),
            PreparedPromptItem::Child(prepared) => PromptChildRow {
                prepared: Arc::clone(prepared),
                palette: *palette,
                md_styles: md_styles.clone(),
                on_link_click: on_link_click.clone(),
            }
            .into_any_element(),
            PreparedPromptItem::Session(prepared) => PromptSessionRow {
                prepared: Arc::clone(prepared),
                palette: *palette,
                md_styles: md_styles.clone(),
                on_link_click: on_link_click.clone(),
            }
            .into_any_element(),
            PreparedPromptItem::Context(prepared) => PromptContextRow {
                prepared: Arc::clone(prepared),
                palette: *palette,
            }
            .into_any_element(),
        };
        elements.push(el);
    }

    if elements.len() == 1 {
        elements.pop().unwrap_or_else(|| div().into_any_element())
    } else {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .children(elements)
            .into_any_element()
    }
}

fn render_user_prompt_bubble(text: SharedString, palette: &BeepPalette) -> AnyElement {
    if is_conversation_compacted_text(text.as_ref()) {
        return render_compacted_divider(palette);
    }

    crate::markdown::prompt_card(text, palette)
}

/// Compact collapsible hairline row (`<name> · <state>`) for `<beep-child>` replies.
#[derive(IntoElement)]
struct PromptChildRow {
    prepared: Arc<PreparedChildPrompt>,
    palette: BeepPalette,
    md_styles: TextViewStyle,
    on_link_click: Option<MarkdownLinkCallback>,
}

impl RenderOnce for PromptChildRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        let prepared = self.prepared;
        let default_open = prepared.default_open;
        let open_state = window.use_keyed_state(prepared.id.clone(), cx, |_, _| default_open);
        let is_open = *open_state.read(cx);

        let toggle_state = open_state.clone();

        let mut header = div()
            .id(prepared.toggle_id.clone())
            .w_full()
            .h(px(26.0))
            .px(px(10.0))
            .cursor_pointer()
            .hover(move |s| s.bg(palette.hover))
            .flex()
            .items_center()
            .gap(px(6.0))
            .on_click(move |_, _, cx| {
                toggle_state.update(cx, |open, cx| {
                    *open = !*open;
                    cx.notify();
                });
            })
            .child(icons::chevron(is_open, palette.dim))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .child(prepared.display_name.clone()),
            );

        if let Some((badge_text, tone)) = &prepared.state_badge {
            header = header
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(sans_font())
                        .text_size(px(12.5))
                        .text_color(palette.dim)
                        .child("·"),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(3.0))
                        .bg(palette.bg_elevated)
                        .font_family(mono_font())
                        .text_size(px(11.0))
                        .text_color(tone.resolve(&palette))
                        .child(badge_text.clone()),
                );
        }

        let surface_bg = if palette.dark {
            palette.bg_surface
        } else {
            palette.bg_sidebar
        };

        let mut container = div()
            .w_full()
            .rounded(px(RADIUS_SM))
            .bg(surface_bg)
            .border_1()
            .border_color(palette.border)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(header);

        if is_open && !prepared.text.is_empty() {
            let processed =
                cached_preprocessed_markdown(prepared.md_cache_id.as_ref(), prepared.text.as_ref());
            let mut body_view =
                transcript_markdown(prepared.md_id.clone(), processed, self.md_styles, &palette);

            if let Some(link_cb) = self.on_link_click {
                body_view = body_view.on_link_click(move |url, _event, window, cx| {
                    link_cb(url.as_ref(), window, cx);
                });
            }

            container = container.child(
                div()
                    .w_full()
                    .border_t_1()
                    .border_color(palette.border)
                    .px(px(12.0))
                    .py(px(8.0))
                    .child(body_view),
            );
        }

        container.into_any_element()
    }
}

/// Compact collapsible hairline row (`From <name>`) for `<from-session>` messages.
#[derive(IntoElement)]
struct PromptSessionRow {
    prepared: Arc<PreparedSessionPrompt>,
    palette: BeepPalette,
    md_styles: TextViewStyle,
    on_link_click: Option<MarkdownLinkCallback>,
}

impl RenderOnce for PromptSessionRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        let prepared = self.prepared;
        let open_state = window.use_keyed_state(prepared.id.clone(), cx, |_, _| false);
        let is_open = *open_state.read(cx);

        let toggle_state = open_state.clone();

        let header = div()
            .id(prepared.toggle_id.clone())
            .w_full()
            .h(px(26.0))
            .px(px(10.0))
            .cursor_pointer()
            .hover(move |s| s.bg(palette.hover))
            .flex()
            .items_center()
            .gap(px(6.0))
            .on_click(move |_, _, cx| {
                toggle_state.update(cx, |open, cx| {
                    *open = !*open;
                    cx.notify();
                });
            })
            .child(icons::chevron(is_open, palette.dim))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .child(prepared.label.clone()),
            );

        let surface_bg = if palette.dark {
            palette.bg_surface
        } else {
            palette.bg_sidebar
        };

        let mut container = div()
            .w_full()
            .rounded(px(RADIUS_SM))
            .bg(surface_bg)
            .border_1()
            .border_color(palette.border)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(header);

        if is_open && !prepared.text.is_empty() {
            let processed =
                cached_preprocessed_markdown(prepared.md_cache_id.as_ref(), prepared.text.as_ref());
            let mut body_view =
                transcript_markdown(prepared.md_id.clone(), processed, self.md_styles, &palette);

            if let Some(link_cb) = self.on_link_click {
                body_view = body_view.on_link_click(move |url, _event, window, cx| {
                    link_cb(url.as_ref(), window, cx);
                });
            }

            container = container.child(
                div()
                    .w_full()
                    .border_t_1()
                    .border_color(palette.border)
                    .px(px(12.0))
                    .py(px(8.0))
                    .child(body_view),
            );
        }

        container.into_any_element()
    }
}

/// Tiny dim collapsible fold (`Context`) shown only when an entry carries standalone context.
#[derive(IntoElement)]
struct PromptContextRow {
    prepared: Arc<PreparedContextPrompt>,
    palette: BeepPalette,
}

impl RenderOnce for PromptContextRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        let prepared = self.prepared;
        let open_state = window.use_keyed_state(prepared.id.clone(), cx, |_, _| false);
        let is_open = *open_state.read(cx);

        let toggle_state = open_state.clone();

        let header = div()
            .id(prepared.toggle_id.clone())
            .h(px(20.0))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(5.0))
            .text_color(palette.dim)
            .hover(move |s| s.text_color(palette.muted))
            .on_click(move |_, _, cx| {
                toggle_state.update(cx, |open, cx| {
                    *open = !*open;
                    cx.notify();
                });
            })
            .child(icons::chevron(is_open, palette.dim))
            .child(
                div()
                    .font_family(sans_font())
                    .text_size(px(11.5))
                    .child("Context"),
            );

        let mut container = div().w_full().flex().flex_col().gap(px(4.0)).child(header);

        if is_open && !prepared.text.is_empty() {
            container = container.child(
                div()
                    .w_full()
                    .rounded(px(RADIUS_SM))
                    .bg(palette.bg_surface)
                    .border_1()
                    .border_color(palette.border)
                    .px(px(10.0))
                    .py(px(6.0))
                    .font_family(mono_font())
                    .text_size(px(11.5))
                    .line_height(px(17.0))
                    .text_color(palette.muted)
                    .child(prepared.text.clone()),
            );
        }

        container.into_any_element()
    }
}

#[allow(clippy::too_many_arguments)]
fn render_beep_assistant_turn(
    entry: &ChatEntry,
    tools: &[ToolStep],
    tool_fold_override: Option<(u64, ToolFoldOverride)>,
    is_last_tool_block: bool,
    palette: &BeepPalette,
    md_styles: &TextViewStyle,
    on_openui_action: &Option<OpenUiActionCallback>,
    on_link_click: &Option<MarkdownLinkCallback>,
) -> AnyElement {
    let mut root = div().w_full().min_w_0().flex().flex_col().gap(px(6.0));

    if !tools.is_empty() {
        root = root.child(SessionToolStepsBlock {
            prepared: prepared_tool_steps(&entry.id, tools),
            timestamp: entry.timestamp_label.clone().map(SharedString::from),
            fold_override: tool_fold_override,
            is_last_tool_block,
            palette: *palette,
        });
    }

    if is_conversation_compacted_text(&entry.markdown) {
        root = root.child(render_compacted_divider(palette));
        return root.into_any_element();
    }

    let segments = cached_assistant_segments(&entry.id, &entry.markdown);
    if !segments.is_empty() {
        let prepared_items = prepared_assistant_items(&entry.id, &segments);
        let mut fallback_openui_cb: Option<OpenUiActionCallback> = None;

        for item in prepared_items.iter() {
            match item {
                PreparedAssistantItem::Markdown { id, markdown } => {
                    let mut view = transcript_markdown(
                        id.clone(),
                        markdown.clone(),
                        md_styles.clone(),
                        palette,
                    );

                    if let Some(link_cb) = on_link_click.clone() {
                        view = view.on_link_click(move |url, _event, window, cx| {
                            link_cb(url.as_ref(), window, cx);
                        });
                    }
                    root = root.child(view);
                }
                PreparedAssistantItem::OpenUi(seg_idx) => {
                    if let Some(AssistantMarkdownSegment::OpenUi(doc)) = segments.get(*seg_idx) {
                        let cb = match on_openui_action {
                            Some(existing) => Rc::clone(existing),
                            None => Rc::clone(fallback_openui_cb.get_or_insert_with(|| {
                                Rc::new(
                                    |_: crate::openui_view::OpenUiAction,
                                     _: &mut Window,
                                     _: &mut App| {},
                                )
                            })),
                        };
                        root = root.child(render_openui_doc(doc, palette, cb));
                    }
                }
            }
        }
    }

    root.into_any_element()
}

/// Show only the current or most recent command until the user expands the group.
#[derive(IntoElement)]
struct SessionToolStepsBlock {
    prepared: Arc<PreparedToolSteps>,
    timestamp: Option<SharedString>,
    fold_override: Option<(u64, ToolFoldOverride)>,
    is_last_tool_block: bool,
    palette: BeepPalette,
}

impl RenderOnce for SessionToolStepsBlock {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        let prepared = self.prepared;

        let open_state = window.use_keyed_state(prepared.block_id.clone(), cx, |_, _| false);
        let gen_state = window.use_keyed_state(prepared.override_gen_id.clone(), cx, |_, _| 0u64);

        let current_open = *open_state.read(cx);
        let last_gen = *gen_state.read(cx);
        let (resolved_open, next_gen) = resolve_tool_fold_override(
            current_open,
            last_gen,
            self.fold_override,
            self.is_last_tool_block,
        );
        if next_gen != last_gen {
            gen_state.update(cx, |g, _| *g = next_gen);
            if resolved_open != current_open {
                open_state.update(cx, |open, _| *open = resolved_open);
            }
        }
        let is_open = resolved_open;

        let chevron = if is_open {
            icons::UiGlyph::ChevronDown
        } else {
            icons::UiGlyph::ChevronRight
        };
        let latest = prepared
            .active
            .or_else(|| prepared.steps.len().checked_sub(1));
        let toggle_state = open_state.clone();

        let header = div()
            .id(prepared.toggle_id.clone())
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .px(px(6.0))
            .py(px(3.0))
            .rounded(px(5.0))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_color(palette.muted)
            .hover(move |s| s.bg(palette.dark_tint(0.04, palette.hover)))
            .on_click(move |_, _, cx| {
                toggle_state.update(cx, |open, cx| {
                    *open = !*open;
                    cx.notify();
                });
            })
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.5))
                    .line_height(px(18.0))
                    .child(prepared.summary.clone()),
            )
            .child(icons::render_glyph(chevron, 11.0, palette.muted));

        let mut container = div()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(header);

        if is_open {
            let mut list = div()
                .min_w_0()
                .ml(px(6.0))
                .pl(px(11.0))
                .border_l_1()
                .border_color(palette.dark_tint(0.08, palette.border))
                .flex()
                .flex_col()
                .gap(px(4.0));

            for (index, step) in prepared.steps.iter().enumerate() {
                let timestamp = self.timestamp.as_ref().filter(|_| latest == Some(index));
                list = list.child(render_beep_tool_command_line(
                    step, &palette, timestamp, true,
                ));
                if let Some(detail) = &step.detail {
                    list = list.child(
                        div()
                            .rounded(px(RADIUS_SM))
                            .bg(palette.code_background())
                            .px(px(12.0))
                            .py(px(8.0))
                            .font_family(mono_font())
                            .text_size(px(12.0))
                            .line_height(px(19.0))
                            .text_color(palette.muted)
                            .child(detail.clone()),
                    );
                }
            }
            container = container.child(list);
        } else if (self.is_last_tool_block || prepared.active.is_some())
            && let Some(index) = latest
        {
            container = container.child(render_beep_tool_command_line(
                &prepared.steps[index],
                &palette,
                self.timestamp.as_ref(),
                false,
            ));
        }

        container.into_any_element()
    }
}

fn render_beep_tool_command_line(
    step: &PreparedToolLine,
    palette: &BeepPalette,
    timestamp: Option<&SharedString>,
    expanded: bool,
) -> AnyElement {
    let (verb, mark) = if step.failed {
        (
            "Failed",
            icons::render_glyph(icons::UiGlyph::Alert, 12.0, palette.err),
        )
    } else if step.running {
        (
            "Running",
            div()
                .size(px(5.0))
                .rounded_full()
                .bg(palette.accent)
                .into_any_element(),
        )
    } else {
        (
            "Ran",
            icons::render_glyph(icons::UiGlyph::Check, 12.0, palette.ok),
        )
    };
    let command = match step.label.as_ref() {
        "Bash" | "Shell" | "run_command" | "exec_command" if !expanded => step
            .detail
            .as_ref()
            .filter(|detail| !detail.contains('\n'))
            .unwrap_or(&step.label),
        _ => &step.label,
    };
    div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .h(px(24.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .font_family(mono_font())
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(if palette.dark {
            rgb(0x9AA0AA).into()
        } else {
            palette.muted
        })
        .child(
            div()
                .flex_shrink_0()
                .text_color(if palette.dark {
                    rgb(0x6E737E).into()
                } else {
                    palette.dim
                })
                .child(">_"),
        )
        .child(div().flex_shrink_0().child(verb))
        .child(div().flex_1().min_w_0().truncate().child(command.clone()))
        .child(mark)
        .children(timestamp.map(|ts| {
            div()
                .flex_shrink_0()
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child(ts.clone())
        }))
        .into_any_element()
}

fn render_compacted_divider(palette: &BeepPalette) -> AnyElement {
    div()
        .w_full()
        .min_w_0()
        .py(px(6.0))
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(div().flex_1().h(px(1.0)).bg(palette.border))
        .child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child("conversation compacted"),
        )
        .child(div().flex_1().h(px(1.0)).bg(palette.border))
        .into_any_element()
}

fn render_beep_system_note(entry: &ChatEntry, palette: &BeepPalette) -> AnyElement {
    let trimmed = entry.markdown.trim();
    if is_conversation_compacted_text(trimmed) {
        return render_compacted_divider(palette);
    }
    if let Some((first_line, rest)) = trimmed.split_once('\n')
        && is_conversation_compacted_text(first_line)
    {
        let trailing = rest.trim();
        if trailing.is_empty() {
            return render_compacted_divider(palette);
        }
        return div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(render_compacted_divider(palette))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .font_family(sans_font())
                    .text_size(px(12.0))
                    .text_color(palette.muted)
                    .child(cached_entry_shared_text(&entry.id, trailing)),
            )
            .into_any_element();
    }

    div()
        .w_full()
        .py(px(2.0))
        .font_family(sans_font())
        .text_size(px(12.0))
        .text_color(palette.muted)
        .child(cached_entry_shared_text(&entry.id, &entry.markdown))
        .into_any_element()
}

fn render_beep_error_card(entry: &ChatEntry, palette: &BeepPalette) -> AnyElement {
    div()
        .w_full()
        .rounded(px(RADIUS_SM))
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
                .w(px(6.0))
                .h(px(6.0))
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
                .child(cached_entry_shared_text(&entry.id, &entry.markdown)),
        )
        .into_any_element()
}

fn render_todo_dock(
    todos: &[TodoItem],
    summary: &TodoDockSummary,
    expanded: bool,
    palette: &BeepPalette,
    on_toggle: ChatAction,
) -> AnyElement {
    let palette = *palette;
    let count_text = format!("Plan {}/{}", summary.completed, summary.total);

    let header = div()
        .id("chat-todo-dock-toggle")
        .w_full()
        .py(px(6.0))
        .line_height(px(18.0))
        .px(px(12.0))
        .cursor_pointer()
        .hover(move |s| s.bg(palette.hover))
        .flex()
        .items_center()
        .gap(px(8.0))
        .on_click(move |_, window, cx| on_toggle(window, cx))
        .child(icons::chevron(expanded, palette.dim))
        .child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.muted)
                .child(SharedString::from(count_text)),
        )
        .child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child("·"),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(sans_font())
                .text_size(px(12.0))
                .text_color(palette.fg)
                .child(SharedString::from(summary.active_text.clone())),
        );

    let mut container = div()
        .w_full()
        .rounded(px(RADIUS_MD))
        .mb(px(8.0))
        .bg(palette.dark_tint(0.03, palette.bg_surface))
        .border_1()
        .border_color(palette.card_border())
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(header);

    if expanded {
        let mut items = div()
            .w_full()
            .border_t_1()
            .border_color(palette.border)
            .px(px(12.0))
            .py(px(6.0))
            .flex()
            .flex_col()
            .gap(px(4.0));

        for item in todos {
            let (mark_el, text_color) = match item.status {
                TodoStatus::Completed => (
                    icons::render_glyph(icons::UiGlyph::Check, 11.0, palette.ok),
                    palette.muted,
                ),
                TodoStatus::InProgress => (
                    div()
                        .w(px(7.0))
                        .h(px(7.0))
                        .rounded_full()
                        .bg(palette.needs_you)
                        .into_any_element(),
                    palette.fg,
                ),
                TodoStatus::Pending => (
                    div()
                        .w(px(9.0))
                        .h(px(9.0))
                        .rounded_full()
                        .border_1()
                        .border_color(palette.dim)
                        .into_any_element(),
                    palette.muted,
                ),
            };
            items = items.child(
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .w(px(12.0))
                            .h(px(12.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(mark_el),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(sans_font())
                            .text_size(px(12.0))
                            .text_color(text_color)
                            .child(SharedString::from(item.text.clone())),
                    ),
            );
        }

        container = container.child(items);
    }

    container.into_any_element()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        CHAT_COLUMN_MAX_WIDTH_PX, CHAT_HEADER_HEIGHT_PX, CONTEXT_METER_COMPUTE_COUNT,
        MAX_INITIAL_VISIBLE_ENTRIES, SESSION_TOP_BAR_HEIGHT_PX, TodoDockSummary, ToolFoldOverride,
        cached_context_meter, chat_entry_matches_query, clean_tool_label, estimate_context_meter,
        extract_short_usage_window, format_clean_tool_detail, format_session_location,
        format_thought_tool_summary, hidden_transcript_entry_count, infer_worktree_branch,
        is_conversation_compacted_text, prepared_tool_steps, resolve_tool_fold_override,
        todo_dock_summary, visible_prompt_parts,
    };
    use crate::markdown::{PromptPart, split_prompt_parts};
    use beep_app::state::{TodoItem, TodoStatus, ToolStep};
    use beep_app::{ChatEntry, ChatEntryKind, RowStatus};

    #[test]
    fn hides_todo_dock_when_empty_or_all_completed_and_idle() {
        assert_eq!(todo_dock_summary(&[], RowStatus::Working), None);

        let all_done = vec![
            TodoItem {
                text: "First".into(),
                status: TodoStatus::Completed,
            },
            TodoItem {
                text: "Second".into(),
                status: TodoStatus::Completed,
            },
        ];
        assert_eq!(todo_dock_summary(&all_done, RowStatus::Idle), None);
        assert_eq!(
            todo_dock_summary(&all_done, RowStatus::Working),
            Some(TodoDockSummary {
                completed: 2,
                total: 2,
                active_text: "All items completed".into(),
            })
        );
    }

    #[test]
    fn picks_in_progress_item_for_summary_line() {
        let items = vec![
            TodoItem {
                text: "Step one".into(),
                status: TodoStatus::Completed,
            },
            TodoItem {
                text: "Step two".into(),
                status: TodoStatus::InProgress,
            },
            TodoItem {
                text: "Step three".into(),
                status: TodoStatus::Pending,
            },
        ];

        assert_eq!(
            todo_dock_summary(&items, RowStatus::Working),
            Some(TodoDockSummary {
                completed: 1,
                total: 3,
                active_text: "Step two".into(),
            })
        );
    }

    #[test]
    fn formats_beep_session_header_location_and_thought_lines() {
        assert_eq!(CHAT_HEADER_HEIGHT_PX, 44.0);
        assert_eq!(CHAT_COLUMN_MAX_WIDTH_PX, 900.0);
        assert_eq!(
            format_session_location(Some("acme/widget"), Some("native-gpui"), Some("build-box")),
            "acme/widget · native-gpui @ build-box"
        );
        assert_eq!(
            format_session_location(Some("acme/widget"), None, Some("build-box")),
            "acme/widget @ build-box"
        );
        assert_eq!(
            infer_worktree_branch(Some(Path::new("/srv/project/.worktrees/fix-ui/apps"))),
            Some("fix-ui".to_owned())
        );

        let mut steps = vec![
            ToolStep {
                id: "1".into(),
                label: "Read".into(),
                detail: Some("src/lib.rs".into()),
                running: false,
                failed: false,
            },
            ToolStep {
                id: "2".into(),
                label: "Bash".into(),
                detail: Some("cargo test".into()),
                running: false,
                failed: false,
            },
        ];
        assert_eq!(
            format_thought_tool_summary(&steps),
            "Thought · Ran 2 commands"
        );
        steps[1].running = true;
        let running = prepared_tool_steps("in-flight", &steps);
        assert_eq!(running.active, Some(1));
        assert_eq!(running.summary.as_ref(), "Thought · Ran 1 command");
        assert_eq!(running.steps[1].detail.as_deref(), Some("cargo test"));
    }

    #[test]
    fn omits_system_reminders_paired_with_user_or_child_and_keeps_standalone_context() {
        let user_and_reminder =
            "<system-reminder>\nInternal rules\n</system-reminder>\nFix the inline code spacing.";
        assert_eq!(
            visible_prompt_parts(split_prompt_parts(user_and_reminder)),
            vec![PromptPart::User("Fix the inline code spacing.".to_owned())]
        );

        let child_and_reminder = "<system-reminder>\nContext\n</system-reminder>\n<beep-child id=\"c1\" name=\"UI Reviewer\" state=\"finished\">\nLooks good.\n</beep-child>";
        assert_eq!(
            visible_prompt_parts(split_prompt_parts(child_and_reminder)),
            vec![PromptPart::Child {
                id: "c1".to_owned(),
                name: "UI Reviewer".to_owned(),
                state: "finished".to_owned(),
                text: "Looks good.".to_owned(),
            }]
        );

        let standalone_ctx = "<beep-context>\nWorkspace tools\n</beep-context>";
        assert_eq!(
            visible_prompt_parts(split_prompt_parts(standalone_ctx)),
            vec![PromptPart::Context("Workspace tools".to_owned())]
        );
    }

    #[test]
    fn caps_initial_visible_transcript_window_at_36_entries() {
        assert_eq!(MAX_INITIAL_VISIBLE_ENTRIES, 36);
        assert_eq!(hidden_transcript_entry_count(0, false), 0);
        assert_eq!(hidden_transcript_entry_count(36, false), 0);
        assert_eq!(hidden_transcript_entry_count(37, false), 1);
        assert_eq!(hidden_transcript_entry_count(120, false), 84);
        assert_eq!(hidden_transcript_entry_count(120, true), 0);
    }

    #[test]
    fn caches_context_meter_and_invalidates_on_session_count_last_id_or_len() {
        fn entry(id: &str, len: usize) -> ChatEntry {
            ChatEntry {
                id: id.to_owned(),
                kind: ChatEntryKind::User,
                markdown: "x".repeat(len),
                timestamp_label: None,
            }
        }

        assert_eq!(cached_context_meter("s-empty", &[]), (0.0, None));

        let mut entries = vec![entry("e-1", 4_000), entry("e-2", 8_000)];
        let start_computes = CONTEXT_METER_COMPUTE_COUNT.with(std::cell::Cell::get);

        let first = cached_context_meter("sess-alpha", &entries);
        assert_eq!(first, estimate_context_meter(&entries));
        assert_eq!(first.0, 3_000.0 / 128_000.0);
        assert_eq!(first.1.as_deref(), Some("~2% of 128k  3.0k tokens"));
        let after_first = CONTEXT_METER_COMPUTE_COUNT.with(std::cell::Cell::get);
        assert_eq!(after_first, start_computes + 1);

        // Repeated frame with identical (session_id, len, last_id, last_markdown_len) hits cache.
        let hit = cached_context_meter("sess-alpha", &entries);
        assert_eq!(hit, first);
        assert_eq!(
            CONTEXT_METER_COMPUTE_COUNT.with(std::cell::Cell::get),
            after_first
        );

        // Streaming growth on last entry markdown length invalidates and recomputes accurately.
        entries[1].markdown.push_str(&"x".repeat(4_000));
        let after_stream = cached_context_meter("sess-alpha", &entries);
        assert_eq!(after_stream, estimate_context_meter(&entries));
        assert_ne!(after_stream, first);
        assert_eq!(
            CONTEXT_METER_COMPUTE_COUNT.with(std::cell::Cell::get),
            after_first + 1
        );

        // Appending a new entry invalidates by entries.len() and last_entry_id.
        entries.push(entry("e-3", 12_000));
        let after_append = cached_context_meter("sess-alpha", &entries);
        assert_eq!(after_append, estimate_context_meter(&entries));
        assert_eq!(
            CONTEXT_METER_COMPUTE_COUNT.with(std::cell::Cell::get),
            after_first + 2
        );

        // Changing last_entry_id with same entry count and length invalidates.
        entries[2].id = "e-3-replaced".to_owned();
        let after_id_swap = cached_context_meter("sess-alpha", &entries);
        assert_eq!(after_id_swap, estimate_context_meter(&entries));
        assert_eq!(
            CONTEXT_METER_COMPUTE_COUNT.with(std::cell::Cell::get),
            after_first + 3
        );

        // Switching session_id invalidates while retaining previous session in MRU cache.
        let other_sess = cached_context_meter("sess-beta", &entries);
        assert_eq!(other_sess, estimate_context_meter(&entries));
        assert_eq!(
            CONTEXT_METER_COMPUTE_COUNT.with(std::cell::Cell::get),
            after_first + 4
        );

        // Returning to sess-alpha is an O(1) cache hit with zero extra computation.
        let alpha_again = cached_context_meter("sess-alpha", &entries);
        assert_eq!(alpha_again, after_id_swap);
        assert_eq!(
            CONTEXT_METER_COMPUTE_COUNT.with(std::cell::Cell::get),
            after_first + 4
        );
    }

    #[test]
    fn cleans_tool_details_never_leaks_json_and_keeps_finished_failed_turns_collapsed() {
        // Complete JSON with Path + line bounds when label only names the tool.
        let read_detail = format_clean_tool_detail(
            "read_file",
            Some(
                r#"{"EndLine":160,"Path":"/srv/project/.worktrees/native-gpui/apps/gpui/src/chat_pane.rs","StartLine":1}"#,
            ),
        );
        assert_eq!(
            read_detail.as_deref(),
            Some("apps/gpui/src/chat_pane.rs:1-160")
        );

        // When label already names the target file, redundant JSON Path detail is omitted cleanly.
        assert_eq!(
            format_clean_tool_detail(
                "Read .worktrees/native-gpui/apps/gpui/src/chat_pane.rs",
                Some(
                    r#"{"EndLine":160,"Path":"/srv/project/.worktrees/native-gpui/apps/gpui/src/chat_pane.rs"}"#
                ),
            ),
            None
        );

        // Truncated 240-char CommandLine JSON extracts a single <=48-char human command with zero braces.
        let truncated_cmd = r#"{"CommandLine":"rg -n \"deferred\" /srv/project/.worktrees/native-gpui/apps/gpui/src/composer.rs /srv/project/.worktrees/native-gpui/apps/gpui/src/chat_pane.rs --color never"#;
        let cmd_detail = format_clean_tool_detail("run_command", Some(truncated_cmd))
            .expect("should extract short command from truncated JSON");
        assert!(!cmd_detail.starts_with('{'));
        assert!(!cmd_detail.contains("\":"));
        assert!(cmd_detail.chars().count() <= 48);
        assert!(cmd_detail.starts_with("rg -n \"deferred\" apps/gpui/src/composer.rs"));

        // Truncated Edits / array JSON blobs with no extra human summary never leak verbatim.
        assert_eq!(
            format_clean_tool_detail(
                "Edit apps/gpui/src/composer.rs",
                Some(r#"{"Edits":[{"Replacemen"#),
            ),
            None
        );
        assert_eq!(
            format_clean_tool_detail(
                "edit_file",
                Some(r#"[{"Target":"old","Replacement":"new"}]"#)
            ),
            None
        );

        // Worktree paths in labels shorten to crisp relative paths.
        assert_eq!(
            clean_tool_label("Edit /srv/project/.worktrees/native-gpui/apps/gpui/src/chat_pane.rs"),
            "Edit apps/gpui/src/chat_pane.rs"
        );

        // A failure alone does not force the group open.
        let finished_with_failure = vec![
            ToolStep {
                id: "1".into(),
                label: "Read /srv/project/.worktrees/native-gpui/apps/gpui/src/missing.rs".into(),
                detail: Some(
                    r#"{"Path":"/srv/project/.worktrees/native-gpui/apps/gpui/src/missing.rs"}"#
                        .into(),
                ),
                running: false,
                failed: true,
            },
            ToolStep {
                id: "2".into(),
                label: "Read /srv/project/.worktrees/native-gpui/apps/gpui/src/chat_pane.rs".into(),
                detail: None,
                running: false,
                failed: false,
            },
        ];
        assert_eq!(
            format_thought_tool_summary(&finished_with_failure),
            "Thought · Ran 2 commands"
        );
        let prepared = prepared_tool_steps("entry-failed-turn", &finished_with_failure);
        assert!(prepared.active.is_none());
        assert_eq!(prepared.summary.as_ref(), "Thought · Ran 2 commands");
        assert_eq!(
            prepared.steps[0].label.as_ref(),
            "Read apps/gpui/src/missing.rs"
        );
        assert_eq!(prepared.steps[0].detail, None);

        // Conversation compacted markers match case-insensitively.
        assert!(is_conversation_compacted_text("[conversation compacted]"));
        assert!(is_conversation_compacted_text(
            "  [Conversation Compacted]\n"
        ));
        assert!(!is_conversation_compacted_text("Normal message"));
    }

    #[cfg(debug_assertions)]
    #[gpui_kit::test]
    fn unread_badge_overlays_the_bell_without_widening_it(cx: &mut gpui_kit::TestAppContext) {
        use super::{SessionTopBarProps, render_session_top_bar};
        use crate::theme::BeepPalette;
        use gpui_kit::{
            Context, IntoElement, ParentElement as _, Render, Styled as _, Window, div, px,
        };
        use std::rc::Rc;
        struct Header;
        impl Render for Header {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .w(px(760.0))
                    .child(render_session_top_bar(SessionTopBarProps {
                        detail: None,
                        draft_project_name: None,
                        draft_machine_name: None,
                        draft_agent: None,
                        new_session_mode: true,
                        dock_open: true,
                        usage: None,
                        bell_count: 7,
                        palette: &BeepPalette::dark(),
                        on_reopen_dock: Rc::new(|_, _| {}),
                        on_toggle_diff: Rc::new(|_, _| {}),
                        on_open_notifications: Rc::new(|_, _| {}),
                    }))
            }
        }
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| Header);
        cx.run_until_parked();
        let bell = cx.debug_bounds("session-bell").expect("bell");
        let badge = cx.debug_bounds("session-unread").expect("unread count");
        assert_eq!(bell.size, gpui_kit::size(px(26.0), px(26.0)));
        assert_eq!(badge.size, gpui_kit::size(px(14.0), px(14.0)));
        assert_eq!(badge.top(), bell.top() - px(1.0));
        assert_eq!(badge.right(), bell.right() + px(2.0));
    }

    #[test]
    fn resolves_tool_fold_overrides_find_matches_and_top_bar_metrics() {
        assert_eq!(SESSION_TOP_BAR_HEIGHT_PX, 42.0);
        assert_eq!(
            extract_short_usage_window(Some("max · 5h window · build-box")),
            Some("5h".to_owned())
        );
        assert_eq!(
            extract_short_usage_window(Some("Week $214.80 · Month $682.10")),
            None
        );

        // No override or generation 0 preserves current open state.
        assert_eq!(resolve_tool_fold_override(false, 0, None, true), (false, 0));
        assert_eq!(
            resolve_tool_fold_override(false, 0, Some((0, ToolFoldOverride::ExpandAll)), true),
            (false, 0)
        );

        // Generation 1 ExpandAll opens every block; repeated frames at gen 1 preserve manual toggles.
        assert_eq!(
            resolve_tool_fold_override(false, 0, Some((1, ToolFoldOverride::ExpandAll)), false),
            (true, 1)
        );
        assert_eq!(
            resolve_tool_fold_override(false, 1, Some((1, ToolFoldOverride::ExpandAll)), false),
            (false, 1)
        );

        // Generation 2 ToggleLast flips only the last tool block.
        assert_eq!(
            resolve_tool_fold_override(true, 1, Some((2, ToolFoldOverride::ToggleLast)), false),
            (true, 2)
        );
        assert_eq!(
            resolve_tool_fold_override(true, 1, Some((2, ToolFoldOverride::ToggleLast)), true),
            (false, 2)
        );

        // Generation 3 CollapseAll folds every block.
        assert_eq!(
            resolve_tool_fold_override(true, 2, Some((3, ToolFoldOverride::CollapseAll)), false),
            (false, 3)
        );

        let entry = ChatEntry {
            id: "e-find".to_owned(),
            kind: ChatEntryKind::Assistant {
                agent: "claude".to_owned(),
                model: None,
                tools: vec![ToolStep {
                    id: "t-1".to_owned(),
                    label: "Read shortcuts.rs".to_owned(),
                    detail: Some("apps/gpui/src/shortcuts.rs:1-80".to_owned()),
                    running: false,
                    failed: false,
                }],
            },
            markdown: "Wired the inline find bar and usage pills.".to_owned(),
            timestamp_label: None,
        };
        assert!(!chat_entry_matches_query(&entry, "   "));
        assert!(chat_entry_matches_query(&entry, "INLINE FIND"));
        assert!(chat_entry_matches_query(&entry, "shortcuts.rs"));
        assert!(!chat_entry_matches_query(&entry, "nonexistent-token"));
    }
}
