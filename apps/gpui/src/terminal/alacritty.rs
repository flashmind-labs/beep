//! Pure-Rust fallback terminal backend powered by `alacritty_terminal` (`0.26`)
//! and `alacritty_terminal::vte::ansi::Processor`.

use std::cell::RefCell;
use std::rc::Rc;

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event as AlacrittyEvent, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::{Config, TermMode};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Processor, Rgb};
use gpui_kit::Keystroke;

use super::engine::{
    CellStyle, CursorState, TermCell, TermCursorShape, TermRgba, TermRow, TerminalEngine,
    TerminalSnapshot, ansi_index_to_rgba, encode_xterm_key,
};

#[derive(Debug, Clone, Copy)]
struct GridDimensions {
    cols: usize,
    rows: usize,
}

impl Dimensions for GridDimensions {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

#[derive(Default)]
struct ListenerState {
    title: Option<String>,
    pty_writes: Vec<Vec<u8>>,
}

#[derive(Clone, Default)]
struct ProxyListener {
    state: Rc<RefCell<ListenerState>>,
}

impl EventListener for ProxyListener {
    fn send_event(&self, event: AlacrittyEvent) {
        let mut state = self.state.borrow_mut();
        match event {
            AlacrittyEvent::Title(title) => {
                state.title = if title.is_empty() { None } else { Some(title) };
            }
            AlacrittyEvent::ResetTitle => {
                state.title = None;
            }
            AlacrittyEvent::PtyWrite(text) if !text.is_empty() => {
                state.pty_writes.push(text.into_bytes());
            }
            _ => {}
        }
    }
}

/// Pure-Rust VT engine backed by `alacritty_terminal::Term` and `vte::ansi::Processor`.
pub struct AlacrittyVtEngine {
    term: Term<ProxyListener>,
    processor: Processor,
    listener: ProxyListener,
}

impl AlacrittyVtEngine {
    /// Creates an `AlacrittyVtEngine` with `cols` x `rows` cells and 10,000 lines of scrollback.
    #[must_use]
    pub fn new(cols: u16, rows: u16) -> Self {
        let dims = GridDimensions {
            cols: usize::from(cols.max(2)),
            rows: usize::from(rows.max(1)),
        };
        let config = Config {
            scrolling_history: 10_000,
            kitty_keyboard: true,
            ..Config::default()
        };
        let listener = ProxyListener::default();
        let term = Term::new(config, &dims, listener.clone());

        Self {
            term,
            processor: Processor::new(),
            listener,
        }
    }
}

impl TerminalEngine for AlacrittyVtEngine {
    fn feed_bytes(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.processor.advance(&mut self.term, bytes);
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        let dims = GridDimensions {
            cols: usize::from(cols.max(2)),
            rows: usize::from(rows.max(1)),
        };
        self.term.resize(dims);
    }

    fn snapshot(&self) -> TerminalSnapshot {
        let grid = self.term.grid();
        let cols = grid.columns();
        let screen_lines = grid.screen_lines();
        let display_offset = grid.display_offset();
        let scrollback_total = grid.history_size();
        let colors = self.term.colors();

        let mut rows = Vec::with_capacity(screen_lines);
        for vp_row in 0..screen_lines {
            let line = Line(vp_row as i32 - display_offset as i32);
            let grid_row = &grid[line];
            let wrapped = cols > 0 && grid_row[Column(cols - 1)].flags.contains(Flags::WRAPLINE);

            let mut cells = Vec::with_capacity(cols);
            for col in 0..cols {
                let cell = &grid_row[Column(col)];
                let flags = cell.flags;

                let style = CellStyle {
                    fg: resolve_fg_color(cell.fg, colors),
                    bg: resolve_bg_color(cell.bg, colors),
                    bold: flags.contains(Flags::BOLD),
                    italic: flags.contains(Flags::ITALIC),
                    underline: flags.intersects(Flags::ALL_UNDERLINES),
                    inverse: flags.contains(Flags::INVERSE),
                    dim: flags.contains(Flags::DIM),
                };

                if flags.contains(Flags::WIDE_CHAR_SPACER) {
                    cells.push(TermCell::wide_spacer(style));
                    continue;
                }

                let is_leading_spacer = flags.contains(Flags::LEADING_WIDE_CHAR_SPACER);
                let is_hidden = flags.contains(Flags::HIDDEN);
                let width = if !is_leading_spacer && flags.contains(Flags::WIDE_CHAR) {
                    2
                } else {
                    1
                };

                let (ch, extra) = if is_leading_spacer || is_hidden {
                    (' ', String::new())
                } else {
                    let extra = match cell.zerowidth() {
                        Some(zw) if !zw.is_empty() => zw.iter().collect(),
                        _ => String::new(),
                    };
                    (cell.c, extra)
                };

                cells.push(TermCell {
                    ch,
                    extra,
                    width,
                    style,
                });
            }

            rows.push(TermRow { cells, wrapped });
        }

        let cursor_point = grid.cursor.point;
        let vp_cursor_line = cursor_point.line.0 + display_offset as i32;
        let in_viewport = vp_cursor_line >= 0 && (vp_cursor_line as usize) < screen_lines;
        let cursor_style = self.term.cursor_style();
        let shape = match cursor_style.shape {
            CursorShape::Block | CursorShape::Hidden => TermCursorShape::Block,
            CursorShape::Underline => TermCursorShape::Underline,
            CursorShape::Beam => TermCursorShape::Bar,
            CursorShape::HollowBlock => TermCursorShape::HollowBlock,
        };
        let visible = self.term.mode().contains(TermMode::SHOW_CURSOR)
            && in_viewport
            && cursor_style.shape != CursorShape::Hidden;

        let max_col = cols.saturating_sub(1) as u16;
        let max_row = screen_lines.saturating_sub(1) as u16;
        let col = (cursor_point.column.0 as u16).min(max_col);
        let row = if in_viewport {
            (vp_cursor_line as u16).min(max_row)
        } else {
            (cursor_point.line.0.max(0) as u16).min(max_row)
        };

        TerminalSnapshot {
            cols: cols as u16,
            rows,
            cursor: CursorState {
                col,
                row,
                visible,
                shape,
                blinking: cursor_style.blinking,
            },
            scrollback_offset: display_offset,
            scrollback_total,
        }
    }

    fn title(&self) -> Option<String> {
        self.listener.state.borrow().title.clone()
    }

    fn encode_key(&self, key: &Keystroke) -> Option<Vec<u8>> {
        let mode = *self.term.mode();
        let app_cursor = mode.contains(TermMode::APP_CURSOR);
        let bracketed_paste = mode.contains(TermMode::BRACKETED_PASTE);
        encode_xterm_key(key, app_cursor, bracketed_paste)
    }

    fn backend_name(&self) -> &'static str {
        "Alacritty VT"
    }

    fn scroll(&mut self, delta_lines: i32) {
        if delta_lines != 0 {
            self.term.scroll_display(Scroll::Delta(delta_lines));
        }
    }

    fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    fn reset(&mut self) {
        let cols = self.term.columns() as u16;
        let rows = self.term.screen_lines() as u16;
        *self = Self::new(cols, rows);
    }

    fn take_pty_writes(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.listener.state.borrow_mut().pty_writes)
    }
}

fn resolve_fg_color(color: Color, colors: &Colors) -> TermRgba {
    match color {
        Color::Spec(Rgb { r, g, b }) => TermRgba::rgb(r, g, b),
        Color::Indexed(idx) => colors[usize::from(idx)]
            .map(|c| TermRgba::rgb(c.r, c.g, c.b))
            .unwrap_or_else(|| ansi_index_to_rgba(idx)),
        Color::Named(named) => {
            if let Some(custom) = colors[named] {
                return TermRgba::rgb(custom.r, custom.g, custom.b);
            }
            resolve_named_color(named)
        }
    }
}

fn resolve_bg_color(color: Color, colors: &Colors) -> TermRgba {
    match color {
        Color::Spec(Rgb { r, g, b }) => TermRgba::rgb(r, g, b),
        Color::Indexed(idx) => colors[usize::from(idx)]
            .map(|c| TermRgba::rgb(c.r, c.g, c.b))
            .unwrap_or_else(|| ansi_index_to_rgba(idx)),
        Color::Named(NamedColor::Background) => colors[NamedColor::Background]
            .map(|c| TermRgba::rgb(c.r, c.g, c.b))
            .unwrap_or(TermRgba::TRANSPARENT),
        Color::Named(named) => {
            if let Some(custom) = colors[named] {
                return TermRgba::rgb(custom.r, custom.g, custom.b);
            }
            resolve_named_color(named)
        }
    }
}

fn resolve_named_color(named: NamedColor) -> TermRgba {
    match named {
        NamedColor::Black => ansi_index_to_rgba(0),
        NamedColor::Red => ansi_index_to_rgba(1),
        NamedColor::Green => ansi_index_to_rgba(2),
        NamedColor::Yellow => ansi_index_to_rgba(3),
        NamedColor::Blue => ansi_index_to_rgba(4),
        NamedColor::Magenta => ansi_index_to_rgba(5),
        NamedColor::Cyan => ansi_index_to_rgba(6),
        NamedColor::White => ansi_index_to_rgba(7),
        NamedColor::BrightBlack => ansi_index_to_rgba(8),
        NamedColor::BrightRed => ansi_index_to_rgba(9),
        NamedColor::BrightGreen => ansi_index_to_rgba(10),
        NamedColor::BrightYellow => ansi_index_to_rgba(11),
        NamedColor::BrightBlue => ansi_index_to_rgba(12),
        NamedColor::BrightMagenta => ansi_index_to_rgba(13),
        NamedColor::BrightCyan => ansi_index_to_rgba(14),
        NamedColor::BrightWhite => ansi_index_to_rgba(15),
        NamedColor::DimBlack => ansi_index_to_rgba(0).dimmed(),
        NamedColor::DimRed => ansi_index_to_rgba(1).dimmed(),
        NamedColor::DimGreen => ansi_index_to_rgba(2).dimmed(),
        NamedColor::DimYellow => ansi_index_to_rgba(3).dimmed(),
        NamedColor::DimBlue => ansi_index_to_rgba(4).dimmed(),
        NamedColor::DimMagenta => ansi_index_to_rgba(5).dimmed(),
        NamedColor::DimCyan => ansi_index_to_rgba(6).dimmed(),
        NamedColor::DimWhite => ansi_index_to_rgba(7).dimmed(),
        NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::Cursor => {
            TermRgba::DEFAULT_FG
        }
        NamedColor::DimForeground => TermRgba::DEFAULT_FG.dimmed(),
        NamedColor::Background => TermRgba::DEFAULT_DARK_BG,
    }
}
