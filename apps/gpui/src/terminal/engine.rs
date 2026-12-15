//! Backend-neutral terminal emulation trait, cell grid snapshot types,
//! Calm + Diri 256-color palette, and xterm keystroke encoding helpers.

use gpui_kit::{Hsla, Keystroke, Rgba};

/// Default column count when initializing a terminal engine.
pub const DEFAULT_COLS: u16 = 80;

/// Default row count when initializing a terminal engine.
pub const DEFAULT_ROWS: u16 = 24;

/// Standard cell pixel width reported for terminal size queries.
pub const DEFAULT_CELL_WIDTH_PX: u16 = 8;

/// Standard cell pixel height reported for terminal size queries.
pub const DEFAULT_CELL_HEIGHT_PX: u16 = 18;

/// Calm + Diri base-16 ANSI colors tuned for legible contrast on dark (`#171717`)
/// and light (`#FAFAFA`) surfaces without harsh neon saturation.
pub const ANSI_BASE_16: [TermRgba; 16] = [
    TermRgba::rgb(0x1F, 0x1F, 0x1F), // 0: Black
    TermRgba::rgb(0xE5, 0x55, 0x61), // 1: Red
    TermRgba::rgb(0x4C, 0xB7, 0x82), // 2: Green (Calm + Diri ok)
    TermRgba::rgb(0xE5, 0xA9, 0x3B), // 3: Yellow
    TermRgba::rgb(0x5C, 0x9C, 0xF5), // 4: Blue
    TermRgba::rgb(0xC6, 0x78, 0xDD), // 5: Magenta
    TermRgba::rgb(0x56, 0xB6, 0xC2), // 6: Cyan
    TermRgba::rgb(0xD4, 0xD4, 0xD8), // 7: White
    TermRgba::rgb(0x63, 0x63, 0x66), // 8: Bright Black (Calm + Diri dim)
    TermRgba::rgb(0xF8, 0x71, 0x71), // 9: Bright Red (Calm + Diri err)
    TermRgba::rgb(0x6E, 0xD0, 0x9E), // 10: Bright Green
    TermRgba::rgb(0xF5, 0x9E, 0x0B), // 11: Bright Yellow (Calm + Diri needs_you)
    TermRgba::rgb(0x7A, 0xB4, 0xFF), // 12: Bright Blue
    TermRgba::rgb(0xD8, 0x96, 0xEE), // 13: Bright Magenta
    TermRgba::rgb(0x70, 0xCE, 0xDA), // 14: Bright Cyan
    TermRgba::rgb(0xF4, 0xF4, 0xF5), // 15: Bright White
];

/// 8-bit RGBA color value for terminal cell foreground and background attributes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct TermRgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl TermRgba {
    /// Fully transparent sentinel used when a cell uses the terminal's default background.
    pub const TRANSPARENT: Self = Self::rgba(0, 0, 0, 0);

    /// Default Calm + Diri terminal foreground (`#E7E7E7`).
    pub const DEFAULT_FG: Self = Self::rgb(0xE7, 0xE7, 0xE7);

    /// Default Calm + Diri dark terminal background (`#171717`).
    pub const DEFAULT_DARK_BG: Self = Self::rgb(0x17, 0x17, 0x17);

    /// Constructs an opaque RGBA color (`a = 255`).
    #[must_use]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// Constructs an RGBA color with explicit alpha.
    #[must_use]
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// True when alpha is zero (unset background).
    #[must_use]
    pub const fn is_transparent(self) -> bool {
        self.a == 0
    }

    /// Scales RGB channels by `2 / 3` for dim ANSI named colors.
    #[must_use]
    pub const fn dimmed(self) -> Self {
        Self {
            r: ((self.r as u16 * 2) / 3) as u8,
            g: ((self.g as u16 * 2) / 3) as u8,
            b: ((self.b as u16 * 2) / 3) as u8,
            a: self.a,
        }
    }

    /// Converts to a normalized GPUI [`Rgba`].
    #[must_use]
    pub fn to_gpui_rgba(self) -> Rgba {
        Rgba {
            r: f32::from(self.r) / 255.0,
            g: f32::from(self.g) / 255.0,
            b: f32::from(self.b) / 255.0,
            a: f32::from(self.a) / 255.0,
        }
    }

    /// Converts to GPUI [`Hsla`].
    #[must_use]
    pub fn to_hsla(self) -> Hsla {
        Hsla::from(self.to_gpui_rgba())
    }
}

impl From<TermRgba> for Rgba {
    fn from(value: TermRgba) -> Self {
        value.to_gpui_rgba()
    }
}

impl From<TermRgba> for Hsla {
    fn from(value: TermRgba) -> Self {
        value.to_hsla()
    }
}

/// Resolves an xterm 256-color palette index (`0..=255`) into [`TermRgba`].
#[must_use]
pub const fn ansi_index_to_rgba(index: u8) -> TermRgba {
    const CUBE_STEPS: [u8; 6] = [0, 95, 135, 175, 215, 255];

    if index < 16 {
        ANSI_BASE_16[index as usize]
    } else if index < 232 {
        let offset = index - 16;
        let r = CUBE_STEPS[(offset / 36) as usize];
        let g = CUBE_STEPS[((offset % 36) / 6) as usize];
        let b = CUBE_STEPS[(offset % 6) as usize];
        TermRgba::rgb(r, g, b)
    } else {
        let gray = 8 + (index - 232) * 10;
        TermRgba::rgb(gray, gray, gray)
    }
}

/// Visual attributes of a single terminal cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CellStyle {
    pub fg: TermRgba,
    pub bg: TermRgba,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
    pub dim: bool,
}

impl Default for CellStyle {
    fn default() -> Self {
        Self {
            fg: TermRgba::DEFAULT_FG,
            bg: TermRgba::TRANSPARENT,
            bold: false,
            italic: false,
            underline: false,
            inverse: false,
            dim: false,
        }
    }
}

impl CellStyle {
    /// Resolves effective `(foreground, optional_background)` GPUI colors against
    /// the active Calm + Diri surface palette, applying `inverse` and `dim`.
    #[must_use]
    pub fn resolve_colors(
        &self,
        theme_fg: Hsla,
        theme_bg: Hsla,
        dark_theme: bool,
    ) -> (Hsla, Option<Hsla>) {
        let raw_fg = if self.fg.is_transparent() || (!dark_theme && self.fg == TermRgba::DEFAULT_FG)
        {
            theme_fg
        } else {
            self.fg.to_hsla()
        };

        let raw_bg = if self.bg.is_transparent() {
            None
        } else {
            Some(self.bg.to_hsla())
        };

        let (mut fg, bg) = if self.inverse {
            (raw_bg.unwrap_or(theme_bg), Some(raw_fg))
        } else {
            (raw_fg, raw_bg)
        };

        if self.dim {
            fg = fg.opacity(0.64);
        }

        (fg, bg)
    }
}

/// Content and style of a single grid cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermCell {
    /// Base Unicode scalar (`' '` for an empty cell, `'\0'` for a wide-char trailing spacer).
    pub ch: char,
    /// Zero-width or combining codepoints belonging to this cell's grapheme cluster.
    pub extra: String,
    /// Display width in columns (`1` narrow, `2` wide, `0` wide-char spacer).
    pub width: u8,
    /// Cell visual style.
    pub style: CellStyle,
}

impl Default for TermCell {
    fn default() -> Self {
        Self::blank()
    }
}

impl TermCell {
    /// Creates an empty single-width space cell with default styling.
    #[must_use]
    pub fn blank() -> Self {
        Self {
            ch: ' ',
            extra: String::new(),
            width: 1,
            style: CellStyle::default(),
        }
    }

    /// Creates a trailing spacer cell following a 2-column wide character.
    #[must_use]
    pub fn wide_spacer(style: CellStyle) -> Self {
        Self {
            ch: '\0',
            extra: String::new(),
            width: 0,
            style,
        }
    }

    /// True if this cell is the trailing spacer column of a wide character.
    #[must_use]
    pub const fn is_wide_spacer(&self) -> bool {
        self.width == 0
    }

    /// Appends this cell's visible grapheme cluster into `out` (no-op for wide spacers).
    pub fn push_text_into(&self, out: &mut String) {
        if self.width == 0 {
            return;
        }
        let base = if self.ch == '\0' { ' ' } else { self.ch };
        out.push(base);
        if !self.extra.is_empty() {
            out.push_str(&self.extra);
        }
    }
}

/// Single rendered row in a [`TerminalSnapshot`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TermRow {
    pub cells: Vec<TermCell>,
    pub wrapped: bool,
}

impl TermRow {
    /// Full untrimmed UTF-8 text of the row, omitting wide-character trailing spacers.
    #[must_use]
    pub fn text(&self) -> String {
        let mut out = String::with_capacity(self.cells.len());
        for cell in &self.cells {
            cell.push_text_into(&mut out);
        }
        out
    }

    /// Row text with trailing ASCII spaces stripped.
    #[must_use]
    pub fn trimmed_text(&self) -> String {
        let mut out = self.text();
        let trimmed_len = out.trim_end_matches(' ').len();
        out.truncate(trimmed_len);
        out
    }
}

/// Visual shape of the terminal cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TermCursorShape {
    #[default]
    Block,
    Underline,
    Bar,
    HollowBlock,
}

/// Cursor coordinates, visibility, and visual shape within the current viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorState {
    /// Zero-indexed column in the viewport.
    pub col: u16,
    /// Zero-indexed row in the viewport.
    pub row: u16,
    /// True when the cursor is enabled (DEC mode 25) and inside the visible viewport.
    pub visible: bool,
    /// Requested cursor shape.
    pub shape: TermCursorShape,
    /// Whether cursor blinking is requested by terminal state.
    pub blinking: bool,
}

impl Default for CursorState {
    fn default() -> Self {
        Self {
            col: 0,
            row: 0,
            visible: true,
            shape: TermCursorShape::Block,
            blinking: false,
        }
    }
}

/// Complete viewport snapshot produced by a [`TerminalEngine`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSnapshot {
    pub cols: u16,
    pub rows: Vec<TermRow>,
    pub cursor: CursorState,
    /// Number of lines currently scrolled back from the live bottom (`0` at live output).
    pub scrollback_offset: usize,
    /// Total lines retained in scrollback history above the active screen.
    pub scrollback_total: usize,
}

impl TerminalSnapshot {
    /// Number of visible rows in this snapshot.
    #[must_use]
    pub fn row_count(&self) -> u16 {
        self.rows.len() as u16
    }

    /// Trimmed text of `row_idx`, or an empty string if out of range.
    #[must_use]
    pub fn line_text(&self, row_idx: usize) -> String {
        self.rows
            .get(row_idx)
            .map(TermRow::trimmed_text)
            .unwrap_or_default()
    }

    /// Looks up the cell at `(col, row)`.
    #[must_use]
    pub fn cell(&self, col: u16, row: u16) -> Option<&TermCell> {
        self.rows
            .get(usize::from(row))
            .and_then(|r| r.cells.get(usize::from(col)))
    }
}

/// Backend-neutral VT parser and screen buffer interface (`Ghostty VT` or `Alacritty VT`).
pub trait TerminalEngine {
    /// Feeds raw PTY output bytes into the VT state machine.
    fn feed_bytes(&mut self, bytes: &[u8]);

    /// Resizes the terminal grid to `cols` x `rows` cells.
    fn resize(&mut self, cols: u16, rows: u16);

    /// Captures the currently visible viewport cells, styles, cursor, and scrollback position.
    fn snapshot(&self) -> TerminalSnapshot;

    /// Returns the window/tab title set via OSC 0/2 sequences, when non-empty.
    fn title(&self) -> Option<String>;

    /// Encodes a GPUI [`Keystroke`] into bytes to write to PTY stdin, respecting terminal modes.
    fn encode_key(&self, key: &Keystroke) -> Option<Vec<u8>>;

    /// Human-readable backend badge label (`"Ghostty VT"` or `"Alacritty VT"`).
    fn backend_name(&self) -> &'static str;

    /// Scrolls the viewport by `delta_lines` (positive scrolls up into history, negative down).
    fn scroll(&mut self, _delta_lines: i32) {}

    /// Snaps the viewport back to live output at the bottom of scrollback.
    fn scroll_to_bottom(&mut self) {}

    /// Resets terminal state while keeping current grid dimensions.
    fn reset(&mut self) {}

    /// Drains any queued VT response bytes (such as DSR or DA1 answers) that must go back to the PTY.
    fn take_pty_writes(&mut self) -> Vec<Vec<u8>> {
        Vec::new()
    }
}

/// Standard xterm / VT key encoder shared as the baseline for `AlacrittyVtEngine`
/// and as a fallback for unmapped Unicode keystrokes.
#[must_use]
pub fn encode_xterm_key(
    key: &Keystroke,
    app_cursor: bool,
    bracketed_paste_newline: bool,
) -> Option<Vec<u8>> {
    let _ = bracketed_paste_newline;
    if key.is_modifier_key() || key.modifiers.platform {
        return None;
    }

    let shift = key.modifiers.shift;
    let alt = key.modifiers.alt;
    let ctrl = key.modifiers.control;
    let xterm_mod = 1 + u8::from(shift) + (u8::from(alt) * 2) + (u8::from(ctrl) * 4);
    let has_mods = xterm_mod > 1;
    let name = key.key.as_str();

    // Special named keys.
    match name {
        "enter" => {
            return Some(if alt { vec![0x1b, b'\r'] } else { vec![b'\r'] });
        }
        "backspace" => {
            let byte = if ctrl { 0x08 } else { 0x7f };
            return Some(if alt { vec![0x1b, byte] } else { vec![byte] });
        }
        "tab" => {
            if shift {
                return Some(b"\x1b[Z".to_vec());
            }
            return Some(if alt { vec![0x1b, b'\t'] } else { vec![b'\t'] });
        }
        "escape" => {
            return Some(if alt { vec![0x1b, 0x1b] } else { vec![0x1b] });
        }
        "space" => {
            if ctrl {
                return Some(if alt { vec![0x1b, 0x00] } else { vec![0x00] });
            }
            return Some(if alt { vec![0x1b, b' '] } else { vec![b' '] });
        }
        "up" | "down" | "right" | "left" | "home" | "end" => {
            let suffix = match name {
                "up" => b'A',
                "down" => b'B',
                "right" => b'C',
                "left" => b'D',
                "home" => b'H',
                "end" => b'F',
                _ => unreachable!(),
            };
            if has_mods {
                return Some(format!("\x1b[1;{xterm_mod}{}", suffix as char).into_bytes());
            }
            let prefix = if app_cursor { b'O' } else { b'[' };
            return Some(vec![0x1b, prefix, suffix]);
        }
        "insert" | "delete" | "pageup" | "pagedown" => {
            let code = match name {
                "insert" => 2,
                "delete" => 3,
                "pageup" => 5,
                "pagedown" => 6,
                _ => unreachable!(),
            };
            return Some(if has_mods {
                format!("\x1b[{code};{xterm_mod}~").into_bytes()
            } else {
                format!("\x1b[{code}~").into_bytes()
            });
        }
        "f1" | "f2" | "f3" | "f4" => {
            let suffix = match name {
                "f1" => 'P',
                "f2" => 'Q',
                "f3" => 'R',
                "f4" => 'S',
                _ => unreachable!(),
            };
            return Some(if has_mods {
                format!("\x1b[1;{xterm_mod}{suffix}").into_bytes()
            } else {
                format!("\x1bO{suffix}").into_bytes()
            });
        }
        "f5" | "f6" | "f7" | "f8" | "f9" | "f10" | "f11" | "f12" => {
            let code = match name {
                "f5" => 15,
                "f6" => 17,
                "f7" => 18,
                "f8" => 19,
                "f9" => 20,
                "f10" => 21,
                "f11" => 23,
                "f12" => 24,
                _ => unreachable!(),
            };
            return Some(if has_mods {
                format!("\x1b[{code};{xterm_mod}~").into_bytes()
            } else {
                format!("\x1b[{code}~").into_bytes()
            });
        }
        _ => {}
    }

    // Control + ASCII key combinations (`Ctrl+A`..`Ctrl+Z`, `Ctrl+[`, `Ctrl+\`, `Ctrl+]`, etc.).
    if ctrl && let Some(ctrl_byte) = encode_ctrl_char(name) {
        return Some(if alt {
            vec![0x1b, ctrl_byte]
        } else {
            vec![ctrl_byte]
        });
    }

    // Printable character input: prefer `key_char` when not holding Alt/Ctrl so layout/shift
    // mappings work naturally, falling back to `key` for synthetic keystrokes.
    if !ctrl {
        if !alt
            && let Some(text) = key.key_char.as_deref()
            && !text.is_empty()
        {
            return Some(text.as_bytes().to_vec());
        }

        if name.chars().count() == 1 {
            let ch = name.chars().next()?;
            let out_ch = if shift { ch.to_ascii_uppercase() } else { ch };
            let mut bytes = Vec::with_capacity(5);
            if alt {
                bytes.push(0x1b);
            }
            let mut buf = [0u8; 4];
            bytes.extend_from_slice(out_ch.encode_utf8(&mut buf).as_bytes());
            return Some(bytes);
        }
    }

    None
}

fn encode_ctrl_char(key_name: &str) -> Option<u8> {
    if key_name.len() != 1 {
        return None;
    }
    let b = key_name.as_bytes()[0];
    match b {
        b'a'..=b'z' => Some(b - b'a' + 1),
        b'A'..=b'Z' => Some(b - b'A' + 1),
        b'@' | b'2' | b' ' => Some(0x00),
        b'[' | b'3' => Some(0x1b),
        b'\\' | b'4' => Some(0x1c),
        b']' | b'5' => Some(0x1d),
        b'^' | b'6' => Some(0x1e),
        b'_' | b'/' | b'7' => Some(0x1f),
        b'?' | b'8' => Some(0x7f),
        _ => None,
    }
}
