//! Keyboard shortcuts registry, keystroke resolver, and instant `Cmd+/` (`Ctrl+/`)
//! Keyboard Shortcuts modal sheet ported from `shortcuts.ts`, `shortcutsheet.tsx`,
//! and `windowkeys.ts`.
//!
//! Renders with zero entrance or exit animation per `AGENTS.md`.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, EventEmitter, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke, MouseButton, ParentElement as _,
    Render, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div, point, px, rgb,
};

use crate::icons::{self, UiGlyph};
use crate::theme::{BeepPalette, RADIUS_MD, RADIUS_SM, RADIUS_XS, mono_font, sans_font};

/// Fixed width of the centered 2-column Keyboard Shortcuts dialog (`760px`).
pub const SHORTCUTS_SHEET_WIDTH_PX: f32 = 760.0;

/// Fixed height of the filter input row inside the sheet (`38px`).
pub const SHORTCUTS_FILTER_HEIGHT_PX: f32 = 38.0;

/// Maximum height of the scrollable 2-column sections body (`500px`).
pub const SHORTCUTS_MAX_BODY_HEIGHT_PX: f32 = 500.0;

const SHORTCUTS_SCRIM_TOP_OFFSET_PX: f32 = 56.0;
const SHORTCUTS_SEARCH_GLYPH_PX: f32 = 14.0;
const SHORTCUTS_SCROLL_STEP_PX: f32 = 84.0;

/// One documented shortcut row: its key cap notation and what it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ShortcutRow {
    pub keys: &'static str,
    pub does: &'static str,
}

/// One section of documented shortcuts grouped by where they apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ShortcutSection {
    pub title: &'static str,
    pub rows: &'static [ShortcutRow],
}

/// Complete keyboard shortcut catalog matching Beep's `shortcuts.ts`.
pub const SHORTCUTS: &[ShortcutSection] = &[
    ShortcutSection {
        title: "Anywhere",
        rows: &[ShortcutRow {
            keys: "⌥ ⌥",
            does: "Open or hide Beep",
        }],
    },
    ShortcutSection {
        title: "General",
        rows: &[
            ShortcutRow {
                keys: "⌘= ⌘-",
                does: "Zoom in, out",
            },
            ShortcutRow {
                keys: "⌘0",
                does: "Actual size",
            },
        ],
    },
    ShortcutSection {
        title: "Window",
        rows: &[
            ShortcutRow {
                keys: "⌘K",
                does: "Search",
            },
            ShortcutRow {
                keys: "⌘B",
                does: "Notifications",
            },
            ShortcutRow {
                keys: "⌥Tab",
                does: "Switch active conversations; hold Option to choose",
            },
            ShortcutRow {
                keys: "⌥⇧Tab",
                does: "Previous active conversation",
            },
            ShortcutRow {
                keys: "⌃Tab",
                does: "Next running session in this project",
            },
            ShortcutRow {
                keys: "⌃⇧Tab",
                does: "Previous running session in this project",
            },
            ShortcutRow {
                keys: "⇧⌘E",
                does: "Show or hide the left panel",
            },
            ShortcutRow {
                keys: "⌘E",
                does: "Fold the sidebar; beside a project's sessions, show it over them",
            },
            ShortcutRow {
                keys: "⌘,",
                does: "Settings",
            },
            ShortcutRow {
                keys: "⌘/",
                does: "Keyboard shortcuts",
            },
            ShortcutRow {
                keys: "⌘N",
                does: "New agent session",
            },
            ShortcutRow {
                keys: "⇧⌘N",
                does: "Open the conversation in a window",
            },
            ShortcutRow {
                keys: "⌘[",
                does: "Back",
            },
            ShortcutRow {
                keys: "⌘]",
                does: "Forward",
            },
            ShortcutRow {
                keys: "⌘W",
                does: "Close tab, else hide",
            },
            ShortcutRow {
                keys: "⌘Q",
                does: "Quit Beep",
            },
            ShortcutRow {
                keys: "esc",
                does: "End Voice while it shows, else up one page",
            },
        ],
    },
    ShortcutSection {
        title: "Projects",
        rows: &[
            ShortcutRow {
                keys: "⇧⌘N",
                does: "Open project in a window",
            },
            ShortcutRow {
                keys: "⌘F",
                does: "Search projects, on the Projects page",
            },
            ShortcutRow {
                keys: "⌘T",
                does: "New terminal in the project",
            },
            ShortcutRow {
                keys: "↩",
                does: "Start a session from the project input",
            },
        ],
    },
    ShortcutSection {
        title: "Find in chat",
        rows: &[
            ShortcutRow {
                keys: "⌘F",
                does: "Find in the conversation",
            },
            ShortcutRow {
                keys: "⌘G / ⇧⌘G",
                does: "Next or previous match, while searching",
            },
            ShortcutRow {
                keys: "↩",
                does: "Next match, in the search field",
            },
            ShortcutRow {
                keys: "⇧↩",
                does: "Previous match, in the search field",
            },
            ShortcutRow {
                keys: "esc",
                does: "Close search",
            },
        ],
    },
    ShortcutSection {
        title: "Agent session",
        rows: &[
            ShortcutRow {
                keys: "↩",
                does: "Send, or steer a running turn",
            },
            ShortcutRow {
                keys: "⇧↩",
                does: "New line",
            },
            ShortcutRow {
                keys: "hold ⌥",
                does: "Dictate while held",
            },
            ShortcutRow {
                keys: "⇧tab",
                does: "Change mode",
            },
            ShortcutRow {
                keys: "⌘↩",
                does: "Allow, or start the agent",
            },
            ShortcutRow {
                keys: "⌘D",
                does: "Deny",
            },
            ShortcutRow {
                keys: "⌘.",
                does: "Stop the turn",
            },
            ShortcutRow {
                keys: "⇧⌘W",
                does: "Close session",
            },
            ShortcutRow {
                keys: "⇧⌘M",
                does: "Pick the model, on the start form and in a conversation",
            },
            ShortcutRow {
                keys: "tab",
                does: "Switch Agent and Manager, in a project's task field",
            },
            ShortcutRow {
                keys: "↑ ↓",
                does: "Move through models, in the model search",
            },
            ShortcutRow {
                keys: "⌘U",
                does: "Open or fold thoughts",
            },
            ShortcutRow {
                keys: "⌘Y",
                does: "Open or fold commands",
            },
            ShortcutRow {
                keys: "⇧⌘Y",
                does: "Open or fold the last command",
            },
            ShortcutRow {
                keys: "home / ⌘↑",
                does: "Top of the log",
            },
            ShortcutRow {
                keys: "end / ⌘↓",
                does: "End of the log",
            },
        ],
    },
    ShortcutSection {
        title: "Side pane",
        rows: &[
            ShortcutRow {
                keys: "⌘J Right",
                does: "Hide or show the right pane",
            },
            ShortcutRow {
                keys: "⌘J Down",
                does: "Hide or show the bottom pane",
            },
            ShortcutRow {
                keys: "⌘1",
                does: "Focus chat",
            },
            ShortcutRow {
                keys: "⌘2-9",
                does: "Pane tab by its place",
            },
            ShortcutRow {
                keys: "⌘O",
                does: "Open folder in the editor, or from the bar the session in the window",
            },
            ShortcutRow {
                keys: "⇧esc",
                does: "Zoom the pane",
            },
            ShortcutRow {
                keys: "⌃tab",
                does: "Next tab",
            },
            ShortcutRow {
                keys: "⌃⇧tab",
                does: "Previous tab",
            },
            ShortcutRow {
                keys: "esc",
                does: "Terminal back to the input",
            },
        ],
    },
    ShortcutSection {
        title: "Terminals",
        rows: &[
            ShortcutRow {
                keys: "Shift+Esc",
                does: "Focus the selected terminal on the Terminals page",
            },
            ShortcutRow {
                keys: "⌘N",
                does: "New terminal like this one",
            },
            ShortcutRow {
                keys: "⌃`",
                does: "New terminal in the session folder",
            },
            ShortcutRow {
                keys: "⌃← / ⌥←",
                does: "Word back",
            },
            ShortcutRow {
                keys: "⌃→ / ⌥→",
                does: "Word forward",
            },
            ShortcutRow {
                keys: "⌘←",
                does: "Line start",
            },
            ShortcutRow {
                keys: "⌘→",
                does: "Line end",
            },
            ShortcutRow {
                keys: "⌥⌫",
                does: "Delete word",
            },
            ShortcutRow {
                keys: "⌘⌫",
                does: "Delete to line start",
            },
            ShortcutRow {
                keys: "⌥⌦",
                does: "Delete next word",
            },
        ],
    },
    ShortcutSection {
        title: "Review",
        rows: &[
            ShortcutRow {
                keys: "j",
                does: "Next file",
            },
            ShortcutRow {
                keys: "k",
                does: "Previous file",
            },
            ShortcutRow {
                keys: "x",
                does: "Fold the file",
            },
            ShortcutRow {
                keys: "/",
                does: "Filter files",
            },
            ShortcutRow {
                keys: "⌘↩",
                does: "Add the comment",
            },
        ],
    },
    ShortcutSection {
        title: "Search",
        rows: &[
            ShortcutRow {
                keys: "↑ ↓",
                does: "Move",
            },
            ShortcutRow {
                keys: "↩",
                does: "Open",
            },
            ShortcutRow {
                keys: "→",
                does: "Open a project's sessions",
            },
            ShortcutRow {
                keys: "←",
                does: "Back to search results",
            },
            ShortcutRow {
                keys: "tab",
                does: "Back to the input",
            },
            ShortcutRow {
                keys: "esc",
                does: "Close",
            },
        ],
    },
    ShortcutSection {
        title: "Sheets and menus",
        rows: &[
            ShortcutRow {
                keys: "esc",
                does: "Close",
            },
            ShortcutRow {
                keys: "↑ ↓",
                does: "Move in a menu",
            },
            ShortcutRow {
                keys: "⌘↩",
                does: "Confirm a sheet",
            },
        ],
    },
];

fn squash(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

fn unfiltered_shortcuts() -> &'static [(&'static str, Vec<ShortcutRow>)] {
    static ALL_SHORTCUTS: OnceLock<Vec<(&'static str, Vec<ShortcutRow>)>> = OnceLock::new();
    ALL_SHORTCUTS.get_or_init(|| {
        SHORTCUTS
            .iter()
            .map(|section| (section.title, section.rows.to_vec()))
            .collect()
    })
}

/// Filters [`SHORTCUTS`] case- and space-insensitively across section titles,
/// action descriptions, and key notations, matching `filterShortcuts` in `shortcuts.ts`.
pub fn filter_shortcuts(query: &str) -> Vec<(&'static str, Vec<ShortcutRow>)> {
    let q = squash(query);
    if q.is_empty() {
        return unfiltered_shortcuts().to_vec();
    }

    let mut out = Vec::new();
    for section in SHORTCUTS {
        if squash(section.title).contains(&q) {
            out.push((section.title, section.rows.to_vec()));
            continue;
        }

        let rows: Vec<ShortcutRow> = section
            .rows
            .iter()
            .copied()
            .filter(|row| squash(row.does).contains(&q) || squash(row.keys).contains(&q))
            .collect();
        if !rows.is_empty() {
            out.push((section.title, rows));
        }
    }

    out
}

/// Typed root workspace action resolved from a global keystroke.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorkspaceShortcut {
    TogglePalette,
    OpenSettings,
    ToggleShortcuts,
    ToggleSidebar,
    ToggleLeftPanel,
    OpenWindow,
    NewSession,
    NewTerminal,
    NavBack,
    NavForward,
    NextActiveSession,
    PrevActiveSession,
    NextProjectSession,
    PrevProjectSession,
    ToggleNotifications,
    CycleMode,
    FocusChat,
    SelectDockTab(usize),
    OpenInExternal,
    ZoomPane,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    FindInView,
    FindNext,
    FindPrev,
    CloseSession,
    OpenModelPicker,
    ApprovePending,
    DenyPending,
    StopTurn,
    ScrollChatTop,
    ScrollChatBottom,
    ToggleThoughts,
    ToggleCommands,
    ToggleLastCommand,
    ReviewNextFile,
    ReviewPrevFile,
    ReviewFoldFile,
    FilterFiles,
    Escape,
}

impl WorkspaceShortcut {
    /// Alias preserving `HistoryBack` naming for back navigation.
    #[allow(non_upper_case_globals)]
    pub const HistoryBack: Self = Self::NavBack;

    /// Alias preserving `HistoryForward` naming for forward navigation.
    #[allow(non_upper_case_globals)]
    pub const HistoryForward: Self = Self::NavForward;
}

/// Active workspace state flags used to gate context-dependent shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ShortcutContext {
    pub overlay_open: bool,
    pub has_pending_question: bool,
    pub on_session: bool,
    pub input_focused: bool,
    pub on_diff: bool,
    pub on_files: bool,
    pub on_terminals: bool,
    pub find_open: bool,
}

/// Resolves a GPUI [`Keystroke`] against [`ShortcutContext`] into a [`WorkspaceShortcut`].
///
/// Accepts `platform` (`Cmd` on macOS) or `control` (`Ctrl` on Linux/Windows) for
/// primary app shortcuts while keeping `Alt+Tab`, `Ctrl+Tab`, `Ctrl+\``, and `Shift+Esc`
/// distinct and gating unmodified navigation/review keys on `!ctx.input_focused`.
pub fn resolve_workspace_shortcut(
    ks: &Keystroke,
    ctx: ShortcutContext,
) -> Option<WorkspaceShortcut> {
    let m = ks.modifiers;
    let key = ks.key.as_str();
    let unmodified = !m.platform && !m.control && !m.alt && !m.shift;

    if unmodified && (key.eq_ignore_ascii_case("escape") || key.eq_ignore_ascii_case("esc")) {
        return Some(WorkspaceShortcut::Escape);
    }

    let cmd_or_ctrl = (m.platform && !m.control) || (m.control && !m.platform);

    if ctx.overlay_open {
        if cmd_or_ctrl && !m.alt && !m.shift {
            if key.eq_ignore_ascii_case("k") {
                return Some(WorkspaceShortcut::TogglePalette);
            }
            if key.eq_ignore_ascii_case("b") {
                return Some(WorkspaceShortcut::ToggleNotifications);
            }
            if key == "/" || key.eq_ignore_ascii_case("slash") {
                return Some(WorkspaceShortcut::ToggleShortcuts);
            }
            if key == "," || key.eq_ignore_ascii_case("comma") {
                return Some(WorkspaceShortcut::OpenSettings);
            }
        }
        return None;
    }

    if m.shift
        && !m.platform
        && !m.control
        && !m.alt
        && (key.eq_ignore_ascii_case("escape") || key.eq_ignore_ascii_case("esc"))
    {
        return Some(WorkspaceShortcut::ZoomPane);
    }

    if m.shift
        && !m.platform
        && !m.control
        && !m.alt
        && ctx.on_session
        && !ctx.on_terminals
        && key.eq_ignore_ascii_case("tab")
    {
        return Some(WorkspaceShortcut::CycleMode);
    }

    if m.alt && !m.platform && !m.control && key.eq_ignore_ascii_case("tab") {
        return Some(if m.shift {
            WorkspaceShortcut::PrevActiveSession
        } else {
            WorkspaceShortcut::NextActiveSession
        });
    }

    if m.alt && !m.platform && !m.control && !m.shift && !ctx.input_focused && !ctx.on_terminals {
        if key.eq_ignore_ascii_case("left") || key.eq_ignore_ascii_case("arrowleft") {
            return Some(WorkspaceShortcut::NavBack);
        }
        if key.eq_ignore_ascii_case("right") || key.eq_ignore_ascii_case("arrowright") {
            return Some(WorkspaceShortcut::NavForward);
        }
    }

    if m.control && !m.platform && !m.alt && key.eq_ignore_ascii_case("tab") {
        return Some(if m.shift {
            WorkspaceShortcut::PrevProjectSession
        } else {
            WorkspaceShortcut::NextProjectSession
        });
    }

    if m.control
        && !m.platform
        && !m.alt
        && !m.shift
        && (key == "`" || key.eq_ignore_ascii_case("backquote"))
    {
        return Some(WorkspaceShortcut::NewTerminal);
    }

    if unmodified && !ctx.input_focused && !ctx.on_terminals {
        if ctx.on_session {
            if key.eq_ignore_ascii_case("home") {
                return Some(WorkspaceShortcut::ScrollChatTop);
            }
            if key.eq_ignore_ascii_case("end") {
                return Some(WorkspaceShortcut::ScrollChatBottom);
            }
        }
        if ctx.on_diff {
            if key.eq_ignore_ascii_case("j") {
                return Some(WorkspaceShortcut::ReviewNextFile);
            }
            if key.eq_ignore_ascii_case("k") {
                return Some(WorkspaceShortcut::ReviewPrevFile);
            }
            if key.eq_ignore_ascii_case("x") {
                return Some(WorkspaceShortcut::ReviewFoldFile);
            }
        }
        if (ctx.on_files || ctx.on_diff) && (key == "/" || key.eq_ignore_ascii_case("slash")) {
            return Some(WorkspaceShortcut::FilterFiles);
        }
        return None;
    }

    if !cmd_or_ctrl || m.alt {
        return None;
    }

    if key == "="
        || key == "+"
        || key.eq_ignore_ascii_case("equal")
        || key.eq_ignore_ascii_case("plus")
    {
        return Some(WorkspaceShortcut::ZoomIn);
    }

    if m.shift {
        if key.eq_ignore_ascii_case("n") {
            return Some(WorkspaceShortcut::OpenWindow);
        }
        if key.eq_ignore_ascii_case("e") {
            return Some(WorkspaceShortcut::ToggleLeftPanel);
        }
        if ctx.find_open && key.eq_ignore_ascii_case("g") {
            return Some(WorkspaceShortcut::FindPrev);
        }
        if key.eq_ignore_ascii_case("m") {
            return Some(WorkspaceShortcut::OpenModelPicker);
        }
        if ctx.on_session {
            if key.eq_ignore_ascii_case("w") {
                return Some(WorkspaceShortcut::CloseSession);
            }
            if key.eq_ignore_ascii_case("y") {
                return Some(WorkspaceShortcut::ToggleLastCommand);
            }
        }
        return None;
    }

    if key == "-" || key.eq_ignore_ascii_case("minus") {
        return Some(WorkspaceShortcut::ZoomOut);
    }
    if key == "0" {
        return Some(WorkspaceShortcut::ZoomReset);
    }
    if key.eq_ignore_ascii_case("f") {
        return Some(WorkspaceShortcut::FindInView);
    }
    if ctx.find_open && key.eq_ignore_ascii_case("g") {
        return Some(WorkspaceShortcut::FindNext);
    }
    if key.eq_ignore_ascii_case("k") {
        return Some(WorkspaceShortcut::TogglePalette);
    }
    if key == "," || key.eq_ignore_ascii_case("comma") {
        return Some(WorkspaceShortcut::OpenSettings);
    }
    if key == "/" || key.eq_ignore_ascii_case("slash") {
        return Some(WorkspaceShortcut::ToggleShortcuts);
    }
    if key.eq_ignore_ascii_case("e") {
        return Some(WorkspaceShortcut::ToggleSidebar);
    }
    if key.eq_ignore_ascii_case("n") {
        return Some(if ctx.on_terminals {
            WorkspaceShortcut::NewTerminal
        } else {
            WorkspaceShortcut::NewSession
        });
    }
    if key.eq_ignore_ascii_case("t") {
        return Some(WorkspaceShortcut::NewTerminal);
    }
    if key == "[" || key.eq_ignore_ascii_case("bracketleft") {
        return Some(WorkspaceShortcut::NavBack);
    }
    if key == "]" || key.eq_ignore_ascii_case("bracketright") {
        return Some(WorkspaceShortcut::NavForward);
    }
    if key.eq_ignore_ascii_case("b") {
        return Some(WorkspaceShortcut::ToggleNotifications);
    }
    if key == "1" {
        return Some(WorkspaceShortcut::FocusChat);
    }
    if let Some(slot) = match key {
        "2" => Some(0),
        "3" => Some(1),
        "4" => Some(2),
        "5" => Some(3),
        "6" => Some(4),
        "7" => Some(5),
        "8" => Some(6),
        "9" => Some(7),
        _ => None,
    } {
        return Some(WorkspaceShortcut::SelectDockTab(slot));
    }
    if key.eq_ignore_ascii_case("o") {
        return Some(WorkspaceShortcut::OpenInExternal);
    }

    if ctx.has_pending_question {
        if key.eq_ignore_ascii_case("enter") || key.eq_ignore_ascii_case("return") {
            return Some(WorkspaceShortcut::ApprovePending);
        }
        if key.eq_ignore_ascii_case("d") {
            return Some(WorkspaceShortcut::DenyPending);
        }
    }

    if ctx.on_session {
        if key == "." || key.eq_ignore_ascii_case("period") {
            return Some(WorkspaceShortcut::StopTurn);
        }
        if key.eq_ignore_ascii_case("up") || key.eq_ignore_ascii_case("arrowup") {
            return Some(WorkspaceShortcut::ScrollChatTop);
        }
        if key.eq_ignore_ascii_case("down") || key.eq_ignore_ascii_case("arrowdown") {
            return Some(WorkspaceShortcut::ScrollChatBottom);
        }
        if key.eq_ignore_ascii_case("u") {
            return Some(WorkspaceShortcut::ToggleThoughts);
        }
        if key.eq_ignore_ascii_case("y") {
            return Some(WorkspaceShortcut::ToggleCommands);
        }
    }

    None
}

/// Visual token inside a row's trailing keycap cluster (`<kbd>` cap or `"or"` joiner).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeycapToken {
    Cap(String),
    Or,
}

/// Formats macOS symbol notation into ASCII labels on Linux/Windows so bundled
/// `IBM Plex Mono` renders crisp keycaps without missing-glyph boxes.
pub fn format_keys_for_platform(keys: &str, is_macos: bool) -> String {
    if is_macos {
        return keys.to_owned();
    }

    keys.replace("⌥ ⌥", "Ctrl+Alt+Space")
        .replace("hold ⌥", "hold Alt")
        .replace("⇧⌘", "Ctrl+Shift+")
        .replace("⌥⇧", "Alt+Shift+")
        .replace("⌃⇧", "Ctrl+Shift+")
        .replace('⌘', "Ctrl+")
        .replace('⌥', "Alt+")
        .replace('⌃', "Ctrl+")
        .replace('⇧', "Shift+")
        .replace('↩', "Enter")
        .replace('↑', "Up")
        .replace('↓', "Down")
        .replace('←', "Left")
        .replace('→', "Right")
        .replace('⌫', "Bksp")
        .replace('⌦', "Del")
}

/// Splits a shortcut string like `"⌃← / ⌥←"` or `"⌘= ⌘-"` into `<kbd>` caps and `"or"` separators.
pub fn parse_keycap_tokens(display_keys: &str) -> Vec<KeycapToken> {
    let mut out = Vec::new();
    for (alt_idx, alternative) in display_keys.split(" / ").enumerate() {
        if alt_idx > 0 {
            out.push(KeycapToken::Or);
        }
        for cap in alternative.split_whitespace() {
            if !cap.is_empty() {
                out.push(KeycapToken::Cap(cap.to_owned()));
            }
        }
    }
    out
}

/// Splits filtered sections into two height-balanced contiguous columns preserving section order.
pub fn split_sections_two_columns<T>(sections: &[(&'static str, Vec<T>)]) -> usize {
    if sections.len() <= 1 {
        return sections.len();
    }

    let weights: Vec<usize> = sections.iter().map(|(_, rows)| 2 + rows.len()).collect();
    let total: usize = weights.iter().sum();

    let mut best_split = 1usize;
    let mut best_diff = usize::MAX;
    let mut left_sum = 0usize;

    for (idx, weight) in weights
        .iter()
        .enumerate()
        .take(sections.len().saturating_sub(1))
    {
        left_sum += *weight;
        let right_sum = total.saturating_sub(left_sum);
        let diff = left_sum.abs_diff(right_sum);
        if diff < best_diff {
            best_diff = diff;
            best_split = idx + 1;
        }
    }

    best_split
}

pub use crate::palette_view::{
    palette_kbd_bg as shortcuts_kbd_bg, palette_panel_bg as shortcuts_panel_bg,
    palette_panel_border as shortcuts_panel_border,
};

/// Shortcut keys use the same resting outline as command hints.
pub fn shortcuts_kbd_border(palette: &BeepPalette) -> Hsla {
    crate::palette_view::palette_kbd_border(palette, false)
}

/// Events emitted by [`ShortcutsSheet`] to the parent workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutsSheetEvent {
    Dismissed,
}

fn sync_shortcuts_filter_cache(
    cached_query: &mut String,
    filtered_sections: &mut Vec<(&'static str, Vec<ShortcutRow>)>,
    query: &str,
) -> bool {
    if cached_query == query {
        return false;
    }
    cached_query.clear();
    cached_query.push_str(query);
    *filtered_sections = filter_shortcuts(query);
    true
}

/// Instant `Cmd+/` (`Ctrl+/`) Keyboard Shortcuts modal GPUI entity.
pub struct ShortcutsSheet {
    input: Entity<InputState>,
    list_scroll: ScrollHandle,
    open: bool,
    cached_query: String,
    filtered_sections: Vec<(&'static str, Vec<ShortcutRow>)>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ShortcutsSheetEvent> for ShortcutsSheet {}

impl ShortcutsSheet {
    /// Creates a closed `ShortcutsSheet` entity ready to be toggled on `Cmd+/` or `Ctrl+/`.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter shortcuts..."));

        let sub = cx.subscribe_in(
            &input,
            window,
            |this, state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let changed = {
                        let raw = state.read(cx).value();
                        if this.cached_query == raw.as_ref() {
                            false
                        } else {
                            let owned = raw.to_string();
                            sync_shortcuts_filter_cache(
                                &mut this.cached_query,
                                &mut this.filtered_sections,
                                &owned,
                            )
                        }
                    };
                    if changed {
                        this.list_scroll.set_offset(point(px(0.0), px(0.0)));
                        cx.notify();
                    }
                }
            },
        );

        Self {
            input,
            list_scroll: ScrollHandle::new(),
            open: false,
            cached_query: String::new(),
            filtered_sections: filter_shortcuts(""),
            _subscriptions: vec![sub],
        }
    }

    /// Returns whether the shortcuts sheet modal is currently open.
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// Returns the currently filtered `(section_title, rows)` pairs.
    pub fn filtered_sections(&self) -> &[(&'static str, Vec<ShortcutRow>)] {
        &self.filtered_sections
    }

    /// Opens the shortcuts sheet immediately, resets the filter, and focuses the filter input.
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = true;
        let _ =
            sync_shortcuts_filter_cache(&mut self.cached_query, &mut self.filtered_sections, "");
        self.list_scroll.set_offset(point(px(0.0), px(0.0)));
        self.input.update(cx, |state, cx| {
            state.clean(window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    /// Toggles the shortcuts sheet open or closed with zero animation delay.
    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.dismiss(cx);
        } else {
            self.open(window, cx);
        }
    }

    /// Closes the shortcuts sheet immediately without emitting [`ShortcutsSheetEvent::Dismissed`].
    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.open = false;
            cx.notify();
        }
    }

    /// Closes the shortcuts sheet immediately and emits [`ShortcutsSheetEvent::Dismissed`].
    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.open = false;
            cx.emit(ShortcutsSheetEvent::Dismissed);
            cx.notify();
        }
    }

    fn scroll_by(&self, delta_y: f32) {
        let cur_y = f32::from(self.list_scroll.offset().y);
        let next_y = (cur_y - delta_y).min(0.0);
        self.list_scroll.set_offset(point(px(0.0), px(next_y)));
    }

    fn handle_key_capture(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let m = ks.modifiers;
        let cmd_or_ctrl = (m.platform && !m.control) || (m.control && !m.platform);

        if ks.key.eq_ignore_ascii_case("escape") || ks.key.eq_ignore_ascii_case("esc") {
            window.prevent_default();
            cx.stop_propagation();
            self.dismiss(cx);
            return;
        }

        if cmd_or_ctrl
            && !m.alt
            && !m.shift
            && (ks.key == "/" || ks.key.eq_ignore_ascii_case("slash"))
        {
            window.prevent_default();
            cx.stop_propagation();
            self.dismiss(cx);
            return;
        }

        if !m.platform && !m.control && !m.alt && !m.shift {
            match ks.key.as_str() {
                "down" => {
                    window.prevent_default();
                    cx.stop_propagation();
                    self.scroll_by(SHORTCUTS_SCROLL_STEP_PX);
                    cx.notify();
                }
                "up" => {
                    window.prevent_default();
                    cx.stop_propagation();
                    self.scroll_by(-SHORTCUTS_SCROLL_STEP_PX);
                    cx.notify();
                }
                "pagedown" => {
                    window.prevent_default();
                    cx.stop_propagation();
                    self.scroll_by(SHORTCUTS_SCROLL_STEP_PX * 3.0);
                    cx.notify();
                }
                "pageup" => {
                    window.prevent_default();
                    cx.stop_propagation();
                    self.scroll_by(-SHORTCUTS_SCROLL_STEP_PX * 3.0);
                    cx.notify();
                }
                _ => {}
            }
        }
    }
}

impl Render for ShortcutsSheet {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }

        let palette = BeepPalette::current(cx);
        {
            let raw_query = self.input.read(cx).value();
            if self.cached_query != raw_query.as_ref() {
                let owned_query = raw_query.to_string();
                let _ = sync_shortcuts_filter_cache(
                    &mut self.cached_query,
                    &mut self.filtered_sections,
                    &owned_query,
                );
            }
        }

        let total_rows: usize = self
            .filtered_sections
            .iter()
            .map(|(_, rows)| rows.len())
            .sum();
        let is_filtering = !self.cached_query.trim().is_empty();

        let mut header_right = div().flex().items_center().gap(px(8.0));
        if is_filtering {
            header_right = header_right.child(
                div()
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(format!(
                        "{total_rows} {}",
                        if total_rows == 1 { "match" } else { "matches" }
                    ))),
            );
        }
        header_right = header_right.child(
            div()
                .id("shortcuts-sheet-esc-close")
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.dismiss(cx);
                }))
                .child(render_kbd_cap(SharedString::from("esc"), true, &palette)),
        );

        let header = div()
            .w_full()
            .px(px(20.0))
            .pt(px(15.0))
            .pb(px(10.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .font_family(sans_font())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(15.0))
                    .text_color(palette.fg)
                    .child("Keyboard shortcuts"),
            )
            .child(header_right);

        let filter_row = div()
            .w_full()
            .px(px(20.0))
            .pb(px(12.0))
            .border_b_1()
            .border_color(palette.border)
            .child(
                div()
                    .w_full()
                    .h(px(SHORTCUTS_FILTER_HEIGHT_PX - 4.0))
                    .px(px(10.0))
                    .rounded(px(RADIUS_SM))
                    .bg(palette.bg_hover)
                    .border_1()
                    .border_color(palette.border)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(icons::render_glyph(
                        UiGlyph::Search,
                        SHORTCUTS_SEARCH_GLYPH_PX,
                        palette.muted,
                    ))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.input)
                                .appearance(false)
                                .bordered(false)
                                .focus_bordered(false)
                                .cleanable(true)
                                .w_full()
                                .font_family(sans_font())
                                .text_size(px(13.0))
                                .text_color(palette.fg),
                        ),
                    ),
            );

        let body = render_sections_scroll_body(
            &self.filtered_sections,
            Some(&self.list_scroll),
            "shortcuts-sheet-scroll",
            &palette,
        );

        let footer = render_shortcuts_footer(total_rows, &palette);
        let lit_top = div()
            .w_full()
            .h(px(1.0))
            .bg(palette.dark_tint(0.08, palette.border));

        let dialog = div()
            .id("shortcuts-sheet-dialog")
            .w(px(SHORTCUTS_SHEET_WIDTH_PX))
            .rounded(px(RADIUS_MD))
            .bg(shortcuts_panel_bg(&palette))
            .border_1()
            .border_color(shortcuts_panel_border(&palette))
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .capture_key_down(cx.listener(Self::handle_key_capture))
            .child(lit_top)
            .child(header)
            .child(filter_row)
            .child(body)
            .child(footer);

        let scrim_bg = if palette.dark {
            Hsla::from(rgb(0x000000)).opacity(0.52)
        } else {
            palette.fg.opacity(0.18)
        };

        div()
            .id("shortcuts-sheet-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(scrim_bg)
            .flex()
            .items_start()
            .justify_center()
            .pt(px(SHORTCUTS_SCRIM_TOP_OFFSET_PX))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.dismiss(cx);
                }),
            )
            .child(dialog)
            .into_any_element()
    }
}

/// Callback invoked when the stateless shortcuts sheet requests dismissal.
pub type ShortcutsCloseAction = Rc<dyn Fn(&mut Window, &mut App)>;

/// Stateless renderer for the `Cmd+/` Keyboard Shortcuts sheet when mounted without an entity.
pub fn render_shortcuts_sheet(
    open: bool,
    palette: &BeepPalette,
    on_close: ShortcutsCloseAction,
) -> AnyElement {
    if !open {
        return div().into_any_element();
    }

    let sections = unfiltered_shortcuts();
    let total_rows: usize = sections.iter().map(|(_, rows)| rows.len()).sum();
    let close_for_esc = Rc::clone(&on_close);
    let close_for_key = Rc::clone(&on_close);
    let close_for_backdrop = on_close;

    let header = div()
        .w_full()
        .px(px(20.0))
        .py(px(13.0))
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(15.0))
                .text_color(palette.fg)
                .child("Keyboard shortcuts"),
        )
        .child(
            div()
                .id("shortcuts-sheet-stateless-esc")
                .cursor_pointer()
                .on_click(move |_, window, cx| close_for_esc(window, cx))
                .child(render_kbd_cap(SharedString::from("esc"), true, palette)),
        );

    let body = render_sections_scroll_body(sections, None, "shortcuts-sheet-stateless", palette);
    let footer = render_shortcuts_footer(total_rows, palette);
    let lit_top = div()
        .w_full()
        .h(px(1.0))
        .bg(palette.dark_tint(0.08, palette.border));

    let dialog = div()
        .id("shortcuts-sheet-stateless-dialog")
        .w(px(SHORTCUTS_SHEET_WIDTH_PX))
        .rounded(px(RADIUS_MD))
        .bg(shortcuts_panel_bg(palette))
        .border_1()
        .border_color(shortcuts_panel_border(palette))
        .shadow_lg()
        .overflow_hidden()
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .capture_key_down(move |event: &KeyDownEvent, window, cx| {
            let ks = &event.keystroke;
            let m = ks.modifiers;
            let cmd_or_ctrl = (m.platform && !m.control) || (m.control && !m.platform);
            let is_esc =
                ks.key.eq_ignore_ascii_case("escape") || ks.key.eq_ignore_ascii_case("esc");
            let is_toggle = cmd_or_ctrl
                && !m.alt
                && !m.shift
                && (ks.key == "/" || ks.key.eq_ignore_ascii_case("slash"));
            if is_esc || is_toggle {
                window.prevent_default();
                cx.stop_propagation();
                close_for_key(window, cx);
            }
        })
        .child(lit_top)
        .child(header)
        .child(body)
        .child(footer);

    let scrim_bg = if palette.dark {
        Hsla::from(rgb(0x000000)).opacity(0.52)
    } else {
        palette.fg.opacity(0.18)
    };

    div()
        .id("shortcuts-sheet-stateless-backdrop")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .bg(scrim_bg)
        .flex()
        .items_start()
        .justify_center()
        .pt(px(SHORTCUTS_SCRIM_TOP_OFFSET_PX))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            close_for_backdrop(window, cx);
        })
        .child(dialog)
        .into_any_element()
}

fn render_shortcuts_footer(total_rows: usize, palette: &BeepPalette) -> AnyElement {
    let toggle_cap = if cfg!(target_os = "macos") {
        "⌘/"
    } else {
        "Ctrl+/"
    };

    div()
        .w_full()
        .px(px(20.0))
        .py(px(6.5))
        .border_t_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(render_kbd_cap(SharedString::from("↑↓"), true, palette))
                .child(
                    div()
                        .font_family(mono_font())
                        .text_size(px(11.0))
                        .text_color(palette.dim)
                        .child("scroll"),
                )
                .child(
                    div()
                        .font_family(mono_font())
                        .text_size(px(10.5))
                        .text_color(palette.dim.opacity(0.75))
                        .child("·"),
                )
                .child(render_kbd_cap(
                    SharedString::from(toggle_cap),
                    true,
                    palette,
                ))
                .child(
                    div()
                        .font_family(sans_font())
                        .text_size(px(11.0))
                        .text_color(palette.dim)
                        .child("or"),
                )
                .child(render_kbd_cap(SharedString::from("esc"), true, palette))
                .child(
                    div()
                        .font_family(mono_font())
                        .text_size(px(11.0))
                        .text_color(palette.dim)
                        .child("close"),
                ),
        )
        .child(
            div()
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child(SharedString::from(format!(
                    "{total_rows} {}",
                    if total_rows == 1 {
                        "shortcut"
                    } else {
                        "shortcuts"
                    }
                ))),
        )
        .into_any_element()
}

enum PreparedKeycapToken {
    Cap(SharedString),
    Or,
}

struct PreparedShortcutsRenderCache {
    upper_titles: HashMap<&'static str, SharedString>,
    key_tokens: HashMap<&'static str, Box<[PreparedKeycapToken]>>,
    section_ids: Vec<ElementId>,
}

fn prepared_shortcuts_render_cache() -> &'static PreparedShortcutsRenderCache {
    static CACHE: OnceLock<PreparedShortcutsRenderCache> = OnceLock::new();
    CACHE.get_or_init(|| {
        let is_macos = cfg!(target_os = "macos");
        let mut upper_titles = HashMap::with_capacity(SHORTCUTS.len());
        let mut key_tokens = HashMap::with_capacity(72);
        let mut section_ids = Vec::with_capacity(SHORTCUTS.len());

        for (idx, section) in SHORTCUTS.iter().enumerate() {
            section_ids.push(ElementId::Name(SharedString::from(format!(
                "shortcuts-sec-{idx}"
            ))));
            upper_titles.insert(
                section.title,
                SharedString::from(section.title.to_ascii_uppercase()),
            );
            for row in section.rows {
                key_tokens.entry(row.keys).or_insert_with(|| {
                    let display = format_keys_for_platform(row.keys, is_macos);
                    parse_keycap_tokens(&display)
                        .into_iter()
                        .map(|tok| match tok {
                            KeycapToken::Cap(label) => {
                                PreparedKeycapToken::Cap(SharedString::from(label))
                            }
                            KeycapToken::Or => PreparedKeycapToken::Or,
                        })
                        .collect::<Vec<_>>()
                        .into_boxed_slice()
                });
            }
        }

        PreparedShortcutsRenderCache {
            upper_titles,
            key_tokens,
            section_ids,
        }
    })
}

fn render_sections_scroll_body(
    sections: &[(&'static str, Vec<ShortcutRow>)],
    scroll_handle: Option<&ScrollHandle>,
    scroll_id: &'static str,
    palette: &BeepPalette,
) -> AnyElement {
    if sections.is_empty() {
        return div()
            .w_full()
            .px(px(20.0))
            .py(px(30.0))
            .flex()
            .items_center()
            .justify_center()
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(12.5))
            .text_color(palette.muted)
            .child("No shortcut matches.")
            .into_any_element();
    }

    let prepared = prepared_shortcuts_render_cache();
    let split_idx = split_sections_two_columns(sections);
    let (left_slice, right_slice) = sections.split_at(split_idx);

    let mut left_col = div().flex_1().min_w_0().flex().flex_col().gap(px(16.0));
    for (sec_idx, (title, rows)) in left_slice.iter().enumerate() {
        left_col = left_col.child(render_shortcut_section(
            sec_idx, title, rows, prepared, palette,
        ));
    }

    let mut grid = div()
        .w_full()
        .px(px(20.0))
        .py(px(14.0))
        .flex()
        .items_start()
        .gap(px(28.0))
        .child(left_col);

    if !right_slice.is_empty() {
        let mut right_col = div().flex_1().min_w_0().flex().flex_col().gap(px(16.0));
        for (offset, (title, rows)) in right_slice.iter().enumerate() {
            right_col = right_col.child(render_shortcut_section(
                split_idx + offset,
                title,
                rows,
                prepared,
                palette,
            ));
        }
        grid = grid.child(right_col);
    }

    if let Some(handle) = scroll_handle {
        let scroll_inner = div()
            .id(ElementId::Name(SharedString::from(scroll_id)))
            .w_full()
            .max_h(px(SHORTCUTS_MAX_BODY_HEIGHT_PX))
            .overflow_y_scroll()
            .track_scroll(handle)
            .child(grid);

        div()
            .relative()
            .w_full()
            .child(scroll_inner)
            .vertical_scrollbar(handle)
            .into_any_element()
    } else {
        div()
            .id(ElementId::Name(SharedString::from(scroll_id)))
            .w_full()
            .max_h(px(SHORTCUTS_MAX_BODY_HEIGHT_PX))
            .overflow_y_scroll()
            .child(grid)
            .into_any_element()
    }
}

fn render_shortcut_section(
    section_index: usize,
    title: &'static str,
    rows: &[ShortcutRow],
    prepared: &PreparedShortcutsRenderCache,
    palette: &BeepPalette,
) -> AnyElement {
    let upper_title = prepared
        .upper_titles
        .get(title)
        .cloned()
        .unwrap_or_else(|| SharedString::from(title.to_ascii_uppercase()));
    let section_id = prepared
        .section_ids
        .get(section_index)
        .cloned()
        .unwrap_or_else(|| {
            ElementId::Name(SharedString::from(format!("shortcuts-sec-{section_index}")))
        });

    let heading = div()
        .w_full()
        .pb(px(4.0))
        .mb(px(2.0))
        .border_b_1()
        .border_color(palette.border.opacity(0.65))
        .font_family(mono_font())
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(10.5))
        .text_color(palette.dim)
        .child(upper_title);

    let mut block = div()
        .id(section_id)
        .w_full()
        .flex()
        .flex_col()
        .gap(px(2.5))
        .child(heading);

    for row in rows {
        block = block.child(render_shortcut_row(row, prepared, palette));
    }

    block.into_any_element()
}

fn render_shortcut_row(
    row: &ShortcutRow,
    prepared: &PreparedShortcutsRenderCache,
    palette: &BeepPalette,
) -> AnyElement {
    let mut caps = div().flex_shrink_0().flex().items_center().gap(px(4.0));

    if let Some(tokens) = prepared.key_tokens.get(row.keys) {
        for token in tokens.iter() {
            match token {
                PreparedKeycapToken::Cap(label) => {
                    caps = caps.child(render_kbd_cap(label.clone(), false, palette));
                }
                PreparedKeycapToken::Or => {
                    caps = caps.child(
                        div()
                            .px(px(2.0))
                            .font_family(sans_font())
                            .font_weight(FontWeight::NORMAL)
                            .text_size(px(11.0))
                            .text_color(palette.dim)
                            .child("or"),
                    );
                }
            }
        }
    } else {
        let display_keys = format_keys_for_platform(row.keys, cfg!(target_os = "macos"));
        for token in parse_keycap_tokens(&display_keys) {
            match token {
                KeycapToken::Cap(label) => {
                    caps = caps.child(render_kbd_cap(SharedString::from(label), false, palette));
                }
                KeycapToken::Or => {
                    caps = caps.child(
                        div()
                            .px(px(2.0))
                            .font_family(sans_font())
                            .font_weight(FontWeight::NORMAL)
                            .text_size(px(11.0))
                            .text_color(palette.dim)
                            .child("or"),
                    );
                }
            }
        }
    }

    div()
        .w_full()
        .py(px(3.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.5))
                .line_height(px(18.0))
                .text_color(palette.fg)
                .child(row.does),
        )
        .child(caps)
        .into_any_element()
}

fn render_kbd_cap(label: SharedString, subtle: bool, palette: &BeepPalette) -> AnyElement {
    let text_color = if subtle {
        palette.muted
    } else if palette.dark {
        Hsla::from(rgb(0xD2D5DC))
    } else {
        palette.fg
    };

    div()
        .flex_shrink_0()
        .min_w(px(20.0))
        .px(px(5.0))
        .py(px(1.5))
        .rounded(px(RADIUS_XS))
        .bg(shortcuts_kbd_bg(palette))
        .border_1()
        .border_color(shortcuts_kbd_border(palette))
        .flex()
        .items_center()
        .justify_center()
        .font_family(mono_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(10.5))
        .text_color(text_color)
        .child(label)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        KeycapToken, SHORTCUTS, ShortcutContext, ShortcutRow, WorkspaceShortcut, filter_shortcuts,
        format_keys_for_platform, parse_keycap_tokens, resolve_workspace_shortcut,
        shortcuts_kbd_bg, shortcuts_kbd_border, shortcuts_panel_bg, shortcuts_panel_border,
        split_sections_two_columns, sync_shortcuts_filter_cache,
    };
    use crate::theme::BeepPalette;
    use gpui_kit::{Hsla, Keystroke, Modifiers, rgb};

    fn ks_cmd(key: &str) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                platform: true,
                ..Modifiers::none()
            },
            key: key.to_owned(),
            key_char: None,
        }
    }

    fn ks_ctrl(key: &str) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Modifiers::none()
            },
            key: key.to_owned(),
            key_char: None,
        }
    }

    fn ks_plain(key: &str) -> Keystroke {
        Keystroke {
            modifiers: Modifiers::none(),
            key: key.to_owned(),
            key_char: None,
        }
    }

    fn ks_with(key: &str, modifiers: Modifiers) -> Keystroke {
        Keystroke {
            modifiers,
            key: key.to_owned(),
            key_char: None,
        }
    }

    #[test]
    fn shortcuts_catalog_covers_all_eleven_sections_including_quit_beep() {
        let titles: Vec<&str> = SHORTCUTS.iter().map(|s| s.title).collect();
        assert_eq!(
            titles,
            vec![
                "Anywhere",
                "General",
                "Window",
                "Projects",
                "Find in chat",
                "Agent session",
                "Side pane",
                "Terminals",
                "Review",
                "Search",
                "Sheets and menus",
            ]
        );

        let window_sec = SHORTCUTS
            .iter()
            .find(|s| s.title == "Window")
            .expect("Window section exists");
        assert!(
            window_sec
                .rows
                .iter()
                .any(|r| r.keys == "⌘Q" && r.does == "Quit Beep"),
            "Window section must include Cmd+Q Quit Beep"
        );
    }

    #[test]
    fn filter_shortcuts_matches_case_and_space_insensitively() {
        let all = filter_shortcuts("   ");
        assert_eq!(all.len(), SHORTCUTS.len());

        // Key lookup ignores case and spaces ("⌘ k" finds "⌘K").
        let cmd_k = filter_shortcuts("⌘ k");
        assert_eq!(cmd_k.len(), 1);
        assert_eq!(cmd_k[0].0, "Window");
        assert_eq!(cmd_k[0].1.len(), 1);
        assert_eq!(cmd_k[0].1[0].does, "Search");

        // Section title match preserves all rows of that section.
        let find_sec = filter_shortcuts("FIND IN CHAT");
        assert!(
            find_sec
                .iter()
                .any(|(title, rows)| *title == "Find in chat" && rows.len() == 5)
        );

        // Description match finds Quit Beep.
        let quit_hits = filter_shortcuts("quit beep");
        assert_eq!(quit_hits.len(), 1);
        assert_eq!(quit_hits[0].0, "Window");
        assert_eq!(quit_hits[0].1[0].keys, "⌘Q");

        // Unmatched query returns empty vector.
        assert!(filter_shortcuts("zzzz-no-such-shortcut").is_empty());
    }

    #[test]
    fn resolves_window_and_navigation_bindings_for_cmd_and_ctrl() {
        let ctx = ShortcutContext::default();

        for make in [ks_cmd, ks_ctrl] {
            let mut new_window = make("n");
            new_window.modifiers.shift = true;
            assert_eq!(
                resolve_workspace_shortcut(&new_window, ctx),
                Some(WorkspaceShortcut::OpenWindow)
            );
            let mut toggle = make("e");
            toggle.modifiers.shift = true;
            assert_eq!(
                resolve_workspace_shortcut(&toggle, ctx),
                Some(WorkspaceShortcut::ToggleLeftPanel)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("k"), ctx),
                Some(WorkspaceShortcut::TogglePalette)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make(","), ctx),
                Some(WorkspaceShortcut::OpenSettings)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("/"), ctx),
                Some(WorkspaceShortcut::ToggleShortcuts)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("e"), ctx),
                Some(WorkspaceShortcut::ToggleSidebar)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("n"), ctx),
                Some(WorkspaceShortcut::NewSession)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("t"), ctx),
                Some(WorkspaceShortcut::NewTerminal)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("["), ctx),
                Some(WorkspaceShortcut::HistoryBack)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("]"), ctx),
                Some(WorkspaceShortcut::HistoryForward)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("b"), ctx),
                Some(WorkspaceShortcut::ToggleNotifications)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("1"), ctx),
                Some(WorkspaceShortcut::FocusChat)
            );
            for (digit, slot) in [
                ("2", 0),
                ("3", 1),
                ("4", 2),
                ("5", 3),
                ("6", 4),
                ("7", 5),
                ("8", 6),
                ("9", 7),
            ] {
                assert_eq!(
                    resolve_workspace_shortcut(&make(digit), ctx),
                    Some(WorkspaceShortcut::SelectDockTab(slot))
                );
            }
            assert_eq!(resolve_workspace_shortcut(&make("j"), ctx), None);
            assert_eq!(
                resolve_workspace_shortcut(&make("o"), ctx),
                Some(WorkspaceShortcut::OpenInExternal)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("f"), ctx),
                Some(WorkspaceShortcut::FindInView)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("="), ctx),
                Some(WorkspaceShortcut::ZoomIn)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("+"), ctx),
                Some(WorkspaceShortcut::ZoomIn)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("equal"), ctx),
                Some(WorkspaceShortcut::ZoomIn)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("plus"), ctx),
                Some(WorkspaceShortcut::ZoomIn)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("-"), ctx),
                Some(WorkspaceShortcut::ZoomOut)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("minus"), ctx),
                Some(WorkspaceShortcut::ZoomOut)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("0"), ctx),
                Some(WorkspaceShortcut::ZoomReset)
            );
        }
    }

    #[test]
    fn keeps_alt_tab_ctrl_tab_and_ctrl_backquote_distinct() {
        let ctx = ShortcutContext::default();

        let alt_tab = ks_with(
            "tab",
            Modifiers {
                alt: true,
                ..Modifiers::none()
            },
        );
        let alt_shift_tab = ks_with(
            "tab",
            Modifiers {
                alt: true,
                shift: true,
                ..Modifiers::none()
            },
        );
        assert_eq!(
            resolve_workspace_shortcut(&alt_tab, ctx),
            Some(WorkspaceShortcut::NextActiveSession)
        );
        assert_eq!(
            resolve_workspace_shortcut(&alt_shift_tab, ctx),
            Some(WorkspaceShortcut::PrevActiveSession)
        );

        let ctrl_tab = ks_with(
            "tab",
            Modifiers {
                control: true,
                ..Modifiers::none()
            },
        );
        let ctrl_shift_tab = ks_with(
            "tab",
            Modifiers {
                control: true,
                shift: true,
                ..Modifiers::none()
            },
        );
        assert_eq!(
            resolve_workspace_shortcut(&ctrl_tab, ctx),
            Some(WorkspaceShortcut::NextProjectSession)
        );
        assert_eq!(
            resolve_workspace_shortcut(&ctrl_shift_tab, ctx),
            Some(WorkspaceShortcut::PrevProjectSession)
        );

        // Cmd+Tab is reserved for OS app switching and must not match project session cycling.
        assert_eq!(resolve_workspace_shortcut(&ks_cmd("tab"), ctx), None);

        // Ctrl+` opens a terminal in the session folder, while Cmd+` stays free for OS window cycle.
        assert_eq!(
            resolve_workspace_shortcut(&ks_ctrl("`"), ctx),
            Some(WorkspaceShortcut::NewTerminal)
        );
        assert_eq!(resolve_workspace_shortcut(&ks_cmd("`"), ctx), None);
    }

    #[test]
    fn resolves_session_pending_and_overlay_contexts_cleanly() {
        let idle_ctx = ShortcutContext::default();
        let session_ctx = ShortcutContext {
            on_session: true,
            ..ShortcutContext::default()
        };
        let pending_ctx = ShortcutContext {
            has_pending_question: true,
            on_session: true,
            ..ShortcutContext::default()
        };
        let overlay_ctx = ShortcutContext {
            overlay_open: true,
            has_pending_question: true,
            on_session: true,
            ..ShortcutContext::default()
        };

        // Pending approval bindings activate only when a question is pending.
        assert_eq!(resolve_workspace_shortcut(&ks_cmd("enter"), idle_ctx), None);
        assert_eq!(resolve_workspace_shortcut(&ks_cmd("d"), session_ctx), None);
        for make in [ks_cmd, ks_ctrl] {
            assert_eq!(
                resolve_workspace_shortcut(&make("enter"), pending_ctx),
                Some(WorkspaceShortcut::ApprovePending)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("d"), pending_ctx),
                Some(WorkspaceShortcut::DenyPending)
            );
        }

        // Session bindings activate when on_session is true.
        assert_eq!(resolve_workspace_shortcut(&ks_cmd("."), idle_ctx), None);
        assert_eq!(resolve_workspace_shortcut(&ks_cmd("up"), idle_ctx), None);
        assert_eq!(resolve_workspace_shortcut(&ks_cmd("down"), idle_ctx), None);
        assert_eq!(resolve_workspace_shortcut(&ks_cmd("u"), idle_ctx), None);
        assert_eq!(resolve_workspace_shortcut(&ks_cmd("y"), idle_ctx), None);

        for make in [ks_cmd, ks_ctrl] {
            assert_eq!(
                resolve_workspace_shortcut(&make("."), session_ctx),
                Some(WorkspaceShortcut::StopTurn)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("up"), session_ctx),
                Some(WorkspaceShortcut::ScrollChatTop)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("down"), session_ctx),
                Some(WorkspaceShortcut::ScrollChatBottom)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("u"), session_ctx),
                Some(WorkspaceShortcut::ToggleThoughts)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make("y"), session_ctx),
                Some(WorkspaceShortcut::ToggleCommands)
            );
        }

        // Escape resolves both with and without an open overlay.
        assert_eq!(
            resolve_workspace_shortcut(&ks_plain("escape"), idle_ctx),
            Some(WorkspaceShortcut::Escape)
        );
        assert_eq!(
            resolve_workspace_shortcut(&ks_plain("escape"), overlay_ctx),
            Some(WorkspaceShortcut::Escape)
        );

        // When an overlay is open, modal toggles still work while Ctrl+N stays with the modal.
        assert_eq!(
            resolve_workspace_shortcut(&ks_cmd("/"), overlay_ctx),
            Some(WorkspaceShortcut::ToggleShortcuts)
        );
        assert_eq!(
            resolve_workspace_shortcut(&ks_ctrl("k"), overlay_ctx),
            Some(WorkspaceShortcut::TogglePalette)
        );
        assert_eq!(resolve_workspace_shortcut(&ks_ctrl("n"), overlay_ctx), None);
    }

    #[test]
    fn resolves_zoom_find_shifted_session_home_end_and_review_shortcuts() {
        let cmd_shift = |key: &str| {
            ks_with(
                key,
                Modifiers {
                    platform: true,
                    shift: true,
                    ..Modifiers::none()
                },
            )
        };
        let ctrl_shift = |key: &str| {
            ks_with(
                key,
                Modifiers {
                    control: true,
                    shift: true,
                    ..Modifiers::none()
                },
            )
        };
        let shift_only = |key: &str| {
            ks_with(
                key,
                Modifiers {
                    shift: true,
                    ..Modifiers::none()
                },
            )
        };

        // Shift+Esc resolves ZoomPane even when input_focused or on_terminals is true,
        // and yields to an open modal overlay.
        for key in ["escape", "esc"] {
            assert_eq!(
                resolve_workspace_shortcut(
                    &shift_only(key),
                    ShortcutContext {
                        input_focused: true,
                        on_session: true,
                        ..ShortcutContext::default()
                    }
                ),
                Some(WorkspaceShortcut::ZoomPane)
            );
            assert_eq!(
                resolve_workspace_shortcut(
                    &shift_only(key),
                    ShortcutContext {
                        on_terminals: true,
                        input_focused: true,
                        ..ShortcutContext::default()
                    }
                ),
                Some(WorkspaceShortcut::ZoomPane)
            );
            assert_eq!(
                resolve_workspace_shortcut(
                    &shift_only(key),
                    ShortcutContext {
                        overlay_open: true,
                        ..ShortcutContext::default()
                    }
                ),
                None
            );
        }

        // Shifted ZoomIn (`⇧⌘+` and `⇧⌘=`) resolves ZoomIn, while shifted `-` and `0` do not zoom.
        let base_ctx = ShortcutContext::default();
        for make_shift in [cmd_shift, ctrl_shift] {
            for plus_key in ["=", "+", "equal", "plus"] {
                assert_eq!(
                    resolve_workspace_shortcut(&make_shift(plus_key), base_ctx),
                    Some(WorkspaceShortcut::ZoomIn)
                );
            }
            assert_eq!(resolve_workspace_shortcut(&make_shift("-"), base_ctx), None);
            assert_eq!(resolve_workspace_shortcut(&make_shift("0"), base_ctx), None);
            assert_eq!(resolve_workspace_shortcut(&make_shift("f"), base_ctx), None);

            // ⇧⌘M opens model picker everywhere (start form and session).
            assert_eq!(
                resolve_workspace_shortcut(&make_shift("m"), base_ctx),
                Some(WorkspaceShortcut::OpenModelPicker)
            );
        }

        // FindNext (`⌘G`) and FindPrev (`⇧⌘G`) require `find_open`.
        let find_ctx = ShortcutContext {
            find_open: true,
            ..ShortcutContext::default()
        };
        assert_eq!(resolve_workspace_shortcut(&ks_cmd("g"), base_ctx), None);
        assert_eq!(resolve_workspace_shortcut(&cmd_shift("g"), base_ctx), None);
        assert_eq!(
            resolve_workspace_shortcut(&ks_cmd("g"), find_ctx),
            Some(WorkspaceShortcut::FindNext)
        );
        assert_eq!(
            resolve_workspace_shortcut(&ks_ctrl("g"), find_ctx),
            Some(WorkspaceShortcut::FindNext)
        );
        assert_eq!(
            resolve_workspace_shortcut(&cmd_shift("g"), find_ctx),
            Some(WorkspaceShortcut::FindPrev)
        );
        assert_eq!(
            resolve_workspace_shortcut(&ctrl_shift("g"), find_ctx),
            Some(WorkspaceShortcut::FindPrev)
        );

        // CloseSession (`⇧⌘W`) and ToggleLastCommand (`⇧⌘Y`) require `on_session`.
        let session_ctx = ShortcutContext {
            on_session: true,
            ..ShortcutContext::default()
        };
        assert_eq!(resolve_workspace_shortcut(&cmd_shift("w"), base_ctx), None);
        assert_eq!(resolve_workspace_shortcut(&cmd_shift("y"), base_ctx), None);
        for make_shift in [cmd_shift, ctrl_shift] {
            assert_eq!(
                resolve_workspace_shortcut(&make_shift("w"), session_ctx),
                Some(WorkspaceShortcut::CloseSession)
            );
            assert_eq!(
                resolve_workspace_shortcut(&make_shift("y"), session_ctx),
                Some(WorkspaceShortcut::ToggleLastCommand)
            );
        }

        // Unmodified Home / End scroll chat only when on_session and !input_focused.
        assert_eq!(
            resolve_workspace_shortcut(&ks_plain("home"), session_ctx),
            Some(WorkspaceShortcut::ScrollChatTop)
        );
        assert_eq!(
            resolve_workspace_shortcut(&ks_plain("end"), session_ctx),
            Some(WorkspaceShortcut::ScrollChatBottom)
        );
        let session_input_ctx = ShortcutContext {
            on_session: true,
            input_focused: true,
            ..ShortcutContext::default()
        };
        assert_eq!(
            resolve_workspace_shortcut(&ks_plain("home"), session_input_ctx),
            None
        );
        assert_eq!(
            resolve_workspace_shortcut(&ks_plain("end"), session_input_ctx),
            None
        );
        assert_eq!(
            resolve_workspace_shortcut(&shift_only("home"), session_ctx),
            None
        );

        // Review shortcuts (`j`, `k`, `x`, `/`) resolve on diff/files only when `!input_focused`.
        let diff_ctx = ShortcutContext {
            on_diff: true,
            ..ShortcutContext::default()
        };
        assert_eq!(
            resolve_workspace_shortcut(&ks_plain("j"), diff_ctx),
            Some(WorkspaceShortcut::ReviewNextFile)
        );
        assert_eq!(
            resolve_workspace_shortcut(&ks_plain("k"), diff_ctx),
            Some(WorkspaceShortcut::ReviewPrevFile)
        );
        assert_eq!(
            resolve_workspace_shortcut(&ks_plain("x"), diff_ctx),
            Some(WorkspaceShortcut::ReviewFoldFile)
        );
        assert_eq!(
            resolve_workspace_shortcut(&ks_plain("/"), diff_ctx),
            Some(WorkspaceShortcut::FilterFiles)
        );

        let files_ctx = ShortcutContext {
            on_files: true,
            ..ShortcutContext::default()
        };
        assert_eq!(
            resolve_workspace_shortcut(&ks_plain("/"), files_ctx),
            Some(WorkspaceShortcut::FilterFiles)
        );
        assert_eq!(resolve_workspace_shortcut(&ks_plain("j"), files_ctx), None);

        let diff_input_ctx = ShortcutContext {
            on_diff: true,
            on_files: true,
            input_focused: true,
            ..ShortcutContext::default()
        };
        for key in ["j", "k", "x", "/"] {
            assert_eq!(
                resolve_workspace_shortcut(&ks_plain(key), diff_input_ctx),
                None,
                "review key {key:?} must not fire while input_focused is true"
            );
        }

        // On Terminals screen, ⌘N spawns a new terminal like the current one.
        let terminals_ctx = ShortcutContext {
            on_terminals: true,
            ..ShortcutContext::default()
        };
        assert_eq!(
            resolve_workspace_shortcut(&ks_cmd("n"), terminals_ctx),
            Some(WorkspaceShortcut::NewTerminal)
        );
    }

    #[test]
    fn never_swallows_plain_typing_keys_or_conflicting_modifiers() {
        let active_ctx = ShortcutContext {
            overlay_open: false,
            has_pending_question: true,
            on_session: true,
            ..ShortcutContext::default()
        };

        for key in [
            "j", "k", "x", "/", ",", ".", "1", "2", "d", "n", "t", "enter", "tab", "up", "down",
        ] {
            assert_eq!(
                resolve_workspace_shortcut(&ks_plain(key), active_ctx),
                None,
                "plain key {key:?} must not be swallowed globally"
            );
        }

        let cmd_ctrl_k = ks_with(
            "k",
            Modifiers {
                platform: true,
                control: true,
                ..Modifiers::none()
            },
        );
        let cmd_shift_k = ks_with(
            "k",
            Modifiers {
                platform: true,
                shift: true,
                ..Modifiers::none()
            },
        );
        assert_eq!(resolve_workspace_shortcut(&cmd_ctrl_k, active_ctx), None);
        assert_eq!(resolve_workspace_shortcut(&cmd_shift_k, active_ctx), None);
    }

    #[test]
    fn sheet_tokens_keycap_formatting_and_column_split_match_linear_dark_spec() {
        let dark = BeepPalette::dark();
        assert_eq!(shortcuts_panel_bg(&dark), Hsla::from(rgb(0x141519)));
        assert_eq!(shortcuts_panel_border(&dark), dark.border_strong);
        assert_eq!(
            shortcuts_kbd_bg(&dark),
            Hsla::from(rgb(0xFFFFFF)).opacity(0.055)
        );
        assert_eq!(
            shortcuts_kbd_border(&dark),
            Hsla::from(rgb(0xFFFFFF)).opacity(0.09)
        );

        assert_eq!(format_keys_for_platform("⌘K", true), "⌘K");
        assert_eq!(format_keys_for_platform("⌘K", false), "Ctrl+K");
        assert_eq!(format_keys_for_platform("⌥ ⌥", false), "Ctrl+Alt+Space");
        assert_eq!(
            format_keys_for_platform("⌃← / ⌥←", false),
            "Ctrl+Left / Alt+Left"
        );

        assert_eq!(
            parse_keycap_tokens("Ctrl+Left / Alt+Left"),
            vec![
                KeycapToken::Cap("Ctrl+Left".to_owned()),
                KeycapToken::Or,
                KeycapToken::Cap("Alt+Left".to_owned()),
            ]
        );

        let all = filter_shortcuts("");
        let split = split_sections_two_columns(&all);
        assert!(split > 0 && split < all.len());
    }

    #[test]
    fn shortcuts_filter_cache_recomputes_only_when_query_changes() {
        let mut cached_query = String::new();
        let mut filtered: Vec<(&'static str, Vec<ShortcutRow>)> = filter_shortcuts("");
        assert_eq!(filtered.len(), SHORTCUTS.len());

        // Cursor blink / scroll frames with unchanged empty query perform zero recomputation.
        assert!(!sync_shortcuts_filter_cache(
            &mut cached_query,
            &mut filtered,
            ""
        ));

        // Changing query updates cached_query and filtered sections.
        assert!(sync_shortcuts_filter_cache(
            &mut cached_query,
            &mut filtered,
            "quit beep"
        ));
        assert_eq!(cached_query, "quit beep");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].0, "Window");

        // Repeated frames with the same non-empty query hit cache.
        assert!(!sync_shortcuts_filter_cache(
            &mut cached_query,
            &mut filtered,
            "quit beep"
        ));

        // Clearing back to empty query invalidates and restores full catalog.
        assert!(sync_shortcuts_filter_cache(
            &mut cached_query,
            &mut filtered,
            ""
        ));
        assert_eq!(filtered.len(), SHORTCUTS.len());
    }

    #[test]
    fn nav_back_forward_cmd_b_and_shift_tab_respect_input_and_terminal_focus() {
        let idle_ctx = ShortcutContext::default();
        let input_ctx = ShortcutContext {
            on_session: true,
            input_focused: true,
            ..ShortcutContext::default()
        };
        let terminal_ctx = ShortcutContext {
            on_session: true,
            on_terminals: true,
            ..ShortcutContext::default()
        };
        let overlay_ctx = ShortcutContext {
            overlay_open: true,
            input_focused: true,
            ..ShortcutContext::default()
        };

        let alt_only = |key: &str| {
            ks_with(
                key,
                Modifiers {
                    alt: true,
                    ..Modifiers::none()
                },
            )
        };
        let alt_shift = |key: &str| {
            ks_with(
                key,
                Modifiers {
                    alt: true,
                    shift: true,
                    ..Modifiers::none()
                },
            )
        };
        let shift_only = |key: &str| {
            ks_with(
                key,
                Modifiers {
                    shift: true,
                    ..Modifiers::none()
                },
            )
        };

        // Cmd+[ / Ctrl+[ and Cmd+] / Ctrl+] ALWAYS resolve even when input_focused is true.
        for make in [ks_cmd, ks_ctrl] {
            for ctx in [idle_ctx, input_ctx, terminal_ctx] {
                assert_eq!(
                    resolve_workspace_shortcut(&make("["), ctx),
                    Some(WorkspaceShortcut::NavBack)
                );
                assert_eq!(
                    resolve_workspace_shortcut(&make("]"), ctx),
                    Some(WorkspaceShortcut::NavForward)
                );
                assert_eq!(
                    resolve_workspace_shortcut(&make("b"), ctx),
                    Some(WorkspaceShortcut::ToggleNotifications)
                );
            }
            // Cmd+B / Ctrl+B also resolves while an overlay is open so pressing it again closes Notifications.
            assert_eq!(
                resolve_workspace_shortcut(&make("b"), overlay_ctx),
                Some(WorkspaceShortcut::ToggleNotifications)
            );
        }

        // Alt+Left / Alt+Right resolve when !input_focused && !on_terminals,
        // and defer to text word-movement / terminal shells when input_focused or on_terminals.
        for left_key in ["left", "arrowleft"] {
            assert_eq!(
                resolve_workspace_shortcut(&alt_only(left_key), idle_ctx),
                Some(WorkspaceShortcut::NavBack)
            );
            assert_eq!(
                resolve_workspace_shortcut(&alt_only(left_key), input_ctx),
                None
            );
            assert_eq!(
                resolve_workspace_shortcut(&alt_only(left_key), terminal_ctx),
                None
            );
            assert_eq!(
                resolve_workspace_shortcut(&alt_shift(left_key), idle_ctx),
                None
            );
        }
        for right_key in ["right", "arrowright"] {
            assert_eq!(
                resolve_workspace_shortcut(&alt_only(right_key), idle_ctx),
                Some(WorkspaceShortcut::NavForward)
            );
            assert_eq!(
                resolve_workspace_shortcut(&alt_only(right_key), input_ctx),
                None
            );
            assert_eq!(
                resolve_workspace_shortcut(&alt_only(right_key), terminal_ctx),
                None
            );
            assert_eq!(
                resolve_workspace_shortcut(&alt_shift(right_key), idle_ctx),
                None
            );
        }

        // Shift+Tab cycles mode on Session (including when composer input is focused),
        // but yields on Terminals and non-Session screens.
        assert_eq!(
            resolve_workspace_shortcut(&shift_only("tab"), input_ctx),
            Some(WorkspaceShortcut::CycleMode)
        );
        assert_eq!(
            resolve_workspace_shortcut(
                &shift_only("tab"),
                ShortcutContext {
                    on_session: true,
                    ..ShortcutContext::default()
                }
            ),
            Some(WorkspaceShortcut::CycleMode)
        );
        assert_eq!(
            resolve_workspace_shortcut(&shift_only("tab"), idle_ctx),
            None
        );
        assert_eq!(
            resolve_workspace_shortcut(&shift_only("tab"), terminal_ctx),
            None
        );
        assert_eq!(
            resolve_workspace_shortcut(&shift_only("tab"), overlay_ctx),
            None
        );
    }
}
