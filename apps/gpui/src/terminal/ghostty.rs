//! Native Ghostty terminal backend powered by `ghostty-vt` (`libghostty-vt` 0.9.0).
//!
//! Compiled on macOS (prebuilt Apple XCFramework) and on other targets when
//! `--features ghostty` is enabled.

use std::cell::RefCell;

use ghostty_vt::key::{
    Action as KeyAction, Encoder as KeyEncoder, Event as KeyEvent, Key as GhosttyKey, Mods,
    OptionAsAlt,
};
use ghostty_vt::render::{CellIterator, CursorVisualStyle, RenderState, RowIterator};
use ghostty_vt::screen::CellWide;
use ghostty_vt::style::{Palette, RgbColor, Underline};
use ghostty_vt::terminal::{Mode, ScrollViewport};
use ghostty_vt::{Error as GhosttyError, Event as VtEvent, Terminal, TerminalOptions};
use gpui_kit::Keystroke;

use super::engine::{
    CellStyle, CursorState, DEFAULT_CELL_HEIGHT_PX, DEFAULT_CELL_WIDTH_PX, TermCell,
    TermCursorShape, TermRgba, TermRow, TerminalEngine, TerminalSnapshot, ansi_index_to_rgba,
    encode_xterm_key,
};

struct RenderCache {
    state: RenderState,
    rows: RowIterator,
    cells: CellIterator,
}

struct KeyCache {
    encoder: KeyEncoder,
    event: KeyEvent,
}

/// Native VT engine backed by `ghostty_vt::Terminal` and `ghostty_vt::RenderState`.
pub struct GhosttyVtEngine {
    terminal: Terminal,
    render_cache: RefCell<RenderCache>,
    key_cache: RefCell<KeyCache>,
    pending_pty_writes: Vec<Vec<u8>>,
}

impl GhosttyVtEngine {
    /// Creates a new `GhosttyVtEngine` initialized with the Calm + Diri 256-color palette.
    pub fn new(cols: u16, rows: u16) -> Result<Self, GhosttyError> {
        let cols = cols.max(2);
        let rows = rows.max(1);

        let mut terminal = Terminal::new(TerminalOptions {
            cols,
            rows,
            max_scrollback: 10_000_000,
        })?;

        let mut raw_palette = [RgbColor::default(); 256];
        for idx in 0..=255u8 {
            let color = ansi_index_to_rgba(idx);
            raw_palette[usize::from(idx)] = RgbColor {
                r: color.r,
                g: color.g,
                b: color.b,
            };
        }

        terminal.set_default_color_palette(Some(Palette(raw_palette)))?;
        terminal.set_default_fg_color(Some(RgbColor {
            r: TermRgba::DEFAULT_FG.r,
            g: TermRgba::DEFAULT_FG.g,
            b: TermRgba::DEFAULT_FG.b,
        }))?;
        terminal.set_default_bg_color(None)?;
        terminal.resize(
            cols,
            rows,
            u32::from(DEFAULT_CELL_WIDTH_PX),
            u32::from(DEFAULT_CELL_HEIGHT_PX),
        )?;

        let render_cache = RenderCache {
            state: RenderState::new()?,
            rows: RowIterator::new()?,
            cells: CellIterator::new()?,
        };
        let key_cache = KeyCache {
            encoder: KeyEncoder::new()?,
            event: KeyEvent::new()?,
        };

        Ok(Self {
            terminal,
            render_cache: RefCell::new(render_cache),
            key_cache: RefCell::new(key_cache),
            pending_pty_writes: Vec::new(),
        })
    }

    fn drain_events(&mut self) {
        for event in self.terminal.events() {
            if let VtEvent::PtyWrite(bytes) = event
                && !bytes.is_empty()
            {
                self.pending_pty_writes.push(bytes);
            }
        }
    }
}

impl TerminalEngine for GhosttyVtEngine {
    fn feed_bytes(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.terminal.vt_write(bytes);
        self.drain_events();
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        let cols = cols.max(2);
        let rows = rows.max(1);
        let _ = self.terminal.resize(
            cols,
            rows,
            u32::from(DEFAULT_CELL_WIDTH_PX),
            u32::from(DEFAULT_CELL_HEIGHT_PX),
        );
        self.drain_events();
    }

    fn snapshot(&self) -> TerminalSnapshot {
        let fallback_cols = self.terminal.cols().unwrap_or(80);
        let fallback_rows = self.terminal.rows().unwrap_or(24);
        let (scrollback_offset, scrollback_total) = match self.terminal.scrollbar() {
            Ok(sb) => {
                let total = sb.total as usize;
                let offset = sb.offset as usize;
                let len = sb.len as usize;
                (
                    total.saturating_sub(offset.saturating_add(len)),
                    total.saturating_sub(len),
                )
            }
            Err(_) => (0, self.terminal.scrollback_rows().unwrap_or(0)),
        };

        let mut cache = self.render_cache.borrow_mut();
        let RenderCache {
            state,
            rows: row_iterator,
            cells: cell_iterator,
        } = &mut *cache;

        let Ok(snap) = state.update(&self.terminal) else {
            return empty_snapshot(
                fallback_cols,
                fallback_rows,
                scrollback_offset,
                scrollback_total,
            );
        };

        let cols = snap.cols().unwrap_or(fallback_cols);
        let row_count = snap.rows().unwrap_or(fallback_rows);
        let cursor_state = extract_cursor(&snap, &self.terminal, cols, row_count);

        let mut out_rows = Vec::with_capacity(usize::from(row_count));
        let mut utf8_scratch = String::with_capacity(16);

        if let Ok(mut row_iter) = row_iterator.update(&snap) {
            while let Some(row) = row_iter.next() {
                let wrapped = row
                    .raw_row()
                    .and_then(|raw| raw.is_wrapped())
                    .unwrap_or(false);
                let mut cells = Vec::with_capacity(usize::from(cols));

                if let Ok(mut cell_iter) = cell_iterator.update(row) {
                    while let Some(cell) = cell_iter.next() {
                        cells.push(extract_cell(cell, &mut utf8_scratch));
                    }
                }

                while cells.len() < usize::from(cols) {
                    cells.push(TermCell::blank());
                }
                out_rows.push(TermRow { cells, wrapped });
            }
        }

        while out_rows.len() < usize::from(row_count) {
            out_rows.push(TermRow {
                cells: vec![TermCell::blank(); usize::from(cols)],
                wrapped: false,
            });
        }

        let _ = snap.clean();

        TerminalSnapshot {
            cols,
            rows: out_rows,
            cursor: cursor_state,
            scrollback_offset,
            scrollback_total,
        }
    }

    fn title(&self) -> Option<String> {
        match self.terminal.title() {
            Ok(title) if !title.is_empty() => Some(title.to_owned()),
            _ => None,
        }
    }

    fn encode_key(&self, key: &Keystroke) -> Option<Vec<u8>> {
        if key.is_modifier_key() || key.modifiers.platform {
            return None;
        }

        let ghostty_key = map_ghostty_key(key.key.as_str());
        let mut mods = Mods::empty();
        if key.modifiers.shift {
            mods.insert(Mods::SHIFT);
        }
        if key.modifiers.alt {
            mods.insert(Mods::ALT);
        }
        if key.modifiers.control {
            mods.insert(Mods::CTRL);
        }

        if ghostty_key != GhosttyKey::Unidentified {
            let mut cache = self.key_cache.borrow_mut();
            let KeyCache { encoder, event } = &mut *cache;

            encoder
                .set_options_from_terminal(&self.terminal)
                .set_macos_option_as_alt(OptionAsAlt::True);

            event
                .set_action(KeyAction::Press)
                .set_key(ghostty_key)
                .set_mods(mods)
                .set_composing(false);

            let (utf8_text, consumed_shift, unshifted_cp) = key_text_payload(key, ghostty_key);
            let mut consumed = Mods::empty();
            if consumed_shift {
                consumed.insert(Mods::SHIFT);
            }
            event.set_consumed_mods(consumed);
            event.set_unshifted_codepoint(unshifted_cp);
            event.set_utf8(utf8_text);

            let mut encoded = Vec::with_capacity(16);
            if encoder.encode_to_vec(event, &mut encoded).is_ok() && !encoded.is_empty() {
                return Some(encoded);
            }
        }

        let app_cursor = self.terminal.mode(Mode::DECCKM).unwrap_or(false);
        let bracketed_paste = self.terminal.mode(Mode::BRACKETED_PASTE).unwrap_or(false);
        encode_xterm_key(key, app_cursor, bracketed_paste)
    }

    fn backend_name(&self) -> &'static str {
        "Ghostty VT"
    }

    fn scroll(&mut self, delta_lines: i32) {
        if delta_lines != 0 {
            // In `ghostty-vt`, negative delta scrolls up into scrollback history.
            self.terminal
                .scroll_viewport(ScrollViewport::Delta(-(delta_lines as isize)));
        }
    }

    fn scroll_to_bottom(&mut self) {
        self.terminal.scroll_viewport(ScrollViewport::Bottom);
    }

    fn reset(&mut self) {
        self.terminal.reset();
        self.pending_pty_writes.clear();
    }

    fn take_pty_writes(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.pending_pty_writes)
    }
}

fn extract_cell(
    cell: &ghostty_vt::render::CellIteration<'_>,
    utf8_scratch: &mut String,
) -> TermCell {
    let fg = match cell.fg_color() {
        Ok(Some(c)) => TermRgba::rgb(c.r, c.g, c.b),
        _ => TermRgba::DEFAULT_FG,
    };
    let bg = match cell.bg_color() {
        Ok(Some(c)) => TermRgba::rgb(c.r, c.g, c.b),
        _ => TermRgba::TRANSPARENT,
    };

    let mut bold = false;
    let mut italic = false;
    let mut underline = false;
    let mut inverse = false;
    let mut dim = false;
    let mut invisible = false;

    if cell.has_styling().unwrap_or(false)
        && let Ok(s) = cell.style()
    {
        bold = s.bold;
        italic = s.italic;
        underline = s.underline != Underline::None;
        inverse = s.inverse;
        dim = s.faint;
        invisible = s.invisible;
    }

    let style = CellStyle {
        fg,
        bg,
        bold,
        italic,
        underline,
        inverse,
        dim,
    };

    let wide = cell
        .raw_cell()
        .and_then(|raw| raw.wide())
        .unwrap_or(CellWide::Narrow);

    match wide {
        CellWide::SpacerTail => return TermCell::wide_spacer(style),
        CellWide::SpacerHead => {
            return TermCell {
                ch: ' ',
                extra: String::new(),
                width: 1,
                style,
            };
        }
        CellWide::Narrow | CellWide::Wide => {}
    }

    let width = if wide == CellWide::Wide { 2 } else { 1 };
    if invisible {
        return TermCell {
            ch: ' ',
            extra: String::new(),
            width,
            style,
        };
    }

    utf8_scratch.clear();
    let _ = cell.graphemes_utf8(utf8_scratch);
    if utf8_scratch.is_empty() {
        return TermCell {
            ch: ' ',
            extra: String::new(),
            width,
            style,
        };
    }

    let mut chars = utf8_scratch.chars();
    let ch = chars.next().unwrap_or(' ');
    let rest = chars.as_str();
    let extra = if rest.is_empty() {
        String::new()
    } else {
        rest.to_owned()
    };

    TermCell {
        ch,
        extra,
        width,
        style,
    }
}

fn extract_cursor(
    snap: &ghostty_vt::render::Snapshot<'_>,
    terminal: &Terminal,
    cols: u16,
    rows: u16,
) -> CursorState {
    let max_col = cols.saturating_sub(1);
    let max_row = rows.saturating_sub(1);

    match snap.cursor() {
        Ok(cursor) => {
            let shape = match cursor.visual_style {
                CursorVisualStyle::Block => TermCursorShape::Block,
                CursorVisualStyle::Underline => TermCursorShape::Underline,
                CursorVisualStyle::Bar => TermCursorShape::Bar,
                CursorVisualStyle::BlockHollow => TermCursorShape::HollowBlock,
                _ => TermCursorShape::Block,
            };
            match cursor.viewport {
                Some(vp) => CursorState {
                    col: vp.x.min(max_col),
                    row: vp.y.min(max_row),
                    visible: cursor.visible,
                    shape,
                    blinking: cursor.blinking,
                },
                None => CursorState {
                    col: terminal.cursor_x().unwrap_or(0).min(max_col),
                    row: terminal.cursor_y().unwrap_or(0).min(max_row),
                    visible: false,
                    shape,
                    blinking: cursor.blinking,
                },
            }
        }
        Err(_) => CursorState {
            col: terminal.cursor_x().unwrap_or(0).min(max_col),
            row: terminal.cursor_y().unwrap_or(0).min(max_row),
            visible: terminal.is_cursor_visible().unwrap_or(true),
            shape: TermCursorShape::Block,
            blinking: false,
        },
    }
}

fn empty_snapshot(
    cols: u16,
    rows: u16,
    scrollback_offset: usize,
    scrollback_total: usize,
) -> TerminalSnapshot {
    let blank_row = TermRow {
        cells: vec![TermCell::blank(); usize::from(cols)],
        wrapped: false,
    };
    TerminalSnapshot {
        cols,
        rows: vec![blank_row; usize::from(rows)],
        cursor: CursorState::default(),
        scrollback_offset,
        scrollback_total,
    }
}

fn key_text_payload(key: &Keystroke, ghostty_key: GhosttyKey) -> (Option<String>, bool, char) {
    if is_non_text_key(ghostty_key) {
        return (None, false, '\0');
    }

    let unshifted = if key.key.chars().count() == 1 {
        key.key
            .chars()
            .next()
            .map(|c| c.to_ascii_lowercase())
            .unwrap_or('\0')
    } else if ghostty_key == GhosttyKey::Space {
        ' '
    } else {
        '\0'
    };

    if key.modifiers.control {
        return (None, false, unshifted);
    }

    if let Some(kc) = key.key_char.as_deref()
        && !kc.is_empty()
        && kc.chars().all(is_valid_encoder_text_char)
    {
        return (Some(kc.to_owned()), key.modifiers.shift, unshifted);
    }

    if ghostty_key == GhosttyKey::Space {
        return (Some(" ".to_owned()), false, ' ');
    }

    if unshifted != '\0' && is_valid_encoder_text_char(unshifted) {
        let out = if key.modifiers.shift {
            unshifted.to_ascii_uppercase()
        } else {
            unshifted
        };
        return (Some(out.to_string()), key.modifiers.shift, unshifted);
    }

    (None, false, unshifted)
}

fn is_valid_encoder_text_char(ch: char) -> bool {
    let cp = u32::from(ch);
    cp >= 0x20 && cp != 0x7f && !(0xF700..=0xF8FF).contains(&cp)
}

fn is_non_text_key(key: GhosttyKey) -> bool {
    matches!(
        key,
        GhosttyKey::Enter
            | GhosttyKey::Backspace
            | GhosttyKey::Tab
            | GhosttyKey::Escape
            | GhosttyKey::Delete
            | GhosttyKey::Insert
            | GhosttyKey::Home
            | GhosttyKey::End
            | GhosttyKey::PageUp
            | GhosttyKey::PageDown
            | GhosttyKey::ArrowUp
            | GhosttyKey::ArrowDown
            | GhosttyKey::ArrowLeft
            | GhosttyKey::ArrowRight
            | GhosttyKey::F1
            | GhosttyKey::F2
            | GhosttyKey::F3
            | GhosttyKey::F4
            | GhosttyKey::F5
            | GhosttyKey::F6
            | GhosttyKey::F7
            | GhosttyKey::F8
            | GhosttyKey::F9
            | GhosttyKey::F10
            | GhosttyKey::F11
            | GhosttyKey::F12
    )
}

fn map_ghostty_key(name: &str) -> GhosttyKey {
    match name {
        "a" | "A" => GhosttyKey::A,
        "b" | "B" => GhosttyKey::B,
        "c" | "C" => GhosttyKey::C,
        "d" | "D" => GhosttyKey::D,
        "e" | "E" => GhosttyKey::E,
        "f" | "F" => GhosttyKey::F,
        "g" | "G" => GhosttyKey::G,
        "h" | "H" => GhosttyKey::H,
        "i" | "I" => GhosttyKey::I,
        "j" | "J" => GhosttyKey::J,
        "k" | "K" => GhosttyKey::K,
        "l" | "L" => GhosttyKey::L,
        "m" | "M" => GhosttyKey::M,
        "n" | "N" => GhosttyKey::N,
        "o" | "O" => GhosttyKey::O,
        "p" | "P" => GhosttyKey::P,
        "q" | "Q" => GhosttyKey::Q,
        "r" | "R" => GhosttyKey::R,
        "s" | "S" => GhosttyKey::S,
        "t" | "T" => GhosttyKey::T,
        "u" | "U" => GhosttyKey::U,
        "v" | "V" => GhosttyKey::V,
        "w" | "W" => GhosttyKey::W,
        "x" | "X" => GhosttyKey::X,
        "y" | "Y" => GhosttyKey::Y,
        "z" | "Z" => GhosttyKey::Z,
        "0" => GhosttyKey::Digit0,
        "1" => GhosttyKey::Digit1,
        "2" => GhosttyKey::Digit2,
        "3" => GhosttyKey::Digit3,
        "4" => GhosttyKey::Digit4,
        "5" => GhosttyKey::Digit5,
        "6" => GhosttyKey::Digit6,
        "7" => GhosttyKey::Digit7,
        "8" => GhosttyKey::Digit8,
        "9" => GhosttyKey::Digit9,
        "`" => GhosttyKey::Backquote,
        "\\" => GhosttyKey::Backslash,
        "[" => GhosttyKey::BracketLeft,
        "]" => GhosttyKey::BracketRight,
        "," => GhosttyKey::Comma,
        "=" => GhosttyKey::Equal,
        "-" => GhosttyKey::Minus,
        "." => GhosttyKey::Period,
        "'" => GhosttyKey::Quote,
        ";" => GhosttyKey::Semicolon,
        "/" => GhosttyKey::Slash,
        "enter" => GhosttyKey::Enter,
        "backspace" => GhosttyKey::Backspace,
        "tab" => GhosttyKey::Tab,
        "escape" => GhosttyKey::Escape,
        "space" | " " => GhosttyKey::Space,
        "up" => GhosttyKey::ArrowUp,
        "down" => GhosttyKey::ArrowDown,
        "left" => GhosttyKey::ArrowLeft,
        "right" => GhosttyKey::ArrowRight,
        "home" => GhosttyKey::Home,
        "end" => GhosttyKey::End,
        "pageup" => GhosttyKey::PageUp,
        "pagedown" => GhosttyKey::PageDown,
        "insert" => GhosttyKey::Insert,
        "delete" => GhosttyKey::Delete,
        "f1" => GhosttyKey::F1,
        "f2" => GhosttyKey::F2,
        "f3" => GhosttyKey::F3,
        "f4" => GhosttyKey::F4,
        "f5" => GhosttyKey::F5,
        "f6" => GhosttyKey::F6,
        "f7" => GhosttyKey::F7,
        "f8" => GhosttyKey::F8,
        "f9" => GhosttyKey::F9,
        "f10" => GhosttyKey::F10,
        "f11" => GhosttyKey::F11,
        "f12" => GhosttyKey::F12,
        _ => GhosttyKey::Unidentified,
    }
}
