//! Native GPUI terminal emulator pane with event-driven PTY streaming (0 fps while idle),
//! Calm + Diri 36px header chrome, `IBM Plex Mono` styled text runs, cursor block,
//! focus/keyboard forwarding, and scrollback navigation.

use std::io::{Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

use beep_app::{ControllerHandle, TerminalInput, TerminalSummary};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use tokio::sync::mpsc::{Sender, unbounded_channel};

use crate::theme::{BeepPalette, RADIUS_SM, mono_font, sans_font};

use super::alacritty::AlacrittyVtEngine;
use super::engine::{
    CursorState, DEFAULT_CELL_HEIGHT_PX, DEFAULT_CELL_WIDTH_PX, DEFAULT_COLS, DEFAULT_ROWS,
    TermCursorShape, TermRow, TerminalEngine, TerminalSnapshot,
};
#[cfg(any(target_os = "macos", feature = "ghostty"))]
use super::ghostty::GhosttyVtEngine;

/// Instantiates the platform's default [`TerminalEngine`]:
/// - `GhosttyVtEngine` (`libghostty-vt`) on macOS or when compiled with `--features ghostty`.
/// - `AlacrittyVtEngine` (`alacritty_terminal`) as the pure-Rust fallback elsewhere.
#[must_use]
pub fn create_default_engine(cols: u16, rows: u16) -> Box<dyn TerminalEngine> {
    let cols = cols.max(2);
    let rows = rows.max(1);

    #[cfg(any(target_os = "macos", feature = "ghostty"))]
    if let Ok(engine) = GhosttyVtEngine::new(cols, rows) {
        return Box::new(engine);
    }

    Box::new(AlacrittyVtEngine::new(cols, rows))
}

/// Fixed height of the Calm + Diri terminal toolbar (`36px`).
pub const TERMINAL_HEADER_HEIGHT_PX: f32 = 36.0;

/// Monospace font size inside the terminal grid (`12.5px`).
pub const TERMINAL_FONT_SIZE_PX: f32 = 12.5;

/// Fixed row line height inside the terminal grid (`18px`).
pub const TERMINAL_LINE_HEIGHT_PX: f32 = 18.0;

/// Approximate `IBM Plex Mono` character advance at `12.5px` used for grid auto-resize.
const TERMINAL_CELL_ADVANCE_PX: f32 = 7.6;

/// Horizontal and vertical padding around the terminal cell grid (`10px` x `8px`).
const GRID_PAD_X_PX: f32 = 10.0;
const GRID_PAD_Y_PX: f32 = 8.0;

/// Lifecycle events emitted by [`TerminalPane`] to its parent workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalPaneEvent {
    /// User clicked the Close button in the terminal header.
    Closed,
    /// User restarted the local shell session.
    Restarted,
    /// Underlying shell process exited with an optional exit status code.
    Exited(Option<u32>),
}

enum PtyMessage {
    Output(Vec<u8>),
    Exited(Option<u32>),
}

struct LivePty {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
}

impl Drop for LivePty {
    fn drop(&mut self) {
        let _ = self.killer.kill();
    }
}

/// Native GPUI terminal pane backed by [`TerminalEngine`] (`Ghostty VT` or `Alacritty VT`)
/// and a local `portable_pty` shell process.
pub struct TerminalPane {
    engine: Box<dyn TerminalEngine>,
    snapshot: TerminalSnapshot,
    attached: bool,
    remote: Option<Sender<TerminalInput>>,
    stream: Option<Task<()>>,
    pty: Option<LivePty>,
    cwd: Option<PathBuf>,
    shell_label: String,
    cols: u16,
    rows: u16,
    open: bool,
    exit_code: Option<u32>,
    spawn_error: Option<String>,
    generation: u64,
    scroll_line_carry: f32,
    focus_handle: FocusHandle,
}

impl EventEmitter<TerminalPaneEvent> for TerminalPane {}

impl Focusable for TerminalPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TerminalPane {
    /// Creates an open terminal pane and immediately spawns a local shell PTY in `cwd`.
    pub fn new(cwd: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let mut pane = Self::new_idle(cwd, cx);
        pane.open = true;
        pane.spawn_shell(cx);
        pane
    }

    /// Creates an idle (closed) terminal pane with no spawned child process until [`Self::open`]
    /// or [`Self::restart`] is called.
    pub fn new_idle(cwd: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let cols = DEFAULT_COLS;
        let rows = DEFAULT_ROWS;
        let engine = create_default_engine(cols, rows);
        let snapshot = engine.snapshot();
        let (_, shell_label) = resolve_user_shell();

        Self {
            engine,
            snapshot,
            attached: false,
            remote: None,
            stream: None,
            pty: None,
            cwd,
            shell_label,
            cols,
            rows,
            open: false,
            exit_code: None,
            spawn_error: None,
            generation: 0,
            scroll_line_carry: 0.0,
            focus_handle: cx.focus_handle(),
        }
    }

    /// True while the terminal pane is marked open.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// True while a live local shell PTY session is running.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.pty.is_some() || self.remote.is_some()
    }

    /// Active grid dimensions `(cols, rows)`.
    #[must_use]
    pub fn dimensions(&self) -> (u16, u16) {
        (self.cols, self.rows)
    }

    /// Active VT backend pill label (`"Ghostty VT"` or `"Alacritty VT"`).
    #[must_use]
    pub fn backend_name(&self) -> &'static str {
        self.engine.backend_name()
    }

    /// Effective header title (OSC 0/2 title if present, otherwise shell basename).
    #[must_use]
    pub fn title(&self) -> String {
        self.engine
            .title()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| self.shell_label.clone())
    }

    /// Latest captured viewport snapshot.
    #[must_use]
    pub fn snapshot(&self) -> &TerminalSnapshot {
        &self.snapshot
    }

    pub fn attached(
        controller: &ControllerHandle,
        row: TerminalSummary,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut pane = Self::new_idle(None, cx);
        pane.shell_label = format!("{} · {}", row.machine_name, row.title);
        pane.open = true;
        let connection = controller.attach_terminal(row, pane.cols, pane.rows);
        pane.attached = true;
        pane.remote = Some(connection.input);
        let mut output = connection.output;
        pane.stream = Some(cx.spawn(async move |weak, cx| {
            let mut reason = String::from("Terminal disconnected");
            while let Some(message) = output.recv().await {
                let bytes = match message {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        reason = format!("{error:#}");
                        break;
                    }
                };
                if weak
                    .update(cx, |this, cx| {
                        this.apply_pty_messages(0, &[PtyMessage::Output(bytes)], cx)
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = weak.update(cx, |this, cx| {
                this.remote = None;
                this.spawn_error = Some(reason);
                cx.notify();
            });
        }));
        pane
    }

    fn send_remote(&mut self, input: TerminalInput) {
        if let Some(tx) = &self.remote
            && tx.try_send(input).is_err()
        {
            self.remote = None;
            self.stream = None;
            self.spawn_error = Some("Terminal disconnected. Reselect it to reconnect.".into());
        }
    }

    /// Updates the working directory used the next time a shell is spawned or restarted.
    pub fn set_cwd(&mut self, cwd: Option<PathBuf>) {
        self.cwd = cwd;
    }

    #[cfg(test)]
    pub(crate) fn show_idle_for_focus_test(&mut self) {
        self.open = true;
    }

    /// Opens the terminal pane, spawning a shell PTY if none is currently running.
    pub fn open(&mut self, cwd: Option<PathBuf>, cx: &mut Context<Self>) {
        if cwd.is_some() {
            self.cwd = cwd;
        }
        self.open = true;
        if self.pty.is_none() {
            self.engine.reset();
            self.snapshot = self.engine.snapshot();
            self.spawn_shell(cx);
        }
        cx.notify();
    }

    /// Focuses the terminal grid so keyboard events route to the PTY.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus_handle.focus(window, cx);
    }

    /// Terminates any existing PTY, resets the VT screen, and spawns a fresh shell.
    pub fn restart(&mut self, cx: &mut Context<Self>) {
        if self.attached {
            return;
        }
        self.pty = None;
        self.exit_code = None;
        self.spawn_error = None;
        self.scroll_line_carry = 0.0;
        self.open = true;
        self.engine.reset();
        self.snapshot = self.engine.snapshot();
        self.spawn_shell(cx);
        cx.emit(TerminalPaneEvent::Restarted);
        cx.notify();
    }

    /// Closes the terminal pane and drops the running PTY process immediately.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.remote = None;
        self.stream = None;
        self.generation = self.generation.wrapping_add(1);
        self.pty = None;
        self.open = false;
        self.scroll_line_carry = 0.0;
        cx.emit(TerminalPaneEvent::Closed);
        cx.notify();
    }

    /// Writes raw bytes directly to PTY stdin when a shell is active.
    pub fn write_input(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if self.remote.is_some() {
            self.send_remote(TerminalInput::Keys(bytes.to_vec()));
        }
        if let Some(pty) = &mut self.pty {
            let _ = pty.writer.write_all(bytes);
            let _ = pty.writer.flush();
        }
    }

    /// Resizes both the VT engine and underlying OS PTY (`SIGWINCH`).
    pub fn resize_grid(&mut self, cols: u16, rows: u16, cx: &mut Context<Self>) {
        let cols = cols.clamp(20, 400);
        let rows = rows.clamp(4, 200);
        if cols == self.cols && rows == self.rows {
            return;
        }

        self.cols = cols;
        self.rows = rows;
        self.engine.resize(cols, rows);
        for reply in self.engine.take_pty_writes() {
            self.write_input(&reply);
        }
        self.send_remote(TerminalInput::Resize(cols, rows));
        if let Some(pty) = &self.pty {
            let _ = pty.master.resize(pty_size(cols, rows));
        }
        self.snapshot = self.engine.snapshot();
        cx.notify();
    }

    /// Scrolls the viewport by `delta_lines` (positive scrolls up into scrollback history).
    pub fn scroll_lines(&mut self, delta_lines: i32, cx: &mut Context<Self>) {
        if delta_lines == 0 {
            return;
        }
        self.engine.scroll(delta_lines);
        self.snapshot = self.engine.snapshot();
        cx.notify();
    }

    /// Jumps back to the live bottom of scrollback.
    pub fn scroll_to_bottom(&mut self, cx: &mut Context<Self>) {
        if self.snapshot.scrollback_offset == 0 {
            return;
        }
        self.engine.scroll_to_bottom();
        self.snapshot = self.engine.snapshot();
        cx.notify();
    }

    fn spawn_shell(&mut self, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        let session_gen = self.generation;
        self.exit_code = None;
        self.spawn_error = None;

        let pty_system = native_pty_system();
        let pair = match pty_system.openpty(pty_size(self.cols, self.rows)) {
            Ok(pair) => pair,
            Err(err) => {
                self.spawn_error = Some(format!("Failed to allocate PTY: {err}"));
                return;
            }
        };

        let (shell_prog, shell_label) = resolve_user_shell();
        self.shell_label = shell_label;

        let mut cmd = match shell_prog {
            Some(prog) => CommandBuilder::new(prog),
            None => CommandBuilder::new_default_prog(),
        };
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        if let Some(dir) = self.cwd.as_deref().filter(|p| p.is_dir()) {
            cmd.cwd(dir);
        }

        let mut child = match pair.slave.spawn_command(cmd) {
            Ok(child) => child,
            Err(err) => {
                self.spawn_error = Some(format!("Failed to spawn shell: {err}"));
                return;
            }
        };

        // Drop the slave handle immediately so the master reader receives EOF on child exit.
        drop(pair.slave);

        let killer = child.clone_killer();
        let mut reader = match pair.master.try_clone_reader() {
            Ok(reader) => reader,
            Err(err) => {
                let _ = child.kill();
                self.spawn_error = Some(format!("Failed to clone PTY reader: {err}"));
                return;
            }
        };
        let writer = match pair.master.take_writer() {
            Ok(writer) => writer,
            Err(err) => {
                let _ = child.kill();
                self.spawn_error = Some(format!("Failed to open PTY writer: {err}"));
                return;
            }
        };

        let (tx, mut rx) = unbounded_channel::<PtyMessage>();

        let thread_spawn = std::thread::Builder::new()
            .name("beep-gpui-pty-reader".to_owned())
            .spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            if tx.send(PtyMessage::Output(buf[..n].to_vec())).is_err() {
                                break;
                            }
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                let exit_code = child.wait().ok().map(|status| status.exit_code());
                let _ = tx.send(PtyMessage::Exited(exit_code));
            });

        if let Err(err) = thread_spawn {
            let mut killer = killer;
            let _ = killer.kill();
            self.spawn_error = Some(format!("Failed to start PTY reader thread: {err}"));
            return;
        }

        self.pty = Some(LivePty {
            master: pair.master,
            writer,
            killer,
        });

        // Pure push wakeup loop: sleeps completely at 0 fps until the PTY thread pushes bytes.
        cx.spawn(async move |weak, cx| {
            let mut batch = Vec::new();
            while let Some(first) = rx.recv().await {
                batch.clear();
                batch.push(first);
                while let Ok(next) = rx.try_recv() {
                    batch.push(next);
                }
                let alive = weak
                    .update(cx, |this, cx| {
                        this.apply_pty_messages(session_gen, &batch, cx);
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn apply_pty_messages(
        &mut self,
        session_gen: u64,
        messages: &[PtyMessage],
        cx: &mut Context<Self>,
    ) {
        if session_gen != self.generation {
            return;
        }

        let mut fed_output = false;
        let mut exited = None;

        for msg in messages {
            match msg {
                PtyMessage::Output(bytes) => {
                    self.engine.feed_bytes(bytes);
                    fed_output = true;
                }
                PtyMessage::Exited(code) => {
                    exited = Some(*code);
                }
            }
        }

        if fed_output {
            for reply in self.engine.take_pty_writes() {
                self.write_input(&reply);
            }
        }

        if let Some(code) = exited {
            self.pty = None;
            self.exit_code = code;
            cx.emit(TerminalPaneEvent::Exited(code));
        }

        self.snapshot = self.engine.snapshot();
        cx.notify();
    }

    fn apply_measured_viewport(&mut self, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        let inner_w = (f32::from(bounds.size.width) - (GRID_PAD_X_PX * 2.0)).max(0.0);
        let inner_h = (f32::from(bounds.size.height) - (GRID_PAD_Y_PX * 2.0)).max(0.0);
        if inner_w < TERMINAL_CELL_ADVANCE_PX * 10.0 || inner_h < TERMINAL_LINE_HEIGHT_PX * 2.0 {
            return;
        }

        let new_cols = (inner_w / TERMINAL_CELL_ADVANCE_PX).floor() as u16;
        let new_rows = (inner_h / TERMINAL_LINE_HEIGHT_PX).floor() as u16;
        self.resize_grid(new_cols, new_rows, cx);
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &event.keystroke;

        // Keyboard scrollback navigation (`Shift+PageUp`, `Shift+PageDown`, `Shift+Home`, `Shift+End`).
        if ks.modifiers.shift
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && !ks.modifiers.platform
        {
            let page = i32::from(self.rows.saturating_sub(2).max(1));
            match ks.key.as_str() {
                "pageup" => {
                    self.scroll_lines(page, cx);
                    cx.stop_propagation();
                    return;
                }
                "pagedown" => {
                    self.scroll_lines(-page, cx);
                    cx.stop_propagation();
                    return;
                }
                "home" => {
                    let top = self.snapshot.scrollback_total as i32;
                    self.scroll_lines(top.max(1), cx);
                    cx.stop_propagation();
                    return;
                }
                "end" => {
                    self.scroll_to_bottom(cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }

        // Clipboard paste (`Cmd+V` on macOS, `Ctrl+Shift+V` on Linux/Windows).
        let is_paste = (ks.modifiers.platform
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && ks.key.eq_ignore_ascii_case("v"))
            || (ks.modifiers.control
                && ks.modifiers.shift
                && !ks.modifiers.alt
                && ks.key.eq_ignore_ascii_case("v"));

        if is_paste {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
                && !text.is_empty()
            {
                if self.snapshot.scrollback_offset > 0 {
                    self.engine.scroll_to_bottom();
                    self.snapshot = self.engine.snapshot();
                    cx.notify();
                }
                self.write_input(text.as_bytes());
            }
            cx.stop_propagation();
            return;
        }

        if let Some(bytes) = self.engine.encode_key(ks) {
            if self.snapshot.scrollback_offset > 0 {
                self.engine.scroll_to_bottom();
                self.snapshot = self.engine.snapshot();
                cx.notify();
            }
            self.write_input(&bytes);
            cx.stop_propagation();
        }
    }

    fn handle_scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let delta_lines = match event.delta {
            ScrollDelta::Lines(pt) => pt.y,
            ScrollDelta::Pixels(pt) => f32::from(pt.y) / TERMINAL_LINE_HEIGHT_PX,
        };

        self.scroll_line_carry += delta_lines;
        let whole_lines = self.scroll_line_carry.trunc() as i32;
        if whole_lines != 0 {
            self.scroll_line_carry -= whole_lines as f32;
            self.scroll_lines(whole_lines, cx);
        }
    }
}

impl Render for TerminalPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }

        let palette = BeepPalette::current(cx);
        let is_focused = self.focus_handle.is_focused(window);
        let header = self.render_header(&palette, cx);
        let body = self.render_grid_body(is_focused, &palette, cx);

        div()
            .id("terminal-pane-root")
            .key_context("TerminalPane")
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus_handle.focus(window, cx);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                this.handle_key_down(event, cx);
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                this.handle_scroll(event, cx);
            }))
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(palette.sheet)
            .text_color(palette.fg)
            .child(header)
            .child(body)
            .into_any_element()
    }
}

impl TerminalPane {
    fn render_header(&self, palette: &BeepPalette, cx: &mut Context<Self>) -> AnyElement {
        let status_color = if self.spawn_error.is_some() {
            palette.err
        } else if self.pty.is_some() || self.remote.is_some() {
            palette.ok
        } else {
            palette.dim
        };

        let title = if self.attached {
            self.shell_label.clone()
        } else {
            self.title()
        };
        let backend = self.backend_name();
        let dims = format!("{}x{}", self.cols, self.rows);

        let mut left = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .min_w_0()
            .child(
                div()
                    .w(px(6.0))
                    .h(px(6.0))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(status_color),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(sans_font())
                    .text_size(px(12.5))
                    .text_color(palette.fg)
                    .child(SharedString::from(title)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(6.0))
                    .py(px(1.5))
                    .rounded(px(RADIUS_SM))
                    .bg(palette.elevated)
                    .border_1()
                    .border_color(palette.border)
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(palette.muted)
                    .child(backend),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child(SharedString::from(dims)),
            );

        if self.snapshot.scrollback_offset > 0 {
            let offset_label = format!("-{}", self.snapshot.scrollback_offset);
            let hover_bg = palette.hover;
            left = left.child(
                div()
                    .id("terminal-scrollback-pill")
                    .flex_shrink_0()
                    .px(px(6.0))
                    .py(px(1.5))
                    .rounded(px(RADIUS_SM))
                    .bg(palette.active_pill)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(palette.fg)
                    .on_click(cx.listener(|this, _, _, cx| this.scroll_to_bottom(cx)))
                    .child(SharedString::from(offset_label)),
            );
        }

        let right = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .flex_shrink_0()
            .when(!self.attached, |el| {
                el.child(
                    Button::new("terminal-pane-restart")
                        .ghost()
                        .xsmall()
                        .label("Restart")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.restart(cx);
                            this.focus_handle.focus(window, cx);
                        })),
                )
            })
            .child(
                Button::new("terminal-pane-close")
                    .ghost()
                    .xsmall()
                    .label("Close")
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            );

        div()
            .h(px(TERMINAL_HEADER_HEIGHT_PX))
            .flex_shrink_0()
            .w_full()
            .px(px(12.0))
            .bg(palette.sheet)
            .border_b_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(left)
            .child(right)
            .into_any_element()
    }

    fn render_grid_body(
        &self,
        is_focused: bool,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(error) = &self.spawn_error {
            return div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(20.0))
                .child(
                    div()
                        .font_family(mono_font())
                        .text_size(px(12.0))
                        .text_color(palette.err)
                        .child(SharedString::from(error.clone())),
                )
                .into_any_element();
        }

        let cursor = self.snapshot.cursor;
        let mut grid_rows = div()
            .size_full()
            .px(px(GRID_PAD_X_PX))
            .py(px(GRID_PAD_Y_PX))
            .flex()
            .flex_col()
            .overflow_hidden()
            .font_family(mono_font())
            .text_size(px(TERMINAL_FONT_SIZE_PX))
            .line_height(px(TERMINAL_LINE_HEIGHT_PX))
            .text_color(palette.fg);

        for (row_idx, row) in self.snapshot.rows.iter().enumerate() {
            grid_rows = grid_rows.child(render_terminal_row(
                row, row_idx, cursor, is_focused, palette,
            ));
        }

        if self.pty.is_none()
            && let Some(code) = self.exit_code
        {
            grid_rows = grid_rows.child(
                div()
                    .pt(px(4.0))
                    .font_family(mono_font())
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .child(SharedString::from(format!(
                        "[Process exited with code {code}. Click Restart to open a new shell.]"
                    ))),
            );
        }

        let weak = cx.entity().downgrade();
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .on_children_prepainted(move |bounds_list, _window, cx| {
                if let Some(bounds) = bounds_list.first().copied() {
                    let _ = weak.update(cx, |this, cx| {
                        this.apply_measured_viewport(bounds, cx);
                    });
                }
            })
            .child(grid_rows)
            .into_any_element()
    }
}

fn render_terminal_row(
    row: &TermRow,
    row_idx: usize,
    cursor: CursorState,
    is_focused: bool,
    palette: &BeepPalette,
) -> AnyElement {
    let cursor_col = if cursor.visible && usize::from(cursor.row) == row_idx {
        Some(usize::from(cursor.col))
    } else {
        None
    };

    // Find the last column that needs rendering (non-space glyph, background fill, underline, or cursor).
    let mut active_end = 0usize;
    for (col_idx, cell) in row.cells.iter().enumerate() {
        let has_cursor = cursor_col == Some(col_idx);
        let has_content = !cell.is_wide_spacer() && (cell.ch != ' ' || !cell.extra.is_empty());
        let has_visual_bg = !cell.style.bg.is_transparent() || cell.style.inverse;
        if has_cursor || has_content || has_visual_bg || cell.style.underline {
            active_end = col_idx + 1;
        }
    }

    if active_end == 0 {
        return div()
            .w_full()
            .h(px(TERMINAL_LINE_HEIGHT_PX))
            .flex_shrink_0()
            .into_any_element();
    }

    let mut line_text = String::with_capacity(active_end);
    let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();

    for (col_idx, cell) in row.cells[..active_end].iter().enumerate() {
        if cell.is_wide_spacer() {
            continue;
        }

        let start = line_text.len();
        cell.push_text_into(&mut line_text);
        let end = line_text.len();
        if end == start {
            continue;
        }

        let style = build_cell_highlight(
            cell,
            cursor_col == Some(col_idx),
            cursor.shape,
            is_focused,
            palette,
        );

        if let Some((last_range, last_style)) = highlights.last_mut()
            && *last_style == style
            && last_range.end == start
        {
            last_range.end = end;
        } else {
            highlights.push((start..end, style));
        }
    }

    let styled = if highlights.is_empty() {
        StyledText::new(SharedString::from(line_text))
    } else {
        StyledText::new(SharedString::from(line_text)).with_highlights(highlights)
    };

    div()
        .w_full()
        .h(px(TERMINAL_LINE_HEIGHT_PX))
        .flex_shrink_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(styled)
        .into_any_element()
}

fn build_cell_highlight(
    cell: &super::engine::TermCell,
    is_cursor: bool,
    cursor_shape: TermCursorShape,
    is_focused: bool,
    palette: &BeepPalette,
) -> HighlightStyle {
    let (mut fg, mut bg) = cell
        .style
        .resolve_colors(palette.fg, palette.sheet, palette.dark);

    let mut font_weight = cell.style.bold.then_some(FontWeight::SEMIBOLD);
    let font_style = cell.style.italic.then_some(FontStyle::Italic);
    let mut underline = cell.style.underline.then_some(UnderlineStyle {
        thickness: px(1.0),
        color: Some(fg),
        wavy: false,
    });

    if is_cursor {
        if is_focused {
            match cursor_shape {
                TermCursorShape::Block => {
                    bg = Some(palette.fg);
                    fg = palette.sheet;
                    if font_weight.is_none() {
                        font_weight = Some(FontWeight::MEDIUM);
                    }
                }
                TermCursorShape::Underline => {
                    underline = Some(UnderlineStyle {
                        thickness: px(2.0),
                        color: Some(palette.fg),
                        wavy: false,
                    });
                }
                TermCursorShape::Bar => {
                    bg = Some(palette.fg.opacity(0.22));
                    underline = Some(UnderlineStyle {
                        thickness: px(1.5),
                        color: Some(palette.fg),
                        wavy: false,
                    });
                }
                TermCursorShape::HollowBlock => {
                    bg = Some(palette.fg.opacity(0.24));
                    underline = Some(UnderlineStyle {
                        thickness: px(1.0),
                        color: Some(palette.fg),
                        wavy: false,
                    });
                }
            }
        } else {
            bg = Some(palette.fg.opacity(0.20));
        }
    }

    HighlightStyle {
        color: Some(fg),
        background_color: bg,
        font_weight,
        font_style,
        underline,
        ..Default::default()
    }
}

fn pty_size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows,
        cols,
        pixel_width: cols.saturating_mul(DEFAULT_CELL_WIDTH_PX),
        pixel_height: rows.saturating_mul(DEFAULT_CELL_HEIGHT_PX),
    }
}

fn resolve_user_shell() -> (Option<String>, String) {
    if let Ok(shell) = std::env::var("SHELL") {
        let trimmed = shell.trim();
        if !trimmed.is_empty() {
            let label = Path::new(trimmed)
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("shell")
                .to_owned();
            return (Some(trimmed.to_owned()), label);
        }
    }
    (None, "shell".to_owned())
}
