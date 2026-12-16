//! Native pixel-art and Monet brush-stroke scene renderer ported from `painted-art.tsx`.
//!
//! Embeds Beep's 23 signature vector and pixel-art scenes (`5` sidebar rail portraits,
//! `5` daily Monet paintings, and `13` project horizon floors), rasterizes them onto
//! low-resolution pixel grids with `resvg`, applies deterministic horizontal stroke/dither
//! variation and smooth bottom-edge alpha fade-out, and upscales via nearest-neighbor into
//! cached straight-alpha `BGRA8` [`RenderImage`] textures.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::{
    AnyElement, Hsla, IntoElement as _, ObjectFit, ParentElement as _, RenderImage, Styled as _,
    StyledImage as _, div, img, linear_color_stop, linear_gradient, px, rgb,
};

/// Height of the top-left sidebar rail painting backdrop (`124px`).
pub const RAIL_BACKDROP_HEIGHT_PX: f32 = 124.0;

/// Nearest-neighbor pixel block side in display pixels (`const PIXEL = 4` in `painted-art.tsx`).
const PIXEL_BLOCK: u32 = 4;

/// Low-resolution pixel grid dimensions for sidebar rail portraits (`64x31` -> `256x124` at `4x`).
const RAIL_GRID_W: u32 = 64;
const RAIL_GRID_H: u32 = 31;

/// Low-resolution pixel grid dimensions for daily paintings (`160x64` -> `640x256` at `4x`).
const DAILY_GRID_W: u32 = 160;
const DAILY_GRID_H: u32 = 64;

/// Low-resolution pixel grid dimensions for project horizons (`160x64` -> `640x256` at `4x`).
const HORIZON_GRID_W: u32 = 160;
const HORIZON_GRID_H: u32 = 64;

const RAIL_SUNRISE_SVG: &[u8] = include_bytes!("../assets/scenes/rail-sunrise.svg");
const RAIL_HAYSTACKS_SVG: &[u8] = include_bytes!("../assets/scenes/rail-haystacks.svg");
const RAIL_LILIES_SVG: &[u8] = include_bytes!("../assets/scenes/rail-lilies.svg");
const RAIL_PARLIAMENT_SVG: &[u8] = include_bytes!("../assets/scenes/rail-parliament.svg");
const RAIL_WANDERER_SVG: &[u8] = include_bytes!("../assets/scenes/rail-wanderer.svg");

const DAILY_SUNRISE_SVG: &[u8] = include_bytes!("../assets/scenes/sunrise.svg");
const DAILY_HAYSTACKS_SVG: &[u8] = include_bytes!("../assets/scenes/haystacks.svg");
const DAILY_LILIES_SVG: &[u8] = include_bytes!("../assets/scenes/lilies.svg");
const DAILY_PARLIAMENT_SVG: &[u8] = include_bytes!("../assets/scenes/parliament.svg");
const DAILY_HAZE_SVG: &[u8] = include_bytes!("../assets/scenes/haze.svg");

const HORIZON_HARBOR_SVG: &[u8] = include_bytes!("../assets/scenes/harbor.svg");
const HORIZON_OBSERVATORY_SVG: &[u8] = include_bytes!("../assets/scenes/observatory.svg");
const HORIZON_STATION_SVG: &[u8] = include_bytes!("../assets/scenes/station.svg");
const HORIZON_HUT_SVG: &[u8] = include_bytes!("../assets/scenes/hut.svg");
const HORIZON_CABIN_SVG: &[u8] = include_bytes!("../assets/scenes/cabin.svg");
const HORIZON_CANAL_SVG: &[u8] = include_bytes!("../assets/scenes/canal.svg");
const HORIZON_DESERT_SVG: &[u8] = include_bytes!("../assets/scenes/desert.svg");
const HORIZON_CLIFF_SVG: &[u8] = include_bytes!("../assets/scenes/cliff.svg");
const HORIZON_WINDMILL_SVG: &[u8] = include_bytes!("../assets/scenes/windmill.svg");
const HORIZON_VILLAGE_SVG: &[u8] = include_bytes!("../assets/scenes/village.svg");
const HORIZON_ROOFTOPS_SVG: &[u8] = include_bytes!("../assets/scenes/rooftops.svg");
const HORIZON_CAMPFIRE_SVG: &[u8] = include_bytes!("../assets/scenes/campfire.svg");
const HORIZON_BRIDGE_SVG: &[u8] = include_bytes!("../assets/scenes/bridge.svg");

/// Portrait pixel-art scenes after Monet and Friedrich for the sidebar rail backdrop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RailScene {
    Sunrise,
    Haystacks,
    Lilies,
    Parliament,
    Wanderer,
}

impl RailScene {
    /// All sidebar rail scenes in canonical `RAIL_SCENES` order from `painted-art.tsx`.
    pub const ALL: [Self; 5] = [
        Self::Sunrise,
        Self::Haystacks,
        Self::Lilies,
        Self::Parliament,
        Self::Wanderer,
    ];

    /// Picks a deterministic sidebar rail scene from a project or scope name.
    pub fn for_key(name: &str) -> Self {
        let idx = (project_hash(name) as usize) % Self::ALL.len();
        Self::ALL[idx]
    }

    /// Picks today's sidebar rail scene, harmonized with [`DailyScene::today`].
    pub fn daily() -> Self {
        match DailyScene::today() {
            DailyScene::Sunrise | DailyScene::Haze => Self::Sunrise,
            DailyScene::Haystacks => Self::Haystacks,
            DailyScene::Lilies => Self::Lilies,
            DailyScene::Parliament => Self::Parliament,
        }
    }

    /// Scene identifier slug matching the original CSS class name.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Sunrise => "sunrise",
            Self::Haystacks => "haystacks",
            Self::Lilies => "lilies",
            Self::Parliament => "parliament",
            Self::Wanderer => "wanderer",
        }
    }

    const fn svg_bytes(self) -> &'static [u8] {
        match self {
            Self::Sunrise => RAIL_SUNRISE_SVG,
            Self::Haystacks => RAIL_HAYSTACKS_SVG,
            Self::Lilies => RAIL_LILIES_SVG,
            Self::Parliament => RAIL_PARLIAMENT_SVG,
            Self::Wanderer => RAIL_WANDERER_SVG,
        }
    }

    /// Focal vertical window `(y_offset, height)` inside the `240x426` rail portrait SVG,
    /// centered on the sky, sun/towers/bridge/wanderer subject, and foreground water/fog.
    const fn focal_window(self) -> (f32, f32) {
        match self {
            Self::Sunrise => (156.0, 154.0),
            Self::Haystacks => (166.0, 158.0),
            Self::Lilies => (174.0, 168.0),
            Self::Parliament => (142.0, 158.0),
            Self::Wanderer => (140.0, 162.0),
        }
    }

    const fn seed(self) -> u32 {
        match self {
            Self::Sunrise => 101,
            Self::Haystacks => 203,
            Self::Lilies => 307,
            Self::Parliament => 409,
            Self::Wanderer => 503,
        }
    }
}

/// Monet brush-stroke scenes for daily empty states and dawn haze backdrops.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DailyScene {
    Sunrise,
    Haystacks,
    Lilies,
    Parliament,
    Haze,
}

impl DailyScene {
    /// All daily/haze painted scenes.
    pub const ALL: [Self; 5] = [
        Self::Sunrise,
        Self::Haystacks,
        Self::Lilies,
        Self::Parliament,
        Self::Haze,
    ];

    /// The four daily rotating Monet paintings (`DAILY` in `painted-art.tsx`).
    pub const ROTATION: [Self; 4] = [
        Self::Sunrise,
        Self::Haystacks,
        Self::Lilies,
        Self::Parliament,
    ];

    /// Picks today's painting (`Sunrise`, `Haystacks`, `Lilies`, or `Parliament`, one day each).
    pub fn today() -> Self {
        let day = current_epoch_days();
        Self::ROTATION[(day as usize) % Self::ROTATION.len()]
    }

    /// Scene identifier slug matching the original CSS class name.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Sunrise => "sunrise",
            Self::Haystacks => "haystacks",
            Self::Lilies => "lilies",
            Self::Parliament => "parliament",
            Self::Haze => "haze",
        }
    }

    const fn svg_bytes(self) -> &'static [u8] {
        match self {
            Self::Sunrise => DAILY_SUNRISE_SVG,
            Self::Haystacks => DAILY_HAYSTACKS_SVG,
            Self::Lilies => DAILY_LILIES_SVG,
            Self::Parliament => DAILY_PARLIAMENT_SVG,
            Self::Haze => DAILY_HAZE_SVG,
        }
    }

    /// Normalized `data-level` horizon line where water or open ground begins (`0.0..=1.0`).
    const fn water_level(self) -> f32 {
        match self {
            Self::Sunrise => 0.58,
            Self::Haystacks => 0.40,
            Self::Lilies => 0.43,
            Self::Parliament => 0.57,
            Self::Haze => 1.00,
        }
    }

    const fn stretch_aspect(self) -> bool {
        matches!(self, Self::Haze)
    }

    const fn seed(self) -> u32 {
        match self {
            Self::Sunrise => 7,
            Self::Haystacks => 19,
            Self::Lilies => 31,
            Self::Parliament => 43,
            Self::Haze => 59,
        }
    }
}

/// Pixel-art horizon scenes assigned deterministically per project name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HorizonScene {
    Harbor,
    Observatory,
    Station,
    Hut,
    Cabin,
    Canal,
    Desert,
    Cliff,
    Windmill,
    Village,
    Rooftops,
    Campfire,
    Bridge,
}

impl HorizonScene {
    /// All 13 horizon scenes in canonical `HORIZON_SCENES` order from `painted-art.tsx`.
    pub const ALL: [Self; 13] = [
        Self::Harbor,
        Self::Observatory,
        Self::Station,
        Self::Hut,
        Self::Cabin,
        Self::Canal,
        Self::Desert,
        Self::Cliff,
        Self::Windmill,
        Self::Village,
        Self::Rooftops,
        Self::Campfire,
        Self::Bridge,
    ];

    /// Picks a project's deterministic pixel-art horizon scene from its name.
    pub fn for_project(name: &str) -> Self {
        let idx = (project_hash(name) as usize) % Self::ALL.len();
        Self::ALL[idx]
    }

    /// Scene identifier slug matching the original CSS class name.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Harbor => "harbor",
            Self::Observatory => "observatory",
            Self::Station => "station",
            Self::Hut => "hut",
            Self::Cabin => "cabin",
            Self::Canal => "canal",
            Self::Desert => "desert",
            Self::Cliff => "cliff",
            Self::Windmill => "windmill",
            Self::Village => "village",
            Self::Rooftops => "rooftops",
            Self::Campfire => "campfire",
            Self::Bridge => "bridge",
        }
    }

    const fn svg_bytes(self) -> &'static [u8] {
        match self {
            Self::Harbor => HORIZON_HARBOR_SVG,
            Self::Observatory => HORIZON_OBSERVATORY_SVG,
            Self::Station => HORIZON_STATION_SVG,
            Self::Hut => HORIZON_HUT_SVG,
            Self::Cabin => HORIZON_CABIN_SVG,
            Self::Canal => HORIZON_CANAL_SVG,
            Self::Desert => HORIZON_DESERT_SVG,
            Self::Cliff => HORIZON_CLIFF_SVG,
            Self::Windmill => HORIZON_WINDMILL_SVG,
            Self::Village => HORIZON_VILLAGE_SVG,
            Self::Rooftops => HORIZON_ROOFTOPS_SVG,
            Self::Campfire => HORIZON_CAMPFIRE_SVG,
            Self::Bridge => HORIZON_BRIDGE_SVG,
        }
    }

    const fn seed(self) -> u32 {
        (self as u32 + 1) * 73
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ArtCacheKey {
    Rail(RailScene, bool),
    Daily(DailyScene, bool),
    Horizon(HorizonScene, bool),
}

static ART_CACHE: OnceLock<Mutex<HashMap<ArtCacheKey, Arc<RenderImage>>>> = OnceLock::new();

fn art_cache() -> &'static Mutex<HashMap<ArtCacheKey, Arc<RenderImage>>> {
    ART_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Deterministic rolling hash matching `projectHash` in `painted-art.tsx`.
pub fn project_hash(name: &str) -> u32 {
    let mut hash: u32 = 7;
    let mut utf16_buf = [0u16; 2];
    for ch in name.chars() {
        let code_unit = u32::from(ch.encode_utf16(&mut utf16_buf)[0]);
        hash = hash.wrapping_mul(31).wrapping_add(code_unit);
    }
    hash
}

fn current_epoch_days() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() / 86_400)
        .unwrap_or(0)
}

/// Returns the cached pixel-art [`RenderImage`] for a sidebar [`RailScene`] and theme mode.
pub fn rail_art_image(scene: RailScene, dark: bool) -> Option<Arc<RenderImage>> {
    cached_or_render(ArtCacheKey::Rail(scene, dark), || {
        render_rail_scene(scene, dark)
    })
}

/// Returns the cached pixel-art [`RenderImage`] for a [`DailyScene`] painting and theme mode.
pub fn daily_art_image(scene: DailyScene, dark: bool) -> Option<Arc<RenderImage>> {
    cached_or_render(ArtCacheKey::Daily(scene, dark), || {
        render_daily_scene(scene, dark)
    })
}

/// Returns the cached pixel-art [`RenderImage`] for a project [`HorizonScene`] and theme mode.
pub fn horizon_art_image(scene: HorizonScene, dark: bool) -> Option<Arc<RenderImage>> {
    cached_or_render(ArtCacheKey::Horizon(scene, dark), || {
        render_horizon_scene(scene, dark)
    })
}

/// Renders the subtle top-left sidebar rail pixel-art backdrop (`124px` tall, fading into `bg_sidebar`).
pub fn render_rail_backdrop(scene: RailScene, dark: bool) -> AnyElement {
    let mut layer = div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(RAIL_BACKDROP_HEIGHT_PX))
        .overflow_hidden();

    if let Some(image) = rail_art_image(scene, dark) {
        layer = layer.child(
            img(image)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .opacity(if dark { 0.36 } else { 0.24 }),
        );
    }

    layer.into_any_element()
}

/// Renders a subtle pixel-art horizon strip positioned behind the single-project page header.
pub fn render_horizon_banner(project_name: &str, dark: bool) -> AnyElement {
    let scene = HorizonScene::for_project(project_name);
    let mut layer = div().absolute().inset_0().overflow_hidden();

    if let Some(image) = horizon_art_image(scene, dark) {
        layer = layer.child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(156.0))
                .child(
                    img(image)
                        .size_full()
                        .object_fit(ObjectFit::Fill)
                        .opacity(if dark { 0.34 } else { 0.22 }),
                ),
        );
    }

    layer.into_any_element()
}

/// Renders today's Monet pixel-art backdrop behind empty states in Home and Projects.
pub fn render_daily_backdrop(dark: bool) -> AnyElement {
    let scene = DailyScene::today();
    let surface = if dark {
        Hsla::from(rgb(0x0F1011))
    } else {
        Hsla::from(rgb(0xFAFAFA))
    };

    let mut layer = div().absolute().inset_0().overflow_hidden();

    if let Some(image) = daily_art_image(scene, dark) {
        layer = layer
            .child(
                img(image)
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .opacity(if dark { 0.40 } else { 0.28 }),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(56.0))
                    .bg(linear_gradient(
                        180.0,
                        linear_color_stop(surface.opacity(0.0), 0.0),
                        linear_color_stop(surface, 1.0),
                    )),
            );
    }

    layer.into_any_element()
}

fn cached_or_render(
    key: ArtCacheKey,
    build: impl FnOnce() -> Option<Arc<RenderImage>>,
) -> Option<Arc<RenderImage>> {
    {
        let guard = art_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = guard.get(&key) {
            return Some(Arc::clone(existing));
        }
    }

    let rendered = build()?;

    let mut guard = art_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard.entry(key).or_insert_with(|| Arc::clone(&rendered));
    Some(Arc::clone(entry))
}

struct Mulberry32 {
    state: u32,
}

impl Mulberry32 {
    const fn new(seed: u32) -> Self {
        Self { state: seed }
    }

    fn next_f32(&mut self) -> f32 {
        self.state = self.state.wrapping_add(0x6D2B_79F5);
        let mut t = (self.state ^ (self.state >> 15)).wrapping_mul(1 | self.state);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        ((t ^ (t >> 14)) as f32) / 4_294_967_296.0
    }
}

fn parse_embedded_svg(svg_bytes: &[u8]) -> Option<resvg::usvg::Tree> {
    if svg_bytes.is_empty() {
        return None;
    }
    let options = resvg::usvg::Options::default();
    resvg::usvg::Tree::from_data(svg_bytes, &options).ok()
}

/// Rasterizes `(crop_x, crop_y, crop_w, crop_h)` of `tree` into straight-alpha `[R, G, B, A]` pixels.
fn rasterize_region_rgba(
    tree: &resvg::usvg::Tree,
    crop_x: f32,
    crop_y: f32,
    crop_w: f32,
    crop_h: f32,
    dst_w: u32,
    dst_h: u32,
) -> Option<Vec<[u8; 4]>> {
    if dst_w == 0 || dst_h == 0 || !(crop_w > 0.0 && crop_h > 0.0) {
        return None;
    }

    let mut pixmap = resvg::tiny_skia::Pixmap::new(dst_w, dst_h)?;
    let sx = dst_w as f32 / crop_w;
    let sy = dst_h as f32 / crop_h;
    let transform =
        resvg::tiny_skia::Transform::from_row(sx, 0.0, 0.0, sy, -crop_x * sx, -crop_y * sy);
    resvg::render(tree, transform, &mut pixmap.as_mut());

    let raw = pixmap.data();
    let mut out = Vec::with_capacity((dst_w * dst_h) as usize);
    for px_bytes in raw.as_chunks::<4>().0 {
        out.push(unpremultiply_rgba(*px_bytes));
    }
    Some(out)
}

fn unpremultiply_rgba(px_bytes: [u8; 4]) -> [u8; 4] {
    let a = u32::from(px_bytes[3]);
    if a == 0 {
        [0, 0, 0, 0]
    } else if a == 255 {
        px_bytes
    } else {
        let r = ((u32::from(px_bytes[0]) * 255 + a / 2) / a).min(255) as u8;
        let g = ((u32::from(px_bytes[1]) * 255 + a / 2) / a).min(255) as u8;
        let b = ((u32::from(px_bytes[2]) * 255 + a / 2) / a).min(255) as u8;
        [r, g, b, px_bytes[3]]
    }
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() <= f32::EPSILON {
        return if x < edge0 { 0.0 } else { 1.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn adapt_rgb_for_mode(rgb_px: [u8; 3], dark: bool, painterly_pastel: bool) -> [u8; 3] {
    if dark {
        return rgb_px;
    }

    let r = f32::from(rgb_px[0]);
    let g = f32::from(rgb_px[1]);
    let b = f32::from(rgb_px[2]);

    if painterly_pastel {
        // Soften deep twilight colors into a daylight watercolor wash over `#FAFAFA`.
        let nr = (r * 0.72 + 246.0 * 0.28).round().clamp(0.0, 255.0) as u8;
        let ng = (g * 0.72 + 244.0 * 0.28).round().clamp(0.0, 255.0) as u8;
        let nb = (b * 0.74 + 242.0 * 0.26).round().clamp(0.0, 255.0) as u8;
        [nr, ng, nb]
    } else {
        // Lift dark pixel-art silhouettes into soft slate/stone tones while preserving warm lamps/sun.
        let warmth = (r - b).max(0.0);
        let nr = (146.0 + r * 0.43 + warmth * 0.14).round().clamp(0.0, 255.0) as u8;
        let ng = (150.0 + g * 0.41 + warmth * 0.05).round().clamp(0.0, 255.0) as u8;
        let nb = (162.0 + b * 0.37).round().clamp(0.0, 255.0) as u8;
        [nr, ng, nb]
    }
}

fn apply_shade(rgb_px: [u8; 3], factor: f32) -> [u8; 3] {
    [
        (f32::from(rgb_px[0]) * factor).round().clamp(0.0, 255.0) as u8,
        (f32::from(rgb_px[1]) * factor).round().clamp(0.0, 255.0) as u8,
        (f32::from(rgb_px[2]) * factor).round().clamp(0.0, 255.0) as u8,
    ]
}

fn pixel_salience(px_rgba: [u8; 4]) -> u32 {
    let r = u32::from(px_rgba[0]);
    let g = u32::from(px_rgba[1]);
    let b = u32::from(px_rgba[2]);
    let a = u32::from(px_rgba[3]);
    let max_c = r.max(g).max(b);
    let min_c = r.min(g).min(b);
    let chroma = max_c - min_c;
    let lum = (r * 30 + g * 59 + b * 11) / 100;
    a * (lum + chroma * 2 + 16)
}

/// Downsamples a `2x` supersampled grid (`(grid_w*2) x (grid_h*2)`) onto `grid_w x grid_h`,
/// preserving crisp single-pixel stars, warm lamps, and glints.
fn downsample_2x_preserving_accents(
    hi: &[[u8; 4]],
    grid_w: u32,
    grid_h: u32,
    underpaint: Option<[u8; 3]>,
) -> Vec<[u8; 4]> {
    let hi_w = (grid_w * 2) as usize;
    let mut grid = Vec::with_capacity((grid_w * grid_h) as usize);

    for gy in 0..(grid_h as usize) {
        for gx in 0..(grid_w as usize) {
            let samples = [
                hi[(gy * 2) * hi_w + (gx * 2)],
                hi[(gy * 2) * hi_w + (gx * 2 + 1)],
                hi[(gy * 2 + 1) * hi_w + (gx * 2)],
                hi[(gy * 2 + 1) * hi_w + (gx * 2 + 1)],
            ];

            let mut best = samples[0];
            let mut best_score = pixel_salience(samples[0]);
            let mut sum_r = 0u32;
            let mut sum_g = 0u32;
            let mut sum_b = 0u32;
            let mut sum_a = 0u32;

            for s in samples {
                let score = pixel_salience(s);
                if score > best_score {
                    best_score = score;
                    best = s;
                }
                let a = u32::from(s[3]);
                if let Some(bg) = underpaint {
                    let inv = 255 - a;
                    sum_r += (u32::from(s[0]) * a + u32::from(bg[0]) * inv + 127) / 255;
                    sum_g += (u32::from(s[1]) * a + u32::from(bg[1]) * inv + 127) / 255;
                    sum_b += (u32::from(s[2]) * a + u32::from(bg[2]) * inv + 127) / 255;
                    sum_a += 255;
                } else {
                    sum_r += u32::from(s[0]) * a;
                    sum_g += u32::from(s[1]) * a;
                    sum_b += u32::from(s[2]) * a;
                    sum_a += a;
                }
            }

            let avg = if underpaint.is_some() {
                [
                    ((sum_r + 2) / 4) as u8,
                    ((sum_g + 2) / 4) as u8,
                    ((sum_b + 2) / 4) as u8,
                    255,
                ]
            } else if let (Some(r), Some(g), Some(b)) = (
                (sum_r + sum_a / 2).checked_div(sum_a),
                (sum_g + sum_a / 2).checked_div(sum_a),
                (sum_b + sum_a / 2).checked_div(sum_a),
            ) {
                [
                    r.min(255) as u8,
                    g.min(255) as u8,
                    b.min(255) as u8,
                    ((sum_a + 2) / 4) as u8,
                ]
            } else {
                [0, 0, 0, 0]
            };

            let avg_score = pixel_salience(avg);
            let chosen = if best[3] >= 180 && best_score > avg_score.saturating_mul(14) / 10 {
                if underpaint.is_some() {
                    [best[0], best[1], best[2], 255]
                } else {
                    best
                }
            } else {
                avg
            };

            grid.push(chosen);
        }
    }

    grid
}

/// Nearest-neighbor upscales a straight-RGBA low-res grid by `scale` into a straight-BGRA8 `RenderImage`.
fn upscale_nearest_to_render_image(
    grid: &[[u8; 4]],
    grid_w: u32,
    grid_h: u32,
    scale: u32,
) -> Option<Arc<RenderImage>> {
    if grid_w == 0 || grid_h == 0 || scale == 0 || grid.len() != (grid_w * grid_h) as usize {
        return None;
    }

    let out_w = grid_w.checked_mul(scale)?;
    let out_h = grid_h.checked_mul(scale)?;
    let byte_len = (out_w as usize)
        .checked_mul(out_h as usize)?
        .checked_mul(4)?;
    let mut bgra = vec![0u8; byte_len];

    let out_stride = (out_w as usize) * 4;
    let scale_usize = scale as usize;

    for gy in 0..(grid_h as usize) {
        let row_src = &grid[gy * (grid_w as usize)..(gy + 1) * (grid_w as usize)];
        let base_out_y = gy * scale_usize;

        // Fill the first upscaled scanline for this grid row.
        let first_line_offset = base_out_y * out_stride;
        for (gx, &[r, g, b, a]) in row_src.iter().enumerate() {
            let px_bgra = if a == 0 { [0, 0, 0, 0] } else { [b, g, r, a] };
            let x_start = first_line_offset + gx * scale_usize * 4;
            for sx in 0..scale_usize {
                let idx = x_start + sx * 4;
                bgra[idx..idx + 4].copy_from_slice(&px_bgra);
            }
        }

        // Duplicate the scanline `scale - 1` times for exact nearest-neighbor blocks.
        for sy in 1..scale_usize {
            let dst_offset = (base_out_y + sy) * out_stride;
            bgra.copy_within(
                first_line_offset..first_line_offset + out_stride,
                dst_offset,
            );
        }
    }

    let rgba_img = image::RgbaImage::from_raw(out_w, out_h, bgra)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(rgba_img)])))
}

fn render_rail_scene(scene: RailScene, dark: bool) -> Option<Arc<RenderImage>> {
    let tree = parse_embedded_svg(scene.svg_bytes())?;
    let src_w = tree.size().width();
    let (crop_y, crop_h) = scene.focal_window();

    let hi = rasterize_region_rgba(
        &tree,
        0.0,
        crop_y,
        src_w,
        crop_h,
        RAIL_GRID_W * 2,
        RAIL_GRID_H * 2,
    )?;

    // Composite over the dark portrait ground before applying mode palette + bottom alpha fade.
    let mut grid =
        downsample_2x_preserving_accents(&hi, RAIL_GRID_W, RAIL_GRID_H, Some([0x15, 0x16, 0x18]));
    let mut rng = Mulberry32::new(scene.seed());
    let w = RAIL_GRID_W as usize;
    let h = RAIL_GRID_H as usize;

    for gy in 0..h {
        let v = gy as f32 / (h.saturating_sub(1).max(1)) as f32;
        // Full strength at the top behind traffic lights and "Beep", fading smoothly to 0 at bottom.
        let bottom_fade = 1.0 - smoothstep(0.28, 1.0, v);

        let mut gx = 0;
        while gx < w {
            let run_len = 2 + ((rng.next_f32() * 3.0) as usize);
            let shade = 0.94 + rng.next_f32() * 0.12;
            let end = (gx + run_len).min(w);

            for cell in &mut grid[gy * w + gx..gy * w + end] {
                let shaded = apply_shade([cell[0], cell[1], cell[2]], shade);
                let themed = adapt_rgb_for_mode(shaded, dark, false);
                let alpha = (255.0 * bottom_fade).round().clamp(0.0, 255.0) as u8;
                *cell = [themed[0], themed[1], themed[2], alpha];
            }
            gx = end;
        }
    }

    upscale_nearest_to_render_image(&grid, RAIL_GRID_W, RAIL_GRID_H, PIXEL_BLOCK)
}

fn render_daily_scene(scene: DailyScene, dark: bool) -> Option<Arc<RenderImage>> {
    let tree = parse_embedded_svg(scene.svg_bytes())?;
    let src_w = tree.size().width();
    let src_h = tree.size().height();
    if !(src_w > 0.0 && src_h > 0.0) {
        return None;
    }

    let (crop_x, crop_y, crop_w, crop_h) = if scene.stretch_aspect() {
        (0.0, 0.0, src_w, src_h)
    } else {
        let target_aspect = DAILY_GRID_W as f32 / DAILY_GRID_H as f32;
        let src_aspect = src_w / src_h;
        if src_aspect > target_aspect {
            let cw = src_h * target_aspect;
            ((src_w - cw) * 0.5, 0.0, cw, src_h)
        } else {
            let ch = src_w / target_aspect;
            (0.0, (src_h - ch) * 0.5, src_w, ch)
        }
    };

    let base = rasterize_region_rgba(
        &tree,
        crop_x,
        crop_y,
        crop_w,
        crop_h,
        DAILY_GRID_W,
        DAILY_GRID_H,
    )?;

    let w = DAILY_GRID_W as usize;
    let h = DAILY_GRID_H as usize;
    let level = scene.water_level();
    let is_haze = scene == DailyScene::Haze;
    let mut rng = Mulberry32::new(scene.seed());
    let mut grid = vec![[0u8; 4]; w * h];

    for gy in 0..h {
        let v = gy as f32 / (h.saturating_sub(1).max(1)) as f32;
        let on_water = v >= level;
        let sway = if on_water && !is_haze {
            ((gy as f32 * 0.62).sin() * 1.35).round() as isize
        } else {
            0
        };

        let top_feather = if is_haze {
            1.0
        } else {
            0.55 + 0.45 * smoothstep(0.0, 0.14, v)
        };
        let bottom_fade = 1.0 - smoothstep(0.50, 1.0, v);
        let row_fade = top_feather * bottom_fade;

        let mut gx = 0;
        while gx < w {
            let base_run = if on_water { 4 } else { 3 };
            let run_len = base_run + ((rng.next_f32() * 3.0) as usize);
            let swing = if is_haze { 0.06 } else { 0.14 };
            let shade = 1.0 + (rng.next_f32() - 0.5) * swing;
            let end = (gx + run_len).min(w);
            let mid_x = ((gx + end) / 2) as isize;
            let stroke_sample_x = (mid_x + sway).clamp(0, (w - 1) as isize) as usize;
            let stroke_rgb = base[gy * w + stroke_sample_x];

            for x in gx..end {
                let local = base[gy * w + x];
                let local_lum =
                    u32::from(local[0]) * 3 + u32::from(local[1]) * 6 + u32::from(local[2]);
                let stroke_lum = u32::from(stroke_rgb[0]) * 3
                    + u32::from(stroke_rgb[1]) * 6
                    + u32::from(stroke_rgb[2]);

                // Preserve sharp dark ink strokes (boats, masts, towers) over broad brush runs.
                let mixed = if local_lum + 380 < stroke_lum {
                    [local[0], local[1], local[2]]
                } else {
                    [
                        ((u16::from(local[0]) * 3 + u16::from(stroke_rgb[0]) * 2 + 2) / 5) as u8,
                        ((u16::from(local[1]) * 3 + u16::from(stroke_rgb[1]) * 2 + 2) / 5) as u8,
                        ((u16::from(local[2]) * 3 + u16::from(stroke_rgb[2]) * 2 + 2) / 5) as u8,
                    ]
                };

                let shaded = apply_shade(mixed, shade);
                let themed = adapt_rgb_for_mode(shaded, dark, true);

                let u = x as f32 / (w.saturating_sub(1).max(1)) as f32;
                let side_fade = if is_haze {
                    1.0
                } else {
                    (0.35 + 0.65 * smoothstep(0.0, 0.12, u))
                        * (0.35 + 0.65 * (1.0 - smoothstep(0.88, 1.0, u)))
                };
                let alpha = (f32::from(local[3]) * row_fade * side_fade)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                grid[gy * w + x] = [themed[0], themed[1], themed[2], alpha];
            }

            gx = end;
        }
    }

    upscale_nearest_to_render_image(&grid, DAILY_GRID_W, DAILY_GRID_H, PIXEL_BLOCK)
}

fn render_horizon_scene(scene: HorizonScene, dark: bool) -> Option<Arc<RenderImage>> {
    let tree = parse_embedded_svg(scene.svg_bytes())?;
    let src_w = tree.size().width();

    // `y = 96..352` (`640x256`, exact 2.5:1 ratio matching `160x64`) captures the moon, stars,
    // skyline silhouettes, warm glowing lamps, red beacons, and water reflections across all 13 SVGs.
    let hi = rasterize_region_rgba(
        &tree,
        0.0,
        96.0,
        src_w,
        256.0,
        HORIZON_GRID_W * 2,
        HORIZON_GRID_H * 2,
    )?;

    let mut grid = downsample_2x_preserving_accents(&hi, HORIZON_GRID_W, HORIZON_GRID_H, None);
    let mut rng = Mulberry32::new(scene.seed());
    let w = HORIZON_GRID_W as usize;
    let h = HORIZON_GRID_H as usize;
    let sky_tint = if dark {
        [0x1A, 0x20, 0x2C]
    } else {
        [0xCB, 0xD4, 0xE4]
    };

    for gy in 0..h {
        let v = gy as f32 / (h.saturating_sub(1).max(1)) as f32;
        let top_feather = 0.25 + 0.75 * smoothstep(0.0, 0.20, v);
        let bottom_fade = 1.0 - smoothstep(0.60, 1.0, v);
        let row_fade = top_feather * bottom_fade;

        let mut gx = 0;
        while gx < w {
            let run_len = 2 + ((rng.next_f32() * 3.0) as usize);
            let shade = 0.95 + rng.next_f32() * 0.10;
            let end = (gx + run_len).min(w);

            for cell in &mut grid[gy * w + gx..gy * w + end] {
                if cell[3] == 0 {
                    // Subtle atmospheric wash in open sky so stars and silhouettes sit in soft dusk air.
                    let sky_alpha = (72.0 * row_fade).round().clamp(0.0, 255.0) as u8;
                    *cell = [sky_tint[0], sky_tint[1], sky_tint[2], sky_alpha];
                } else {
                    let shaded = apply_shade([cell[0], cell[1], cell[2]], shade);
                    let themed = adapt_rgb_for_mode(shaded, dark, false);
                    let alpha = (f32::from(cell[3]) * row_fade).round().clamp(0.0, 255.0) as u8;
                    *cell = [themed[0], themed[1], themed[2], alpha];
                }
            }
            gx = end;
        }
    }

    upscale_nearest_to_render_image(&grid, HORIZON_GRID_W, HORIZON_GRID_H, PIXEL_BLOCK)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui_kit::RenderImage;

    use super::{
        DAILY_GRID_H, DAILY_GRID_W, DailyScene, HORIZON_GRID_H, HORIZON_GRID_W, HorizonScene,
        PIXEL_BLOCK, RAIL_BACKDROP_HEIGHT_PX, RAIL_GRID_H, RAIL_GRID_W, RailScene, daily_art_image,
        horizon_art_image, project_hash, rail_art_image,
    };

    fn assert_valid_faded_pixel_art(
        image: &Arc<RenderImage>,
        expected_w: u32,
        expected_h: u32,
        label: &str,
    ) {
        assert_eq!(image.frame_count(), 1, "{label}: expected 1 frame");
        let size = image.size(0);
        assert_eq!(
            i32::from(size.width),
            expected_w as i32,
            "{label}: width mismatch"
        );
        assert_eq!(
            i32::from(size.height),
            expected_h as i32,
            "{label}: height mismatch"
        );

        let bytes = image.as_bytes(0).expect("frame 0 pixel bytes must exist");
        let stride = (expected_w as usize) * 4;
        assert_eq!(bytes.len(), stride * (expected_h as usize));

        let non_transparent = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 0 && (px[0] > 0 || px[1] > 0 || px[2] > 0))
            .count();
        assert!(
            non_transparent > (expected_w as usize) * (expected_h as usize) / 4,
            "{label}: expected rich painted pixel coverage, got {non_transparent} pixels"
        );

        // Upper/middle band must have visible alpha while the bottom-most row fades smoothly to 0.
        let mid_y = (expected_h as usize) / 3;
        let mid_row = &bytes[mid_y * stride..(mid_y + 1) * stride];
        let mid_alpha_sum: u64 = mid_row
            .as_chunks::<4>()
            .0
            .iter()
            .map(|px| u64::from(px[3]))
            .sum();
        assert!(
            mid_alpha_sum > 0,
            "{label}: upper-middle scanline should be visible"
        );

        let near_bottom_y = (expected_h as usize) - (PIXEL_BLOCK as usize) * 3;
        let near_bottom_row = &bytes[near_bottom_y * stride..(near_bottom_y + 1) * stride];
        let near_bottom_alpha_sum: u64 = near_bottom_row
            .as_chunks::<4>()
            .0
            .iter()
            .map(|px| u64::from(px[3]))
            .sum();
        assert!(
            near_bottom_alpha_sum < mid_alpha_sum,
            "{label}: near-bottom row alpha ({near_bottom_alpha_sum}) must fade below upper-middle ({mid_alpha_sum})"
        );

        let last_y = (expected_h as usize) - 1;
        let bottom_row = &bytes[last_y * stride..(last_y + 1) * stride];
        assert!(
            bottom_row.as_chunks::<4>().0.iter().all(|px| px[3] == 0),
            "{label}: bottom edge row must fade completely to alpha 0 for seamless background blending"
        );

        // Verify nearest-neighbor `PIXEL_BLOCK x PIXEL_BLOCK` (`4x4`) crisp pixel block uniformity.
        let block = PIXEL_BLOCK as usize;
        let sample_bx = (expected_w as usize / block) / 2;
        let sample_by = (expected_h as usize / block) / 3;
        let origin_idx = (sample_by * block) * stride + (sample_bx * block) * 4;
        let origin_px = &bytes[origin_idx..origin_idx + 4];
        for dy in 0..block {
            for dx in 0..block {
                let idx = (sample_by * block + dy) * stride + (sample_bx * block + dx) * 4;
                assert_eq!(
                    &bytes[idx..idx + 4],
                    origin_px,
                    "{label}: nearest-neighbor 4x4 block must have uniform BGRA pixels"
                );
            }
        }
    }

    #[test]
    fn all_five_rail_scenes_parse_rasterize_fade_and_cache() {
        assert_eq!(RAIL_BACKDROP_HEIGHT_PX, 124.0);
        let expected_w = RAIL_GRID_W * PIXEL_BLOCK;
        let expected_h = RAIL_GRID_H * PIXEL_BLOCK;
        assert_eq!(expected_h, 124);

        for scene in RailScene::ALL {
            for dark in [true, false] {
                let label = format!("rail:{}:dark={dark}", scene.slug());
                let img_first =
                    rail_art_image(scene, dark).unwrap_or_else(|| panic!("{label} failed"));
                assert_valid_faded_pixel_art(&img_first, expected_w, expected_h, &label);

                let img_cached =
                    rail_art_image(scene, dark).expect("cached rail image must return Some");
                assert!(
                    Arc::ptr_eq(&img_first, &img_cached),
                    "{label}: repeated calls must return the cached Arc<RenderImage>"
                );
            }

            let dark_img = rail_art_image(scene, true).expect("dark rail image");
            let light_img = rail_art_image(scene, false).expect("light rail image");
            assert_ne!(
                dark_img.as_bytes(0),
                light_img.as_bytes(0),
                "rail:{} dark and light palettes should differ",
                scene.slug()
            );
        }
    }

    #[test]
    fn all_five_daily_scenes_parse_rasterize_fade_and_cache() {
        let expected_w = DAILY_GRID_W * PIXEL_BLOCK;
        let expected_h = DAILY_GRID_H * PIXEL_BLOCK;

        for scene in DailyScene::ALL {
            for dark in [true, false] {
                let label = format!("daily:{}:dark={dark}", scene.slug());
                let img_first =
                    daily_art_image(scene, dark).unwrap_or_else(|| panic!("{label} failed"));
                assert_valid_faded_pixel_art(&img_first, expected_w, expected_h, &label);

                let img_cached =
                    daily_art_image(scene, dark).expect("cached daily image must return Some");
                assert!(
                    Arc::ptr_eq(&img_first, &img_cached),
                    "{label}: repeated calls must return the cached Arc<RenderImage>"
                );
            }
        }

        let today = DailyScene::today();
        assert!(DailyScene::ROTATION.contains(&today));
        assert!(RailScene::ALL.contains(&RailScene::daily()));
    }

    #[test]
    fn all_thirteen_horizon_scenes_parse_rasterize_fade_and_cache() {
        let expected_w = HORIZON_GRID_W * PIXEL_BLOCK;
        let expected_h = HORIZON_GRID_H * PIXEL_BLOCK;

        for scene in HorizonScene::ALL {
            for dark in [true, false] {
                let label = format!("horizon:{}:dark={dark}", scene.slug());
                let img_first =
                    horizon_art_image(scene, dark).unwrap_or_else(|| panic!("{label} failed"));
                assert_valid_faded_pixel_art(&img_first, expected_w, expected_h, &label);

                let img_cached =
                    horizon_art_image(scene, dark).expect("cached horizon image must return Some");
                assert!(
                    Arc::ptr_eq(&img_first, &img_cached),
                    "{label}: repeated calls must return the cached Arc<RenderImage>"
                );
            }
        }
    }

    #[test]
    fn deterministic_scene_hashing_matches_original_beep_algorithm() {
        assert_eq!(project_hash(""), 7);
        assert_eq!(
            RailScene::for_key("acme/widget"),
            RailScene::for_key("acme/widget")
        );
        assert_eq!(
            HorizonScene::for_project("acme/widget"),
            HorizonScene::for_project("acme/widget")
        );

        let sample_names = [
            "acme/api",
            "acme/web",
            "acme/mobile",
            "core/mesh",
            "core/node",
            "core/proto",
            "infra/deploy",
            "labs/canvas",
        ];
        let mut distinct_horizons = std::collections::HashSet::new();
        let mut distinct_rails = std::collections::HashSet::new();
        for name in sample_names {
            distinct_horizons.insert(HorizonScene::for_project(name));
            distinct_rails.insert(RailScene::for_key(name));
        }
        assert!(distinct_horizons.len() >= 4);
        assert!(distinct_rails.len() >= 3);
    }
}
