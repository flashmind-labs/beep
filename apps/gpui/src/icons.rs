//! Original Beep harness badges, project/machine color swatches, inline SVG UI glyphs,
//! and compact disk/time formatters for Beep GPUI.

use gpui_kit::{
    AnyElement, Hsla, IntoElement as _, ParentElement as _, Styled as _, div, px, rgb, svg,
};

use crate::theme::{BeepPalette, RADIUS_XS, swatch_color};

/// Default outer tile size for harness badges in cards, logs, and lists (`18px`).
pub const HARNESS_BADGE_SIZE_PX: f32 = 18.0;

/// Default size of rounded-square project swatches (`8px`, matching `.cc-pdot`).
pub const PROJECT_SQUARE_SIZE_PX: f32 = 8.0;

/// Default diameter of circular project and machine status dots (`7px`).
pub const STATUS_DOT_SIZE_PX: f32 = 7.0;

// Inline SVG marks using `#000` so `usvg` produces an opaque alpha mask that GPUI
// tints with `.text_color(...)` at 2x device scale without external asset files.

const SVG_HARNESS_CLAUDE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path d="M12 2.2v19.6M2.2 12h19.6M5.1 5.1l13.8 13.8M18.9 5.1L5.1 18.9M8.3 3l7.4 18M15.7 3l-7.4 18M3 8.3l18 7.4M21 8.3l-18 7.4" stroke="#000" stroke-width="2.1" stroke-linecap="round"/></svg>"##;

const SVG_HARNESS_CODEX: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none"><circle cx="12" cy="12" r="7.6" stroke="#000" stroke-width="2.2"/><circle cx="12" cy="12" r="2.7" fill="#000"/></svg>"##;

const SVG_HARNESS_AGY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="23 23 89 89"><g transform="translate(12 10)"><path fill="#000" d="M89.6992 93.695C94.3659 97.195 101.366 94.8617 94.9492 88.445C75.6992 69.7783 79.7825 18.445 55.8659 18.445C31.9492 18.445 36.0325 69.7783 16.7825 88.445C9.78251 95.445 17.3658 97.195 22.0325 93.695C40.1159 81.445 38.9492 59.8617 55.8659 59.8617C72.7825 59.8617 71.6159 81.445 89.6992 93.695Z"/></g></svg>"##;

const SVG_HARNESS_HERMES: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 15.5L12 5l8 10.5"/><path d="M7.5 18.5h9"/><path d="M9 13h6"/></svg>"##;

const SVG_HARNESS_PI: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path fill="#000" fill-rule="evenodd" d="M3 2h13v3h3v8h-3v3H9v6H3zM9 7v4h5V7zM17 18h4v4h-4z"/></svg>"##;

const SVG_HARNESS_FLSH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="28" height="28" viewBox="0 0 28 28"><path fill="#000" d="M14 1 27 27h-3.1L15.4 10v17h-2.8V10L4.1 27H1Z"/></svg>"##;

const SVG_HARNESS_OPENCODE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path fill="#000" fill-rule="evenodd" d="M5 3.5h14v17H5zM8.5 7v10h7V7z"/></svg>"##;

const SVG_SEARCH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round"><circle cx="11" cy="11" r="7"/><path d="M20 20l-4-4"/></svg>"##;

const SVG_HOME: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linejoin="round"><path d="M3 11l9-7 9 7v9a1 1 0 0 1-1 1h-5v-6H9v6H4a1 1 0 0 1-1-1z"/></svg>"##;

const SVG_TERMINALS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M7 9l3 3-3 3M13 15h4"/></svg>"##;

const SVG_TIMELINE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round"><path d="M3 6h7M14 6h7M3 12h11M6 18h14M16 3v18"/></svg>"##;

const SVG_SETTINGS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"/></svg>"##;

const SVG_PR: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="6" cy="5" r="2.2"/><circle cx="6" cy="19" r="2.2"/><circle cx="18" cy="19" r="2.2"/><path d="M6 7.2v9.6M18 16.8V10a3 3 0 0 0-3-3h-4M13 4.5L10.5 7 13 9.5"/></svg>"##;

const SVG_BELL: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 9a6 6 0 0 1 12 0c0 5 2 6.5 2 6.5H4S6 14 6 9"/><path d="M10 19a2 2 0 0 0 4 0"/></svg>"##;

const SVG_EXTERNAL_LINK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M14 4h6v6M20 4l-9 9M19 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1h5"/></svg>"##;

const SVG_SIDEBAR_TOGGLE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/></svg>"##;

const SVG_CHEVRON_RIGHT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><path d="M9 6l6 6-6 6"/></svg>"##;

const SVG_CHEVRON_DOWN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><path d="M6 9l6 6 6-6"/></svg>"##;

const SVG_PLUS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2.2" stroke-linecap="round"><path d="M12 5v14M5 12h14"/></svg>"##;

/// Supported coding-agent harnesses with dedicated geometric marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HarnessKind {
    Claude,
    Codex,
    Antigravity,
    Hermes,
    Pi,
    Flsh,
    OpenCode,
    Other,
}

/// Normalizes an agent/harness identifier (`"claude"`, `"codex"`, `"agy"`, etc.) to [`HarnessKind`].
pub fn classify_harness(agent: &str) -> HarnessKind {
    match agent.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" | "claude_code" => HarnessKind::Claude,
        "codex" | "openai" => HarnessKind::Codex,
        "agy" | "antigravity" => HarnessKind::Antigravity,
        "hermes" => HarnessKind::Hermes,
        "pi" => HarnessKind::Pi,
        "flsh" | "flashmind" | "beep" => HarnessKind::Flsh,
        "opencode" | "open-code" => HarnessKind::OpenCode,
        _ => HarnessKind::Other,
    }
}

/// Brand color associated with a coding-agent harness mark.
pub fn harness_color(agent: &str, palette: &BeepPalette) -> Hsla {
    match classify_harness(agent) {
        HarnessKind::Claude => Hsla::from(rgb(0xD97757)),
        HarnessKind::Codex => palette.fg,
        HarnessKind::Antigravity => Hsla::from(rgb(0x7C86F5)),
        HarnessKind::Hermes => palette.warn,
        HarnessKind::Pi => Hsla::from(rgb(0x38B2AC)),
        HarnessKind::Flsh => Hsla::from(rgb(0x56CCF2)),
        HarnessKind::OpenCode => palette.fg.opacity(0.85),
        HarnessKind::Other => palette.muted,
    }
}

/// Renders an `18px x 18px` Beep `.cc-ag` harness badge tile with its geometric mark.
pub fn render_harness_icon(agent: &str, palette: &BeepPalette) -> AnyElement {
    render_harness_icon_sized(agent, HARNESS_BADGE_SIZE_PX, palette)
}

/// Renders a square `size_px` Beep `.cc-ag` harness badge tile with its geometric mark.
pub fn render_harness_icon_sized(agent: &str, size_px: f32, palette: &BeepPalette) -> AnyElement {
    let kind = classify_harness(agent);
    let color = harness_color(agent, palette);
    let mark_px = (size_px * 0.62).round().max(9.0);

    let tile = div()
        .w(px(size_px))
        .h(px(size_px))
        .flex_shrink_0()
        .rounded(px(RADIUS_XS))
        .bg(palette.bg_elevated)
        .border_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .justify_center();

    let svg_bytes: Option<&'static [u8]> = match kind {
        HarnessKind::Claude => Some(SVG_HARNESS_CLAUDE),
        HarnessKind::Codex => Some(SVG_HARNESS_CODEX),
        HarnessKind::Antigravity => Some(SVG_HARNESS_AGY),
        HarnessKind::Hermes => Some(SVG_HARNESS_HERMES),
        HarnessKind::Pi => Some(SVG_HARNESS_PI),
        HarnessKind::Flsh => Some(SVG_HARNESS_FLSH),
        HarnessKind::OpenCode => Some(SVG_HARNESS_OPENCODE),
        HarnessKind::Other => None,
    };

    if let Some(bytes) = svg_bytes {
        tile.child(
            svg()
                .data(bytes)
                .size(px(mark_px))
                .flex_shrink_0()
                .text_color(color),
        )
        .into_any_element()
    } else {
        let dot_px = (size_px * 0.3).round().max(4.5);
        tile.child(div().w(px(dot_px)).h(px(dot_px)).rounded_full().bg(color))
            .into_any_element()
    }
}

/// Renders a deterministic colored project swatch (`8x8` rounded square when `square == true`,
/// or `7x7` circular dot when `square == false`).
pub fn render_project_swatch(color_index: u8, square: bool) -> AnyElement {
    let color = swatch_color(color_index);
    if square {
        div()
            .w(px(PROJECT_SQUARE_SIZE_PX))
            .h(px(PROJECT_SQUARE_SIZE_PX))
            .flex_shrink_0()
            .rounded(px(2.5))
            .bg(color)
            .into_any_element()
    } else {
        div()
            .w(px(STATUS_DOT_SIZE_PX))
            .h(px(STATUS_DOT_SIZE_PX))
            .flex_shrink_0()
            .rounded_full()
            .bg(color)
            .into_any_element()
    }
}

/// Resolves the indicator dot color for a paired machine (swatch color when online, dim gray offline).
pub fn machine_dot_color(online: bool, color_index: u8, palette: &BeepPalette) -> Hsla {
    if online {
        swatch_color(color_index)
    } else {
        palette.dim.opacity(0.65)
    }
}

/// Renders a `7x7` machine connectivity status dot (swatch color when online, dim gray when offline).
pub fn render_machine_dot(online: bool, color_index: u8, palette: &BeepPalette) -> AnyElement {
    div()
        .w(px(STATUS_DOT_SIZE_PX))
        .h(px(STATUS_DOT_SIZE_PX))
        .flex_shrink_0()
        .rounded_full()
        .bg(machine_dot_color(online, color_index, palette))
        .into_any_element()
}

/// Named UI vector glyphs available across sidebar, top bar, and workspace cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UiGlyph {
    Search,
    Home,
    Terminals,
    Timeline,
    Settings,
    PullRequest,
    Bell,
    ExternalLink,
    SidebarToggle,
    ChevronRight,
    ChevronDown,
    Plus,
}

impl UiGlyph {
    const fn svg_bytes(self) -> &'static [u8] {
        match self {
            Self::Search => SVG_SEARCH,
            Self::Home => SVG_HOME,
            Self::Terminals => SVG_TERMINALS,
            Self::Timeline => SVG_TIMELINE,
            Self::Settings => SVG_SETTINGS,
            Self::PullRequest => SVG_PR,
            Self::Bell => SVG_BELL,
            Self::ExternalLink => SVG_EXTERNAL_LINK,
            Self::SidebarToggle => SVG_SIDEBAR_TOGGLE,
            Self::ChevronRight => SVG_CHEVRON_RIGHT,
            Self::ChevronDown => SVG_CHEVRON_DOWN,
            Self::Plus => SVG_PLUS,
        }
    }
}

/// Renders any [`UiGlyph`] at `size_px` tinted with `color`.
pub fn render_glyph(glyph: UiGlyph, size_px: f32, color: Hsla) -> AnyElement {
    svg()
        .data(glyph.svg_bytes())
        .size(px(size_px))
        .flex_shrink_0()
        .text_color(color)
        .into_any_element()
}

/// Magnifying-glass search glyph (`14px`).
pub fn search(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Search, 14.0, color)
}

/// Home house glyph (`14px`).
pub fn home(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Home, 14.0, color)
}

/// Terminals prompt window glyph (`14px`).
pub fn terminals(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Terminals, 14.0, color)
}

/// Timeline lanes glyph (`14px`).
pub fn timeline(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Timeline, 14.0, color)
}

/// Settings gear glyph (`14px`).
pub fn settings(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Settings, 14.0, color)
}

/// Pull request branch glyph (`13px`).
pub fn pr(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::PullRequest, 13.0, color)
}

/// Notification bell glyph (`14px`).
pub fn bell(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Bell, 14.0, color)
}

/// Open external link / window glyph (`13px`).
pub fn external_link(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::ExternalLink, 13.0, color)
}

/// Sidebar collapse/expand rail glyph (`15px`).
pub fn sidebar_toggle(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::SidebarToggle, 15.0, color)
}

/// Collapsible tree twist chevron (`10px`): points down when `expanded`, right when folded.
pub fn chevron(expanded: bool, color: Hsla) -> AnyElement {
    let glyph = if expanded {
        UiGlyph::ChevronDown
    } else {
        UiGlyph::ChevronRight
    };
    render_glyph(glyph, 10.0, color)
}

/// Plus action glyph (`13px`).
pub fn plus(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Plus, 13.0, color)
}

/// Formats byte counts in compact decimal disk units matching Beep's `format.ts`
/// (`54 GB`, `6.5 GB`, `1.1 TB`, `512 B`).
pub fn format_bytes_compact(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    if bytes < 1_000 {
        return format!("{bytes} B");
    }

    let mut value = bytes as f64;
    let mut unit_idx = 0usize;
    while value >= 999.5 && unit_idx < UNITS.len() - 1 {
        value /= 1_000.0;
        unit_idx += 1;
    }

    if value >= 10.0 {
        format!("{} {}", value.round() as u64, UNITS[unit_idx])
    } else {
        let tenths = (value * 10.0).round() as u64;
        if tenths >= 100 || tenths.is_multiple_of(10) {
            format!("{} {}", tenths / 10, UNITS[unit_idx])
        } else {
            format!("{}.{} {}", tenths / 10, tenths % 10, UNITS[unit_idx])
        }
    }
}

/// Formats a millisecond timestamp relative to `now_ms` in compact form
/// (`now`, `2m ago`, `15h ago`, `1d ago`).
pub fn format_relative_time_compact(updated_ms: i64, now_ms: i64) -> String {
    if updated_ms <= 0 || now_ms <= updated_ms {
        return "now".to_owned();
    }

    let delta_secs = (now_ms - updated_ms) / 1_000;
    if delta_secs < 60 {
        "now".to_owned()
    } else if delta_secs < 3_600 {
        format!("{}m ago", delta_secs / 60)
    } else if delta_secs < 86_400 {
        format!("{}h ago", delta_secs / 3_600)
    } else if delta_secs < 86_400 * 30 {
        format!("{}d ago", delta_secs / 86_400)
    } else if delta_secs < 86_400 * 365 {
        format!("{}mo ago", delta_secs / (86_400 * 30))
    } else {
        format!("{}y ago", delta_secs / (86_400 * 365))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        HarnessKind, SVG_HARNESS_AGY, SVG_HARNESS_CLAUDE, SVG_HARNESS_CODEX, SVG_HARNESS_FLSH,
        SVG_HARNESS_HERMES, SVG_HARNESS_OPENCODE, SVG_HARNESS_PI, UiGlyph, classify_harness,
        format_bytes_compact, format_relative_time_compact, harness_color, machine_dot_color,
    };
    use crate::theme::{BeepPalette, swatch_color};
    use gpui_kit::{Hsla, rgb};

    #[test]
    fn classifies_harnesses_and_maps_brand_colors() {
        let palette = BeepPalette::dark();
        assert_eq!(classify_harness("claude"), HarnessKind::Claude);
        assert_eq!(classify_harness("Claude-Code"), HarnessKind::Claude);
        assert_eq!(classify_harness("codex"), HarnessKind::Codex);
        assert_eq!(classify_harness("agy"), HarnessKind::Antigravity);
        assert_eq!(classify_harness("antigravity"), HarnessKind::Antigravity);
        assert_eq!(classify_harness("hermes"), HarnessKind::Hermes);
        assert_eq!(classify_harness("pi"), HarnessKind::Pi);
        assert_eq!(classify_harness("flsh"), HarnessKind::Flsh);
        assert_eq!(classify_harness("opencode"), HarnessKind::OpenCode);
        assert_eq!(classify_harness("custom-agent"), HarnessKind::Other);

        assert_eq!(harness_color("claude", &palette), Hsla::from(rgb(0xD97757)));
        assert_eq!(harness_color("codex", &palette), palette.fg);
        assert_eq!(harness_color("agy", &palette), Hsla::from(rgb(0x7C86F5)));
        assert_eq!(harness_color("hermes", &palette), palette.warn);
        assert_eq!(harness_color("pi", &palette), Hsla::from(rgb(0x38B2AC)));
        assert_eq!(harness_color("flsh", &palette), Hsla::from(rgb(0x56CCF2)));
        assert_eq!(harness_color("unknown", &palette), palette.muted);
    }

    #[test]
    fn machine_dot_uses_swatch_when_online_and_dim_offline() {
        let palette = BeepPalette::dark();
        assert_eq!(machine_dot_color(true, 3, &palette), swatch_color(3));
        assert_eq!(
            machine_dot_color(false, 3, &palette),
            palette.dim.opacity(0.65)
        );
    }

    #[test]
    fn all_embedded_svg_glyphs_parse_cleanly_in_usvg() {
        let options = resvg::usvg::Options::default();
        let all_svgs: &[&[u8]] = &[
            SVG_HARNESS_CLAUDE,
            SVG_HARNESS_CODEX,
            SVG_HARNESS_AGY,
            SVG_HARNESS_HERMES,
            SVG_HARNESS_PI,
            SVG_HARNESS_FLSH,
            SVG_HARNESS_OPENCODE,
            UiGlyph::Search.svg_bytes(),
            UiGlyph::Home.svg_bytes(),
            UiGlyph::Terminals.svg_bytes(),
            UiGlyph::Timeline.svg_bytes(),
            UiGlyph::Settings.svg_bytes(),
            UiGlyph::PullRequest.svg_bytes(),
            UiGlyph::Bell.svg_bytes(),
            UiGlyph::ExternalLink.svg_bytes(),
            UiGlyph::SidebarToggle.svg_bytes(),
            UiGlyph::ChevronRight.svg_bytes(),
            UiGlyph::ChevronDown.svg_bytes(),
            UiGlyph::Plus.svg_bytes(),
        ];

        for (idx, bytes) in all_svgs.iter().enumerate() {
            let tree = resvg::usvg::Tree::from_data(bytes, &options);
            assert!(tree.is_ok(), "SVG #{idx} failed to parse: {tree:?}");
        }
    }

    #[test]
    fn formats_compact_disk_bytes_and_relative_timestamps() {
        assert_eq!(format_bytes_compact(0), "0 B");
        assert_eq!(format_bytes_compact(512), "512 B");
        assert_eq!(format_bytes_compact(850_000_000), "850 MB");
        assert_eq!(format_bytes_compact(6_500_000_000), "6.5 GB");
        assert_eq!(format_bytes_compact(54_000_000_000), "54 GB");
        assert_eq!(format_bytes_compact(512_000_000_000), "512 GB");
        assert_eq!(format_bytes_compact(1_000_000_000_000), "1 TB");
        assert_eq!(format_bytes_compact(1_100_000_000_000), "1.1 TB");

        let now = 1_700_000_000_000i64;
        assert_eq!(format_relative_time_compact(now, now), "now");
        assert_eq!(format_relative_time_compact(now - 45_000, now), "now");
        assert_eq!(format_relative_time_compact(now - 120_000, now), "2m ago");
        assert_eq!(
            format_relative_time_compact(now - 15 * 3_600_000, now),
            "15h ago"
        );
        assert_eq!(
            format_relative_time_compact(now - 86_400_000, now),
            "1d ago"
        );
    }
}
