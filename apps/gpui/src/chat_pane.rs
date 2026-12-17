//! Center session conversation column: 44px Beep session header, bounded scrollable
//! transcript with full-width user prompt cards, collapsible thought/tool summaries,
//! single-line todo dock, and bottom composer anchor.

use std::path::Path;
use std::rc::Rc;

use beep_app::state::{TodoItem, TodoStatus, ToolStep};
use beep_app::{ChatEntry, ChatEntryKind, RowStatus, SessionDetail, TranscriptLoad};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::text::TextView;
use gpui_kit::{
    AnyElement, App, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px, rgb,
};

use crate::approval_card::{ApprovalAnswerCallback, ApprovalCardData, render_approval_card};
use crate::icons;
use crate::markdown::{
    AssistantMarkdownSegment, MarkdownLinkCallback, PromptPart, beep_inline_code_style,
    beep_markdown_style, preprocess_beep_markdown, split_assistant_markdown, split_prompt_parts,
};
use crate::openui_view::{OpenUiActionCallback, render_openui_doc};
use crate::theme::{BeepPalette, RADIUS_MD, RADIUS_SM, RADIUS_XS, mono_font, sans_font};

/// Fixed height of the Beep session header (`44px`).
pub const CHAT_HEADER_HEIGHT_PX: f32 = 44.0;

/// Maximum reading column width for prose legibility (`720px`).
pub const CHAT_COLUMN_MAX_WIDTH_PX: f32 = 720.0;

/// Default tail window rendered for very large transcripts before expanding history.
pub const MAX_INITIAL_VISIBLE_ENTRIES: usize = 120;

/// Width of the subtle context meter bar in the session header (`36px`).
const CONTEXT_METER_WIDTH_PX: f32 = 36.0;

/// Height of the subtle context meter bar in the session header (`3px`).
const CONTEXT_METER_HEIGHT_PX: f32 = 3.0;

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

/// Formats the muted second line of the session header:
/// `"{project} · {branch} @ {machine} ⌄"` (omitting absent segments cleanly).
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
        (Some(p), Some(b)) => format!("{p} · {b} @ {mach} ⌄"),
        (Some(p), None) => format!("{p} @ {mach} ⌄"),
        (None, Some(b)) => format!("{b} @ {mach} ⌄"),
        (None, None) => format!("@ {mach} ⌄"),
    }
}

/// Infers a worktree branch name when a session's `cwd` sits under `.worktrees/<branch>`.
pub fn infer_worktree_branch(cwd: Option<&Path>) -> Option<String> {
    let path = cwd?;
    let raw = path.to_string_lossy();
    let normalized = raw.replace('\\', "/");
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

/// Summarizes a turn's tool steps in Beep's compact collapsed heading format
/// (`Thought · Ran N commands`, `Thinking · <active>`, or `Thought · <step> failed`).
pub fn format_thought_tool_summary(steps: &[ToolStep]) -> String {
    if let Some(active) = steps.iter().rev().find(|s| s.running) {
        return format!("Thinking · {}", active.label);
    }
    if let Some(failed) = steps.iter().rev().find(|s| s.failed) {
        return format!("Thought · {} failed", failed.label);
    }
    let count = steps.len();
    let noun = if count == 1 { "command" } else { "commands" };
    format!("Thought · Ran {count} {noun}")
}

/// Renders the center session conversation pane.
pub fn render_chat_pane(props: ChatPaneProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let detail = if props.new_session_mode {
        None
    } else {
        props.detail
    };

    let header = render_header(
        detail,
        props.draft_project_name,
        props.draft_machine_name,
        props.draft_agent,
        props.new_session_mode,
        props.dock_open,
        &palette,
        &props.handlers,
    );

    let mut root = div()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(palette.sheet)
        .flex()
        .flex_col()
        .child(header);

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
        .mx_auto()
        .px(px(28.0))
        .pt(px(4.0))
        .pb(px(8.0))
        .flex()
        .flex_col()
        .gap(px(6.0));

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

    let inferred_branch = detail.and_then(|open| infer_worktree_branch(open.row.cwd.as_deref()));

    let (agent, title_label, location_label, status, changed_files, meter_ratio, token_label) =
        match detail {
            Some(open) => {
                let project = open.row.project_name.as_deref().or_else(|| {
                    open.row
                        .cwd
                        .as_deref()
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str())
                });
                let branch = open
                    .row
                    .branch
                    .as_deref()
                    .filter(|b| !b.is_empty())
                    .or(inferred_branch.as_deref());
                let location =
                    format_session_location(project, branch, Some(&open.row.machine_name));
                let (ratio, tok_text) = estimate_context_meter(&open.entries);
                (
                    open.row.agent.as_str(),
                    open.row.title.as_str(),
                    location,
                    open.row.status,
                    open.row.changed_files,
                    ratio,
                    tok_text,
                )
            }
            None if new_session_mode => (
                draft_agent.unwrap_or("claude"),
                "New session",
                format_session_location(draft_project_name, None, draft_machine_name),
                RowStatus::Idle,
                0,
                0.08,
                None,
            ),
            None => (
                "claude",
                "Beep",
                format_session_location(draft_project_name, None, draft_machine_name),
                RowStatus::Idle,
                0,
                0.08,
                None,
            ),
        };

    let left = div()
        .flex()
        .items_center()
        .gap(px(9.0))
        .min_w_0()
        .flex_1()
        .child(icons::render_harness_icon_sized(agent, 15.0, &palette))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .flex_1()
                .gap(px(1.0))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(sans_font())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(13.0))
                        .line_height(px(16.0))
                        .text_color(palette.fg)
                        .child(SharedString::from(title_label.to_owned())),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(sans_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(12.0))
                        .line_height(px(15.0))
                        .text_color(palette.muted)
                        .child(SharedString::from(location_label)),
                ),
        );

    let (meter_color, status_label, status_color) = match status {
        RowStatus::Working => (palette.ok, "• WORKING", palette.ok),
        RowStatus::NeedsYou => (palette.warn, "• NEEDS YOU", palette.warn),
        RowStatus::Failed => (palette.err, "• FAILED", palette.err),
        RowStatus::Unread | RowStatus::Idle => (palette.accent, "• IDLE", palette.dim),
    };

    let fill_px = (meter_ratio.clamp(0.08, 1.0) * CONTEXT_METER_WIDTH_PX).round();

    let meter_bar = div()
        .w(px(CONTEXT_METER_WIDTH_PX))
        .h(px(CONTEXT_METER_HEIGHT_PX))
        .flex_shrink_0()
        .rounded_full()
        .bg(palette.border_strong.opacity(0.65))
        .overflow_hidden()
        .child(div().w(px(fill_px)).h_full().rounded_full().bg(meter_color));

    let mut right = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .flex_shrink_0()
        .font_family(mono_font())
        .text_size(px(11.0))
        .child(meter_bar);

    if let Some(tokens) = token_label {
        right = right.child(div().text_color(palette.muted).child(tokens));
    }

    if changed_files > 0 {
        let files_text = if changed_files == 1 {
            "1 file".to_owned()
        } else {
            format!("{changed_files} files")
        };
        let on_toggle_diff = Rc::clone(&handlers.on_toggle_diff);
        right = right.child(
            div()
                .id("chat-header-changed-files")
                .px(px(4.0))
                .py(px(1.0))
                .rounded(px(RADIUS_XS))
                .cursor_pointer()
                .text_color(palette.muted)
                .hover(move |s| s.bg(palette.hover).text_color(palette.fg))
                .on_click(move |_, window, cx| on_toggle_diff(window, cx))
                .child(SharedString::from(files_text)),
        );
    }

    right = right.child(
        div()
            .font_family(mono_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(10.5))
            .text_color(status_color)
            .child(status_label),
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

fn estimate_context_meter(entries: &[ChatEntry]) -> (f32, Option<SharedString>) {
    if entries.is_empty() {
        return (0.08, None);
    }
    let total_chars: usize = entries.iter().map(|e| e.markdown.len()).sum();
    let est_tokens = (total_chars / 4).max(entries.len() * 24);
    // Normalize against a 128k token window for a calm visual progress fill.
    let ratio = ((est_tokens as f32) / 128_000.0).clamp(0.12, 1.0);
    let label = if est_tokens >= 1_000 {
        let tenths = ((est_tokens as f64) / 100.0).round() as usize;
        if tenths.is_multiple_of(10) {
            format!("{}k", tenths / 10)
        } else {
            format!("{}.{}k", tenths / 10, tenths % 10)
        }
    } else {
        format!("{est_tokens}t")
    };
    (ratio, Some(SharedString::from(label)))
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
                .flex_shrink_0()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(RADIUS_SM))
                .cursor_pointer()
                .hover(move |s| s.bg(palette.hover))
                .font_family(sans_font())
                .text_size(px(11.5))
                .text_color(palette.err)
                .on_click(move |_, window, cx| on_dismiss(window, cx))
                .child("Dismiss"),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_transcript_area(
    detail: Option<&SessionDetail>,
    draft_project_name: Option<&str>,
    new_session_mode: bool,
    show_all_entries: bool,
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
                Some(name) => format!("New session in {name}"),
                None => "Start a new session".to_owned(),
            }
        } else {
            "No session selected".to_owned()
        };
        let subtitle = if new_session_mode {
            "Type a prompt below. Prewarming starts as soon as you begin typing."
        } else {
            "Pick a session from the sidebar or click + New to start one."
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
                    .text_size(px(14.0))
                    .text_color(palette.fg)
                    .child(SharedString::from(heading)),
            )
            .child(
                div()
                    .font_family(sans_font())
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .child(subtitle),
            )
            .into_any_element();
    };

    if open.entries.is_empty() && open.pending_question.is_none() {
        let (title, tone) = match &open.load {
            TranscriptLoad::Loading => ("Loading transcript...".to_owned(), palette.muted),
            TranscriptLoad::Failed(err) => {
                (format!("Failed to load transcript: {err}"), palette.err)
            }
            TranscriptLoad::Idle | TranscriptLoad::Loaded => (
                "No messages yet. Send a prompt below.".to_owned(),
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
                    .text_size(px(13.0))
                    .text_color(tone)
                    .child(SharedString::from(title)),
            )
            .into_any_element();
    }

    let total = open.entries.len();
    let hidden_count = if show_all_entries || total <= MAX_INITIAL_VISIBLE_ENTRIES {
        0
    } else {
        total - MAX_INITIAL_VISIBLE_ENTRIES
    };
    let visible_entries = &open.entries[hidden_count..];

    let mut column = div()
        .w_full()
        .max_w(px(CHAT_COLUMN_MAX_WIDTH_PX))
        .mx_auto()
        .px(px(28.0))
        .py(px(14.0))
        .flex()
        .flex_col()
        .gap(px(12.0));

    if hidden_count > 0 {
        column = column.child(
            div().w_full().flex().justify_center().child(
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
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .on_click(move |_, window, cx| on_show_all_entries(window, cx))
                    .child(SharedString::from(format!(
                        "Show {hidden_count} earlier messages"
                    ))),
            ),
        );
    }

    for entry in visible_entries {
        column = column.child(render_beep_transcript_entry(
            entry,
            &palette,
            on_openui_action.clone(),
            on_link_click.clone(),
        ));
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

/// Renders one transcript entry with original Beep styling:
/// - Full-width left-aligned elevated dark card (`#17181b`, border `#25262b`, `rounded(6)`, `13.5px` / `21px`) for user prompts
/// - Collapsible hairline rows for `<beep-child>` and `<from-session>` protocol parts
/// - Compact `20px` collapsible `Thought · Ran N commands` and `13.5px` / `21px` prose for assistant replies
fn render_beep_transcript_entry(
    entry: &ChatEntry,
    palette: &BeepPalette,
    on_openui_action: Option<OpenUiActionCallback>,
    on_link_click: Option<MarkdownLinkCallback>,
) -> AnyElement {
    match &entry.kind {
        ChatEntryKind::User => render_beep_user_card(entry, palette, on_link_click),
        ChatEntryKind::Assistant { tools, .. } => {
            render_beep_assistant_turn(entry, tools, palette, on_openui_action, on_link_click)
        }
        ChatEntryKind::SystemNote => render_beep_system_note(entry, palette),
        ChatEntryKind::Error => render_beep_error_card(entry, palette),
    }
}

/// Filters parsed [`PromptPart`] items for display: omits `<system-reminder>` / `<beep-context>`
/// whenever the entry contains any user, child, or cross-session content (matching original Beep),
/// while preserving standalone context entries behind a dim collapsible fold.
fn visible_prompt_parts(parts: Vec<PromptPart>) -> Vec<PromptPart> {
    let has_non_context = parts
        .iter()
        .any(|part| !matches!(part, PromptPart::Context(_)));
    if has_non_context {
        parts
            .into_iter()
            .filter(|part| !matches!(part, PromptPart::Context(_)))
            .collect()
    } else {
        parts
    }
}

fn render_beep_user_card(
    entry: &ChatEntry,
    palette: &BeepPalette,
    on_link_click: Option<MarkdownLinkCallback>,
) -> AnyElement {
    let parts = visible_prompt_parts(split_prompt_parts(&entry.markdown));
    if parts.is_empty() {
        let fallback = entry.markdown.trim();
        if fallback.is_empty() {
            return div().into_any_element();
        }
        return render_user_prompt_bubble(fallback, palette);
    }

    let mut elements = Vec::with_capacity(parts.len());
    for (idx, part) in parts.into_iter().enumerate() {
        let el = match part {
            PromptPart::User(text) => render_user_prompt_bubble(&text, palette),
            PromptPart::Child {
                id,
                name,
                state,
                text,
            } => PromptChildRow {
                id: ElementId::Name(SharedString::from(format!(
                    "prompt-child-{}-{idx}",
                    entry.id
                ))),
                child_id: id,
                name,
                state,
                text,
                palette: *palette,
                on_link_click: on_link_click.clone(),
            }
            .into_any_element(),
            PromptPart::Session { id, name, text } => PromptSessionRow {
                id: ElementId::Name(SharedString::from(format!(
                    "prompt-session-{}-{idx}",
                    entry.id
                ))),
                session_id: id,
                name,
                text,
                palette: *palette,
                on_link_click: on_link_click.clone(),
            }
            .into_any_element(),
            PromptPart::Context(text) => PromptContextRow {
                id: ElementId::Name(SharedString::from(format!("prompt-ctx-{}-{idx}", entry.id))),
                text,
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

fn render_user_prompt_bubble(text: &str, palette: &BeepPalette) -> AnyElement {
    let card_bg = if palette.dark {
        Hsla::from(rgb(0x17181B))
    } else {
        palette.elevated
    };
    let card_border = if palette.dark {
        Hsla::from(rgb(0x25262B))
    } else {
        palette.border
    };

    div()
        .w_full()
        .rounded(px(6.0))
        .bg(card_bg)
        .border_1()
        .border_color(card_border)
        .px(px(12.0))
        .py(px(8.0))
        .font_family(sans_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(13.5))
        .line_height(px(21.0))
        .text_color(palette.fg)
        .child(SharedString::from(text.to_owned()))
        .into_any_element()
}

/// Compact collapsible hairline row (`▸ <name> · <state>`) for `<beep-child>` replies.
#[derive(IntoElement)]
struct PromptChildRow {
    id: ElementId,
    child_id: String,
    name: String,
    state: String,
    text: String,
    palette: BeepPalette,
    on_link_click: Option<MarkdownLinkCallback>,
}

impl RenderOnce for PromptChildRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        let state_trimmed = self.state.trim();
        let default_open = state_trimmed.eq_ignore_ascii_case("asking");
        let open_state = window.use_keyed_state(self.id.clone(), cx, |_, _| default_open);
        let is_open = *open_state.read(cx);

        let display_name = if !self.name.trim().is_empty() {
            self.name.trim().to_owned()
        } else if !self.child_id.trim().is_empty() {
            self.child_id.trim().to_owned()
        } else {
            "Subagent".to_owned()
        };

        let badge_color = if state_trimmed.eq_ignore_ascii_case("asking") {
            palette.warn
        } else if state_trimmed.eq_ignore_ascii_case("failed")
            || state_trimmed.eq_ignore_ascii_case("error")
        {
            palette.err
        } else if state_trimmed.eq_ignore_ascii_case("running")
            || state_trimmed.eq_ignore_ascii_case("working")
        {
            palette.ok
        } else {
            palette.muted
        };

        let toggle_id = ElementId::Name(SharedString::from(format!("{}-toggle", self.id)));
        let toggle_state = open_state.clone();

        let mut header = div()
            .id(toggle_id)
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
                    .text_size(px(12.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(display_name)),
            );

        if !state_trimmed.is_empty() {
            header = header
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(sans_font())
                        .text_size(px(12.0))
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
                        .text_color(badge_color)
                        .child(SharedString::from(state_trimmed.to_owned())),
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

        if is_open && !self.text.is_empty() {
            let body_id = ElementId::Name(SharedString::from(format!("{}-md", self.id)));
            let processed = preprocess_beep_markdown(&self.text);
            let mut body_view = TextView::markdown(body_id, processed)
                .selectable(true)
                .style(beep_markdown_style(&palette))
                .inline_code_style(beep_inline_code_style(&palette))
                .w_full()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.5))
                .line_height(px(19.0))
                .text_color(palette.fg.opacity(0.82));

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

/// Compact collapsible hairline row (`▸ From <name>`) for `<from-session>` messages.
#[derive(IntoElement)]
struct PromptSessionRow {
    id: ElementId,
    session_id: String,
    name: String,
    text: String,
    palette: BeepPalette,
    on_link_click: Option<MarkdownLinkCallback>,
}

impl RenderOnce for PromptSessionRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        let open_state = window.use_keyed_state(self.id.clone(), cx, |_, _| false);
        let is_open = *open_state.read(cx);

        let source_name = if !self.name.trim().is_empty() {
            self.name.trim()
        } else if !self.session_id.trim().is_empty() {
            self.session_id.trim()
        } else {
            "another session"
        };
        let label = format!("From {source_name}");

        let toggle_id = ElementId::Name(SharedString::from(format!("{}-toggle", self.id)));
        let toggle_state = open_state.clone();

        let header = div()
            .id(toggle_id)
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
                    .text_size(px(12.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(label)),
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

        if is_open && !self.text.is_empty() {
            let body_id = ElementId::Name(SharedString::from(format!("{}-md", self.id)));
            let processed = preprocess_beep_markdown(&self.text);
            let mut body_view = TextView::markdown(body_id, processed)
                .selectable(true)
                .style(beep_markdown_style(&palette))
                .inline_code_style(beep_inline_code_style(&palette))
                .w_full()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.5))
                .line_height(px(19.0))
                .text_color(palette.fg.opacity(0.82));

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

/// Tiny dim collapsible fold (`▸ Context`) shown only when an entry carries standalone context.
#[derive(IntoElement)]
struct PromptContextRow {
    id: ElementId,
    text: String,
    palette: BeepPalette,
}

impl RenderOnce for PromptContextRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        let open_state = window.use_keyed_state(self.id.clone(), cx, |_, _| false);
        let is_open = *open_state.read(cx);

        let toggle_id = ElementId::Name(SharedString::from(format!("{}-toggle", self.id)));
        let toggle_state = open_state.clone();

        let header = div()
            .id(toggle_id)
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

        if is_open && !self.text.is_empty() {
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
                    .child(SharedString::from(self.text)),
            );
        }

        container.into_any_element()
    }
}

fn render_beep_assistant_turn(
    entry: &ChatEntry,
    tools: &[ToolStep],
    palette: &BeepPalette,
    on_openui_action: Option<OpenUiActionCallback>,
    on_link_click: Option<MarkdownLinkCallback>,
) -> AnyElement {
    let mut root = div().w_full().flex().flex_col().gap(px(6.0));

    if !tools.is_empty() {
        root = root.child(SessionToolStepsBlock {
            id: ElementId::Name(SharedString::from(format!("turn-tools-{}", entry.id))),
            steps: tools.to_vec(),
            palette: *palette,
        });
    }

    let segments = split_assistant_markdown(&entry.markdown);
    if !segments.is_empty() {
        let openui_cb: OpenUiActionCallback = on_openui_action.unwrap_or_else(|| {
            Rc::new(|_: crate::openui_view::OpenUiAction, _: &mut Window, _: &mut App| {})
        });
        let prose_color = palette.fg.opacity(0.92);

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
                        .text_color(prose_color);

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

/// Collapsible `Thought · Ran N commands` block (`20px` row height, `12px` muted `#7b808a`)
/// with hairline left border and subtle muted monospace command lines.
#[derive(IntoElement)]
struct SessionToolStepsBlock {
    id: ElementId,
    steps: Vec<ToolStep>,
    palette: BeepPalette,
}

impl RenderOnce for SessionToolStepsBlock {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        let any_running = self.steps.iter().any(|step| step.running);
        let any_failed = self.steps.iter().any(|step| step.failed);
        let default_open = any_running || any_failed;

        let open_state = window.use_keyed_state(self.id.clone(), cx, |_, _| default_open);
        let is_open = *open_state.read(cx);

        let summary = format_thought_tool_summary(&self.steps);
        let resting_muted = if palette.dark {
            Hsla::from(rgb(0x7B808A))
        } else {
            palette.muted
        };
        let summary_color = if any_failed {
            palette.err
        } else if any_running {
            palette.ok
        } else {
            resting_muted
        };

        let toggle_id = ElementId::Name(SharedString::from(format!("{}-toggle", self.id)));
        let toggle_state = open_state.clone();

        let header = div()
            .id(toggle_id)
            .w_full()
            .h(px(20.0))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_color(summary_color)
            .hover(move |s| s.text_color(palette.fg))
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
                    .text_size(px(12.0))
                    .child(SharedString::from(summary)),
            );

        let mut container = div().w_full().flex().flex_col().gap(px(3.0)).child(header);

        if is_open {
            let mut list = div()
                .w_full()
                .ml(px(5.0))
                .pl(px(11.0))
                .py(px(2.0))
                .border_l_1()
                .border_color(palette.border)
                .flex()
                .flex_col()
                .gap(px(2.0));

            for step in &self.steps {
                list = list.child(render_beep_tool_command_line(step, &palette));
            }
            container = container.child(list);
        }

        container.into_any_element()
    }
}

fn render_beep_tool_command_line(step: &ToolStep, palette: &BeepPalette) -> AnyElement {
    let label_color = if step.failed {
        palette.err
    } else if step.running {
        palette.ok
    } else {
        palette.muted
    };

    let mut line = div()
        .w_full()
        .min_h(px(20.0))
        .flex()
        .items_center()
        .gap(px(7.0))
        .font_family(mono_font())
        .text_size(px(11.5))
        .child(
            div()
                .flex_shrink_0()
                .text_color(label_color)
                .child(SharedString::from(step.label.clone())),
        );

    if let Some(detail) = step.detail.as_deref().filter(|d| !d.is_empty()) {
        line = line.child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(palette.dim)
                .child(SharedString::from(detail.to_owned())),
        );
    }

    line.into_any_element()
}

fn render_beep_system_note(entry: &ChatEntry, palette: &BeepPalette) -> AnyElement {
    div()
        .w_full()
        .py(px(2.0))
        .font_family(sans_font())
        .text_size(px(12.0))
        .text_color(palette.muted)
        .child(SharedString::from(entry.markdown.clone()))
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
                .child(SharedString::from(entry.markdown.clone())),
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
        .h(px(28.0))
        .px(px(10.0))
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
        .bg(palette.elevated)
        .border_1()
        .border_color(palette.border)
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(header);

    if expanded {
        let mut items = div()
            .w_full()
            .border_t_1()
            .border_color(palette.border)
            .px(px(10.0))
            .py(px(6.0))
            .flex()
            .flex_col()
            .gap(px(4.0));

        for item in todos {
            let (mark, mark_color, text_color) = match item.status {
                TodoStatus::Completed => ("[x]", palette.ok, palette.muted),
                TodoStatus::InProgress => ("[~]", palette.needs_you, palette.fg),
                TodoStatus::Pending => ("[ ]", palette.dim, palette.muted),
            };
            items = items.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_family(mono_font())
                            .text_size(px(11.0))
                            .text_color(mark_color)
                            .child(mark),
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
        CHAT_COLUMN_MAX_WIDTH_PX, CHAT_HEADER_HEIGHT_PX, TodoDockSummary, format_session_location,
        format_thought_tool_summary, infer_worktree_branch, todo_dock_summary,
        visible_prompt_parts,
    };
    use crate::markdown::{PromptPart, split_prompt_parts};
    use beep_app::RowStatus;
    use beep_app::state::{TodoItem, TodoStatus, ToolStep};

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
        assert_eq!(CHAT_COLUMN_MAX_WIDTH_PX, 720.0);
        assert_eq!(
            format_session_location(Some("acme/widget"), Some("native-gpui"), Some("build-box")),
            "acme/widget · native-gpui @ build-box ⌄"
        );
        assert_eq!(
            format_session_location(Some("acme/widget"), None, Some("build-box")),
            "acme/widget @ build-box ⌄"
        );
        assert_eq!(
            infer_worktree_branch(Some(Path::new("/srv/project/.worktrees/fix-ui/apps"))),
            Some("fix-ui".to_owned())
        );

        let steps = vec![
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
}
