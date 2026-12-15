//! Native GPUI terminal emulator with Ghostty (`libghostty-vt`) and pure-Rust
//! Alacritty (`alacritty_terminal`) VT backends.

pub mod alacritty;
pub mod engine;
#[cfg(any(target_os = "macos", feature = "ghostty"))]
pub mod ghostty;
pub mod pane;

#[cfg(test)]
mod tests;

pub use alacritty::AlacrittyVtEngine;
pub use engine::{
    ANSI_BASE_16, CellStyle, CursorState, DEFAULT_COLS, DEFAULT_ROWS, TermCell, TermCursorShape,
    TermRgba, TermRow, TerminalEngine, TerminalSnapshot, ansi_index_to_rgba,
};
#[cfg(any(target_os = "macos", feature = "ghostty"))]
pub use ghostty::GhosttyVtEngine;
pub use pane::{
    TERMINAL_FONT_SIZE_PX, TERMINAL_HEADER_HEIGHT_PX, TERMINAL_LINE_HEIGHT_PX, TerminalPane,
    TerminalPaneEvent, create_default_engine,
};
