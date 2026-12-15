//! Center reading column: breadcrumb header, bounded scrollable transcript,
//! single-line collapsible todo dock, and bottom composer anchor.

use std::rc::Rc;

use beep_app::state::{TodoItem, TodoStatus};
use beep_app::{RowStatus, SessionDetail, TranscriptLoad};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use crate::approval_card::{ApprovalAnswerCallback, ApprovalCardData, render_approval_card};
use crate::markdown::{MarkdownLinkCallback, render_chat_entry_interactive};
use crate::openui_view::OpenUiActionCallback;
use crate::theme::{BeepPalette, RADIUS_MD, RADIUS_SM, mono_font, sans_font};

/// Fixed height of the chat pane top breadcrumb header.
pub const CHAT_HEADER_HEIGHT_PX: f32 = 40.0;

/// Maximum reading column width for prose legibility.
pub const CHAT_COLUMN_MAX_WIDTH_PX: f32 = 780.0;

/// Default tail window rendered for very large transcripts before expanding history.
pub const MAX_INITIAL_VISIBLE_ENTRIES: usize = 120;

/// Callback invoked by chat pane header, banner, and dock buttons.
pub type ChatAction = Rc<dyn Fn(&mut Window, &mut App)>;

/// Callbacks invoked by interactive controls inside the chat pane.
pub struct ChatPaneHandlers {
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
    pub new_session_mode: bool,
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

/// Renders the center `#171717` (`palette.sheet`) chat pane.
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
        props.new_session_mode,
        props.diff_open,
        props.files_open,
        props.devices_open,
        props.terminal_open,
        props.preview_open,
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

    let mut bottom_stack = div()
        .flex_shrink_0()
        .w_full()
        .px(px(20.0))
        .pt(px(6.0))
        .pb(px(14.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.0));

    if let Some(open) = detail
        && let Some(summary) = todo_dock_summary(&open.todos, open.row.status)
    {
        bottom_stack = bottom_stack.child(render_todo_dock(
            &open.todos,
            &summary,
            props.todos_expanded,
            &palette,
            Rc::clone(&props.handlers.on_toggle_todos),
        ));
    }

    bottom_stack = bottom_stack.child(
        div()
            .w_full()
            .max_w(px(CHAT_COLUMN_MAX_WIDTH_PX))
            .child(props.composer_element),
    );

    root.child(bottom_stack).into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_header(
    detail: Option<&SessionDetail>,
    draft_project_name: Option<&str>,
    new_session_mode: bool,
    diff_open: bool,
    files_open: bool,
    devices_open: bool,
    terminal_open: bool,
    preview_open: bool,
    palette: &BeepPalette,
    handlers: &ChatPaneHandlers,
) -> AnyElement {
    let palette = *palette;

    let (project_label, title_label, branch, changed_files) = match detail {
        Some(open) => (
            open.row.project_name.as_deref(),
            open.row.title.as_str(),
            open.row.branch.as_deref(),
            open.row.changed_files,
        ),
        None if new_session_mode => (draft_project_name, "New session", None, 0),
        None => (None, "Beep", None, 0),
    };

    let mut breadcrumb = div().flex().items_center().gap(px(6.0)).min_w_0();

    if let Some(project) = project_label.filter(|p| !p.is_empty()) {
        breadcrumb = breadcrumb
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(sans_font())
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .child(SharedString::from(project.to_owned())),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child(">"),
            );
    }

    breadcrumb = breadcrumb.child(
        div()
            .min_w_0()
            .truncate()
            .font_family(sans_font())
            .text_size(px(13.0))
            .text_color(palette.fg)
            .child(SharedString::from(title_label.to_owned())),
    );

    if let Some(branch_name) = branch.filter(|b| !b.is_empty()) {
        breadcrumb = breadcrumb.child(
            div()
                .flex_shrink_0()
                .ml(px(4.0))
                .px(px(6.0))
                .py(px(1.5))
                .rounded(px(RADIUS_SM))
                .bg(palette.elevated)
                .border_1()
                .border_color(palette.border)
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.muted)
                .child(SharedString::from(branch_name.to_owned())),
        );
    }

    let changes_label = if changed_files > 0 {
        format!("Changes ({changed_files})")
    } else {
        "Changes".to_owned()
    };

    let on_toggle_diff = Rc::clone(&handlers.on_toggle_diff);
    let on_toggle_files = Rc::clone(&handlers.on_toggle_files);
    let on_toggle_devices = Rc::clone(&handlers.on_toggle_devices);
    let on_toggle_terminal = Rc::clone(&handlers.on_toggle_terminal);
    let on_toggle_preview = Rc::clone(&handlers.on_toggle_preview);

    let mut right = div().flex().items_center().gap(px(4.0)).flex_shrink_0();

    if detail.is_some() || diff_open {
        right = right.child(render_header_toggle(
            "chat-header-changes-btn",
            changes_label,
            diff_open,
            changed_files > 0,
            &palette,
            on_toggle_diff,
        ));
    }

    right = right.child(render_header_toggle(
        "chat-header-files-btn",
        "Files".to_owned(),
        files_open,
        false,
        &palette,
        on_toggle_files,
    ));

    right = right.child(render_header_toggle(
        "chat-header-devices-btn",
        "Devices".to_owned(),
        devices_open,
        false,
        &palette,
        on_toggle_devices,
    ));

    right = right.child(render_header_toggle(
        "chat-header-terminal-btn",
        "Terminal".to_owned(),
        terminal_open,
        false,
        &palette,
        on_toggle_terminal,
    ));

    right = right.child(render_header_toggle(
        "chat-header-preview-btn",
        "Preview".to_owned(),
        preview_open,
        false,
        &palette,
        on_toggle_preview,
    ));

    div()
        .h(px(CHAT_HEADER_HEIGHT_PX))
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
        .child(breadcrumb)
        .child(right)
        .into_any_element()
}

fn render_header_toggle(
    id: &'static str,
    label: String,
    active: bool,
    emphasized: bool,
    palette: &BeepPalette,
    on_click: ChatAction,
) -> AnyElement {
    let palette = *palette;

    let mut btn = div()
        .id(id)
        .h(px(26.0))
        .px(px(8.0))
        .rounded(px(RADIUS_SM))
        .cursor_pointer()
        .flex()
        .items_center()
        .font_family(sans_font())
        .text_size(px(12.0))
        .text_color(if active {
            palette.fg
        } else if emphasized {
            palette.muted
        } else {
            palette.dim
        })
        .hover(move |s| s.bg(palette.hover).text_color(palette.fg))
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(SharedString::from(label));

    if active {
        btn = btn
            .bg(palette.active_pill)
            .border_1()
            .border_color(palette.border_strong);
    } else if emphasized {
        btn = btn
            .bg(palette.elevated)
            .border_1()
            .border_color(palette.border);
    }

    btn.into_any_element()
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
                    .text_size(px(15.0))
                    .text_color(palette.fg)
                    .child(SharedString::from(heading)),
            )
            .child(
                div()
                    .font_family(sans_font())
                    .text_size(px(13.0))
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
        .px(px(24.0))
        .py(px(20.0))
        .flex()
        .flex_col()
        .gap(px(18.0));

    if hidden_count > 0 {
        column = column.child(
            div().w_full().flex().justify_center().child(
                div()
                    .id("chat-show-earlier-entries")
                    .px(px(10.0))
                    .py(px(5.0))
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

    for entry in visible_entries {
        column = column.child(render_chat_entry_interactive(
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
                .text_size(px(11.5))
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

fn render_todo_dock(
    todos: &[TodoItem],
    summary: &TodoDockSummary,
    expanded: bool,
    palette: &BeepPalette,
    on_toggle: ChatAction,
) -> AnyElement {
    let palette = *palette;
    let chevron = if expanded { "v" } else { ">" };
    let count_text = format!("{} of {}", summary.completed, summary.total);

    let header = div()
        .id("chat-todo-dock-toggle")
        .w_full()
        .h(px(30.0))
        .px(px(10.0))
        .cursor_pointer()
        .hover(move |s| s.bg(palette.hover))
        .flex()
        .items_center()
        .gap(px(8.0))
        .on_click(move |_, window, cx| on_toggle(window, cx))
        .child(
            div()
                .w(px(10.0))
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(10.5))
                .text_color(palette.dim)
                .child(chevron),
        )
        .child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(SharedString::from(count_text)),
        )
        .child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(palette.dim)
                .child("·"),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(sans_font())
                .text_size(px(12.5))
                .text_color(palette.fg)
                .child(SharedString::from(summary.active_text.clone())),
        );

    let mut container = div()
        .w_full()
        .max_w(px(CHAT_COLUMN_MAX_WIDTH_PX))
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
                            .text_size(px(12.5))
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
    use super::{TodoDockSummary, todo_dock_summary};
    use beep_app::RowStatus;
    use beep_app::state::{TodoItem, TodoStatus};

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
}
