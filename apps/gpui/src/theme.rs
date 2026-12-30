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
        atomic::{AtomicU8, Ordering},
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
    Flashmind,
    Studio,
    Classic,
    Quiet,
    Github,
    Zed,
    Cursor,
    Tokyo,
    Mocha,
    Nord,
    Gruvbox,
    Rosepine,
    Geist,
    Mono,
    Paper,
    Solarized,
    Macos,
    Warm,
}

impl Skin {
    pub const ALL: [Self; 20] = [
        Self::Calm,
        Self::Linear,
        Self::Flashmind,
        Self::Studio,
        Self::Classic,
        Self::Quiet,
        Self::Github,
        Self::Zed,
        Self::Cursor,
        Self::Tokyo,
        Self::Mocha,
        Self::Nord,
        Self::Gruvbox,
        Self::Rosepine,
        Self::Geist,
        Self::Mono,
        Self::Paper,
        Self::Solarized,
        Self::Macos,
        Self::Warm,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Calm => "Calm",
            Self::Linear => "Linear",
            Self::Flashmind => "Flashmind",
            Self::Studio => "Studio",
            Self::Classic => "Classic",
            Self::Quiet => "Quiet",
            Self::Github => "GitHub",
            Self::Zed => "Zed",
            Self::Cursor => "Cursor",
            Self::Tokyo => "Tokyo Night",
            Self::Mocha => "Mocha",
            Self::Nord => "Nord",
            Self::Gruvbox => "Gruvbox",
            Self::Rosepine => "Rosé Pine",
            Self::Geist => "Geist",
            Self::Mono => "Mono",
            Self::Paper => "Paper",
            Self::Solarized => "Solarized",
            Self::Macos => "macOS",
            Self::Warm => "Warm",
        }
    }

    pub const fn is_dark(self) -> bool {
        !matches!(
            self,
            Self::Paper | Self::Solarized | Self::Macos | Self::Warm
        )
    }

    pub const fn uses_mono_labels(self) -> bool {
        matches!(
            self,
            Self::Linear
                | Self::Classic
                | Self::Quiet
                | Self::Zed
                | Self::Nord
                | Self::Gruvbox
                | Self::Mono
                | Self::Paper
                | Self::Solarized
        )
    }

    /// Preview swatch `(background_hex, accent_hex)` for Settings.
    pub const fn preview_hex(self) -> (u32, u32) {
        match self {
            Self::Calm => (0x111112, 0xEDEDEE),
            Self::Linear => (0x0F1011, 0x5E6AD2),
            Self::Flashmind => (0x080E14, 0x82E7E0),
            Self::Studio => (0x0E1116, 0x6C79E0),
            Self::Classic => (0x0A0E0C, 0x3B9B7A),
            Self::Quiet => (0x121614, 0x5FB98F),
            Self::Github => (0x0D1117, 0x238636),
            Self::Zed => (0x282C33, 0x74ADE8),
            Self::Cursor => (0x131313, 0xF4F4F4),
            Self::Tokyo => (0x1A1B26, 0x7AA2F7),
            Self::Mocha => (0x1E1E2E, 0xCBA6F7),
            Self::Nord => (0x2E3440, 0x88C0D0),
            Self::Gruvbox => (0x282828, 0xFABD2F),
            Self::Rosepine => (0x191724, 0xEBBCBA),
            Self::Geist => (0x000000, 0xEDEDED),
            Self::Mono => (0x000000, 0xFFFFFF),
            Self::Paper => (0xFAFAF9, 0x1F5FBF),
            Self::Solarized => (0xFDF6E3, 0x268BD2),
            Self::Macos => (0xFFFFFF, 0x007AFF),
            Self::Warm => (0xFBF9F6, 0xD4524C),
        }
    }

    /// The look on screen.
    pub fn current() -> Self {
        let idx = CURRENT_SKIN.load(Ordering::Relaxed) as usize;
        Self::ALL.get(idx).copied().unwrap_or(Self::Calm)
    }

    pub fn set_current(self) {
        let idx = Self::ALL.iter().position(|&s| s == self).unwrap_or(0) as u8;
        CURRENT_SKIN.store(idx, Ordering::Relaxed);
    }
}

/// Fonts and labels read the look where no app context is at hand.
static CURRENT_SKIN: AtomicU8 = AtomicU8::new(0);

/// The font of labels, buttons and counts. Code and paths use `mono_font`.
pub fn chrome_font() -> SharedString {
    if Skin::current().uses_mono_labels() {
        mono_font()
    } else {
        sans_font()
    }
}

/// A section label in the case the look sets it in.
pub fn label(text: &str) -> SharedString {
    if Skin::current().uses_mono_labels() {
        SharedString::from(text.to_uppercase())
    } else {
        SharedString::from(text.to_owned())
    }
}

/// The size of a section label: small capitals read as large as a size below.
pub fn label_size() -> f32 {
    if Skin::current().uses_mono_labels() {
        10.5
    } else {
        12.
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

    /// Builds a palette from canonical `skins.css` hex tokens.
    #[allow(clippy::too_many_arguments)]
    fn from_tokens(
        dark: bool,
        ink: u32,
        deep: u32,
        surface: u32,
        elev: u32,
        border_hex: u32,
        fg_hex: u32,
        muted_hex: u32,
        accent_hex: u32,
        on_accent_hex: u32,
        hot_hex: u32,
        ok_hex: u32,
        err_hex: u32,
        warn_hex: u32,
        link_hex: u32,
    ) -> Self {
        let bg_base = Hsla::from(rgb(ink));
        let bg_sidebar = Hsla::from(rgb(deep));
        let bg_surface = Hsla::from(rgb(surface));
        let bg_elevated = Hsla::from(rgb(elev));
        let fg = Hsla::from(rgb(fg_hex));
        let muted = Hsla::from(rgb(muted_hex));
        let border = Hsla::from(rgb(border_hex));
        let bg_hover = if dark {
            fg.opacity(0.055)
        } else {
            fg.opacity(0.045)
        };
        let bg_selected = if dark {
            fg.opacity(0.10)
        } else {
            fg.opacity(0.08)
        };
        let ok = Hsla::from(rgb(ok_hex));
        let err = Hsla::from(rgb(err_hex));
        let hot = Hsla::from(rgb(hot_hex));
        let warn = Hsla::from(rgb(warn_hex));
        Self {
            dark,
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
            border,
            border_strong: if dark {
                fg.opacity(0.16)
            } else {
                fg.opacity(0.18)
            },
            fg,
            muted,
            dim: muted.opacity(0.76),
            accent: Hsla::from(rgb(accent_hex)),
            on_accent: Hsla::from(rgb(on_accent_hex)),
            warn,
            needs_you: hot,
            hot,
            link: Hsla::from(rgb(link_hex)),
            ok,
            err,
            diff_add_bg: ok.opacity(if dark { 0.14 } else { 0.12 }),
            diff_del_bg: err.opacity(if dark { 0.14 } else { 0.11 }),
        }
    }

    /// The palette of the look on screen, dark or light.
    pub fn for_mode(dark: bool) -> Self {
        let skin = Skin::current();
        if !dark && skin.is_dark() {
            return Self::light();
        }
        match skin {
            Skin::Calm => Self::dark(),
            Skin::Linear => Self::linear(),
            Skin::Flashmind => Self::from_tokens(
                true, 0x080E14, 0x060B10, 0x0D161E, 0x16242D, 0x26323B, 0xF1F4F2, 0x9BAAB1,
                0x82E7E0, 0x080E14, 0xF09B83, 0x82E7A8, 0xF07878, 0xE8C57A, 0x82E7E0,
            ),
            Skin::Studio => Self::from_tokens(
                true, 0x0E1116, 0x0B0D12, 0x151922, 0x1B202B, 0x232836, 0xE7EAF0, 0x8B92A1,
                0x6C79E0, 0xFFFFFF, 0xE89B54, 0x4CB782, 0xE06C75, 0xE8B85C, 0x8F9BF0,
            ),
            Skin::Classic => Self::from_tokens(
                true, 0x0A0E0C, 0x0B100E, 0x121916, 0x1A231E, 0x243028, 0xE4EEE8, 0x92A59A,
                0x3B9B7A, 0x0A0E0C, 0xF07A6A, 0x6FCF97, 0xE8685A, 0xE9B949, 0x9DC3F0,
            ),
            Skin::Quiet => Self::from_tokens(
                true, 0x121614, 0x0E1210, 0x161B18, 0x1F2622, 0x232A26, 0xDFE5E1, 0x87928C,
                0x5FB98F, 0x0B1410, 0xE5826F, 0x5FB98F, 0xD9786D, 0xE3B450, 0xA9C4E8,
            ),
            Skin::Github => Self::from_tokens(
                true, 0x0D1117, 0x010409, 0x0D1117, 0x161B22, 0x30363D, 0xE6EDF3, 0x8D96A0,
                0x238636, 0xFFFFFF, 0xDB6D28, 0x3FB950, 0xF85149, 0xD29922, 0x4493F8,
            ),
            Skin::Zed => Self::from_tokens(
                true, 0x282C33, 0x21252B, 0x2F343E, 0x3B414D, 0x3D424B, 0xDCE0E5, 0xA9AFBC,
                0x74ADE8, 0x1B1E23, 0xD07277, 0xA1C181, 0xD07277, 0xDEC184, 0x74ADE8,
            ),
            Skin::Cursor => Self::from_tokens(
                true, 0x131313, 0x101010, 0x171717, 0x1E1E1E, 0x262626, 0xF0F0F0, 0xA1A1A1,
                0xF4F4F4, 0x131313, 0xF95D64, 0x3FB968, 0xF95D64, 0xE5B567, 0x6BA1F8,
            ),
            Skin::Tokyo => Self::from_tokens(
                true, 0x1A1B26, 0x16161E, 0x1F2335, 0x292E42, 0x2A2F45, 0xC0CAF5, 0x7F87AD,
                0x7AA2F7, 0x16161E, 0xFF9E64, 0x9ECE6A, 0xF7768E, 0xE0AF68, 0x7DCFFF,
            ),
            Skin::Mocha => Self::from_tokens(
                true, 0x1E1E2E, 0x11111B, 0x181825, 0x313244, 0x2C2D3F, 0xCDD6F4, 0x9399B2,
                0xCBA6F7, 0x1E1E2E, 0xFAB387, 0xA6E3A1, 0xF38BA8, 0xF9E2AF, 0x89B4FA,
            ),
            Skin::Nord => Self::from_tokens(
                true, 0x2E3440, 0x292E39, 0x3B4252, 0x434C5E, 0x444C5C, 0xECEFF4, 0xA3ABBC,
                0x88C0D0, 0x2E3440, 0xD08770, 0xA3BE8C, 0xBF616A, 0xEBCB8B, 0x88C0D0,
            ),
            Skin::Gruvbox => Self::from_tokens(
                true, 0x282828, 0x1D2021, 0x32302F, 0x3C3836, 0x45403D, 0xEBDBB2, 0xA89984,
                0xFABD2F, 0x282828, 0xFE8019, 0xB8BB26, 0xFB4934, 0xFABD2F, 0x83A598,
            ),
            Skin::Rosepine => Self::from_tokens(
                true, 0x191724, 0x14121E, 0x1F1D2E, 0x26233A, 0x2A2740, 0xE0DEF4, 0x908CAA,
                0xEBBCBA, 0x191724, 0xF6C177, 0x9CCFD8, 0xEB6F92, 0xF6C177, 0x9CCFD8,
            ),
            Skin::Geist => Self::from_tokens(
                true, 0x000000, 0x000000, 0x0A0A0A, 0x1A1A1A, 0x262626, 0xEDEDED, 0x8F8F8F,
                0xEDEDED, 0x000000, 0xFF990A, 0xEDEDED, 0xFF6166, 0xFFB224, 0xEDEDED,
            ),
            Skin::Mono => Self::from_tokens(
                true, 0x000000, 0x000000, 0x000000, 0x2E2E2E, 0x7A7A7A, 0xFFFFFF, 0xD0D0D0,
                0xFFFFFF, 0x000000, 0xFFFFFF, 0xFFFFFF, 0xFFFFFF, 0xFFFFFF, 0xFFFFFF,
            ),
            Skin::Paper => Self::from_tokens(
                false, 0xFAFAF9, 0xFFFFFF, 0xFFFFFF, 0xF0F0EE, 0xE2E2DE, 0x1D1F21, 0x6B6F74,
                0x1F5FBF, 0xFFFFFF, 0xC9473A, 0x2F8A4C, 0xC9473A, 0xA66A00, 0x1F5FBF,
            ),
            Skin::Solarized => Self::from_tokens(
                false, 0xFDF6E3, 0xFFFBEF, 0xFFFBEF, 0xEEE8D5, 0xE2DAC2, 0x073642, 0x657B83,
                0x268BD2, 0xFFFFFF, 0xCB4B16, 0x859900, 0xDC322F, 0xB58900, 0x268BD2,
            ),
            Skin::Macos => Self::from_tokens(
                false, 0xFFFFFF, 0xF6F6F7, 0xFFFFFF, 0xECECEE, 0xE3E3E6, 0x1D1D1F, 0x86868B,
                0x007AFF, 0xFFFFFF, 0xFF9500, 0x28A745, 0xFF3B30, 0xB07800, 0x007AFF,
            ),
            Skin::Warm => Self::from_tokens(
                false, 0xFBF9F6, 0xFFFDF9, 0xFFFDF9, 0xF0EBE2, 0xE8E1D4, 0x2B2824, 0x857D72,
                0xD4524C, 0xFFFFFF, 0xD4524C, 0x4F8F46, 0xC9473A, 0xA66A00, 0xB8433D,
            ),
        }
    }

    /// The fill of the chosen row or segment of a list.
    pub fn selection(self) -> Hsla {
        match (Skin::current(), self.dark) {
            (Skin::Calm, _) => self.fg.opacity(0.10),
            (_, true) => self.accent.opacity(0.24),
            (_, false) => self.accent.opacity(0.14),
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
