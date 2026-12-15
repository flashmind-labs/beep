//! Root 3-pane GPUI workspace (`Sidebar | ChatPane | optional RightDock`).
//!
//! Subscribes to `AppController` events through an async channel and only calls
//! `cx.notify()` when state actually changes (0 fps while idle).

use std::path::PathBuf;
use std::rc::Rc;

use beep_app::{AppEvent, ControllerHandle};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, ScrollHandle,
    Styled as _, Subscription, Window, div, px,
};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::chat_pane::{ChatPaneHandlers, ChatPaneProps, render_chat_pane};
use crate::composer::{Composer, ComposerEvent, ComposerTarget};
use crate::diff_view::render_diff_pane;
use crate::sidebar::{SidebarHandlers, SidebarProps, render_sidebar};
use crate::theme::{BeepPalette, apply_beep_theme};
use crate::webview::LazyHtmlPreview;

/// Fixed width of the optional right dock (`Diff` or `HtmlPreview`).
pub const RIGHT_DOCK_WIDTH_PX: f32 = 440.0;

/// Active panel mounted in the optional right dock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RightDockMode {
    #[default]
    Closed,
    Diff,
    HtmlPreview,
}

/// Root 3-pane Beep workspace view.
pub struct BeepWorkspace {
    controller: ControllerHandle,
    machine_id: Option<String>,
    session_id: Option<String>,
    project_id: Option<String>,
    right_dock: RightDockMode,
    preview: Entity<LazyHtmlPreview>,
    composer: Entity<Composer>,
    search_input: Entity<InputState>,
    chat_scroll: ScrollHandle,
    todos_expanded: bool,
    show_all_entries: bool,
    dark: bool,
    new_session_mode: bool,
    last_error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl BeepWorkspace {
    /// Creates the root workspace, wiring push notifications from `events_rx` so the UI
    /// redraws strictly on controller updates with zero polling.
    pub fn new(
        controller: ControllerHandle,
        mut events_rx: UnboundedReceiver<AppEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_open = controller.open_session();
        let initial_machine = initial_open.as_ref().map(|d| d.row.machine_id.clone());
        let initial_session = initial_open.as_ref().map(|d| d.row.id.clone());
        let initial_project = initial_open
            .as_ref()
            .and_then(|d| d.row.project_id.clone())
            .or_else(|| controller.projects().into_iter().next().map(|p| p.id));

        let initial_target = match (&initial_machine, &initial_session) {
            (Some(machine_id), Some(session_id)) => ComposerTarget::Existing {
                machine_id: machine_id.clone(),
                session_id: session_id.clone(),
            },
            _ => ComposerTarget::NewDraft {
                project_id: initial_project.clone(),
                cwd: project_cwd(&controller, initial_project.as_deref()),
            },
        };

        let preview = cx.new(|_| LazyHtmlPreview::new());
        let composer = cx.new(|cx| Composer::new(controller.clone(), initial_target, window, cx));
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter sessions..."));

        let mut subscriptions = Vec::new();

        subscriptions.push(
            cx.subscribe(&search_input, |_this, _input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
        );

        subscriptions.push(cx.subscribe(
            &composer,
            |this, _composer, event: &ComposerEvent, cx| match event {
                ComposerEvent::Submitted => {
                    this.new_session_mode = false;
                    this.sync_selection_from_controller(cx);
                    this.chat_scroll.scroll_to_bottom();
                    cx.notify();
                }
            },
        ));

        subscriptions.push(cx.observe(&preview, |this, preview, cx| {
            if this.right_dock == RightDockMode::HtmlPreview && !preview.read(cx).is_open() {
                this.right_dock = RightDockMode::Closed;
                cx.notify();
            }
        }));

        // Event-driven wakeup loop: suspends completely when no controller events arrive.
        cx.spawn(async move |weak, cx| {
            let mut batch = Vec::new();
            while let Some(first) = events_rx.recv().await {
                batch.clear();
                batch.push(first);
                while let Ok(next) = events_rx.try_recv() {
                    batch.push(next);
                }
                let alive = weak
                    .update(cx, |this, cx| {
                        this.handle_controller_events(&batch, cx);
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();

        Self {
            controller,
            machine_id: initial_machine,
            session_id: initial_session,
            project_id: initial_project,
            right_dock: RightDockMode::Closed,
            preview,
            composer,
            search_input,
            chat_scroll: ScrollHandle::new(),
            todos_expanded: false,
            show_all_entries: false,
            dark: BeepPalette::current(cx).dark,
            new_session_mode: initial_open.is_none(),
            last_error: None,
            _subscriptions: subscriptions,
        }
    }

    /// Selects an existing session and loads its transcript and diff asynchronously.
    pub fn select_session(
        &mut self,
        machine_id: String,
        session_id: String,
        cx: &mut Context<Self>,
    ) {
        self.new_session_mode = false;
        self.show_all_entries = false;
        self.todos_expanded = false;
        self.machine_id = Some(machine_id.clone());
        self.session_id = Some(session_id.clone());

        if let Some(row) = self
            .controller
            .sessions()
            .into_iter()
            .find(|s| s.machine_id == machine_id && s.id == session_id)
        {
            self.project_id = row.project_id;
        }

        self.controller
            .select_session(machine_id.clone(), session_id.clone());
        self.composer.update(cx, |composer, cx| {
            composer.set_target(
                ComposerTarget::Existing {
                    machine_id,
                    session_id,
                },
                cx,
            );
        });
        self.chat_scroll.scroll_to_bottom();
        cx.notify();
    }

    /// Enters new-session draft mode targeted at the currently selected project.
    pub fn enter_new_session_mode(&mut self, project_id: Option<String>, cx: &mut Context<Self>) {
        if project_id.is_some() {
            self.project_id = project_id;
        } else if self.project_id.is_none() {
            self.project_id = self.controller.projects().into_iter().next().map(|p| p.id);
        }

        self.new_session_mode = true;
        let target_project = self.project_id.clone();
        let cwd = project_cwd(&self.controller, target_project.as_deref());
        self.composer.update(cx, |composer, cx| {
            composer.set_target(
                ComposerTarget::NewDraft {
                    project_id: target_project,
                    cwd,
                },
                cx,
            );
        });
        cx.notify();
    }

    /// Toggles the right Diff pane, dropping any open child webview first.
    pub fn toggle_diff(&mut self, cx: &mut Context<Self>) {
        match self.right_dock {
            RightDockMode::Diff => {
                self.right_dock = RightDockMode::Closed;
            }
            RightDockMode::HtmlPreview => {
                self.preview.update(cx, |preview, cx| preview.close(cx));
                self.right_dock = RightDockMode::Diff;
                self.refresh_active_diff();
            }
            RightDockMode::Closed => {
                self.right_dock = RightDockMode::Diff;
                self.refresh_active_diff();
            }
        }
        cx.notify();
    }

    /// Toggles the right Diff pane for a specific session clicked via its sidebar Changes chip.
    pub fn toggle_diff_for_session(
        &mut self,
        machine_id: String,
        session_id: String,
        cx: &mut Context<Self>,
    ) {
        let same_session = !self.new_session_mode
            && self.machine_id.as_deref() == Some(machine_id.as_str())
            && self.session_id.as_deref() == Some(session_id.as_str());

        if same_session {
            self.toggle_diff(cx);
            return;
        }

        if self.right_dock == RightDockMode::HtmlPreview {
            self.preview.update(cx, |preview, cx| preview.close(cx));
        }
        self.select_session(machine_id, session_id, cx);
        self.right_dock = RightDockMode::Diff;
        self.refresh_active_diff();
        cx.notify();
    }

    /// Toggles the lazy HTML preview pane. Closing drops the native webview immediately.
    pub fn toggle_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.right_dock == RightDockMode::HtmlPreview {
            self.preview.update(cx, |preview, cx| preview.close(cx));
            self.right_dock = RightDockMode::Closed;
            cx.notify();
            return;
        }

        let (title, html) = self.build_preview_document();
        self.preview.update(cx, |preview, cx| {
            preview.open_html(title, html, window, cx);
        });
        self.right_dock = RightDockMode::HtmlPreview;
        cx.notify();
    }

    /// Flips between the dark and light achromatic Calm + Diri palettes.
    pub fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.dark = !self.dark;
        apply_beep_theme(self.dark, cx);
        cx.notify();
    }

    fn refresh_active_diff(&self) {
        if let Some(detail) = self.controller.open_session()
            && let Some(cwd) = detail.row.cwd
            && cwd.exists()
        {
            self.controller.refresh_diff(cwd);
        }
    }

    fn handle_controller_events(&mut self, events: &[AppEvent], cx: &mut Context<Self>) {
        let mut should_scroll_bottom = false;

        for event in events {
            match event {
                AppEvent::SessionsChanged => {
                    self.sync_selection_from_controller(cx);
                }
                AppEvent::TranscriptUpdated {
                    machine_id,
                    session_id,
                } => {
                    self.sync_selection_from_controller(cx);
                    if self.machine_id.as_deref() == Some(machine_id.as_str())
                        && self.session_id.as_deref() == Some(session_id.as_str())
                    {
                        should_scroll_bottom = true;
                    }
                }
                AppEvent::Error(message) => {
                    self.last_error = Some(message.clone());
                }
                AppEvent::MeshStatusChanged(_)
                | AppEvent::ProjectsChanged
                | AppEvent::MachinesChanged
                | AppEvent::DiffUpdated { .. }
                | AppEvent::Notice(_) => {}
            }
        }

        if should_scroll_bottom {
            self.chat_scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    fn sync_selection_from_controller(&mut self, cx: &mut Context<Self>) {
        if self.new_session_mode {
            return;
        }

        if let Some(open) = self.controller.open_session() {
            let changed = self.machine_id.as_deref() != Some(open.row.machine_id.as_str())
                || self.session_id.as_deref() != Some(open.row.id.as_str());
            self.machine_id = Some(open.row.machine_id.clone());
            self.session_id = Some(open.row.id.clone());
            if open.row.project_id.is_some() {
                self.project_id = open.row.project_id;
            }
            if changed {
                self.composer.update(cx, |composer, cx| {
                    composer.set_target(
                        ComposerTarget::Existing {
                            machine_id: open.row.machine_id,
                            session_id: open.row.id,
                        },
                        cx,
                    );
                });
            }
            return;
        }

        if self.session_id.is_none()
            && let Some(first) = self.controller.sessions().into_iter().next()
        {
            self.select_session(first.machine_id, first.id, cx);
        }
    }

    fn build_preview_document(&self) -> (String, String) {
        let (bg, fg, muted, border) = if self.dark {
            ("#171717", "#E7E7E7", "#8E8E93", "#262626")
        } else {
            ("#FAFAFA", "#18181B", "#636366", "#E4E4E7")
        };

        let (title, body_text) = match self.controller.open_session() {
            Some(detail) => {
                let latest = detail
                    .entries
                    .last()
                    .map(|e| e.markdown.clone())
                    .unwrap_or_else(|| "No transcript output yet.".to_owned());
                (detail.row.title, latest)
            }
            None => (
                "Preview".to_owned(),
                "Open a session to preview rendered HTML artifacts.".to_owned(),
            ),
        };

        let escaped_title = escape_html(&title);
        let escaped_body = escape_html(&body_text);
        let html = format!(
            "<!doctype html><html><head><meta charset='utf-8'><style>\
            body{{margin:0;padding:24px;background:{bg};color:{fg};\
            font-family:-apple-system,BlinkMacSystemFont,'Inter',sans-serif;line-height:1.6;}}\
            h1{{font-size:15px;font-weight:500;margin:0 0 12px 0;padding-bottom:10px;\
            border-bottom:1px solid {border};}}\
            pre{{white-space:pre-wrap;font-size:13px;color:{muted};margin:0;}}\
            </style></head><body><h1>{escaped_title}</h1><pre>{escaped_body}</pre></body></html>"
        );
        (title, html)
    }
}

impl Render for BeepWorkspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let banner = self.controller.banner();
        let machines = self.controller.machines();
        let projects = self.controller.projects();
        let sessions = self.controller.sessions();
        let open_session = self.controller.open_session();
        let open_diff = self.controller.open_diff();
        let search_query = self.search_input.read(cx).value().to_string();

        let draft_project_name = self.project_id.as_deref().and_then(|pid| {
            projects
                .iter()
                .find(|p| p.id == pid)
                .map(|p| p.name.as_str())
        });

        let workspace = cx.entity().downgrade();
        let sidebar_handlers = SidebarHandlers {
            on_new_session: Rc::new({
                let workspace = workspace.clone();
                move |_, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        this.enter_new_session_mode(None, cx);
                    });
                }
            }),
            on_select_project: Rc::new({
                let workspace = workspace.clone();
                move |project_id, _, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        this.enter_new_session_mode(project_id, cx);
                    });
                }
            }),
            on_select_session: Rc::new({
                let workspace = workspace.clone();
                move |machine_id, session_id, _, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        this.select_session(machine_id, session_id, cx);
                    });
                }
            }),
            on_toggle_diff: Rc::new({
                let workspace = workspace.clone();
                move |machine_id, session_id, _, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        this.toggle_diff_for_session(machine_id, session_id, cx);
                    });
                }
            }),
            on_toggle_theme: Rc::new({
                let workspace = workspace.clone();
                move |_, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        this.toggle_theme(cx);
                    });
                }
            }),
        };

        let selected_session = self.machine_id.as_deref().zip(self.session_id.as_deref());

        let sidebar = render_sidebar(SidebarProps {
            search_input: &self.search_input,
            search_query: &search_query,
            projects: &projects,
            sessions: &sessions,
            banner: &banner,
            machines: &machines,
            selected_session,
            selected_project: self.project_id.as_deref(),
            new_session_mode: self.new_session_mode,
            diff_open: self.right_dock == RightDockMode::Diff,
            palette: &palette,
            handlers: sidebar_handlers,
        });

        let chat_handlers = ChatPaneHandlers {
            on_toggle_diff: Rc::new({
                let workspace = workspace.clone();
                move |_, cx| {
                    let _ = workspace.update(cx, |this, cx| this.toggle_diff(cx));
                }
            }),
            on_toggle_preview: Rc::new({
                let workspace = workspace.clone();
                move |window, cx| {
                    let _ = workspace.update(cx, |this, cx| this.toggle_preview(window, cx));
                }
            }),
            on_toggle_todos: Rc::new({
                let workspace = workspace.clone();
                move |_, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        this.todos_expanded = !this.todos_expanded;
                        cx.notify();
                    });
                }
            }),
            on_show_all_entries: Rc::new({
                let workspace = workspace.clone();
                move |_, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        this.show_all_entries = true;
                        cx.notify();
                    });
                }
            }),
            on_dismiss_error: Rc::new({
                let workspace = workspace.clone();
                move |_, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        this.last_error = None;
                        cx.notify();
                    });
                }
            }),
        };

        let chat_pane = render_chat_pane(ChatPaneProps {
            detail: open_session.as_ref(),
            draft_project_name,
            new_session_mode: self.new_session_mode,
            diff_open: self.right_dock == RightDockMode::Diff,
            preview_open: self.right_dock == RightDockMode::HtmlPreview,
            todos_expanded: self.todos_expanded,
            show_all_entries: self.show_all_entries,
            last_error: self.last_error.as_deref(),
            scroll_handle: &self.chat_scroll,
            composer_element: self.composer.clone().into_any_element(),
            palette: &palette,
            handlers: chat_handlers,
        });

        let mut layout = div()
            .size_full()
            .bg(palette.sheet)
            .text_color(palette.fg)
            .flex()
            .flex_row()
            .overflow_hidden()
            .child(sidebar)
            .child(chat_pane);

        match self.right_dock {
            RightDockMode::Closed => {}
            RightDockMode::Diff => {
                layout = layout.child(
                    div()
                        .w(px(RIGHT_DOCK_WIDTH_PX))
                        .flex_shrink_0()
                        .h_full()
                        .child(render_diff_pane(open_diff.as_ref(), &palette)),
                );
            }
            RightDockMode::HtmlPreview => {
                layout = layout.child(
                    div()
                        .w(px(RIGHT_DOCK_WIDTH_PX))
                        .flex_shrink_0()
                        .h_full()
                        .child(self.preview.clone()),
                );
            }
        }

        layout
    }
}

fn project_cwd(controller: &ControllerHandle, project_id: Option<&str>) -> Option<PathBuf> {
    let pid = project_id?;
    controller
        .projects()
        .into_iter()
        .find(|p| p.id == pid)
        .and_then(|p| p.local_path)
}

fn escape_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::escape_html;

    #[test]
    fn escapes_html_special_characters() {
        assert_eq!(
            escape_html("<script>\"a\" & 'b'</script>"),
            "&lt;script&gt;&quot;a&quot; &amp; &#39;b&#39;&lt;/script&gt;"
        );
    }
}
