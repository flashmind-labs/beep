use gpui_kit::{Keystroke, Modifiers};

use super::{ANSI_BASE_16, TermCursorShape, TermRgba, ansi_index_to_rgba, create_default_engine};
use crate::theme::BeepPalette;

#[test]
fn default_engine_initializes_clean_grid_and_backend_name() {
    let engine = create_default_engine(80, 24);
    assert!(matches!(
        engine.backend_name(),
        "Ghostty VT" | "Alacritty VT"
    ));
    assert_eq!(engine.title(), None);

    let snap = engine.snapshot();
    assert_eq!(snap.cols, 80);
    assert_eq!(snap.row_count(), 24);
    assert_eq!(snap.cursor.col, 0);
    assert_eq!(snap.cursor.row, 0);
    assert!(snap.cursor.visible);
    assert_eq!(snap.scrollback_offset, 0);
    assert_eq!(snap.line_text(0), "");
}

#[test]
fn parses_ansi_16_256_truecolor_and_style_attributes() {
    let mut engine = create_default_engine(80, 24);

    // Bold bright-green "OK", space, italic+underline 256-color fg/bg "WARN",
    // space, dim+inverse truecolor "ERR", then reset ".".
    engine.feed_bytes(
        b"\x1b[1;32mOK\x1b[0m \x1b[3;4;38;5;208;48;5;24mWARN\x1b[0m \x1b[2;7;38;2;255;128;64;48;2;16;32;48mERR\x1b[0m.",
    );

    let snap = engine.snapshot();
    assert_eq!(snap.line_text(0), "OK WARN ERR.");
    assert_eq!(snap.cursor.row, 0);
    assert_eq!(snap.cursor.col, 12);

    // "OK" (cols 0..2): bold ANSI green (index 2), transparent default bg.
    let ok_cell = snap.cell(0, 0).expect("cell (0, 0)");
    assert_eq!(ok_cell.ch, 'O');
    assert_eq!(ok_cell.style.fg, ANSI_BASE_16[2]);
    assert_eq!(ok_cell.style.bg, TermRgba::TRANSPARENT);
    assert!(ok_cell.style.bold);
    assert!(!ok_cell.style.italic);
    assert!(!ok_cell.style.underline);

    // Plain space at col 2 after SGR 0 reset.
    let space_cell = snap.cell(2, 0).expect("cell (2, 0)");
    assert_eq!(space_cell.ch, ' ');
    assert_eq!(space_cell.style.fg, TermRgba::DEFAULT_FG);
    assert_eq!(space_cell.style.bg, TermRgba::TRANSPARENT);
    assert!(!space_cell.style.bold);

    // "WARN" (cols 3..7): italic + underline + 256-color fg(208) and bg(24).
    let warn_cell = snap.cell(3, 0).expect("cell (3, 0)");
    assert_eq!(warn_cell.ch, 'W');
    assert_eq!(warn_cell.style.fg, ansi_index_to_rgba(208));
    assert_eq!(warn_cell.style.bg, ansi_index_to_rgba(24));
    assert!(warn_cell.style.italic);
    assert!(warn_cell.style.underline);
    assert!(!warn_cell.style.bold);

    // "ERR" (cols 8..11): dim + inverse + truecolor RGB fg(255,128,64) and bg(16,32,48).
    let err_cell = snap.cell(8, 0).expect("cell (8, 0)");
    assert_eq!(err_cell.ch, 'E');
    assert_eq!(err_cell.style.fg, TermRgba::rgb(255, 128, 64));
    assert_eq!(err_cell.style.bg, TermRgba::rgb(16, 32, 48));
    assert!(err_cell.style.dim);
    assert!(err_cell.style.inverse);

    // Verify theme resolution swaps fg/bg under `inverse` and applies dim opacity.
    let dark = BeepPalette::dark();
    let (resolved_fg, resolved_bg) = err_cell
        .style
        .resolve_colors(dark.fg, dark.sheet, dark.dark);
    assert!(resolved_bg.is_some());
    assert!(resolved_fg.a < 1.0);

    // Trailing "." at col 11 after reset.
    let dot_cell = snap.cell(11, 0).expect("cell (11, 0)");
    assert_eq!(dot_cell.ch, '.');
    assert_eq!(dot_cell.style.fg, TermRgba::DEFAULT_FG);
    assert_eq!(dot_cell.style.bg, TermRgba::TRANSPARENT);
    assert!(!dot_cell.style.inverse);
    assert!(!dot_cell.style.dim);
}

#[test]
fn handles_cursor_movement_visibility_and_shapes() {
    let mut engine = create_default_engine(80, 24);

    // Move to 1-indexed row 5, col 10 -> 0-indexed (col=9, row=4), print "X" -> cursor at (10, 4).
    engine.feed_bytes(b"\x1b[5;10HX");
    let snap = engine.snapshot();
    assert_eq!(snap.cell(9, 4).map(|c| c.ch), Some('X'));
    assert_eq!(snap.cursor.col, 10);
    assert_eq!(snap.cursor.row, 4);

    // Move up 2 rows (\x1b[2A -> row 2), left 4 cols (\x1b[4D -> col 6), print "Y" -> cursor (7, 2).
    engine.feed_bytes(b"\x1b[2A\x1b[4DY");
    let snap = engine.snapshot();
    assert_eq!(snap.cell(6, 2).map(|c| c.ch), Some('Y'));
    assert_eq!(snap.cursor.col, 7);
    assert_eq!(snap.cursor.row, 2);

    // Hide cursor (DECTCEM \x1b[?25l) and switch cursor shape to steady underline (\x1b[4 q).
    engine.feed_bytes(b"\x1b[?25l\x1b[4 q");
    let snap = engine.snapshot();
    assert!(!snap.cursor.visible);
    assert_eq!(snap.cursor.shape, TermCursorShape::Underline);

    // Re-show cursor (\x1b[?25h) and switch to bar (\x1b[6 q).
    engine.feed_bytes(b"\x1b[?25h\x1b[6 q");
    let snap = engine.snapshot();
    assert!(snap.cursor.visible);
    assert_eq!(snap.cursor.shape, TermCursorShape::Bar);
}

#[test]
fn clears_line_and_screen_accurately() {
    let mut engine = create_default_engine(80, 24);

    engine.feed_bytes(b"first line\r\nsecond line\r\nthird line");
    let snap = engine.snapshot();
    assert_eq!(snap.line_text(0), "first line");
    assert_eq!(snap.line_text(1), "second line");
    assert_eq!(snap.line_text(2), "third line");

    // Move to row 2 col 7 ("second| line") and erase to end of line (\x1b[K).
    engine.feed_bytes(b"\x1b[2;7H\x1b[K");
    let snap = engine.snapshot();
    assert_eq!(snap.line_text(1), "second");

    // Clear entire screen and home cursor (\x1b[2J\x1b[H), then write fresh prompt.
    engine.feed_bytes(b"\x1b[2J\x1b[H$ ready");
    let snap = engine.snapshot();
    assert_eq!(snap.line_text(0), "$ ready");
    assert_eq!(snap.line_text(1), "");
    assert_eq!(snap.line_text(2), "");
    assert_eq!(snap.cursor.col, 7);
    assert_eq!(snap.cursor.row, 0);
}

#[test]
fn renders_utf8_multibyte_wide_cjk_and_box_drawing_sequences() {
    let mut engine = create_default_engine(80, 24);

    engine.feed_bytes("café naïve\r\n日本語!\r\n┌──┐".as_bytes());
    let snap = engine.snapshot();

    assert_eq!(snap.line_text(0), "café naïve");
    assert_eq!(snap.line_text(1), "日本語!");
    assert_eq!(snap.line_text(2), "┌──┐");

    // Verify wide CJK cells occupy 2 columns each: cell 0 ('日', width 2), cell 1 (spacer, width 0),
    // cell 2 ('本', width 2), cell 3 (spacer), cell 4 ('語', width 2), cell 5 (spacer), cell 6 ('!', width 1).
    let c0 = snap.cell(0, 1).expect("col 0");
    let c1 = snap.cell(1, 1).expect("col 1");
    let c2 = snap.cell(2, 1).expect("col 2");
    let c6 = snap.cell(6, 1).expect("col 6");
    assert_eq!(c0.ch, '日');
    assert_eq!(c0.width, 2);
    assert!(c1.is_wide_spacer());
    assert_eq!(c2.ch, '本');
    assert_eq!(c2.width, 2);
    assert_eq!(c6.ch, '!');
    assert_eq!(c6.width, 1);
}

#[test]
fn tracks_osc_title_scrollback_resize_and_key_encoding() {
    let mut engine = create_default_engine(80, 24);

    // Set OSC 2 window title.
    engine.feed_bytes(b"\x1b]2;beep-dev-shell\x07");
    assert_eq!(engine.title().as_deref(), Some("beep-dev-shell"));

    // Push 30 numbered lines into a 24-row viewport so 6+ lines enter scrollback.
    for idx in 1..=30 {
        let line = if idx < 30 {
            format!("line-{idx:02}\r\n")
        } else {
            format!("line-{idx:02}")
        };
        engine.feed_bytes(line.as_bytes());
    }

    let live = engine.snapshot();
    assert_eq!(live.scrollback_offset, 0);
    assert!(live.scrollback_total >= 6);
    assert_eq!(live.line_text(23), "line-30");

    // Scroll up 6 lines into history: top visible row becomes `line-01`.
    engine.scroll(6);
    let scrolled = engine.snapshot();
    assert_eq!(scrolled.scrollback_offset, 6);
    assert_eq!(scrolled.line_text(0), "line-01");

    // Snap back to live bottom.
    engine.scroll_to_bottom();
    assert_eq!(engine.snapshot().scrollback_offset, 0);

    // Resize to 100x32.
    engine.resize(100, 32);
    let resized = engine.snapshot();
    assert_eq!(resized.cols, 100);
    assert_eq!(resized.row_count(), 32);

    // Key encoding in normal vs application cursor mode (DECCKM).
    let up = Keystroke {
        modifiers: Modifiers::none(),
        key: "up".to_owned(),
        key_char: None,
    };
    assert_eq!(
        engine.encode_key(&up).as_deref(),
        Some(b"\x1b[A".as_slice())
    );

    engine.feed_bytes(b"\x1b[?1h");
    assert_eq!(
        engine.encode_key(&up).as_deref(),
        Some(b"\x1bOA".as_slice())
    );

    let ctrl_c = Keystroke {
        modifiers: Modifiers {
            control: true,
            ..Modifiers::none()
        },
        key: "c".to_owned(),
        key_char: None,
    };
    assert_eq!(engine.encode_key(&ctrl_c).as_deref(), Some(&[0x03][..]));
}
