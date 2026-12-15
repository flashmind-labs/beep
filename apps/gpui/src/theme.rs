//! Calm + Diri inspired achromatic theme system for Beep GPUI.
//!
//! Typography rules:
//! - Sans chrome (`Inter`) for navigation, prose, and labels.
//! - Zero bold on active sidebar items (selection is indicated by surface tone,
//!   not heavier type).
//! - Monospace (`IBM Plex Mono`) strictly for code, file paths, diffs, and counts.

use std::sync::OnceLock;

use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, FontWeight, Global, Hsla, Pixels, SharedString, px, rgb};

/// Preferred sans-serif font for navigation chrome and reading prose when installed.
pub const FONT_SANS: &str = "Inter";

/// Preferred monospace font reserved for code blocks, paths, diffs, and numeric counts.
pub const FONT_MONO: &str = "IBM Plex Mono";

#[cfg(target_os = "macos")]
const DEFAULT_SANS_FONT: &str = ".AppleSystemUIFont";
#[cfg(target_os = "windows")]
const DEFAULT_SANS_FONT: &str = "Segoe UI";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const DEFAULT_SANS_FONT: &str = "DejaVu Sans";

#[cfg(target_os = "macos")]
const DEFAULT_MONO_FONT: &str = "Menlo";
#[cfg(target_os = "windows")]
const DEFAULT_MONO_FONT: &str = "Consolas";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const DEFAULT_MONO_FONT: &str = "DejaVu Sans Mono";

static RESOLVED_SANS_FONT: OnceLock<SharedString> = OnceLock::new();
static RESOLVED_MONO_FONT: OnceLock<SharedString> = OnceLock::new();

/// Returns the resolved installed sans-serif font family, or the OS default before theme init.
pub fn sans_font() -> SharedString {
    RESOLVED_SANS_FONT
        .get()
        .cloned()
        .unwrap_or_else(|| SharedString::from(DEFAULT_SANS_FONT))
}

/// Returns the resolved installed monospace font family, or the OS default before theme init.
pub fn mono_font() -> SharedString {
    RESOLVED_MONO_FONT
        .get()
        .cloned()
        .unwrap_or_else(|| SharedString::from(DEFAULT_MONO_FONT))
}

/// Small control corner radius (buttons, compact chips, tool rows).
pub const RADIUS_SM: f32 = 6.0;

/// Medium container corner radius (inputs, code blocks, error callouts).
pub const RADIUS_MD: f32 = 8.0;

/// Large surface corner radius (user message bubbles, popovers, dialogs).
pub const RADIUS_LG: f32 = 12.0;

/// Pure achromatic Calm + Diri surface ladder with three semantic status accents.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeepPalette {
    pub dark: bool,
    pub frame: Hsla,
    pub sheet: Hsla,
    pub elevated: Hsla,
    pub active_pill: Hsla,
    pub hover: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,
    pub fg: Hsla,
    pub muted: Hsla,
    pub dim: Hsla,
    pub needs_you: Hsla,
    pub ok: Hsla,
    pub err: Hsla,
    pub diff_add_bg: Hsla,
    pub diff_del_bg: Hsla,
}

impl Global for BeepPalette {}

impl BeepPalette {
    /// Pure achromatic dark ladder (`#111111 -> #171717 -> #1F1F1F -> #262626`).
    pub fn dark() -> Self {
        let ok = Hsla::from(rgb(0x4CB782));
        let err = Hsla::from(rgb(0xF87171));

        Self {
            dark: true,
            frame: Hsla::from(rgb(0x111111)),
            sheet: Hsla::from(rgb(0x171717)),
            elevated: Hsla::from(rgb(0x1F1F1F)),
            active_pill: Hsla::from(rgb(0x262626)),
            hover: Hsla::from(rgb(0x1D1D1D)),
            border: Hsla::from(rgb(0x262626)),
            border_strong: Hsla::from(rgb(0x363636)),
            fg: Hsla::from(rgb(0xE7E7E7)),
            muted: Hsla::from(rgb(0x8E8E93)),
            dim: Hsla::from(rgb(0x636366)),
            needs_you: Hsla::from(rgb(0xF59E0B)),
            ok,
            err,
            diff_add_bg: ok.opacity(0.14),
            diff_del_bg: err.opacity(0.14),
        }
    }

    /// Matching pure achromatic light ladder (`#F4F4F5 -> #FAFAFA -> #FFFFFF -> #E9E9EC`).
    pub fn light() -> Self {
        let ok = Hsla::from(rgb(0x2E9E68));
        let err = Hsla::from(rgb(0xDC2626));

        Self {
            dark: false,
            frame: Hsla::from(rgb(0xF4F4F5)),
            sheet: Hsla::from(rgb(0xFAFAFA)),
            elevated: Hsla::from(rgb(0xFFFFFF)),
            active_pill: Hsla::from(rgb(0xE9E9EC)),
            hover: Hsla::from(rgb(0xEFEFF2)),
            border: Hsla::from(rgb(0xE4E4E7)),
            border_strong: Hsla::from(rgb(0xD4D4D8)),
            fg: Hsla::from(rgb(0x18181B)),
            muted: Hsla::from(rgb(0x636366)),
            dim: Hsla::from(rgb(0x8E8E93)),
            needs_you: Hsla::from(rgb(0xD97706)),
            ok,
            err,
            diff_add_bg: ok.opacity(0.12),
            diff_del_bg: err.opacity(0.11),
        }
    }

    /// Returns the dark or light palette for the given mode flag.
    pub fn for_mode(dark: bool) -> Self {
        if dark { Self::dark() } else { Self::light() }
    }

    /// Reads the active palette from app globals, falling back to `Theme` mode.
    pub fn current(cx: &App) -> Self {
        if let Some(palette) = cx.try_global::<Self>() {
            return *palette;
        }
        let dark = cx.try_global::<Theme>().map(Theme::is_dark).unwrap_or(true);
        Self::for_mode(dark)
    }

    /// Sidebar rows stay normal weight even when active.
    pub const fn sidebar_item_weight() -> FontWeight {
        FontWeight::NORMAL
    }

    /// Crisp small radius (`6px`).
    pub fn radius_sm() -> Pixels {
        px(RADIUS_SM)
    }

    /// Crisp medium radius (`8px`).
    pub fn radius_md() -> Pixels {
        px(RADIUS_MD)
    }

    /// Crisp large radius (`12px`).
    pub fn radius_lg() -> Pixels {
        px(RADIUS_LG)
    }
}

/// Picks `preferred` when installed, else the first installed entry in `fallbacks`,
/// else `default_fallback` so GPUI never logs missing-font warnings.
pub fn resolve_font_family(
    preferred: &str,
    fallbacks: &[&str],
    default_fallback: &str,
    installed: &[String],
) -> SharedString {
    if installed.iter().any(|name| name == preferred) {
        return SharedString::from(preferred.to_owned());
    }
    for candidate in fallbacks {
        if installed.iter().any(|name| name == candidate) {
            return SharedString::from((*candidate).to_owned());
        }
    }
    SharedString::from(default_fallback.to_owned())
}

/// Applies the Calm + Diri neutral palette, fonts, and radii to `gpui_kit::component::Theme`.
pub fn apply_beep_theme(dark: bool, cx: &mut App) {
    let palette = BeepPalette::for_mode(dark);
    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };

    if RESOLVED_SANS_FONT.get().is_none() || RESOLVED_MONO_FONT.get().is_none() {
        let installed = cx.text_system().all_font_names();
        #[cfg(target_os = "macos")]
        let sans_fallbacks: &[&str] = &["SF Pro Text"];
        #[cfg(target_os = "windows")]
        let sans_fallbacks: &[&str] = &["Segoe UI", "Arial"];
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let sans_fallbacks: &[&str] = &["Noto Sans", "DejaVu Sans", "Liberation Sans"];

        #[cfg(target_os = "macos")]
        let mono_fallbacks: &[&str] = &["SF Mono", "Menlo", "Monaco"];
        #[cfg(target_os = "windows")]
        let mono_fallbacks: &[&str] = &["Cascadia Mono", "Consolas"];
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let mono_fallbacks: &[&str] = &["JetBrains Mono", "DejaVu Sans Mono", "Liberation Mono"];

        let _ = RESOLVED_SANS_FONT.set(resolve_font_family(
            FONT_SANS,
            sans_fallbacks,
            DEFAULT_SANS_FONT,
            &installed,
        ));
        let _ = RESOLVED_MONO_FONT.set(resolve_font_family(
            FONT_MONO,
            mono_fallbacks,
            DEFAULT_MONO_FONT,
            &installed,
        ));
    }

    let sans_family = sans_font();
    let mono_family = mono_font();

    // Switch mode first so `Theme::change` loads base mode defaults before our
    // neutral palette overrides are applied in a separate `Theme::update`.
    Theme::change(mode, None, cx);

    Theme::update(cx, |theme| {
        theme.font_family = sans_family;
        theme.font_size = px(14.0);
        theme.mono_font_family = mono_family;
        theme.mono_font_size = px(12.5);
        theme.radius = px(RADIUS_SM);
        theme.radius_lg = px(RADIUS_LG);
        theme.shadow = false;
        theme.focus_ring = false;
        theme.highlight_theme = if dark {
            HighlightTheme::default_dark()
        } else {
            HighlightTheme::default_light()
        };

        let c = &mut theme.colors;
        c.background = palette.sheet;
        c.foreground = palette.fg;

        c.sidebar = palette.frame;
        c.sidebar_foreground = palette.fg;
        c.sidebar_border = palette.border;
        c.sidebar_accent = palette.active_pill;
        c.sidebar_accent_foreground = palette.fg;
        c.sidebar_primary = palette.active_pill;
        c.sidebar_primary_foreground = palette.fg;

        c.title_bar = palette.frame;
        c.title_bar_border = palette.border;
        c.status_bar = palette.frame;
        c.status_bar_border = palette.border;

        c.border = palette.border;
        c.drag_border = palette.border_strong;
        c.input = palette.border_strong;
        c.ring = palette.border_strong;
        c.caret = palette.fg;

        c.muted = palette.elevated;
        c.muted_foreground = palette.muted;
        c.popover = palette.elevated;
        c.popover_foreground = palette.fg;
        c.accent = palette.hover;
        c.accent_foreground = palette.fg;

        c.secondary = palette.elevated;
        c.secondary_hover = palette.active_pill;
        c.secondary_active = palette.active_pill;
        c.secondary_foreground = palette.fg;

        c.primary = palette.fg;
        c.primary_hover = palette.fg.opacity(0.9);
        c.primary_active = palette.fg.opacity(0.8);
        c.primary_foreground = palette.frame;

        c.list = palette.frame;
        c.list_even = palette.frame;
        c.list_head = palette.frame;
        c.list_hover = palette.hover;
        c.list_active = palette.active_pill;
        c.list_active_border = palette.border_strong;
        c.list_highlight_foreground = palette.fg;

        c.button = palette.elevated;
        c.button_hover = palette.active_pill;
        c.button_active = palette.active_pill;
        c.button_foreground = palette.fg;
        c.button_primary = palette.fg;
        c.button_primary_hover = palette.fg.opacity(0.9);
        c.button_primary_active = palette.fg.opacity(0.8);
        c.button_primary_foreground = palette.frame;
        c.button_secondary = palette.elevated;
        c.button_secondary_hover = palette.active_pill;
        c.button_secondary_active = palette.active_pill;
        c.button_secondary_foreground = palette.fg;

        c.table = palette.sheet;
        c.table_even = palette.frame;
        c.table_head = palette.elevated;
        c.table_head_foreground = palette.muted;
        c.table_hover = palette.hover;
        c.table_active = palette.active_pill;
        c.table_active_border = palette.border_strong;
        c.table_row_border = palette.border;

        c.tab = palette.frame;
        c.tab_bar = palette.frame;
        c.tab_active = palette.active_pill;
        c.tab_active_foreground = palette.fg;
        c.tab_foreground = palette.muted;

        c.scrollbar = palette.sheet.opacity(0.0);
        c.scrollbar_thumb = palette.dim.opacity(0.45);
        c.scrollbar_thumb_hover = palette.muted.opacity(0.7);
        c.selection = palette.active_pill.opacity(0.85);

        c.link = palette.fg;
        c.link_hover = palette.fg.opacity(0.85);
        c.link_active = palette.fg.opacity(0.75);

        c.warning = palette.needs_you;
        c.success = palette.ok;
        c.danger = palette.err;
        c.red = palette.err;
        c.green = palette.ok;
        c.yellow = palette.needs_you;
    });

    cx.set_global(palette);
}

#[cfg(test)]
mod tests {
    use super::{
        BeepPalette, DEFAULT_MONO_FONT, DEFAULT_SANS_FONT, FONT_MONO, FONT_SANS, RADIUS_LG,
        RADIUS_MD, RADIUS_SM, mono_font, resolve_font_family, sans_font,
    };
    use gpui_kit::{FontWeight, Hsla, SharedString, rgb};

    #[test]
    fn dark_ladder_is_pure_achromatic_and_monotonic() {
        let p = BeepPalette::dark();
        assert!(p.dark);
        assert_eq!(p.frame, Hsla::from(rgb(0x111111)));
        assert_eq!(p.sheet, Hsla::from(rgb(0x171717)));
        assert_eq!(p.elevated, Hsla::from(rgb(0x1F1F1F)));
        assert_eq!(p.active_pill, Hsla::from(rgb(0x262626)));
        assert_eq!(p.hover, Hsla::from(rgb(0x1D1D1D)));
        assert_eq!(p.border, Hsla::from(rgb(0x262626)));
        assert_eq!(p.border_strong, Hsla::from(rgb(0x363636)));
        assert_eq!(p.fg, Hsla::from(rgb(0xE7E7E7)));
        assert_eq!(p.muted, Hsla::from(rgb(0x8E8E93)));
        assert_eq!(p.dim, Hsla::from(rgb(0x636366)));
        assert_eq!(p.needs_you, Hsla::from(rgb(0xF59E0B)));
        assert_eq!(p.ok, Hsla::from(rgb(0x4CB782)));
        assert_eq!(p.err, Hsla::from(rgb(0xF87171)));

        // Every dark surface step gets progressively lighter with zero chroma.
        assert!(p.frame.l < p.sheet.l);
        assert!(p.sheet.l < p.elevated.l);
        assert!(p.elevated.l < p.active_pill.l);
        assert_eq!(p.frame.s, 0.0);
        assert_eq!(p.sheet.s, 0.0);
        assert_eq!(p.elevated.s, 0.0);
        assert_eq!(p.active_pill.s, 0.0);
    }

    #[test]
    fn light_ladder_matches_expected_surfaces() {
        let p = BeepPalette::light();
        assert!(!p.dark);
        assert_eq!(p.frame, Hsla::from(rgb(0xF4F4F5)));
        assert_eq!(p.sheet, Hsla::from(rgb(0xFAFAFA)));
        assert_eq!(p.elevated, Hsla::from(rgb(0xFFFFFF)));
        assert_eq!(p.active_pill, Hsla::from(rgb(0xE9E9EC)));

        assert!(p.frame.l < p.sheet.l);
        assert!(p.sheet.l < p.elevated.l);
        assert!(p.active_pill.l < p.frame.l);
        assert!(p.diff_add_bg.a > 0.0 && p.diff_add_bg.a < 0.25);
        assert!(p.diff_del_bg.a > 0.0 && p.diff_del_bg.a < 0.25);
    }

    #[test]
    fn mode_selector_and_typography_constants_match_spec() {
        assert_eq!(BeepPalette::for_mode(true), BeepPalette::dark());
        assert_eq!(BeepPalette::for_mode(false), BeepPalette::light());
        assert_eq!(BeepPalette::sidebar_item_weight(), FontWeight::NORMAL);
        assert_eq!(FONT_SANS, "Inter");
        assert_eq!(FONT_MONO, "IBM Plex Mono");
        assert!(!sans_font().is_empty());
        assert!(!mono_font().is_empty());
        assert_eq!((RADIUS_SM, RADIUS_MD, RADIUS_LG), (6.0, 8.0, 12.0));
    }

    #[test]
    fn resolves_installed_and_fallback_font_families() {
        let installed = vec!["Menlo".to_owned(), "Helvetica Neue".to_owned()];
        assert_eq!(
            resolve_font_family(
                "IBM Plex Mono",
                &["SF Mono", "Menlo"],
                DEFAULT_MONO_FONT,
                &installed,
            ),
            SharedString::from("Menlo")
        );
        assert_eq!(
            resolve_font_family("Inter", &["SF Pro Text"], DEFAULT_SANS_FONT, &installed),
            SharedString::from(DEFAULT_SANS_FONT)
        );
        assert_eq!(
            resolve_font_family(
                "Inter",
                &["SF Pro Text"],
                DEFAULT_SANS_FONT,
                &["Inter".to_owned()],
            ),
            SharedString::from("Inter")
        );
    }
}
