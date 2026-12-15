//! Root 3-pane GPUI workspace (`Sidebar | MainScreen | optional RightDock`)
//! plus instant `Cmd+K` / `Ctrl+K` Command Palette overlay.
//!
//! Subscribes to `AppController` events through an async channel and only calls
//! `cx.notify()` when state actually changes (0 fps while idle).

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use beep_app::state::SendPromptRequest;
use beep_app::{AppEvent, ControllerHandle};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{
    AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, RenderImage, ScrollHandle, Styled as _, Subscription,
    Window, div, px,
};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::chat_pane::{ChatPaneHandlers, ChatPaneProps, render_chat_pane};
use crate::composer::{Composer, ComposerEvent, ComposerTarget};
use crate::diff_view::render_diff_pane;
use crate::home_view::{HomeViewHandlers, HomeViewProps, render_home_view};
use crate::machines_view::{MachinesViewProps, render_machines_view};
use crate::openui_view::OpenUiAction;
use crate::palette_view::{CommandPalette, PaletteCommand, PaletteEvent};
use crate::pdf_view::PdfPreviewPane;
use crate::platform::{Autostart, SavedWindowBounds, open_external, send_notification};
use crate::projects_view::{ProjectsViewProps, render_projects_view};
use crate::settings_view::{
    SettingsHandlers, SettingsState, SettingsViewProps, render_settings_view,
};
pub use crate::sidebar::MainScreen;
use crate::sidebar::{SidebarHandlers, SidebarProps, render_sidebar};
use crate::svg_view::{SvgPreviewPane, qr_render_image};
use crate::terminal::{TerminalPane, TerminalPaneEvent};
use crate::theme::{BeepPalette, apply_beep_theme};
use crate::viewer_3d::Viewer3dPane;
use crate::webview::LazyHtmlPreview;

/// Fixed width of the optional right dock (`Diff`, `Terminal`, or native/HTML previews).
pub const RIGHT_DOCK_WIDTH_PX: f32 = 440.0;

/// Raster resolution (2x `132px` slot) used for crisp HiDPI mesh pairing QR codes.
const PAIRING_QR_RASTER_PX: u32 = 264;

/// Active panel mounted in the optional right dock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RightDockMode {
    #[default]
    Closed,
    Diff,
    Terminal,
    HtmlPreview,
    PdfPreview,
    Model3dPreview,
    SvgPreview,
}

/// Root 3-pane Beep workspace view.
pub struct BeepWorkspace {
    controller: ControllerHandle,
    screen: MainScreen,
    projects_view_selection: Option<String>,
    machine_id: Option<String>,
    session_id: Option<String>,
    project_id: Option<String>,
    right_dock: RightDockMode,
    terminal: Entity<TerminalPane>,
    preview: Entity<LazyHtmlPreview>,
    pdf_preview: Entity<PdfPreviewPane>,
    model_3d_preview: Entity<Viewer3dPane>,
    svg_preview: Entity<SvgPreviewPane>,
    palette_modal: Entity<CommandPalette>,
    composer: Entity<Composer>,
    search_input: Entity<InputState>,
    chat_scroll: ScrollHandle,
    focus_handle: FocusHandle,
    pairing_ticket: Option<String>,
    pairing_qr: Option<Arc<RenderImage>>,
    settings: SettingsState,
    autostart: Option<Autostart>,
    todos_expanded: bool,
    show_all_entries: bool,
    dark: bool,
    new_session_mode: bool,
    last_error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for BeepWorkspace {
    fn focus_handle(&self, _cx: &gpui_kit::App) -> FocusHandle {
        self.focus_handle.clone()
    }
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
        let initial_screen = if initial_open.is_some() {
            MainScreen::Session
        } else {
            MainScreen::Home
        };
        let initial_machine = initial_open.as_ref().map(|d| d.row.machine_id.clone());
        let initial_session = initial_open.as_ref().map(|d| d.row.id.clone());
        let initial_project = initial_open
            .as_ref()
            .and_then(|d| d.row.project_id.clone())
            .or_else(|| controller.projects().into_iter().next().map(|p| p.id));

        let initial_cwd = initial_open
            .as_ref()
            .and_then(|d| d.row.cwd.clone())
            .filter(|p| p.exists())
            .or_else(|| project_cwd(&controller, initial_project.as_deref()));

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

        let dark = BeepPalette::current(cx).dark;
        let autostart = match Autostart::new() {
            Ok(auto) => Some(auto),
            Err(err) => {
                tracing::debug!("autostart unavailable: {err:#}");
                None
            }
        };
        let mut settings = SettingsState::new(dark, controller.paths().root().to_path_buf());
        if let Some(ref auto) = autostart
            && let Ok(enabled) = auto.is_enabled()
        {
            settings.launch_at_login = enabled;
        }

        let terminal = cx.new(|cx| TerminalPane::new_idle(initial_cwd, cx));
        let preview = cx.new(|_| LazyHtmlPreview::new());
        let pdf_preview = cx.new(|_| PdfPreviewPane::new());
        let model_3d_preview = cx.new(|_| Viewer3dPane::new());
        let svg_preview = cx.new(|_| SvgPreviewPane::new());
        let palette_modal = cx.new(|cx| CommandPalette::new(window, cx));
        let composer = cx.new(|cx| Composer::new(controller.clone(), initial_target, window, cx));
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter sessions..."));
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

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
                    this.screen = MainScreen::Session;
                    this.new_session_mode = false;
                    this.sync_selection_from_controller(cx);
                    this.chat_scroll.scroll_to_bottom();
                    cx.notify();
                }
            },
        ));

        subscriptions.push(cx.subscribe_in(
            &palette_modal,
            window,
            |this, _palette, event: &PaletteEvent, window, cx| match event {
                PaletteEvent::Execute(command) => {
                    this.execute_palette_command(command.clone(), window, cx);
                }
                PaletteEvent::Dismissed => {
                    this.focus_handle.focus(window, cx);
                    cx.notify();
                }
            },
        ));

        subscriptions.push(cx.subscribe(
            &terminal,
            |this, _term, event: &TerminalPaneEvent, cx| match event {
                TerminalPaneEvent::Closed => {
                    if this.right_dock == RightDockMode::Terminal {
                        this.right_dock = RightDockMode::Closed;
                        cx.notify();
                    }
                }
                TerminalPaneEvent::Restarted | TerminalPaneEvent::Exited(_) => {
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

        subscriptions.push(cx.observe(&pdf_preview, |this, pane, cx| {
            if this.right_dock == RightDockMode::PdfPreview && !pane.read(cx).is_open() {
                this.right_dock = RightDockMode::Closed;
                cx.notify();
            }
        }));

        subscriptions.push(cx.observe(&model_3d_preview, |this, pane, cx| {
            if this.right_dock == RightDockMode::Model3dPreview && !pane.read(cx).is_open() {
                this.right_dock = RightDockMode::Closed;
                cx.notify();
            }
        }));

        subscriptions.push(cx.observe(&svg_preview, |this, pane, cx| {
            if this.right_dock == RightDockMode::SvgPreview && !pane.read(cx).is_open() {
                this.right_dock = RightDockMode::Closed;
                cx.notify();
            }
        }));

        subscriptions.push(cx.observe_window_bounds(window, |this, window, _cx| {
            let bounds = SavedWindowBounds::from_gpui(window.window_bounds());
            if let Err(err) = bounds.save(this.controller.paths().root()) {
                tracing::debug!("failed to persist GPUI window bounds: {err:#}");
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
            screen: initial_screen,
            projects_view_selection: None,
            machine_id: initial_machine,
            session_id: initial_session,
            project_id: initial_project,
            right_dock: RightDockMode::Closed,
            terminal,
            preview,
            pdf_preview,
            model_3d_preview,
            svg_preview,
            palette_modal,
            composer,
            search_input,
            chat_scroll: ScrollHandle::new(),
            focus_handle,
            pairing_ticket: None,
            pairing_qr: None,
            settings,
            autostart,
            todos_expanded: false,
            show_all_entries: false,
            dark,
            new_session_mode: initial_open.is_none(),
            last_error: None,
            _subscriptions: subscriptions,
        }
    }

    /// Active primary screen (`Home`, `Projects`, `Session`, `Machines`, or `Settings`).
    pub const fn active_screen(&self) -> MainScreen {
        self.screen
    }

    /// Active optional right dock mode.
    pub const fn right_dock_mode(&self) -> RightDockMode {
        self.right_dock
    }

    /// Switches to a top-level `MainScreen`.
    pub fn navigate(&mut self, screen: MainScreen, cx: &mut Context<Self>) {
        if screen == MainScreen::Projects {
            self.projects_view_selection = None;
        }
        self.screen = screen;
        cx.notify();
    }

    /// Opens a single project's scoped session view inside `MainScreen::Projects`.
    pub fn open_project_view(&mut self, project_id: String, cx: &mut Context<Self>) {
        self.project_id = Some(project_id.clone());
        self.projects_view_selection = Some(project_id);
        self.screen = MainScreen::Projects;
        cx.notify();
    }

    /// Toggles the instant `Cmd+K` / `Ctrl+K` Command Palette overlay.
    pub fn toggle_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let projects = self.controller.projects();
        let sessions = self.controller.sessions();
        let closing = self.palette_modal.read(cx).is_open();
        self.palette_modal.update(cx, |palette, cx| {
            palette.toggle(projects, sessions, window, cx);
        });
        if closing {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    /// Executes any [`PaletteCommand`] emitted by [`CommandPalette`].
    pub fn execute_palette_command(
        &mut self,
        command: PaletteCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            PaletteCommand::NewSession => {
                self.enter_new_session_mode(None, cx);
            }
            PaletteCommand::ToggleTheme => {
                self.toggle_theme(cx);
                self.focus_handle.focus(window, cx);
            }
            PaletteCommand::OpenHome => {
                self.navigate(MainScreen::Home, cx);
                self.focus_handle.focus(window, cx);
            }
            PaletteCommand::OpenProjects => {
                self.projects_view_selection = None;
                self.navigate(MainScreen::Projects, cx);
                self.focus_handle.focus(window, cx);
            }
            PaletteCommand::OpenMachines => {
                self.navigate(MainScreen::Machines, cx);
                self.focus_handle.focus(window, cx);
            }
            PaletteCommand::OpenSettings => {
                self.navigate(MainScreen::Settings, cx);
                self.focus_handle.focus(window, cx);
            }
            PaletteCommand::ToggleTerminal => {
                self.toggle_terminal(window, cx);
            }
            PaletteCommand::ToggleChanges => {
                self.toggle_diff(cx);
                self.focus_handle.focus(window, cx);
            }
            PaletteCommand::SelectProject { project_id } => {
                self.open_project_view(project_id, cx);
                self.focus_handle.focus(window, cx);
            }
            PaletteCommand::SelectSession {
                machine_id,
                session_id,
            } => {
                self.select_session(machine_id, session_id, cx);
                self.focus_handle.focus(window, cx);
            }
        }
    }

    /// Selects an existing session and loads its transcript and diff asynchronously.
    pub fn select_session(
        &mut self,
        machine_id: String,
        session_id: String,
        cx: &mut Context<Self>,
    ) {
        self.screen = MainScreen::Session;
        self.new_session_mode = false;
        self.show_all_entries = false;
        self.todos_expanded = false;
        self.machine_id = Some(machine_id.clone());
        self.session_id = Some(session_id.clone());

        let mut session_cwd = None;
        if let Some(row) = self
            .controller
            .sessions()
            .into_iter()
            .find(|s| s.machine_id == machine_id && s.id == session_id)
        {
            self.project_id = row.project_id;
            session_cwd = row.cwd;
        }

        if let Some(cwd) = session_cwd.filter(|p| p.exists()) {
            self.terminal.update(cx, |term, _| term.set_cwd(Some(cwd)));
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

        self.screen = MainScreen::Session;
        self.new_session_mode = true;
        let target_project = self.project_id.clone();
        let cwd = project_cwd(&self.controller, target_project.as_deref());
        if let Some(ref dir) = cwd
            && dir.exists()
        {
            self.terminal
                .update(cx, |term, _| term.set_cwd(Some(dir.clone())));
        }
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
        if self.right_dock == RightDockMode::Diff {
            self.switch_right_dock(RightDockMode::Closed, cx);
        } else {
            self.switch_right_dock(RightDockMode::Diff, cx);
            self.refresh_active_diff();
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
        let same_session = self.screen == MainScreen::Session
            && !self.new_session_mode
            && self.machine_id.as_deref() == Some(machine_id.as_str())
            && self.session_id.as_deref() == Some(session_id.as_str());

        if same_session {
            self.toggle_diff(cx);
            return;
        }

        self.switch_right_dock(RightDockMode::Closed, cx);
        self.select_session(machine_id, session_id, cx);
        self.right_dock = RightDockMode::Diff;
        self.refresh_active_diff();
        cx.notify();
    }

    /// Toggles the native terminal pane (`Ghostty VT` on macOS, `Alacritty VT` on Linux),
    /// targeting the open session's working directory when available.
    pub fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.right_dock == RightDockMode::Terminal {
            self.switch_right_dock(RightDockMode::Closed, cx);
            self.focus_handle.focus(window, cx);
            cx.notify();
            return;
        }

        let cwd = self.active_session_cwd();
        self.switch_right_dock(RightDockMode::Terminal, cx);
        self.terminal.update(cx, |term, cx| {
            term.open(cwd, cx);
            term.focus(window, cx);
        });
        cx.notify();
    }

    /// Toggles the lazy HTML preview pane. Closing drops the native webview immediately.
    pub fn toggle_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.right_dock == RightDockMode::HtmlPreview {
            self.switch_right_dock(RightDockMode::Closed, cx);
            cx.notify();
            return;
        }

        self.switch_right_dock(RightDockMode::HtmlPreview, cx);
        let (title, html) = self.build_preview_document();
        self.preview.update(cx, |preview, cx| {
            preview.open_html(title, html, window, cx);
        });
        cx.notify();
    }

    /// Opens a `.pdf` document in the native zero-webview `PdfPreviewPane`.
    pub fn open_pdf_preview(&mut self, path: impl AsRef<Path>, cx: &mut Context<Self>) {
        let path_buf = path.as_ref().to_path_buf();
        self.switch_right_dock(RightDockMode::PdfPreview, cx);
        self.pdf_preview
            .update(cx, |pane, cx| pane.open_file(path_buf, cx));
        cx.notify();
    }

    /// Opens a `.glb`, `.gltf`, `.obj`, or `.stl` mesh in the native `Viewer3dPane`.
    pub fn open_model_3d_preview(&mut self, path: impl AsRef<Path>, cx: &mut Context<Self>) {
        let path_buf = path.as_ref().to_path_buf();
        self.switch_right_dock(RightDockMode::Model3dPreview, cx);
        self.model_3d_preview
            .update(cx, |pane, cx| pane.open_file(path_buf, cx));
        cx.notify();
    }

    /// Opens an `.svg` vector document in the native zero-webview `SvgPreviewPane`.
    pub fn open_svg_preview(&mut self, path: impl AsRef<Path>, cx: &mut Context<Self>) {
        let path_buf = path.as_ref().to_path_buf();
        self.switch_right_dock(RightDockMode::SvgPreview, cx);
        self.svg_preview
            .update(cx, |pane, cx| pane.open_file(path_buf, cx));
        cx.notify();
    }

    /// Routes a clicked Markdown hyperlink or relative artifact path to the appropriate native
    /// preview dock (`PdfPreview`, `Model3dPreview`, `SvgPreview`, `HtmlPreview`), `beep://`
    /// session link, or external OS handler.
    pub fn open_markdown_link(
        &mut self,
        raw_link: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let trimmed = raw_link.trim();
        if trimmed.is_empty() {
            return;
        }

        if let Some(rest) = trimmed.strip_prefix("beep://session/") {
            let (sess, mach) = match rest.split_once('@') {
                Some((s, m)) => (s.trim(), Some(m.trim())),
                None => (rest.trim(), None),
            };
            if let Some(row) = self.controller.sessions().into_iter().find(|r| {
                r.id == sess && mach.is_none_or(|m| r.machine_id == m || r.machine_name == m)
            }) {
                self.select_session(row.machine_id, row.id, cx);
            }
            return;
        }

        if trimmed.starts_with("http://")
            || trimmed.starts_with("https://")
            || trimmed.starts_with("mailto:")
        {
            if let Err(err) = open_external(trimmed) {
                self.last_error = Some(format!("{err}"));
                cx.notify();
            }
            return;
        }

        let clean_rel = strip_line_anchor(trimmed);
        let candidate = Path::new(clean_rel);
        let resolved = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else if let Some(base) = self.active_session_cwd() {
            base.join(candidate)
        } else {
            candidate.to_path_buf()
        };

        let ext = resolved
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);

        match ext.as_deref() {
            Some("pdf") => {
                self.open_pdf_preview(resolved, cx);
            }
            Some("glb" | "gltf" | "obj" | "stl") => {
                self.open_model_3d_preview(resolved, cx);
            }
            Some("svg") => {
                self.open_svg_preview(resolved, cx);
            }
            Some("html" | "htm") => match std::fs::read_to_string(&resolved) {
                Ok(html) => {
                    let title = resolved
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("Preview")
                        .to_owned();
                    self.switch_right_dock(RightDockMode::HtmlPreview, cx);
                    self.preview
                        .update(cx, |preview, cx| preview.open_html(title, html, window, cx));
                    cx.notify();
                }
                Err(err) => {
                    self.last_error = Some(format!("Failed to read {}: {err}", resolved.display()));
                    cx.notify();
                }
            },
            _ => {
                if let Err(err) = open_external(&resolved.to_string_lossy()) {
                    self.last_error = Some(format!("{err}"));
                    cx.notify();
                }
            }
        }
    }

    /// Requests a fresh mesh pairing ticket and rasterizes its QR code natively via `resvg`.
    pub fn request_pairing_qr(&mut self, cx: &mut Context<Self>) {
        let rx = self.controller.mint_pairing_ticket();
        cx.spawn(async move |weak, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                match outcome {
                    Ok(ticket) => match qr_render_image(&ticket, PAIRING_QR_RASTER_PX, this.dark) {
                        Ok(image) => {
                            this.pairing_ticket = Some(ticket);
                            this.pairing_qr = Some(image);
                        }
                        Err(err) => {
                            this.last_error = Some(format!("{err:#}"));
                        }
                    },
                    Err(err) => {
                        this.last_error = Some(format!("{err:#}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Flips between the dark and light achromatic Calm + Diri palettes.
    pub fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.set_dark_theme(!self.dark, cx);
    }

    /// Sets the active dark/light Calm + Diri palette and refreshes theme-sensitive textures.
    pub fn set_dark_theme(&mut self, dark: bool, cx: &mut Context<Self>) {
        if self.dark == dark {
            return;
        }
        self.dark = dark;
        self.settings.dark_theme = dark;
        apply_beep_theme(dark, cx);

        if let Some(ticket) = self.pairing_ticket.as_deref()
            && let Ok(image) = qr_render_image(ticket, PAIRING_QR_RASTER_PX, dark)
        {
            self.pairing_qr = Some(image);
        }
        cx.notify();
    }

    fn set_launch_at_login(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.autostart.is_none() {
            self.autostart = Autostart::new().ok();
        }
        match &self.autostart {
            Some(auto) => match auto.set_enabled(enabled) {
                Ok(()) => {
                    self.settings.launch_at_login = enabled;
                }
                Err(err) => {
                    tracing::warn!("failed to toggle launch at login: {err:#}");
                    self.last_error = Some(format!("{err}"));
                }
            },
            None => {
                self.last_error =
                    Some("OS login autostart is unavailable in this environment.".to_owned());
            }
        }
        cx.notify();
    }

    fn switch_right_dock(&mut self, next: RightDockMode, cx: &mut Context<Self>) {
        if self.right_dock == next {
            return;
        }
        match self.right_dock {
            RightDockMode::HtmlPreview => {
                self.preview.update(cx, |preview, cx| preview.close(cx));
            }
            RightDockMode::PdfPreview => {
                self.pdf_preview.update(cx, |pane, cx| pane.close(cx));
            }
            RightDockMode::Model3dPreview => {
                self.model_3d_preview.update(cx, |pane, cx| pane.close(cx));
            }
            RightDockMode::SvgPreview => {
                self.svg_preview.update(cx, |pane, cx| pane.close(cx));
            }
            RightDockMode::Closed | RightDockMode::Diff | RightDockMode::Terminal => {}
        }
        self.right_dock = next;
    }

    fn active_session_cwd(&self) -> Option<PathBuf> {
        if !self.new_session_mode
            && let Some(detail) = self.controller.open_session()
            && let Some(cwd) = detail.row.cwd
            && cwd.exists()
        {
            return Some(cwd);
        }
        project_cwd(&self.controller, self.project_id.as_deref()).filter(|p| p.exists())
    }

    fn refresh_active_diff(&self) {
        if let Some(cwd) = self.active_session_cwd() {
            self.controller.refresh_diff(cwd);
        }
    }

    fn handle_openui_action(&mut self, action: OpenUiAction, cx: &mut Context<Self>) {
        let prompt = if action.prompt.trim().is_empty() {
            action.label
        } else {
            action.prompt
        };
        if let (Some(machine_id), Some(session_id)) =
            (self.machine_id.clone(), self.session_id.clone())
            && !self.new_session_mode
        {
            self.controller.send_prompt(SendPromptRequest {
                machine_id,
                session_id,
                text: prompt,
            });
            self.chat_scroll.scroll_to_bottom();
            cx.notify();
        }
    }

    fn handle_root_key_capture(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let cmd_or_ctrl = (ks.modifiers.platform && !ks.modifiers.control)
            || (ks.modifiers.control && !ks.modifiers.platform);
        if cmd_or_ctrl
            && !ks.modifiers.alt
            && !ks.modifiers.shift
            && ks.key.eq_ignore_ascii_case("k")
        {
            window.prevent_default();
            cx.stop_propagation();
            self.toggle_command_palette(window, cx);
        }
    }

    fn handle_controller_events(&mut self, events: &[AppEvent], cx: &mut Context<Self>) {
        let mut should_scroll_bottom = false;
        let mut catalog_changed = false;

        for event in events {
            match event {
                AppEvent::SessionsChanged => {
                    catalog_changed = true;
                    self.sync_selection_from_controller(cx);
                }
                AppEvent::ProjectsChanged => {
                    catalog_changed = true;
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
                AppEvent::Notice(message) => {
                    if self.settings.agent_notifications {
                        let _ = send_notification("Beep", message);
                    }
                }
                AppEvent::Error(message) => {
                    self.last_error = Some(message.clone());
                }
                AppEvent::MeshStatusChanged(_)
                | AppEvent::MachinesChanged
                | AppEvent::DiffUpdated { .. } => {}
            }
        }

        if catalog_changed && self.palette_modal.read(cx).is_open() {
            let projects = self.controller.projects();
            let sessions = self.controller.sessions();
            self.palette_modal.update(cx, |palette, cx| {
                palette.set_catalog(projects, sessions, cx);
            });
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
                if let Some(cwd) = open.row.cwd.filter(|p| p.exists()) {
                    self.terminal.update(cx, |term, _| term.set_cwd(Some(cwd)));
                }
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
            self.machine_id = Some(first.machine_id.clone());
            self.session_id = Some(first.id.clone());
            if self.project_id.is_none() {
                self.project_id = first.project_id;
            }
            self.controller.select_session(first.machine_id, first.id);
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
            on_navigate: Rc::new({
                let workspace = workspace.clone();
                move |screen, _, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        this.navigate(screen, cx);
                    });
                }
            }),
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
                        if let Some(pid) = project_id {
                            this.open_project_view(pid, cx);
                        } else {
                            this.enter_new_session_mode(None, cx);
                        }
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
            active_screen: self.screen,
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

        let center_pane = match self.screen {
            MainScreen::Home => render_home_view(HomeViewProps {
                sessions: &sessions,
                palette: &palette,
                handlers: HomeViewHandlers {
                    on_open_session: Rc::new({
                        let workspace = workspace.clone();
                        move |machine_id, session_id, _, cx| {
                            let _ = workspace.update(cx, |this, cx| {
                                this.select_session(machine_id, session_id, cx);
                            });
                        }
                    }),
                    on_new_session: Rc::new({
                        let workspace = workspace.clone();
                        move |_, cx| {
                            let _ = workspace.update(cx, |this, cx| {
                                this.enter_new_session_mode(None, cx);
                            });
                        }
                    }),
                },
            }),
            MainScreen::Projects => {
                let scoped_project = self
                    .projects_view_selection
                    .as_deref()
                    .and_then(|pid| projects.iter().find(|p| p.id == pid));

                render_projects_view(ProjectsViewProps {
                    projects: &projects,
                    sessions: &sessions,
                    selected_project: scoped_project,
                    palette: &palette,
                    on_select_project: Rc::new({
                        let workspace = workspace.clone();
                        move |project_id, _, cx| {
                            let _ = workspace.update(cx, |this, cx| {
                                this.open_project_view(project_id, cx);
                            });
                        }
                    }),
                    on_back_to_projects: Some(Rc::new({
                        let workspace = workspace.clone();
                        move |_, cx| {
                            let _ = workspace.update(cx, |this, cx| {
                                this.projects_view_selection = None;
                                cx.notify();
                            });
                        }
                    })),
                    on_new_session: Some(Rc::new({
                        let workspace = workspace.clone();
                        move |project_id, _, cx| {
                            let _ = workspace.update(cx, |this, cx| {
                                this.enter_new_session_mode(project_id, cx);
                            });
                        }
                    })),
                    on_open_session: Some(Rc::new({
                        let workspace = workspace.clone();
                        move |machine_id, session_id, _, cx| {
                            let _ = workspace.update(cx, |this, cx| {
                                this.select_session(machine_id, session_id, cx);
                            });
                        }
                    })),
                })
            }
            MainScreen::Session => {
                let chat_handlers = ChatPaneHandlers {
                    on_toggle_diff: Rc::new({
                        let workspace = workspace.clone();
                        move |_, cx| {
                            let _ = workspace.update(cx, |this, cx| this.toggle_diff(cx));
                        }
                    }),
                    on_toggle_terminal: Rc::new({
                        let workspace = workspace.clone();
                        move |window, cx| {
                            let _ =
                                workspace.update(cx, |this, cx| this.toggle_terminal(window, cx));
                        }
                    }),
                    on_toggle_preview: Rc::new({
                        let workspace = workspace.clone();
                        move |window, cx| {
                            let _ =
                                workspace.update(cx, |this, cx| this.toggle_preview(window, cx));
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
                    on_openui_action: Some(Rc::new({
                        let workspace = workspace.clone();
                        move |action, _, cx| {
                            let _ = workspace
                                .update(cx, |this, cx| this.handle_openui_action(action, cx));
                        }
                    })),
                    on_link_click: Some(Arc::new({
                        let workspace = workspace.clone();
                        move |url: &str, window, cx| {
                            let target = url.to_owned();
                            let _ = workspace.update(cx, |this, cx| {
                                this.open_markdown_link(&target, window, cx);
                            });
                        }
                    })),
                };

                render_chat_pane(ChatPaneProps {
                    detail: open_session.as_ref(),
                    draft_project_name,
                    new_session_mode: self.new_session_mode,
                    diff_open: self.right_dock == RightDockMode::Diff,
                    terminal_open: self.right_dock == RightDockMode::Terminal,
                    preview_open: self.right_dock == RightDockMode::HtmlPreview,
                    todos_expanded: self.todos_expanded,
                    show_all_entries: self.show_all_entries,
                    last_error: self.last_error.as_deref(),
                    scroll_handle: &self.chat_scroll,
                    composer_element: self.composer.clone().into_any_element(),
                    palette: &palette,
                    handlers: chat_handlers,
                })
            }
            MainScreen::Machines => render_machines_view(MachinesViewProps {
                machines: &machines,
                banner: Some(&banner),
                pairing_qr: self.pairing_qr.clone(),
                pairing_ticket: self.pairing_ticket.as_deref(),
                on_request_pairing: Some(Rc::new({
                    let workspace = workspace.clone();
                    move |_, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            this.request_pairing_qr(cx);
                        });
                    }
                })),
                palette: &palette,
            }),
            MainScreen::Settings => render_settings_view(SettingsViewProps {
                state: &self.settings,
                palette: &palette,
                handlers: SettingsHandlers {
                    on_set_dark_theme: Rc::new({
                        let workspace = workspace.clone();
                        move |dark, _, cx| {
                            let _ = workspace.update(cx, |this, cx| {
                                this.set_dark_theme(dark, cx);
                            });
                        }
                    }),
                    on_toggle_launch_at_login: Rc::new({
                        let workspace = workspace.clone();
                        move |enabled, _, cx| {
                            let _ = workspace.update(cx, |this, cx| {
                                this.set_launch_at_login(enabled, cx);
                            });
                        }
                    }),
                    on_toggle_notifications: Rc::new({
                        let workspace = workspace.clone();
                        move |enabled, _, cx| {
                            let _ = workspace.update(cx, |this, cx| {
                                this.settings.agent_notifications = enabled;
                                cx.notify();
                            });
                        }
                    }),
                    on_open_data_folder: Some(Rc::new({
                        let workspace = workspace.clone();
                        move |folder, _, cx| {
                            if let Err(err) = open_external(&folder.to_string_lossy()) {
                                let _ = workspace.update(cx, |this, cx| {
                                    this.last_error = Some(format!("{err}"));
                                    cx.notify();
                                });
                            }
                        }
                    })),
                },
            }),
        };

        let mut panes = div()
            .size_full()
            .flex()
            .flex_row()
            .overflow_hidden()
            .child(sidebar)
            .child(center_pane);

        match self.right_dock {
            RightDockMode::Closed => {}
            RightDockMode::Diff => {
                panes = panes.child(
                    div()
                        .w(px(RIGHT_DOCK_WIDTH_PX))
                        .flex_shrink_0()
                        .h_full()
                        .child(render_diff_pane(open_diff.as_ref(), &palette)),
                );
            }
            RightDockMode::Terminal => {
                panes = panes.child(
                    div()
                        .w(px(RIGHT_DOCK_WIDTH_PX))
                        .flex_shrink_0()
                        .h_full()
                        .border_l_1()
                        .border_color(palette.border)
                        .child(self.terminal.clone()),
                );
            }
            RightDockMode::HtmlPreview => {
                panes = panes.child(
                    div()
                        .w(px(RIGHT_DOCK_WIDTH_PX))
                        .flex_shrink_0()
                        .h_full()
                        .child(self.preview.clone()),
                );
            }
            RightDockMode::PdfPreview => {
                panes = panes.child(
                    div()
                        .w(px(RIGHT_DOCK_WIDTH_PX))
                        .flex_shrink_0()
                        .h_full()
                        .child(self.pdf_preview.clone()),
                );
            }
            RightDockMode::Model3dPreview => {
                panes = panes.child(
                    div()
                        .w(px(RIGHT_DOCK_WIDTH_PX))
                        .flex_shrink_0()
                        .h_full()
                        .child(self.model_3d_preview.clone()),
                );
            }
            RightDockMode::SvgPreview => {
                panes = panes.child(
                    div()
                        .w(px(RIGHT_DOCK_WIDTH_PX))
                        .flex_shrink_0()
                        .h_full()
                        .child(self.svg_preview.clone()),
                );
            }
        }

        div()
            .id("beep-workspace-root")
            .relative()
            .size_full()
            .bg(palette.sheet)
            .text_color(palette.fg)
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(Self::handle_root_key_capture))
            .child(panes)
            .child(self.palette_modal.clone())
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

fn strip_line_anchor(raw: &str) -> &str {
    let without_hash = raw.split('#').next().unwrap_or(raw);
    if let Some((path, suffix)) = without_hash.rsplit_once(':')
        && !path.is_empty()
        && suffix.chars().all(|c| c.is_ascii_digit() || c == '-')
    {
        return path;
    }
    without_hash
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
    use super::{MainScreen, RightDockMode, escape_html, strip_line_anchor};

    #[test]
    fn escapes_html_special_characters() {
        assert_eq!(
            escape_html("<script>\"a\" & 'b'</script>"),
            "&lt;script&gt;&quot;a&quot; &amp; &#39;b&#39;&lt;/script&gt;"
        );
    }

    #[test]
    fn strips_line_and_fragment_anchors_from_file_links() {
        assert_eq!(strip_line_anchor("docs/spec.pdf#page=2"), "docs/spec.pdf");
        assert_eq!(strip_line_anchor("src/main.rs:42"), "src/main.rs");
        assert_eq!(strip_line_anchor("models/part.stl"), "models/part.stl");
    }

    #[test]
    fn navigation_and_dock_defaults_are_home_and_closed() {
        assert_eq!(MainScreen::default(), MainScreen::Home);
        assert_eq!(RightDockMode::default(), RightDockMode::Closed);
    }
}
