//! The looks of the app: Calm (the default), Linear and light.
//!
//! Typography rules:
//! - Sans chrome (`Inter`) for navigation, prose, and labels.
//! - Normal weight on sidebar items (selection is indicated by surface tone).
//! - Monospace (`IBM Plex Mono`) for code, file paths, diffs, shortcuts, and counts.

use std::{
    borrow::Cow,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use gpui_kit::component::Theme;
pub use gpui_kit::component::ThemeMode;
use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::{
    App, Font, FontFallbacks, FontWeight, Global, Hsla, Pixels, SharedString, font, px, rgb,
};
use serde::{Deserialize, Serialize};

/// Preferred sans-serif font for navigation chrome and reading prose when installed.
pub const FONT_SANS: &str = "Inter";

/// Preferred monospace font reserved for code blocks, paths, diffs, and numeric counts.
pub const FONT_MONO: &str = "IBM Plex Mono";

/// Bundled original Beep `IBM Plex Mono` Regular TrueType font (`latin` + `latin-ext`).
pub const IBM_PLEX_MONO_REGULAR: &[u8] = include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf");

/// The icons terminal programs draw, which no text font has.
const FONT_SYMBOLS: &str = "Symbols Nerd Font Mono";
const SYMBOLS_NERD_FONT: &[u8] = include_bytes!("../assets/fonts/SymbolsNerdFontMono-Regular.ttf");

struct BeepFontsRegistered(bool);

impl Global for BeepFontsRegistered {}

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

/// The font of a terminal's screen: `mono_font`, then the bundled icons.
pub fn terminal_font() -> Font {
    Font {
        fallbacks: Some(FontFallbacks::from_fonts(vec![FONT_SYMBOLS.to_owned()])),
        ..font(mono_font())
    }
}

/// Corner radius of buttons, key caps and tags (`--radius-sm`).
pub const RADIUS_XS: f32 = 6.0;

/// Corner radius of rows and controls (`--radius-sm`).
pub const RADIUS_SM: f32 = 6.0;

/// Corner radius of cards, sheets and fields (`--radius`).
pub const RADIUS_MD: f32 = 10.0;

/// Corner radius of messages, popovers and dialogs (`--radius`).
pub const RADIUS_LG: f32 = 10.0;

/// Height of a control (`--ctl-h`).
pub const CTL_HEIGHT_PX: f32 = 28.0;

/// Deterministic 8-slot vibrant Beep project and machine swatch hex colors:
/// emerald, coral, amber, indigo, cyan, violet, orange, teal.
pub const SWATCH_HEX: [u32; 8] = [
    0x4CB782, 0xEB5757, 0xF2C94C, 0x5E6AD2, 0x56CCF2, 0xBB6BD9, 0xF2994A, 0x38B2AC,
];

/// Maps deterministic index `0..8` (wrapping modulo 8) to Beep's vibrant project/machine dot palette.
pub fn swatch_color(index: u8) -> Hsla {
    Hsla::from(rgb(SWATCH_HEX[(index as usize) % SWATCH_HEX.len()]))
}

/// A look for the whole app, as Settings names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Skin {
    /// Neutral dark, sentence-case labels in the reading font, no glow.
    #[default]
    Calm,
    /// The look before Calm: an indigo accent and small capitals in the mono font.
    Linear,
}

impl Skin {
    pub const ALL: [Self; 2] = [Self::Calm, Self::Linear];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Calm => "Calm",
            Self::Linear => "Linear",
        }
    }

    /// The look on screen.
    pub fn current() -> Self {
        if LINEAR.load(Ordering::Relaxed) {
            Self::Linear
        } else {
            Self::Calm
        }
    }

    pub fn set_current(self) {
        LINEAR.store(self == Self::Linear, Ordering::Relaxed);
    }
}

/// Fonts and labels read the look where no app context is at hand.
static LINEAR: AtomicBool = AtomicBool::new(false);

/// The font of labels, buttons and counts. Code and paths use `mono_font`.
pub fn chrome_font() -> SharedString {
    match Skin::current() {
        Skin::Calm => sans_font(),
        Skin::Linear => mono_font(),
    }
}

/// A section label in the case the look sets it in.
pub fn label(text: &str) -> SharedString {
    match Skin::current() {
        Skin::Calm => SharedString::from(text.to_owned()),
        Skin::Linear => SharedString::from(text.to_uppercase()),
    }
}

/// The size of a section label: small capitals read as large as a size below.
pub fn label_size() -> f32 {
    match Skin::current() {
        Skin::Calm => 12.,
        Skin::Linear => 10.5,
    }
}

/// Beep surface and semantic token palette (Calm dark default and crisp light).
///
/// Exposes both the canonical `skins.css` names (`bg_base`, `bg_sidebar`,
/// `bg_surface`, `bg_elevated`, `bg_hover`, `bg_selected`, `accent`, `warn`, `hot`, `link`)
/// and the surface aliases (`sheet`, `frame`, `elevated`, `hover`, `active_pill`, `needs_you`)
/// used across GPUI workspace panes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeepPalette {
    pub dark: bool,
    pub bg_base: Hsla,
    pub bg_sidebar: Hsla,
    pub bg_surface: Hsla,
    pub bg_elevated: Hsla,
    pub bg_hover: Hsla,
    pub bg_selected: Hsla,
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
    pub accent: Hsla,
    /// Text and icons on top of `accent`.
    pub on_accent: Hsla,
    pub warn: Hsla,
    pub needs_you: Hsla,
    pub hot: Hsla,
    pub link: Hsla,
    pub ok: Hsla,
    pub err: Hsla,
    pub diff_add_bg: Hsla,
    pub diff_del_bg: Hsla,
}

impl Global for BeepPalette {}

impl BeepPalette {
    /// Keep panel backings opaque and composite interaction states over each surface.
    pub fn dark() -> Self {
        let bg_base = Hsla::from(rgb(0x111112));
        let bg_sidebar = Hsla::from(rgb(0x0A0A0B));
        let bg_surface = Hsla::from(rgb(0x161618));
        let bg_elevated = Hsla::from(rgb(0x19191B));
        let fg = Hsla::from(rgb(0xEDEDEE));
        let bg_hover = fg.opacity(0.05);
        let bg_selected = fg.opacity(0.09);
        let hot = Hsla::from(rgb(0xE8A14F));
        let ok = Hsla::from(rgb(0x4FB286));
        let err = Hsla::from(rgb(0xE5686A));

        Self {
            dark: true,
            bg_base,
            bg_sidebar,
            bg_surface,
            bg_elevated,
            bg_hover,
            bg_selected,
            frame: bg_sidebar,
            sheet: bg_base,
            elevated: bg_elevated,
            active_pill: bg_selected,
            hover: bg_hover,
            border: fg.opacity(0.08),
            border_strong: fg.opacity(0.14),
            fg,
            muted: Hsla::from(rgb(0x8B8B90)),
            dim: Hsla::from(rgb(0x7F7F84)),
            accent: fg,
            on_accent: bg_base,
            warn: Hsla::from(rgb(0xE2BD5C)),
            needs_you: hot,
            hot,
            link: Hsla::from(rgb(0x9DB1F5)),
            ok,
            err,
            diff_add_bg: ok.opacity(0.14),
            diff_del_bg: err.opacity(0.14),
        }
    }

    /// The look before Calm.
    pub fn linear() -> Self {
        let bg_base = Hsla::from(rgb(0x0F1011));
        let bg_sidebar = Hsla::from(rgb(0x121315));
        let bg_surface = Hsla::from(rgb(0x151617));
        let bg_elevated = Hsla::from(rgb(0x1B1C1F));
        let white = Hsla::from(rgb(0xFFFFFF));
        let bg_hover = white.opacity(0.045);
        let bg_selected = white.opacity(0.08);
        let warn = Hsla::from(rgb(0xF2C94C));
        let ok = Hsla::from(rgb(0x4CB782));
        let err = Hsla::from(rgb(0xEB5757));

        Self {
            dark: true,
            bg_base,
            bg_sidebar,
            bg_surface,
            bg_elevated,
            bg_hover,
            bg_selected,
            frame: bg_sidebar,
            sheet: bg_base,
            elevated: bg_elevated,
            active_pill: bg_selected,
            hover: bg_hover,
            border: white.opacity(0.065),
            border_strong: white.opacity(0.11),
            fg: Hsla::from(rgb(0xE3E4E6)),
            muted: Hsla::from(rgb(0x8A8F98)),
            dim: Hsla::from(rgb(0x5E636D)),
            accent: Hsla::from(rgb(0x5E6AD2)),
            on_accent: white,
            warn,
            needs_you: warn,
            hot: Hsla::from(rgb(0xF2994A)),
            link: Hsla::from(rgb(0x8A9CF0)),
            ok,
            err,
            diff_add_bg: ok.opacity(0.14),
            diff_del_bg: err.opacity(0.14),
        }
    }

    /// Crisp Linear-inspired light skin for daylight reading.
    pub fn light() -> Self {
        let bg_base = Hsla::from(rgb(0xFAFAFA));
        let bg_sidebar = Hsla::from(rgb(0xF4F4F6));
        let bg_surface = Hsla::from(rgb(0xFFFFFF));
        let bg_elevated = Hsla::from(rgb(0xF0F1F4));
        let bg_hover = Hsla::from(rgb(0xECEEF2));
        let bg_selected = Hsla::from(rgb(0xE4E6EC));
        let warn = Hsla::from(rgb(0xC88A04));
        let ok = Hsla::from(rgb(0x2E9E68));
        let err = Hsla::from(rgb(0xDC2626));

        Self {
            dark: false,
            bg_base,
            bg_sidebar,
            bg_surface,
            bg_elevated,
            bg_hover,
            bg_selected,
            frame: bg_sidebar,
            sheet: bg_base,
            elevated: bg_surface,
            active_pill: bg_selected,
            hover: bg_hover,
            border: Hsla::from(rgb(0xE2E4E9)),
            border_strong: Hsla::from(rgb(0xCFD2DA)),
            fg: Hsla::from(rgb(0x18191C)),
            muted: Hsla::from(rgb(0x62666F)),
            dim: Hsla::from(rgb(0x8A8F98)),
            accent: Hsla::from(rgb(0x5E6AD2)),
            on_accent: Hsla::from(rgb(0xFFFFFF)),
            warn,
            needs_you: warn,
            hot: Hsla::from(rgb(0xD97706)),
            link: Hsla::from(rgb(0x4755C7)),
            ok,
            err,
            diff_add_bg: ok.opacity(0.12),
            diff_del_bg: err.opacity(0.11),
        }
    }

    pub(crate) fn dark_tint(self, opacity: f32, light: Hsla) -> Hsla {
        if self.dark {
            Hsla::from(rgb(0xFFFFFF)).opacity(opacity)
        } else {
            light
        }
    }

    pub(crate) fn card_border(self) -> Hsla {
        self.dark_tint(0.07, self.border)
    }

    pub(crate) fn primary_text(self) -> Hsla {
        if self.dark {
            rgb(0xECEEF1).into()
        } else {
            self.fg
        }
    }

    pub(crate) fn code_background(self) -> Hsla {
        if self.dark {
            rgb(0x0B0C0E).into()
        } else {
            self.bg_elevated
        }
    }

    /// The palette of the look on screen, dark or light.
    pub fn for_mode(dark: bool) -> Self {
        match (dark, Skin::current()) {
            (false, _) => Self::light(),
            (true, Skin::Calm) => Self::dark(),
            (true, Skin::Linear) => Self::linear(),
        }
    }

    /// The fill of the chosen row or segment of a list.
    pub fn selection(self) -> Hsla {
        match (Skin::current(), self.dark) {
            (Skin::Calm, _) => self.fg.opacity(0.10),
            (Skin::Linear, true) => self.accent.opacity(0.24),
            (Skin::Linear, false) => self.accent.opacity(0.14),
        }
    }

    /// Whether paintings and glows show behind the sidebar, the rail and lists. Calm keeps them to
    /// empty screens and the project board.
    pub fn paints(self) -> bool {
        Skin::current() != Skin::Calm
    }

    /// Reads the active palette from app globals, falling back to `Theme` mode.
    pub fn current(cx: &App) -> Self {
        if let Some(palette) = cx.try_global::<Self>() {
            return *palette;
        }
        let dark = cx.try_global::<Theme>().map(Theme::is_dark).unwrap_or(true);
        Self::for_mode(dark)
    }

    /// Maps deterministic index `0..8` to Beep's vibrant project/machine dot palette.
    pub fn swatch(index: u8) -> Hsla {
        swatch_color(index)
    }

    /// Sidebar rows stay normal weight even when active.
    pub const fn sidebar_item_weight() -> FontWeight {
        FontWeight::NORMAL
    }

    /// Radius of rows and controls.
    pub fn radius_sm() -> Pixels {
        px(RADIUS_SM)
    }

    /// Radius of cards.
    pub fn radius_md() -> Pixels {
        px(RADIUS_MD)
    }

    /// Radius of popovers and dialogs.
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

/// Applies the Beep Linear palette, fonts, and radii to `gpui_kit::component::Theme`.
pub fn apply_beep_theme(dark: bool, cx: &mut App) {
    let palette = BeepPalette::for_mode(dark);
    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };

    let bundled_mono_ok = if let Some(registered) = cx.try_global::<BeepFontsRegistered>() {
        registered.0
    } else {
        let ok = cx
            .text_system()
            .add_fonts(vec![
                Cow::Borrowed(IBM_PLEX_MONO_REGULAR),
                Cow::Borrowed(SYMBOLS_NERD_FONT),
            ])
            .is_ok();
        cx.set_global(BeepFontsRegistered(ok));
        ok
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
        let resolved_mono = if bundled_mono_ok {
            SharedString::from(FONT_MONO)
        } else {
            resolve_font_family(FONT_MONO, mono_fallbacks, DEFAULT_MONO_FONT, &installed)
        };
        let _ = RESOLVED_MONO_FONT.set(resolved_mono);
    }

    let sans_family = sans_font();
    let mono_family = mono_font();
    let on_accent = palette.on_accent;

    // Switch mode first so `Theme::change` loads base mode defaults before
    // Beep's skin overrides are applied in `Theme::update`.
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
        c.background = palette.bg_base;
        c.foreground = palette.fg;

        c.sidebar = palette.bg_sidebar;
        c.sidebar_foreground = palette.fg;
        c.sidebar_border = palette.border;
        c.sidebar_accent = palette.bg_selected;
        c.sidebar_accent_foreground = palette.fg;
        c.sidebar_primary = palette.accent;
        c.sidebar_primary_foreground = on_accent;

        c.title_bar = palette.bg_sidebar;
        c.title_bar_border = palette.border;
        c.status_bar = palette.bg_sidebar;
        c.status_bar_border = palette.border;

        c.border = palette.border;
        c.drag_border = palette.border_strong;
        c.input = palette.border_strong;
        c.ring = palette.accent;
        c.caret = palette.accent;

        c.muted = palette.bg_elevated;
        c.muted_foreground = palette.muted;
        c.popover = palette.bg_elevated;
        c.popover_foreground = palette.fg;
        c.accent = palette.bg_hover;
        c.accent_foreground = palette.fg;

        c.secondary = palette.bg_elevated;
        c.secondary_hover = palette.bg_hover;
        c.secondary_active = palette.bg_selected;
        c.secondary_foreground = palette.fg;

        c.primary = palette.accent;
        c.primary_hover = palette.accent.opacity(0.9);
        c.primary_active = palette.accent.opacity(0.82);
        c.primary_foreground = on_accent;

        c.list = palette.bg_sidebar;
        c.list_even = palette.bg_sidebar;
        c.list_head = palette.bg_sidebar;
        c.list_hover = palette.bg_hover;
        c.list_active = palette.bg_selected;
        c.list_active_border = palette.border_strong;
        c.list_highlight_foreground = palette.fg;

        c.button = palette.bg_elevated;
        c.button_hover = palette.bg_hover;
        c.button_active = palette.bg_selected;
        c.button_foreground = palette.fg;
        c.button_primary = palette.accent;
        c.button_primary_hover = palette.accent.opacity(0.9);
        c.button_primary_active = palette.accent.opacity(0.82);
        c.button_primary_foreground = on_accent;
        c.button_secondary = palette.bg_elevated;
        c.button_secondary_hover = palette.bg_hover;
        c.button_secondary_active = palette.bg_selected;
        c.button_secondary_foreground = palette.fg;

        c.table = palette.bg_base;
        c.table_even = palette.bg_surface;
        c.table_head = palette.bg_elevated;
        c.table_head_foreground = palette.muted;
        c.table_hover = palette.bg_hover;
        c.table_active = palette.bg_selected;
        c.table_active_border = palette.border_strong;
        c.table_row_border = palette.border;

        c.tab = palette.bg_sidebar;
        c.tab_bar = palette.bg_sidebar;
        c.tab_active = palette.bg_selected;
        c.tab_active_foreground = palette.fg;
        c.tab_foreground = palette.muted;

        c.scrollbar = palette.bg_base.opacity(0.0);
        c.scrollbar_thumb = palette.dim.opacity(0.45);
        c.scrollbar_thumb_hover = palette.muted.opacity(0.7);
        c.selection = palette.accent.opacity(0.32);

        c.link = palette.link;
        c.link_hover = palette.link.opacity(0.85);
        c.link_active = palette.link.opacity(0.75);

        c.warning = palette.warn;
        c.success = palette.ok;
        c.danger = palette.err;
        c.red = palette.err;
        c.green = palette.ok;
        c.yellow = palette.warn;
    });

    cx.set_global(palette);
}

#[cfg(test)]
mod tests {
    use super::{
        BeepPalette, DEFAULT_MONO_FONT, DEFAULT_SANS_FONT, FONT_MONO, FONT_SANS,
        IBM_PLEX_MONO_REGULAR, SWATCH_HEX, Skin, label, mono_font, resolve_font_family, sans_font,
        swatch_color,
    };
    use gpui_kit::{FontWeight, Hsla, SharedString, rgb};

    #[test]
    fn dark_skin_composites_hairlines_and_selection_over_each_surface() {
        let white = Hsla::from(rgb(0xFFFFFF));
        let p = BeepPalette::linear();
        assert!(p.dark);
        assert_eq!(p.bg_base, Hsla::from(rgb(0x0F1011)));
        assert_eq!(p.bg_sidebar, Hsla::from(rgb(0x121315)));
        assert_eq!(p.bg_surface, Hsla::from(rgb(0x151617)));
        assert_eq!(p.bg_elevated, Hsla::from(rgb(0x1B1C1F)));
        assert_eq!(p.bg_hover, white.opacity(0.045));
        assert_eq!(p.bg_selected, white.opacity(0.08));
        assert_eq!(p.border, white.opacity(0.065));
        assert_eq!(p.border_strong, white.opacity(0.11));
        assert_eq!(p.fg, Hsla::from(rgb(0xE3E4E6)));
        assert_eq!(p.muted, Hsla::from(rgb(0x8A8F98)));
        assert_eq!(p.dim, Hsla::from(rgb(0x5E636D)));
        assert_eq!(p.accent, Hsla::from(rgb(0x5E6AD2)));
        assert_eq!(p.ok, Hsla::from(rgb(0x4CB782)));
        assert_eq!(p.err, Hsla::from(rgb(0xEB5757)));
        assert_eq!(p.warn, Hsla::from(rgb(0xF2C94C)));
        assert_eq!(p.needs_you, Hsla::from(rgb(0xF2C94C)));
        assert_eq!(p.hot, Hsla::from(rgb(0xF2994A)));
        assert_eq!(p.link, Hsla::from(rgb(0x8A9CF0)));

        // Legacy surface aliases map cleanly to the Linear surface ladder.
        assert_eq!(p.sheet, p.bg_base);
        assert_eq!(p.frame, p.bg_sidebar);
        assert_eq!(p.elevated, p.bg_elevated);
        assert_eq!(p.hover, p.bg_hover);
        assert_eq!(p.active_pill, p.bg_selected);

        // Dark surfaces step monotonically upward in lightness.
        assert!(p.bg_base.l < p.bg_sidebar.l);
        assert!(p.bg_sidebar.l < p.bg_surface.l);
        assert!(p.bg_surface.l < p.bg_elevated.l);
        for surface in [p.bg_base, p.bg_sidebar, p.bg_surface, p.bg_elevated] {
            assert!(surface.l < surface.blend(p.hover).l);
            assert!(surface.blend(p.hover).l < surface.blend(p.active_pill).l);
            assert!(surface.blend(p.border).l < surface.blend(p.border_strong).l);
        }
        let border = gpui_kit::Styled::border_color(gpui_kit::StyleRefinement::default(), p.border);
        assert_eq!(border.border_color, Some(p.border));
        assert!(p.border.opacity(0.55).a < p.border.a);
    }

    #[test]
    fn calm_reads_in_white_on_near_black() {
        let p = BeepPalette::dark();
        assert_eq!(Skin::default(), Skin::Calm);
        assert_eq!(p.accent, p.fg);
        assert_eq!(p.on_accent, p.bg_base);
        assert_eq!(p.needs_you, p.hot);
        assert!(p.frame.l < p.sheet.l && p.sheet.l < p.bg_surface.l);
        assert!(p.bg_surface.l < p.bg_elevated.l);
        assert_eq!(label("Needs you"), "Needs you");
    }

    #[test]
    fn light_skin_and_deterministic_swatches_match_spec() {
        let p = BeepPalette::light();
        assert!(!p.dark);
        assert!(p.bg_sidebar.l < p.bg_base.l);
        assert!(p.bg_base.l < p.bg_surface.l);
        assert!(p.diff_add_bg.a > 0.0 && p.diff_add_bg.a < 0.25);
        assert!(p.diff_del_bg.a > 0.0 && p.diff_del_bg.a < 0.25);

        assert_eq!(SWATCH_HEX.len(), 8);
        assert_eq!(swatch_color(0), Hsla::from(rgb(0x4CB782)));
        assert_eq!(swatch_color(1), Hsla::from(rgb(0xEB5757)));
        assert_eq!(swatch_color(2), Hsla::from(rgb(0xF2C94C)));
        assert_eq!(swatch_color(3), Hsla::from(rgb(0x5E6AD2)));
        assert_eq!(swatch_color(4), Hsla::from(rgb(0x56CCF2)));
        assert_eq!(swatch_color(5), Hsla::from(rgb(0xBB6BD9)));
        assert_eq!(swatch_color(6), Hsla::from(rgb(0xF2994A)));
        assert_eq!(swatch_color(7), Hsla::from(rgb(0x38B2AC)));
        assert_eq!(swatch_color(8), swatch_color(0));
        assert_eq!(BeepPalette::swatch(3), swatch_color(3));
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

    #[test]
    fn bundled_ibm_plex_mono_is_valid_non_empty_ttf() {
        assert!(IBM_PLEX_MONO_REGULAR.len() > 1024);
        let magic = &IBM_PLEX_MONO_REGULAR[..4];
        assert!(
            magic == b"\0\x01\0\0" || magic == b"OTTO",
            "unexpected font header magic: {magic:?}"
        );
    }
}
