//! Native Monet brush-stroke and pixel-art scene renderer ported from `painted-art.tsx`.
//!
//! Renders Beep's five Monet vector scenes (`sunrise`, `haze`, `haystacks`, `lilies`,
//! `parliament`) using the exact `layStrokes()` + `draw()` round-cap brush algorithm at
//! native grid resolution (`320x128` daily, `246x140` haze), and rasterizes the 13 `HorizonScene`
//! (`320x180`) and 5 `RailScene` (`240x426`) pixel-art SVGs on background worker threads
//! into cached straight-alpha `BGRA8` [`RenderImage`] textures with calm 4-FPS ambient life
//! on mounted `Daily` and `Horizon` scenes and zero 120Hz animation spin.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, Bounds, Corners, Element, ElementId,
    GlobalElementId, Hsla, InspectorElementId, IntoElement as _, LayoutId, ObjectFit,
    ParentElement as _, Pixels, RenderImage, SharedString, Style, Styled as _, Window, div,
    linear_color_stop, linear_gradient, point, px, relative, rgb, size,
};

use crate::theme::BeepPalette;

/// Height of the top-left sidebar Monet dawn haze backdrop (`140px`, `280px` physical at 2x).
pub const RAIL_BACKDROP_HEIGHT_PX: f32 = 140.0;

/// Height of the bottom-anchored portrait `RailScene` pixel-art backdrop in the `268px` Project Rail
/// (`476px`, matching the `240:426` portrait aspect ratio at `268px` width, clamped to rail height).
pub const PROJECT_RAIL_ART_HEIGHT_PX: f32 = 476.0;

/// Duration of the one-shot pixel-by-pixel dissolve-in for `ProjectArt` (`RailScene`), in milliseconds.
const RAIL_LAND_MS: u64 = 1_200;

/// Duration of the one-shot pixel-by-pixel dissolve-in for `HorizonArt` (`HorizonScene`), in milliseconds.
const HORIZON_LAND_MS: u64 = 1_400;

/// Duration of the one-shot brush-stroke reveal for `DailyScene::Sunrise`, in milliseconds.
const DAILY_SUNRISE_PLAY_MS: u64 = 1_600;

/// Duration of the one-shot brush-stroke reveal for other animated `DailyScene`s, in milliseconds.
const DAILY_DEFAULT_PLAY_MS: u64 = 1_400;

/// Number of discrete one-shot reveal steps (`0..12`) before transitioning to the resting image.
const REVEAL_STEPS: usize = 12;

/// Number of cyclic periodic frames in the ambient loop cache (`24` steps over `6.0s` = `250ms`/step).
pub const AMBIENT_LOOP_FRAMES: usize = 24;

/// Total duration of one 24-frame ambient cycle (`6000ms` -> `250ms` per step, `4.0 FPS`).
pub const AMBIENT_LOOP_DURATION_MS: u64 = 6_000;

/// Maximum ambient frame rate (`4.0 FPS`).
pub const AMBIENT_MAX_FPS: f32 = 4.0;

/// Virtual stroke-grid divisor for daily Monet brush-stroke scenes (`const PIXEL = 4` in `painted-art.tsx`).
const PIXEL_BLOCK: u32 = 4;

/// Virtual stroke-grid divisor mapping `492x280` `HazeArt` strokes onto a crisp `246x140` native buffer.
const HAZE_PIXEL_BLOCK: u32 = 2;

/// Native pixel-art dimensions of `rail-*.svg` (`RAIL_W = 240, RAIL_H = 426` in `painted-art.tsx`).
const RAIL_NATIVE_W: u32 = 240;
const RAIL_NATIVE_H: u32 = 426;

/// Native `1x` pixel-art grid dimensions of horizon `*.svg` (`640x360` 2x blocks -> `320x180` native grid).
const HORIZON_NATIVE_W: u32 = 320;
const HORIZON_NATIVE_H: u32 = 180;

/// Virtual stroke-layout dimensions for `HazeArt` (`492x280` -> `246x140` native `RenderImage`).
const HAZE_CANVAS_W: u32 = 492;
const HAZE_CANVAS_H: u32 = 280;
#[cfg(test)]
const HAZE_GRID_W: u32 = HAZE_CANVAS_W / HAZE_PIXEL_BLOCK;
#[cfg(test)]
const HAZE_GRID_H: u32 = HAZE_CANVAS_H / HAZE_PIXEL_BLOCK;

/// Virtual stroke-layout dimensions for daily Monet paintings (`1280x512` -> `320x128` native `RenderImage`).
const DAILY_CANVAS_W: u32 = 1280;
const DAILY_CANVAS_H: u32 = 512;
#[cfg(test)]
const DAILY_GRID_W: u32 = DAILY_CANVAS_W / PIXEL_BLOCK;
#[cfg(test)]
const DAILY_GRID_H: u32 = DAILY_CANVAS_H / PIXEL_BLOCK;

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

/// Portrait `240x426` pixel-art scenes after Monet and Friedrich (`ProjectArt` in `painted-art.tsx`).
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

    /// Whether this scene animates on screen (one-shot pixel dissolve-in on first view, then still).
    pub const fn is_animated(self) -> bool {
        true
    }

    /// Whether this scene runs a continuous ambient loop after its initial reveal (`false` for rail art).
    pub const fn has_ambient_loop(self) -> bool {
        false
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
    /// All daily and haze Monet painted scenes.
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

    /// Whether this scene animates (`false` for `HazeArt`, which stays completely still).
    pub const fn is_animated(self) -> bool {
        !matches!(self, Self::Haze)
    }

    /// Whether this scene runs a live cyclic ambient shimmer after its initial stroke reveal.
    pub const fn has_ambient_loop(self) -> bool {
        !matches!(self, Self::Haze)
    }

    const fn play_ms(self) -> u64 {
        match self {
            Self::Sunrise => DAILY_SUNRISE_PLAY_MS,
            Self::Haystacks | Self::Lilies | Self::Parliament => DAILY_DEFAULT_PLAY_MS,
            Self::Haze => 0,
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

    /// Scene brush scale matching `BRUSH` in `painted-art.tsx`.
    const fn brush(self) -> f64 {
        match self {
            Self::Sunrise => 1.0,
            Self::Haze => 0.55,
            Self::Haystacks => 0.65,
            Self::Lilies => 0.70,
            Self::Parliament => 0.65,
        }
    }

    /// Normalized `data-level` horizon line where water or open ground begins (`0.0..=1.0`).
    const fn water_level(self) -> f64 {
        match self {
            Self::Sunrise => 0.58,
            Self::Haystacks => 0.40,
            Self::Lilies => 0.43,
            Self::Parliament => 0.57,
            Self::Haze => 1.00,
        }
    }

    /// Normalized `data-rise` climb distance (`0.3` on `sunrise.svg`, `0.0` elsewhere).
    const fn climb(self) -> f64 {
        match self {
            Self::Sunrise => 0.30,
            Self::Haystacks | Self::Lilies | Self::Parliament | Self::Haze => 0.0,
        }
    }

    /// Whether the SVG has `preserveAspectRatio="none"` (`true` for `haze.svg`).
    const fn stretch_aspect(self) -> bool {
        matches!(self, Self::Haze)
    }

    const fn canvas_dimensions(self) -> (u32, u32) {
        match self {
            Self::Haze => (HAZE_CANVAS_W, HAZE_CANVAS_H),
            Self::Sunrise | Self::Haystacks | Self::Lilies | Self::Parliament => {
                (DAILY_CANVAS_W, DAILY_CANVAS_H)
            }
        }
    }

    const fn stroke_block(self) -> u32 {
        match self {
            Self::Haze => HAZE_PIXEL_BLOCK,
            Self::Sunrise | Self::Haystacks | Self::Lilies | Self::Parliament => PIXEL_BLOCK,
        }
    }
}

/// Pixel-art `640x360` horizon scenes assigned deterministically per project name.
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

    /// Whether this horizon scene animates (one-shot pixel dissolve-in followed by live ambient loop).
    pub const fn is_animated(self) -> bool {
        true
    }

    /// Whether this horizon scene runs a live cyclic ambient loop while visible.
    pub const fn has_ambient_loop(self) -> bool {
        true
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
}

/// Discriminated painted-art backdrop kind driven by [`PaintedArtElement`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaintedArtKind {
    Haze,
    Rail(RailScene),
    Horizon(HorizonScene),
    Daily(DailyScene),
}

impl PaintedArtKind {
    /// Returns whether this scene performs any animation (`false` for `HazeArt`).
    pub const fn is_animated(self) -> bool {
        match self {
            Self::Haze => false,
            Self::Rail(scene) => scene.is_animated(),
            Self::Horizon(scene) => scene.is_animated(),
            Self::Daily(scene) => scene.is_animated(),
        }
    }

    /// Returns whether this scene runs a continuous cyclic ambient loop after reveal.
    pub const fn has_ambient_loop(self) -> bool {
        match self {
            Self::Haze | Self::Rail(_) => false,
            Self::Horizon(scene) => scene.has_ambient_loop(),
            Self::Daily(scene) => scene.has_ambient_loop(),
        }
    }

    const fn reveal_duration_ms(self) -> u64 {
        match self {
            Self::Haze => 0,
            Self::Rail(_) => RAIL_LAND_MS,
            Self::Horizon(_) => HORIZON_LAND_MS,
            Self::Daily(scene) => scene.play_ms(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ArtCacheKey {
    Rail(RailScene, bool),
    Daily(DailyScene, bool),
    Horizon(HorizonScene, bool),
    Reveal(PaintedArtKind, bool, u8),
    DailyAmbient(DailyScene, bool, u8),
    HorizonAmbient(HorizonScene, bool, u8),
}

enum CacheLookup {
    Hit(Arc<RenderImage>),
    InFlight,
    Failed,
}

type RgbaGrid = Vec<[u8; 4]>;
type RgbCanvas = Vec<[f32; 3]>;
type LoopFrameArray = [Option<Arc<RenderImage>>; AMBIENT_LOOP_FRAMES];
type RailGridMap = HashMap<(RailScene, bool), Arc<RgbaGrid>>;
type HorizonGridMap = HashMap<(HorizonScene, bool), Arc<RgbaGrid>>;
type MonetCanvasMap = HashMap<DailyScene, Arc<RgbCanvas>>;
type HorizonLoopMap = HashMap<(HorizonScene, bool), Box<LoopFrameArray>>;
type DailyLoopMap = HashMap<(DailyScene, bool), Box<LoopFrameArray>>;

static ART_CACHE: LazyLock<RwLock<HashMap<ArtCacheKey, Arc<RenderImage>>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));
static IN_FLIGHT: LazyLock<Mutex<HashSet<ArtCacheKey>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));
static FAILED_ART_KEYS: LazyLock<Mutex<HashSet<ArtCacheKey>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));
static SCENE_BUILD_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

static RAIL_GRID_CACHE: OnceLock<RwLock<RailGridMap>> = OnceLock::new();
static HORIZON_THEMED_GRID_CACHE: OnceLock<RwLock<HorizonGridMap>> = OnceLock::new();
static STUDIED_HORIZON_CACHE: OnceLock<RwLock<HashMap<HorizonScene, Arc<StudiedHorizon>>>> =
    OnceLock::new();
static MONET_PLAN_CACHE: OnceLock<RwLock<HashMap<DailyScene, Arc<MonetScenePlan>>>> =
    OnceLock::new();
static MONET_BASE_CANVAS_CACHE: OnceLock<RwLock<MonetCanvasMap>> = OnceLock::new();

static HORIZON_LOOP_CACHE: OnceLock<Mutex<HorizonLoopMap>> = OnceLock::new();
static DAILY_LOOP_CACHE: OnceLock<Mutex<DailyLoopMap>> = OnceLock::new();

static RAIL_BEGAN: OnceLock<Mutex<HashMap<RailScene, Instant>>> = OnceLock::new();
static HORIZON_BEGAN: OnceLock<Mutex<HashMap<HorizonScene, Instant>>> = OnceLock::new();
static DAILY_BEGAN: OnceLock<Mutex<HashMap<DailyScene, Instant>>> = OnceLock::new();

static STALE_REVEAL_IMAGES: OnceLock<Mutex<Vec<Arc<RenderImage>>>> = OnceLock::new();

#[cfg(test)]
static ART_SVG_PARSE_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn art_cache() -> &'static RwLock<HashMap<ArtCacheKey, Arc<RenderImage>>> {
    &ART_CACHE
}

fn rail_grid_cache() -> &'static RwLock<RailGridMap> {
    RAIL_GRID_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn horizon_themed_grid_cache() -> &'static RwLock<HorizonGridMap> {
    HORIZON_THEMED_GRID_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn studied_horizon_cache() -> &'static RwLock<HashMap<HorizonScene, Arc<StudiedHorizon>>> {
    STUDIED_HORIZON_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn monet_plan_cache() -> &'static RwLock<HashMap<DailyScene, Arc<MonetScenePlan>>> {
    MONET_PLAN_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn monet_base_canvas_cache() -> &'static RwLock<MonetCanvasMap> {
    MONET_BASE_CANVAS_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn horizon_loop_cache() -> &'static Mutex<HorizonLoopMap> {
    HORIZON_LOOP_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn daily_loop_cache() -> &'static Mutex<DailyLoopMap> {
    DAILY_LOOP_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn rail_began_map() -> &'static Mutex<HashMap<RailScene, Instant>> {
    RAIL_BEGAN.get_or_init(|| Mutex::new(HashMap::new()))
}

fn horizon_began_map() -> &'static Mutex<HashMap<HorizonScene, Instant>> {
    HORIZON_BEGAN.get_or_init(|| Mutex::new(HashMap::new()))
}

fn daily_began_map() -> &'static Mutex<HashMap<DailyScene, Instant>> {
    DAILY_BEGAN.get_or_init(|| Mutex::new(HashMap::new()))
}

fn stale_reveal_images() -> &'static Mutex<Vec<Arc<RenderImage>>> {
    STALE_REVEAL_IMAGES.get_or_init(|| Mutex::new(Vec::new()))
}

fn scene_began_at(kind: PaintedArtKind, now: Instant) -> Instant {
    match kind {
        PaintedArtKind::Haze => now,
        PaintedArtKind::Rail(scene) => {
            let mut guard = rail_began_map()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *guard.entry(scene).or_insert(now)
        }
        PaintedArtKind::Horizon(scene) => {
            let mut guard = horizon_began_map()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *guard.entry(scene).or_insert(now)
        }
        PaintedArtKind::Daily(scene) => {
            let mut guard = daily_began_map()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *guard.entry(scene).or_insert(now)
        }
    }
}

fn still_art_enabled(cx: &App) -> bool {
    std::env::var_os("BEEP_STILL_ART").is_some() || cx.reduce_motion()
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

/// Returns the cached native pixel-art [`RenderImage`] (`240x426`) for a [`RailScene`].
pub fn rail_art_image(scene: RailScene, dark: bool) -> Option<Arc<RenderImage>> {
    cached_or_render(ArtCacheKey::Rail(scene, dark), || {
        render_rail_scene(scene, dark)
    })
}

/// Returns the cached Monet brush-stroke [`RenderImage`] (`320x128` daily, `246x140` haze) for a [`DailyScene`].
pub fn daily_art_image(scene: DailyScene, dark: bool) -> Option<Arc<RenderImage>> {
    cached_or_render(ArtCacheKey::Daily(scene, dark), || {
        render_daily_scene(scene, dark)
    })
}

/// Returns the cached native pixel-art [`RenderImage`] (`320x180`) for a project [`HorizonScene`].
pub fn horizon_art_image(scene: HorizonScene, dark: bool) -> Option<Arc<RenderImage>> {
    cached_or_render(ArtCacheKey::Horizon(scene, dark), || {
        render_horizon_scene(scene, dark)
    })
}

/// Returns a cached frame `frame_idx` (`0..24`) of a [`HorizonScene`]'s seamless cyclic ambient loop,
/// rendering and caching that single frame on demand on first access.
pub fn horizon_ambient_frame(
    scene: HorizonScene,
    dark: bool,
    frame_idx: usize,
) -> Option<Arc<RenderImage>> {
    let slot = frame_idx % AMBIENT_LOOP_FRAMES;
    {
        let guard = horizon_loop_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(frames) = guard.get(&(scene, dark))
            && let Some(existing) = &frames[slot]
        {
            return Some(Arc::clone(existing));
        }
    }

    let rendered = render_horizon_ambient_frame(scene, dark, slot)?;

    let mut guard = horizon_loop_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let frames = guard
        .entry((scene, dark))
        .or_insert_with(|| Box::new(std::array::from_fn(|_| None)));
    let entry = frames[slot].get_or_insert_with(|| Arc::clone(&rendered));
    Some(Arc::clone(entry))
}

/// Returns a cached frame `frame_idx` (`0..24`) of a [`DailyScene`]'s seamless cyclic ambient shimmer,
/// rendering and caching that single frame on demand on first access.
pub fn daily_ambient_frame(
    scene: DailyScene,
    dark: bool,
    frame_idx: usize,
) -> Option<Arc<RenderImage>> {
    if !scene.has_ambient_loop() {
        return daily_art_image(scene, dark);
    }

    let slot = frame_idx % AMBIENT_LOOP_FRAMES;
    {
        let guard = daily_loop_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(frames) = guard.get(&(scene, dark))
            && let Some(existing) = &frames[slot]
        {
            return Some(Arc::clone(existing));
        }
    }

    let rendered = render_daily_ambient_frame(scene, dark, slot)?;

    let mut guard = daily_loop_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let frames = guard
        .entry((scene, dark))
        .or_insert_with(|| Box::new(std::array::from_fn(|_| None)));
    let entry = frames[slot].get_or_insert_with(|| Arc::clone(&rendered));
    Some(Arc::clone(entry))
}

/// Renders a Monet [`DailyScene`] at normalized brush-stroke reveal `progress` (`0.0..=1.0`).
pub fn daily_reveal_image(
    scene: DailyScene,
    dark: bool,
    progress: f32,
) -> Option<Arc<RenderImage>> {
    if !scene.is_animated() || progress >= 1.0 {
        return daily_art_image(scene, dark);
    }
    render_daily_scene_progress(scene, dark, progress.clamp(0.0, 1.0))
}

struct RevealFrameSlot {
    kind: PaintedArtKind,
    dark: bool,
    step: usize,
    image: Arc<RenderImage>,
}

#[derive(Default)]
struct PaintedArtElementState {
    reveal: Option<RevealFrameSlot>,
}

impl Drop for PaintedArtElementState {
    fn drop(&mut self) {
        if let Some(slot) = self.reveal.take()
            && let Ok(mut queue) = stale_reveal_images().lock()
        {
            queue.push(slot.image);
        }
    }
}

/// Custom GPUI [`Element`] that drives non-blocking background art baking, a one-shot
/// mount reveal (`1.2s..1.6s`), and an optional 4-FPS stepped ambient loop on `Daily` and
/// `Horizon` scenes with zero 120Hz `request_animation_frame()` spin.
pub struct PaintedArtElement {
    id: ElementId,
    kind: PaintedArtKind,
    dark: bool,
    object_fit: ObjectFit,
    align_x: f32,
    align_y: f32,
    ambient_frame: Option<usize>,
}

impl PaintedArtElement {
    pub fn new(
        id: impl Into<SharedString>,
        kind: PaintedArtKind,
        dark: bool,
        object_fit: ObjectFit,
        align_x: f32,
        align_y: f32,
    ) -> Self {
        Self {
            id: ElementId::Name(id.into()),
            kind,
            dark,
            object_fit,
            align_x,
            align_y,
            ambient_frame: None,
        }
    }

    pub fn with_ambient_frame(mut self, frame_idx: usize) -> Self {
        self.ambient_frame = Some(frame_idx % AMBIENT_LOOP_FRAMES);
        self
    }

    /// Wraps `Daily` and `Horizon` scenes in a 4-FPS (`250ms`/step) 24-frame GPUI [`Animation`]
    /// that runs only while mounted, keeping `HazeArt`, `RailScene`, and `BEEP_STILL_ART` static.
    pub fn into_animated_element(self) -> AnyElement {
        if !self.kind.has_ambient_loop() || std::env::var_os("BEEP_STILL_ART").is_some() {
            return self.into_any_element();
        }

        let anim_id = ElementId::NamedChild(Arc::new(self.id.clone()), "ambient".into());
        let mut anim = Animation::new(Duration::from_millis(AMBIENT_LOOP_DURATION_MS))
            .repeat()
            .with_steps(AMBIENT_LOOP_FRAMES);
        anim.max_fps = Some(AMBIENT_MAX_FPS);
        anim.synced = true;

        self.with_animation(anim_id, anim, |art, delta| {
            let frame_idx =
                ((delta * AMBIENT_LOOP_FRAMES as f32).round() as usize) % AMBIENT_LOOP_FRAMES;
            art.with_ambient_frame(frame_idx)
        })
        .into_any_element()
    }

    const fn resting_cache_key(&self) -> ArtCacheKey {
        match self.kind {
            PaintedArtKind::Haze => ArtCacheKey::Daily(DailyScene::Haze, self.dark),
            PaintedArtKind::Rail(scene) => ArtCacheKey::Rail(scene, self.dark),
            PaintedArtKind::Horizon(scene) => ArtCacheKey::Horizon(scene, self.dark),
            PaintedArtKind::Daily(scene) => ArtCacheKey::Daily(scene, self.dark),
        }
    }

    const fn ambient_cache_key(&self, frame_idx: usize) -> Option<ArtCacheKey> {
        let slot = (frame_idx % AMBIENT_LOOP_FRAMES) as u8;
        match self.kind {
            PaintedArtKind::Haze | PaintedArtKind::Rail(_) => None,
            PaintedArtKind::Horizon(scene) => {
                Some(ArtCacheKey::HorizonAmbient(scene, self.dark, slot))
            }
            PaintedArtKind::Daily(scene) => {
                if scene.has_ambient_loop() {
                    Some(ArtCacheKey::DailyAmbient(scene, self.dark, slot))
                } else {
                    None
                }
            }
        }
    }

    fn prewarm_next_reveal_or_resting(&self, step: usize) {
        if step + 1 < REVEAL_STEPS {
            let next_key = ArtCacheKey::Reveal(self.kind, self.dark, (step + 1) as u8);
            let _ = lookup_or_spawn_art(next_key, false);
        } else {
            let _ = lookup_or_spawn_art(self.resting_cache_key(), false);
            if let Some(first_ambient) = self.ambient_cache_key(0) {
                let _ = lookup_or_spawn_art(first_ambient, false);
            }
        }
    }

    fn compute_image_bounds(&self, bounds: Bounds<Pixels>, image: &RenderImage) -> Bounds<Pixels> {
        match &self.object_fit {
            ObjectFit::Fill => bounds,
            ObjectFit::Cover => {
                let frame_size = image.size(0);
                let img_w = i32::from(frame_size.width) as f32;
                let img_h = i32::from(frame_size.height) as f32;
                let bw = f32::from(bounds.size.width);
                let bh = f32::from(bounds.size.height);
                if !(img_w > 0.0 && img_h > 0.0 && bw > 0.0 && bh > 0.0) {
                    return bounds;
                }
                let scale = (bw / img_w).max(bh / img_h);
                let sw = img_w * scale;
                let sh = img_h * scale;
                let ox = f32::from(bounds.origin.x) - (sw - bw) * self.align_x;
                let oy = f32::from(bounds.origin.y) - (sh - bh) * self.align_y;
                Bounds {
                    origin: point(px(ox), px(oy)),
                    size: size(px(sw), px(sh)),
                }
            }
            other => other.get_bounds(bounds, image.size(0)),
        }
    }
}

impl Element for PaintedArtElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Ok(mut queue) = stale_reveal_images().lock() {
            for stale in queue.drain(..) {
                let _ = window.drop_image(stale);
            }
        }

        if bounds.size.width <= Pixels::ZERO || bounds.size.height <= Pixels::ZERO {
            return;
        }

        let still = !self.kind.is_animated() || still_art_enabled(cx);
        let now = Instant::now();
        let reveal_ms = self.kind.reveal_duration_ms();
        let elapsed = if still || reveal_ms == 0 {
            Duration::from_millis(reveal_ms)
        } else {
            now.saturating_duration_since(scene_began_at(self.kind, now))
        };
        let reveal_dur = Duration::from_millis(reveal_ms);
        let in_reveal = !still && reveal_ms > 0 && elapsed < reveal_dur;
        let resting_key = self.resting_cache_key();

        let (selected_image, request_next_frame) =
            window.with_optional_element_state(id, |prev_state, window| {
                let mut state = prev_state
                    .flatten()
                    .unwrap_or_else(PaintedArtElementState::default);

                if in_reveal {
                    let ratio =
                        (elapsed.as_secs_f32() / reveal_dur.as_secs_f32()).clamp(0.0, 0.999_9);
                    let step = ((ratio * REVEAL_STEPS as f32).floor() as usize)
                        .min(REVEAL_STEPS.saturating_sub(1));

                    if let Some(ref slot) = state.reveal
                        && (slot.kind != self.kind || slot.dark != self.dark)
                        && let Some(old) = state.reveal.take()
                    {
                        let _ = window.drop_image(old.image);
                    }

                    let reuse = state.reveal.as_ref().and_then(|slot| {
                        (slot.kind == self.kind && slot.dark == self.dark && slot.step == step)
                            .then(|| Arc::clone(&slot.image))
                    });

                    if let Some(cached_step) = reuse {
                        self.prewarm_next_reveal_or_resting(step);
                        return ((Some(cached_step), true), Some(state));
                    }

                    let reveal_key = ArtCacheKey::Reveal(self.kind, self.dark, step as u8);
                    match lookup_or_spawn_art(reveal_key, true) {
                        CacheLookup::Hit(built) => {
                            if let Some(old) = state.reveal.take() {
                                let _ = window.drop_image(old.image);
                            }
                            state.reveal = Some(RevealFrameSlot {
                                kind: self.kind,
                                dark: self.dark,
                                step,
                                image: Arc::clone(&built),
                            });
                            self.prewarm_next_reveal_or_resting(step);
                            ((Some(built), true), Some(state))
                        }
                        CacheLookup::InFlight => {
                            let fallback =
                                state.reveal.as_ref().map(|slot| Arc::clone(&slot.image));
                            ((fallback, true), Some(state))
                        }
                        CacheLookup::Failed => match lookup_or_spawn_art(resting_key, false) {
                            CacheLookup::Hit(img) => ((Some(img), true), Some(state)),
                            CacheLookup::InFlight => ((None, true), Some(state)),
                            CacheLookup::Failed => ((None, false), Some(state)),
                        },
                    }
                } else {
                    evict_unused_reveal_frames(self.kind, self.dark);

                    if !still
                        && let Some(frame_idx) = self.ambient_frame
                        && let Some(amb_key) = self.ambient_cache_key(frame_idx)
                        && let CacheLookup::Hit(amb_img) = lookup_or_spawn_art(amb_key, false)
                    {
                        if let Some(old) = state.reveal.take() {
                            let _ = window.drop_image(old.image);
                        }
                        if let Some(next_key) =
                            self.ambient_cache_key((frame_idx + 1) % AMBIENT_LOOP_FRAMES)
                        {
                            let _ = lookup_or_spawn_art(next_key, false);
                        }
                        return ((Some(amb_img), false), Some(state));
                    }

                    match lookup_or_spawn_art(resting_key, false) {
                        CacheLookup::Hit(resting_img) => {
                            if let Some(old) = state.reveal.take() {
                                let _ = window.drop_image(old.image);
                            }
                            if !still
                                && let Some(frame_idx) = self.ambient_frame
                                && let Some(next_key) =
                                    self.ambient_cache_key((frame_idx + 1) % AMBIENT_LOOP_FRAMES)
                            {
                                let _ = lookup_or_spawn_art(next_key, false);
                            }
                            ((Some(resting_img), false), Some(state))
                        }
                        CacheLookup::InFlight => {
                            if let Some(ref slot) = state.reveal
                                && (slot.kind != self.kind || slot.dark != self.dark)
                                && let Some(old) = state.reveal.take()
                            {
                                let _ = window.drop_image(old.image);
                            }
                            let fallback =
                                state.reveal.as_ref().map(|slot| Arc::clone(&slot.image));
                            ((fallback, true), Some(state))
                        }
                        CacheLookup::Failed => {
                            if let Some(old) = state.reveal.take() {
                                let _ = window.drop_image(old.image);
                            }
                            ((None, false), Some(state))
                        }
                    }
                }
            });

        if let Some(image) = selected_image {
            let image_bounds = self.compute_image_bounds(bounds, &image);
            let _ = window.paint_image(bounds, image_bounds, Corners::default(), image, 0, false);
        }

        if request_next_frame {
            window.request_animation_frame();
        }
    }
}

/// Renders the Monet impressionist dawn `HazeArt` mosaic behind the top-left sidebar traffic lights
/// and `"Beep"` brand row (`140px` tall, fading cleanly to 0 alpha over the bottom 45%, always still).
pub fn render_haze_backdrop(dark: bool) -> AnyElement {
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(RAIL_BACKDROP_HEIGHT_PX))
        .overflow_hidden()
        .child(
            div()
                .size_full()
                .opacity(if dark { 0.50 } else { 0.34 })
                .child(PaintedArtElement::new(
                    "painted-art-sidebar-haze",
                    PaintedArtKind::Haze,
                    dark,
                    ObjectFit::Fill,
                    0.5,
                    0.0,
                )),
        )
        .into_any_element()
}

/// Renders the top-left sidebar Monet `HazeArt` backdrop (`haze.svg` painted with 4px brush blocks,
/// matching `.cc-side > .painted-art` in original Beep).
pub fn render_rail_backdrop(_scene: RailScene, dark: bool) -> AnyElement {
    render_haze_backdrop(dark)
}

/// Renders a project's portrait pixel-art [`RailScene`] (`240x426` at 2x `480x852`, matching
/// `ProjectArt` and `.cc-rail > .painted-art` in original Beep) anchored to the bottom of the
/// Project Rail with a soft top-to-bottom fade into `#131416` (dark) / `#f4f4f6` (light).
///
/// Dissolves in pixel-by-pixel once per launch over `1.8s` and then rests completely still.
pub fn render_project_rail_art(project_name: &str, dark: bool) -> AnyElement {
    let scene = RailScene::for_key(project_name);
    let sidebar_bg = if dark {
        Hsla::from(rgb(0x131416))
    } else {
        Hsla::from(rgb(0xF4F4F6))
    };

    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(px(PROJECT_RAIL_ART_HEIGHT_PX))
        .max_h_full()
        .overflow_hidden()
        .child(
            div()
                .size_full()
                .opacity(if dark { 0.24 } else { 0.22 })
                .child(PaintedArtElement::new(
                    SharedString::from(format!("painted-art-project-rail-{}", scene.slug())),
                    PaintedArtKind::Rail(scene),
                    dark,
                    ObjectFit::Cover,
                    0.5,
                    1.0,
                )),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(220.0))
                .bg(linear_gradient(
                    180.0,
                    linear_color_stop(sidebar_bg, 0.0),
                    linear_color_stop(sidebar_bg.opacity(0.0), 1.0),
                )),
        )
        .into_any_element()
}

/// Renders a crisp 2x native pixel-art horizon backdrop behind the single-project page header.
pub fn render_horizon_banner(project_name: &str, dark: bool) -> AnyElement {
    let scene = HorizonScene::for_project(project_name);
    div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .child(
            div()
                .size_full()
                .opacity(if dark { 0.46 } else { 0.26 })
                .child(
                    PaintedArtElement::new(
                        SharedString::from(format!("painted-art-horizon-banner-{}", scene.slug())),
                        PaintedArtKind::Horizon(scene),
                        dark,
                        ObjectFit::Cover,
                        0.62,
                        1.0,
                    )
                    .into_animated_element(),
                ),
        )
        .into_any_element()
}

/// Renders the project's pixel-art [`HorizonScene`] over the whole board, dimmer the more
/// `active_cards` it is behind (`.horizon-art` in `native.css`).
pub fn render_project_horizon_backdrop(
    project_name: &str,
    active_cards: usize,
    palette: &BeepPalette,
) -> AnyElement {
    let scene = HorizonScene::for_project(project_name);
    let dark = palette.dark;
    let opacity = match (active_cards, dark) {
        (0, true) => 0.94,
        (1..4, true) => 0.72,
        (_, true) => 0.24,
        (0, false) => 0.36,
        (1..4, false) => 0.22,
        (_, false) => 0.10,
    };
    // How much of the page covers the scene at each height: all of it at the top, where the
    // cards are, nothing at the horizon, and some at the floor.
    let cover = [
        (0.0, 1.0),
        (0.20, 0.77),
        (0.28, 0.50),
        (0.44, 0.06),
        (0.60, 0.0),
        (1.0, 0.58),
    ];
    let surface = palette.bg_base;

    div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .child(
            div().size_full().opacity(opacity).child(
                PaintedArtElement::new(
                    SharedString::from(format!("painted-art-project-horizon-{}", scene.slug())),
                    PaintedArtKind::Horizon(scene),
                    dark,
                    ObjectFit::Cover,
                    0.62,
                    1.0,
                )
                .into_animated_element(),
            ),
        )
        .children(cover.windows(2).map(|stops| {
            let ((top, from), (bottom, to)) = (stops[0], stops[1]);
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(gpui_kit::relative(top))
                .h(gpui_kit::relative(bottom - top))
                .bg(linear_gradient(
                    180.0,
                    linear_color_stop(surface.opacity(from), 0.0),
                    linear_color_stop(surface.opacity(to), 1.0),
                ))
        }))
        .into_any_element()
}

/// Renders today's Monet brush-stroke backdrop behind empty states in Home and Projects.
pub fn render_daily_backdrop(dark: bool) -> AnyElement {
    let scene = DailyScene::today();
    let surface = if dark {
        Hsla::from(rgb(0x0F1011))
    } else {
        Hsla::from(rgb(0xFAFAFA))
    };

    div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .child(
            div()
                .size_full()
                .opacity(if dark { 0.46 } else { 0.32 })
                .child(
                    PaintedArtElement::new(
                        SharedString::from(format!("painted-art-daily-{}", scene.slug())),
                        PaintedArtKind::Daily(scene),
                        dark,
                        ObjectFit::Cover,
                        0.5,
                        0.5,
                    )
                    .into_animated_element(),
                ),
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
        )
        .into_any_element()
}

fn render_reveal_step_for_kind(
    kind: PaintedArtKind,
    dark: bool,
    step: usize,
) -> Option<Arc<RenderImage>> {
    let clamped_step = step.min(REVEAL_STEPS.saturating_sub(1));
    let denom = (REVEAL_STEPS.saturating_sub(1).max(1)) as f32;
    let done = 0.24 + 0.72 * (clamped_step as f32 / denom);

    match kind {
        PaintedArtKind::Haze => render_daily_scene(DailyScene::Haze, dark),
        PaintedArtKind::Rail(scene) => render_rail_dissolve_frame(scene, dark, done),
        PaintedArtKind::Horizon(scene) => render_horizon_dissolve_frame(scene, dark, done),
        PaintedArtKind::Daily(scene) => render_daily_scene_progress(scene, dark, done),
    }
}

fn bake_art_key(key: ArtCacheKey) -> Option<Arc<RenderImage>> {
    match key {
        ArtCacheKey::Rail(scene, dark) => render_rail_scene(scene, dark),
        ArtCacheKey::Daily(scene, dark) => render_daily_scene(scene, dark),
        ArtCacheKey::Horizon(scene, dark) => render_horizon_scene(scene, dark),
        ArtCacheKey::Reveal(kind, dark, step) => {
            render_reveal_step_for_kind(kind, dark, usize::from(step))
        }
        ArtCacheKey::DailyAmbient(scene, dark, step) => {
            daily_ambient_frame(scene, dark, usize::from(step))
        }
        ArtCacheKey::HorizonAmbient(scene, dark, step) => {
            horizon_ambient_frame(scene, dark, usize::from(step))
        }
    }
}

fn evict_unused_reveal_frames(kind: PaintedArtKind, dark: bool) {
    let has_any = match art_cache().try_read() {
        Ok(guard) => (0..REVEAL_STEPS)
            .any(|step| guard.contains_key(&ArtCacheKey::Reveal(kind, dark, step as u8))),
        Err(std::sync::TryLockError::Poisoned(poisoned)) => {
            let guard = poisoned.into_inner();
            (0..REVEAL_STEPS)
                .any(|step| guard.contains_key(&ArtCacheKey::Reveal(kind, dark, step as u8)))
        }
        Err(std::sync::TryLockError::WouldBlock) => false,
    };
    if !has_any {
        return;
    }

    match art_cache().try_write() {
        Ok(mut guard) => {
            for step in 0..REVEAL_STEPS {
                guard.remove(&ArtCacheKey::Reveal(kind, dark, step as u8));
            }
        }
        Err(std::sync::TryLockError::Poisoned(poisoned)) => {
            let mut guard = poisoned.into_inner();
            for step in 0..REVEAL_STEPS {
                guard.remove(&ArtCacheKey::Reveal(kind, dark, step as u8));
            }
        }
        Err(std::sync::TryLockError::WouldBlock) => {}
    }
}

/// Non-blocking cache lookup used inside `PaintedArtElement::paint()`.
///
/// Never blocks the UI thread on rasterization or lock contention: on a cache miss, inserts `key`
/// into `IN_FLIGHT` and spawns at most one background worker thread to rasterize `key` into
/// `ART_CACHE`.
fn lookup_or_spawn_art(key: ArtCacheKey, take_on_hit: bool) -> CacheLookup {
    if take_on_hit {
        let present = match art_cache().try_read() {
            Ok(guard) => guard.contains_key(&key),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                poisoned.into_inner().contains_key(&key)
            }
            Err(std::sync::TryLockError::WouldBlock) => return CacheLookup::InFlight,
        };
        if present {
            return match art_cache().try_write() {
                Ok(mut guard) => guard
                    .remove(&key)
                    .map_or(CacheLookup::InFlight, CacheLookup::Hit),
                Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned
                    .into_inner()
                    .remove(&key)
                    .map_or(CacheLookup::InFlight, CacheLookup::Hit),
                Err(std::sync::TryLockError::WouldBlock) => CacheLookup::InFlight,
            };
        }
    } else {
        match art_cache().try_read() {
            Ok(guard) => {
                if let Some(existing) = guard.get(&key) {
                    return CacheLookup::Hit(Arc::clone(existing));
                }
            }
            Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                if let Some(existing) = poisoned.into_inner().get(&key) {
                    return CacheLookup::Hit(Arc::clone(existing));
                }
            }
            Err(std::sync::TryLockError::WouldBlock) => return CacheLookup::InFlight,
        }
    }

    if FAILED_ART_KEYS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains(&key)
    {
        return CacheLookup::Failed;
    }

    let mut race_hit_to_take = false;
    let should_spawn = {
        let mut in_flight = IN_FLIGHT
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match art_cache().try_read() {
            Ok(guard) => {
                if let Some(existing) = guard.get(&key) {
                    if !take_on_hit {
                        return CacheLookup::Hit(Arc::clone(existing));
                    }
                    race_hit_to_take = true;
                    false
                } else {
                    in_flight.insert(key)
                }
            }
            Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                if let Some(existing) = poisoned.into_inner().get(&key) {
                    if !take_on_hit {
                        return CacheLookup::Hit(Arc::clone(existing));
                    }
                    race_hit_to_take = true;
                    false
                } else {
                    in_flight.insert(key)
                }
            }
            Err(std::sync::TryLockError::WouldBlock) => false,
        }
    };

    if race_hit_to_take {
        return match art_cache().try_write() {
            Ok(mut guard) => guard
                .remove(&key)
                .map_or(CacheLookup::InFlight, CacheLookup::Hit),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned
                .into_inner()
                .remove(&key)
                .map_or(CacheLookup::InFlight, CacheLookup::Hit),
            Err(std::sync::TryLockError::WouldBlock) => CacheLookup::InFlight,
        };
    }

    if should_spawn {
        std::thread::spawn(move || {
            let baked = bake_art_key(key);
            match baked {
                Some(image) => {
                    let mut cache = art_cache()
                        .write()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    cache.entry(key).or_insert(image);
                }
                None => {
                    FAILED_ART_KEYS
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .insert(key);
                }
            }
            IN_FLIGHT
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .remove(&key);
        });
    }

    CacheLookup::InFlight
}

fn cached_or_render(
    key: ArtCacheKey,
    build: impl FnOnce() -> Option<Arc<RenderImage>>,
) -> Option<Arc<RenderImage>> {
    {
        let guard = art_cache()
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = guard.get(&key) {
            return Some(Arc::clone(existing));
        }
    }

    let rendered = build()?;

    let mut guard = art_cache()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard.entry(key).or_insert_with(|| Arc::clone(&rendered));
    Some(Arc::clone(entry))
}

/// Deterministic Mulberry32 PRNG matching `sequence(seed)` in `painted-art.tsx`.
struct Mulberry32 {
    state: u32,
}

impl Mulberry32 {
    const fn new(seed: u32) -> Self {
        Self { state: seed }
    }

    fn next_f64(&mut self) -> f64 {
        self.state = self.state.wrapping_add(0x6D2B_79F5);
        let mut t = (self.state ^ (self.state >> 15)).wrapping_mul(1 | self.state);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
}

/// One brush stroke laid down by `lay_strokes`, matching `interface Stroke` in `painted-art.tsx`.
#[derive(Debug, Clone, Copy)]
struct BrushStroke {
    x: f64,
    y: f64,
    length: f64,
    width: f64,
    tilt: f64,
    tint: f64,
    glint: f64,
}

/// Decoded and rasterized Monet scene layers matching `interface Picture` in `painted-art.tsx`.
struct MonetPicture {
    pic_w: u32,
    pic_h: u32,
    lit: Vec<[u8; 4]>,
    plain: Vec<[u8; 4]>,
    rise: Option<Vec<[u8; 4]>>,
    ink: Option<Vec<[u8; 4]>>,
    level: f64,
    climb: f64,
}

/// Ports `layStrokes(width, height, scene, picture)` from `painted-art.tsx` using `sequence(7)`.
fn lay_strokes(width: f64, height: f64, brush: f64, level: f64) -> Vec<BrushStroke> {
    let mut rng = Mulberry32::new(7);
    let mut strokes = Vec::new();

    let mut add = |rng: &mut Mulberry32, x: f64, y: f64, length: f64, thick: f64| {
        let len_rand = rng.next_f64();
        let wid_rand = rng.next_f64();
        let tilt_rand = rng.next_f64();
        let tint = rng.next_f64();
        let glint = rng.next_f64();
        let tilt_span = if y / height > level { 0.12 } else { 0.5 };
        strokes.push(BrushStroke {
            x,
            y,
            length: length * brush * (0.7 + len_rand * 0.6),
            width: thick * brush * (0.7 + wid_rand * 0.6),
            tilt: (tilt_rand - 0.5) * tilt_span,
            tint,
            glint,
        });
    };

    let y_step = 10.0 * brush;
    let x_step = 26.0 * brush;
    let mut y = 0.0;
    while y < height + 10.0 {
        let mut x = 0.0;
        while x < width + 26.0 {
            let jx = (rng.next_f64() - 0.5) * 20.0 * brush;
            let jy = (rng.next_f64() - 0.5) * 8.0 * brush;
            add(&mut rng, x + jx, y + jy, 40.0, 13.0);
            x += x_step;
        }
        y += y_step;
    }

    let fine_count = (width * height / (260.0 * brush * brush)).round() as usize;
    for _ in 0..fine_count {
        let fx = rng.next_f64() * width;
        let fy = rng.next_f64() * height;
        add(&mut rng, fx, fy, 18.0, 5.0);
    }

    strokes
}

fn sample_picture_at(pixels: &[[u8; 4]], pic_w: u32, pic_h: u32, u: f64, v: f64) -> [u8; 4] {
    let x = (u * f64::from(pic_w))
        .floor()
        .clamp(0.0, f64::from(pic_w.saturating_sub(1))) as usize;
    let y = (v * f64::from(pic_h))
        .floor()
        .clamp(0.0, f64::from(pic_h.saturating_sub(1))) as usize;
    pixels[y * (pic_w as usize) + x]
}

/// Ports `colourAt(picture, u, v, glint, lift)` from `painted-art.tsx`.
fn colour_at(picture: &MonetPicture, u: f64, v: f64, glint: f64, lift: f64) -> [f64; 3] {
    let base_buf = if glint > 0.5 {
        &picture.lit
    } else {
        &picture.plain
    };
    let base_px = sample_picture_at(base_buf, picture.pic_w, picture.pic_h, u, v);
    let mut colour = [
        f64::from(base_px[0]),
        f64::from(base_px[1]),
        f64::from(base_px[2]),
    ];

    if let Some(rise_buf) = &picture.rise
        && v < picture.level
    {
        let over = sample_picture_at(rise_buf, picture.pic_w, picture.pic_h, u, v - lift);
        let alpha = f64::from(over[3]) / 255.0;
        colour[0] += (f64::from(over[0]) - colour[0]) * alpha;
        colour[1] += (f64::from(over[1]) - colour[1]) * alpha;
        colour[2] += (f64::from(over[2]) - colour[2]) * alpha;
    }

    colour
}

/// Hides SVG elements belonging to any of `hidden_classes` by replacing `class="<name>"` with `display="none"`.
fn svg_hide_classes(svg_str: &str, hidden_classes: &[&str]) -> String {
    let mut out = svg_str.to_owned();
    for cls in hidden_classes {
        let needle = format!("class=\"{cls}\"");
        if out.contains(&needle) {
            out = out.replace(&needle, "display=\"none\"");
        }
    }
    out
}

/// Extracts an SVG variant keeping `<defs>` and only root children carrying `class="<target_class>"`,
/// matching `only(root, name)` in `painted-art.tsx`. Returns `None` if no root child has that class.
fn svg_only_root_class(svg_str: &str, target_class: &str) -> Option<String> {
    let class_attr = format!("class=\"{target_class}\"");
    if !svg_str.contains(&class_attr) {
        return None;
    }

    let svg_open_start = svg_str.find("<svg")?;
    let svg_open_end = svg_open_start + svg_str[svg_open_start..].find('>')? + 1;
    let svg_close_start = svg_str.rfind("</svg>")?;
    if svg_close_start <= svg_open_end {
        return None;
    }

    let body = &svg_str[svg_open_end..svg_close_start];
    let bytes = body.as_bytes();
    let mut kept = String::with_capacity(svg_str.len() / 2);
    kept.push_str(&svg_str[..svg_open_end]);

    let mut pos = 0usize;
    let mut matched_target = false;

    while pos < bytes.len() {
        let Some(rel_lt) = body[pos..].find('<') else {
            break;
        };
        let tag_start = pos + rel_lt;

        if body[tag_start..].starts_with("<!--") {
            let Some(rel_end) = body[tag_start + 4..].find("-->") else {
                break;
            };
            pos = tag_start + 4 + rel_end + 3;
            continue;
        }

        let Some(rel_gt) = body[tag_start..].find('>') else {
            break;
        };
        let open_end = tag_start + rel_gt + 1;
        let open_tag = &body[tag_start..open_end];

        if open_tag.starts_with("</") || open_tag.starts_with("<?") || open_tag.starts_with("<!") {
            pos = open_end;
            continue;
        }

        let self_closing = open_tag.trim_end().ends_with("/>");
        let name_slice = open_tag[1..open_tag.len() - 1].trim_start();
        let tag_name_len = name_slice
            .find(|c: char| c.is_ascii_whitespace() || c == '/')
            .unwrap_or(name_slice.len());
        let tag_name = &name_slice[..tag_name_len];

        let elem_end = if self_closing {
            open_end
        } else {
            find_matching_element_end(body, open_end, tag_name).unwrap_or(bytes.len())
        };

        let is_defs = tag_name.eq_ignore_ascii_case("defs");
        let is_target = open_tag.contains(&class_attr);
        if is_defs || is_target {
            kept.push_str(&body[tag_start..elem_end]);
            if is_target {
                matched_target = true;
            }
        }

        pos = elem_end;
    }

    if !matched_target {
        return None;
    }

    kept.push_str("</svg>");
    Some(kept)
}

fn find_matching_element_end(body: &str, after_open: usize, tag_name: &str) -> Option<usize> {
    let mut depth = 1usize;
    let mut cursor = after_open;

    while cursor < body.len() {
        let rel_lt = body[cursor..].find('<')?;
        let lt = cursor + rel_lt;

        if body[lt..].starts_with("<!--") {
            let rel_end = body[lt + 4..].find("-->")?;
            cursor = lt + 4 + rel_end + 3;
            continue;
        }

        let rel_gt = body[lt..].find('>')?;
        let gt_end = lt + rel_gt + 1;
        let tag = &body[lt..gt_end];

        if let Some(rest) = tag.strip_prefix("</") {
            let close_name = rest[..rest.len() - 1].trim();
            if close_name == tag_name {
                depth -= 1;
                if depth == 0 {
                    return Some(gt_end);
                }
            }
        } else if !tag.starts_with("<?")
            && !tag.starts_with("<!")
            && !tag.trim_end().ends_with("/>")
        {
            let inner = tag[1..tag.len() - 1].trim_start();
            let nlen = inner
                .find(|c: char| c.is_ascii_whitespace() || c == '/')
                .unwrap_or(inner.len());
            if &inner[..nlen] == tag_name {
                depth += 1;
            }
        }

        cursor = gt_end;
    }

    None
}

fn parse_embedded_svg(svg_bytes: &[u8]) -> Option<resvg::usvg::Tree> {
    if svg_bytes.is_empty() {
        return None;
    }
    #[cfg(test)]
    ART_SVG_PARSE_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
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
        // Soften deep dusk colors into a luminous daylight watercolor wash over light surfaces.
        let nr = (r * 0.72 + 246.0 * 0.28).round().clamp(0.0, 255.0) as u8;
        let ng = (g * 0.72 + 244.0 * 0.28).round().clamp(0.0, 255.0) as u8;
        let nb = (b * 0.74 + 242.0 * 0.26).round().clamp(0.0, 255.0) as u8;
        [nr, ng, nb]
    } else {
        // Lift dark pixel-art silhouettes into crisp slate/stone tones while preserving warm lamps.
        let warmth = (r - b).max(0.0);
        let nr = (142.0 + r * 0.44 + warmth * 0.16).round().clamp(0.0, 255.0) as u8;
        let ng = (146.0 + g * 0.42 + warmth * 0.06).round().clamp(0.0, 255.0) as u8;
        let nb = (158.0 + b * 0.38).round().clamp(0.0, 255.0) as u8;
        [nr, ng, nb]
    }
}

/// Converts a native straight-RGBA pixel grid `1:1` into a straight-BGRA8 `RenderImage`
/// without CPU software upscaling; GPUI/Metal scales textures smoothly on draw.
fn rgba_grid_to_render_image(
    grid: &[[u8; 4]],
    grid_w: u32,
    grid_h: u32,
) -> Option<Arc<RenderImage>> {
    if grid_w == 0 || grid_h == 0 || grid.len() != (grid_w * grid_h) as usize {
        return None;
    }

    let byte_len = grid.len().checked_mul(4)?;
    let mut bgra = Vec::with_capacity(byte_len);
    for &[r, g, b, a] in grid {
        if a == 0 {
            bgra.extend_from_slice(&[0, 0, 0, 0]);
        } else {
            bgra.extend_from_slice(&[b, g, r, a]);
        }
    }

    let rgba_img = image::RgbaImage::from_raw(grid_w, grid_h, bgra)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(rgba_img)])))
}

/// Decodes and rasterizes a Monet SVG scene into `lit`, `plain`, `rise`, and `ink` layers,
/// matching `decode()` + `rasterize()` in `painted-art.tsx` at native grid dimensions.
fn build_monet_picture(scene: DailyScene, grid_w: u32, grid_h: u32) -> Option<MonetPicture> {
    let svg_str = std::str::from_utf8(scene.svg_bytes()).ok()?;
    let lit_svg = svg_hide_classes(svg_str, &["ink", "rise"]);
    let plain_svg = svg_hide_classes(svg_str, &["ink", "rise", "glint"]);

    let lit_tree = parse_embedded_svg(lit_svg.as_bytes())?;
    let plain_tree = parse_embedded_svg(plain_svg.as_bytes())?;

    let natural_w = lit_tree.size().width();
    let natural_h = lit_tree.size().height();
    if !(natural_w > 0.0 && natural_h > 0.0) {
        return None;
    }

    let pic_w = grid_w.max(1);
    let pic_h = grid_h.max(1);

    let (crop_x, crop_y, crop_w, crop_h) = if scene.stretch_aspect() {
        (0.0, 0.0, natural_w, natural_h)
    } else {
        let cover_scale = (pic_w as f32 / natural_w).max(pic_h as f32 / natural_h);
        let sw = pic_w as f32 / cover_scale;
        let sh = pic_h as f32 / cover_scale;
        ((natural_w - sw) * 0.5, (natural_h - sh) * 0.5, sw, sh)
    };

    let lit = rasterize_region_rgba(&lit_tree, crop_x, crop_y, crop_w, crop_h, pic_w, pic_h)?;
    let plain = rasterize_region_rgba(&plain_tree, crop_x, crop_y, crop_w, crop_h, pic_w, pic_h)?;

    let rise = svg_only_root_class(svg_str, "rise")
        .and_then(|s| parse_embedded_svg(s.as_bytes()))
        .and_then(|tree| {
            rasterize_region_rgba(&tree, crop_x, crop_y, crop_w, crop_h, pic_w, pic_h)
        });

    let ink = svg_only_root_class(svg_str, "ink")
        .and_then(|s| parse_embedded_svg(s.as_bytes()))
        .and_then(|tree| {
            rasterize_region_rgba(&tree, crop_x, crop_y, crop_w, crop_h, grid_w, grid_h)
        });

    Some(MonetPicture {
        pic_w,
        pic_h,
        lit,
        plain,
        rise,
        ink,
        level: scene.water_level(),
        climb: scene.climb(),
    })
}

/// Rasterizes a round-cap brush stroke segment `(ax, ay) -> (bx, by)` with half-width `radius`
/// onto `canvas` (`grid_w x grid_h`) with subpixel edge anti-aliasing matching HTML5 Canvas 2D.
fn paint_round_cap_stroke(
    canvas: &mut [[f32; 3]],
    grid_w: u32,
    grid_h: u32,
    a: (f32, f32),
    b: (f32, f32),
    radius: f32,
    rgb_color: [f32; 3],
) {
    let (ax, ay) = a;
    let (bx, by) = b;
    let pad = radius + 0.5;
    let max_fx = ax.max(bx) + pad;
    let max_fy = ay.max(by) + pad;
    let min_fx = ax.min(bx) - pad;
    let min_fy = ay.min(by) - pad;

    if max_fx < 0.0 || max_fy < 0.0 || min_fx >= grid_w as f32 || min_fy >= grid_h as f32 {
        return;
    }

    let min_x = min_fx.floor().max(0.0) as u32;
    let max_x = (max_fx.ceil().max(0.0) as u32).min(grid_w);
    let min_y = min_fy.floor().max(0.0) as u32;
    let max_y = (max_fy.ceil().max(0.0) as u32).min(grid_h);

    let vx = bx - ax;
    let vy = by - ay;
    let len_sq = vx * vx + vy * vy;
    let thin_weight = if radius < 0.5 {
        (radius * 2.0).clamp(0.0, 1.0)
    } else {
        1.0
    };

    let stride = grid_w as usize;
    for gy in min_y..max_y {
        let py = gy as f32 + 0.5;
        let row = &mut canvas[(gy as usize) * stride..(gy as usize + 1) * stride];

        for (dx_idx, cell) in row[min_x as usize..max_x as usize].iter_mut().enumerate() {
            let px_c = (min_x as usize + dx_idx) as f32 + 0.5;
            let t = if len_sq > 1e-6 {
                (((px_c - ax) * vx + (py - ay) * vy) / len_sq).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let qx = ax + t * vx - px_c;
            let qy = ay + t * vy - py;
            let dist = (qx * qx + qy * qy).sqrt();
            let cov = (radius + 0.5 - dist).clamp(0.0, 1.0) * thin_weight;

            if cov > 0.0 {
                cell[0] += (rgb_color[0] - cell[0]) * cov;
                cell[1] += (rgb_color[1] - cell[1]) * cov;
                cell[2] += (rgb_color[2] - cell[2]) * cov;
            }
        }
    }
}

struct MonetScenePlan {
    canvas_w: u32,
    canvas_h: u32,
    grid_w: u32,
    grid_h: u32,
    stroke_block: u32,
    picture: MonetPicture,
    strokes: Vec<BrushStroke>,
}

const HORIZON_FLAG_MIST: u8 = 0x40;
const HORIZON_FLAG_SIGNAL: u8 = 0x20;

#[derive(Debug, Clone, Copy, Default)]
struct HorizonPixelMask {
    lamp_group: u8,
    star_seed: u8,
    flags: u8,
}

struct StudiedHorizon {
    base_rgba: Vec<[u8; 4]>,
    masks: Vec<HorizonPixelMask>,
    sky_y: u32,
    water_y: Option<u32>,
}

fn pixel_hash_u32(x: u32, y: u32) -> u32 {
    let mut h = x
        .wrapping_mul(0x9E37_79B1)
        .wrapping_add(y.wrapping_mul(0x85EB_CA77))
        .wrapping_add(0xC2B2_AE3D);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7FEB_352D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846C_A68B);
    h ^ (h >> 16)
}

fn pixel_hash_f32(x: u32, y: u32) -> f32 {
    (pixel_hash_u32(x, y) >> 8) as f32 / 16_777_216.0
}

fn svg_root_i32_attr(svg_str: &str, attr_name: &str) -> Option<i32> {
    let open_start = svg_str.find("<svg")?;
    let open_end = open_start + svg_str[open_start..].find('>')?;
    let open_tag = &svg_str[open_start..open_end];
    let needle = format!("{attr_name}=\"");
    let val_start = open_tag.find(&needle)? + needle.len();
    let rest = &open_tag[val_start..];
    let val_end = rest.find('"')?;
    rest[..val_end].trim().parse::<i32>().ok()
}

fn monet_scene_plan(scene: DailyScene) -> Option<Arc<MonetScenePlan>> {
    {
        let guard = monet_plan_cache()
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = guard.get(&scene) {
            return Some(Arc::clone(existing));
        }
    }

    let _build_guard = SCENE_BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    {
        let guard = monet_plan_cache()
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = guard.get(&scene) {
            return Some(Arc::clone(existing));
        }
    }

    let (canvas_w, canvas_h) = scene.canvas_dimensions();
    let stroke_block = scene.stroke_block();
    let grid_w = canvas_w / stroke_block;
    let grid_h = canvas_h / stroke_block;
    if grid_w == 0 || grid_h == 0 {
        return None;
    }

    let picture = build_monet_picture(scene, grid_w, grid_h)?;
    let strokes = lay_strokes(
        f64::from(canvas_w),
        f64::from(canvas_h),
        scene.brush(),
        picture.level,
    );
    let plan = Arc::new(MonetScenePlan {
        canvas_w,
        canvas_h,
        grid_w,
        grid_h,
        stroke_block,
        picture,
        strokes,
    });

    let mut guard = monet_plan_cache()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard.entry(scene).or_insert_with(|| Arc::clone(&plan));
    Some(Arc::clone(entry))
}

fn monet_finished_base_canvas(scene: DailyScene) -> Option<Arc<Vec<[f32; 3]>>> {
    {
        let guard = monet_base_canvas_cache()
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = guard.get(&scene) {
            return Some(Arc::clone(existing));
        }
    }

    let plan = monet_scene_plan(scene)?;
    let width_f = f64::from(plan.canvas_w);
    let height_f = f64::from(plan.canvas_h);
    let light = if plan.picture.rise.is_some() {
        1.0_f64
    } else {
        0.95_f64
    };
    let lift = 0.0_f64;
    let scale = 1.0 / f64::from(plan.stroke_block);
    let stride = plan.grid_w as usize;
    let mut canvas = vec![[0.0_f32; 3]; (plan.grid_w * plan.grid_h) as usize];

    let mut band_y = 0u32;
    while band_y < plan.canvas_h {
        let c = colour_at(&plan.picture, 0.05, f64::from(band_y) / height_f, 0.0, lift);
        let shade = light * 0.8;
        let band_rgb = [
            (c[0] * shade).round().clamp(0.0, 255.0) as f32,
            (c[1] * shade).round().clamp(0.0, 255.0) as f32,
            (c[2] * shade).round().clamp(0.0, 255.0) as f32,
        ];

        let y0 = (f64::from(band_y) * scale) as f32;
        let y1 = (f64::from((band_y + 6).min(plan.canvas_h)) * scale) as f32;
        let gy_start = (y0.floor().max(0.0) as u32).min(plan.grid_h);
        let gy_end = (y1.ceil().max(0.0) as u32).min(plan.grid_h);

        for gy in gy_start..gy_end {
            let row_top = gy as f32;
            let row_bot = (gy + 1) as f32;
            let cov = (y1.min(row_bot) - y0.max(row_top)).clamp(0.0, 1.0);
            if cov > 0.0 {
                for cell in &mut canvas[(gy as usize) * stride..(gy as usize + 1) * stride] {
                    cell[0] += band_rgb[0] * cov;
                    cell[1] += band_rgb[1] * cov;
                    cell[2] += band_rgb[2] * cov;
                }
            }
        }

        band_y += 6;
    }

    for s in &plan.strokes {
        let half_dx = s.tilt.cos() * s.length * 0.5;
        let half_dy = s.tilt.sin() * s.length * 0.5;
        let c = colour_at(&plan.picture, s.x / width_f, s.y / height_f, s.glint, lift);
        let shade = light * (0.86 + s.tint * 0.28);
        let stroke_rgb = [
            (c[0] * shade).round().clamp(0.0, 255.0) as f32,
            (c[1] * shade).round().clamp(0.0, 255.0) as f32,
            (c[2] * shade).round().clamp(0.0, 255.0) as f32,
        ];

        let ax = ((s.x - half_dx) * scale) as f32;
        let ay = ((s.y - half_dy) * scale) as f32;
        let bx = ((s.x + half_dx) * scale) as f32;
        let by = ((s.y + half_dy) * scale) as f32;
        let radius = ((s.width * scale) * 0.5) as f32;

        paint_round_cap_stroke(
            &mut canvas,
            plan.grid_w,
            plan.grid_h,
            (ax, ay),
            (bx, by),
            radius,
            stroke_rgb,
        );
    }

    if let Some(ink_buf) = &plan.picture.ink {
        for (cell, ink_px) in canvas.iter_mut().zip(ink_buf.iter()) {
            let ia = f32::from(ink_px[3]) / 255.0;
            if ia > 0.0 {
                cell[0] += (f32::from(ink_px[0]) - cell[0]) * ia;
                cell[1] += (f32::from(ink_px[1]) - cell[1]) * ia;
                cell[2] += (f32::from(ink_px[2]) - cell[2]) * ia;
            }
        }
    }

    let built = Arc::new(canvas);
    let mut guard = monet_base_canvas_cache()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard.entry(scene).or_insert_with(|| Arc::clone(&built));
    Some(Arc::clone(entry))
}

fn paint_round_cap_stroke_premul(
    canvas: &mut [[f32; 4]],
    grid_w: u32,
    grid_h: u32,
    a: (f32, f32),
    b: (f32, f32),
    radius: f32,
    rgb_color: [f32; 3],
) {
    let (ax, ay) = a;
    let (bx, by) = b;
    let pad = radius + 0.5;
    let max_fx = ax.max(bx) + pad;
    let max_fy = ay.max(by) + pad;
    let min_fx = ax.min(bx) - pad;
    let min_fy = ay.min(by) - pad;

    if max_fx < 0.0 || max_fy < 0.0 || min_fx >= grid_w as f32 || min_fy >= grid_h as f32 {
        return;
    }

    let min_x = min_fx.floor().max(0.0) as u32;
    let max_x = (max_fx.ceil().max(0.0) as u32).min(grid_w);
    let min_y = min_fy.floor().max(0.0) as u32;
    let max_y = (max_fy.ceil().max(0.0) as u32).min(grid_h);

    let vx = bx - ax;
    let vy = by - ay;
    let len_sq = vx * vx + vy * vy;
    let thin_weight = if radius < 0.5 {
        (radius * 2.0).clamp(0.0, 1.0)
    } else {
        1.0
    };

    let stride = grid_w as usize;
    for gy in min_y..max_y {
        let py = gy as f32 + 0.5;
        let row = &mut canvas[(gy as usize) * stride..(gy as usize + 1) * stride];

        for (dx_idx, cell) in row[min_x as usize..max_x as usize].iter_mut().enumerate() {
            let px_c = (min_x as usize + dx_idx) as f32 + 0.5;
            let t = if len_sq > 1e-6 {
                (((px_c - ax) * vx + (py - ay) * vy) / len_sq).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let qx = ax + t * vx - px_c;
            let qy = ay + t * vy - py;
            let dist = (qx * qx + qy * qy).sqrt();
            let cov = (radius + 0.5 - dist).clamp(0.0, 1.0) * thin_weight;

            if cov > 0.0 {
                let inv = 1.0 - cov;
                cell[0] = rgb_color[0] * cov + cell[0] * inv;
                cell[1] = rgb_color[1] * cov + cell[1] * inv;
                cell[2] = rgb_color[2] * cov + cell[2] * inv;
                cell[3] = cov + cell[3] * inv;
            }
        }
    }
}

fn monet_row_fade(is_haze: bool, v: f32) -> f32 {
    if is_haze {
        1.0 - smoothstep(0.55, 1.0, v)
    } else {
        let top_feather = 0.45 + 0.55 * smoothstep(0.0, 0.14, v);
        let bottom_fade = 1.0 - smoothstep(0.62, 1.0, v);
        top_feather * bottom_fade
    }
}

fn monet_side_fade(is_haze: bool, u: f32) -> f32 {
    if is_haze {
        1.0
    } else {
        (0.35 + 0.65 * smoothstep(0.0, 0.12, u)) * (0.35 + 0.65 * (1.0 - smoothstep(0.88, 1.0, u)))
    }
}

/// Ports `draw(stage, strokes, done = 1, picture, width, height)` from `painted-art.tsx`
/// onto a native grid buffer (`320x128` daily, `246x140` haze) and converts directly into a
/// straight-alpha `BGRA8` [`RenderImage`] without CPU software upscaling.
fn render_daily_scene(scene: DailyScene, dark: bool) -> Option<Arc<RenderImage>> {
    let plan = monet_scene_plan(scene)?;
    let canvas = monet_finished_base_canvas(scene)?;

    let is_haze = scene == DailyScene::Haze;
    let grid_w = plan.grid_w;
    let grid_h = plan.grid_h;
    let stride = grid_w as usize;
    let max_y = (grid_h.saturating_sub(1).max(1)) as f32;
    let max_x = (grid_w.saturating_sub(1).max(1)) as f32;
    let mut grid = Vec::with_capacity(canvas.len());

    for gy in 0..grid_h {
        let v = gy as f32 / max_y;
        let row_fade = monet_row_fade(is_haze, v);

        for gx in 0..grid_w {
            let cell = canvas[(gy as usize) * stride + (gx as usize)];
            let raw_rgb = [
                cell[0].round().clamp(0.0, 255.0) as u8,
                cell[1].round().clamp(0.0, 255.0) as u8,
                cell[2].round().clamp(0.0, 255.0) as u8,
            ];
            let themed = adapt_rgb_for_mode(raw_rgb, dark, true);
            let side_fade = monet_side_fade(is_haze, gx as f32 / max_x);
            let alpha = (255.0 * row_fade * side_fade).round().clamp(0.0, 255.0) as u8;
            grid.push([themed[0], themed[1], themed[2], alpha]);
        }
    }

    rgba_grid_to_render_image(&grid, grid_w, grid_h)
}

/// Renders progressive brush-stroke reveal (`0.0 <= progress < 1.0`) for [`DailyScene`].
fn render_daily_scene_progress(
    scene: DailyScene,
    dark: bool,
    progress: f32,
) -> Option<Arc<RenderImage>> {
    if progress >= 1.0 || !scene.is_animated() {
        return render_daily_scene(scene, dark);
    }

    let plan = monet_scene_plan(scene)?;
    let done = f64::from(progress.clamp(0.0, 1.0));
    let rise = 1.0 - (1.0 - done).powi(3);
    let light = if plan.picture.rise.is_some() {
        0.5 + 0.5 * rise
    } else {
        0.95
    };
    let lift = plan.picture.climb * (1.0 - rise);
    let scale = 1.0 / f64::from(plan.stroke_block);
    let width_f = f64::from(plan.canvas_w);
    let height_f = f64::from(plan.canvas_h);

    let grid_w = plan.grid_w;
    let grid_h = plan.grid_h;
    let stride = grid_w as usize;
    let mut canvas = vec![[0.0_f32; 4]; (grid_w * grid_h) as usize];

    let under_alpha = smoothstep(0.80, 1.0, progress);
    if under_alpha > 0.0 {
        let mut band_y = 0u32;
        while band_y < plan.canvas_h {
            let c = colour_at(&plan.picture, 0.05, f64::from(band_y) / height_f, 0.0, lift);
            let shade = light * 0.8;
            let band_rgb = [
                (c[0] * shade).round().clamp(0.0, 255.0) as f32,
                (c[1] * shade).round().clamp(0.0, 255.0) as f32,
                (c[2] * shade).round().clamp(0.0, 255.0) as f32,
            ];

            let y0 = (f64::from(band_y) * scale) as f32;
            let y1 = (f64::from((band_y + 6).min(plan.canvas_h)) * scale) as f32;
            let gy_start = (y0.floor().max(0.0) as u32).min(grid_h);
            let gy_end = (y1.ceil().max(0.0) as u32).min(grid_h);

            for gy in gy_start..gy_end {
                let row_top = gy as f32;
                let row_bot = (gy + 1) as f32;
                let cov = (y1.min(row_bot) - y0.max(row_top)).clamp(0.0, 1.0) * under_alpha;
                if cov > 0.0 {
                    for cell in &mut canvas[(gy as usize) * stride..(gy as usize + 1) * stride] {
                        cell[0] += band_rgb[0] * cov;
                        cell[1] += band_rgb[1] * cov;
                        cell[2] += band_rgb[2] * cov;
                        cell[3] = (cell[3] + cov).min(1.0);
                    }
                }
            }

            band_y += 6;
        }
    }

    let shown = if done <= 0.0 {
        0
    } else {
        ((plan.strokes.len() as f64 * done).round() as usize).clamp(1, plan.strokes.len())
    };

    for s in &plan.strokes[..shown] {
        let half_dx = s.tilt.cos() * s.length * 0.5;
        let half_dy = s.tilt.sin() * s.length * 0.5;
        let c = colour_at(&plan.picture, s.x / width_f, s.y / height_f, s.glint, lift);
        let shade = light * (0.86 + s.tint * 0.28);
        let stroke_rgb = [
            (c[0] * shade).round().clamp(0.0, 255.0) as f32,
            (c[1] * shade).round().clamp(0.0, 255.0) as f32,
            (c[2] * shade).round().clamp(0.0, 255.0) as f32,
        ];

        let ax = ((s.x - half_dx) * scale) as f32;
        let ay = ((s.y - half_dy) * scale) as f32;
        let bx = ((s.x + half_dx) * scale) as f32;
        let by = ((s.y + half_dy) * scale) as f32;
        let radius = ((s.width * scale) * 0.5) as f32;

        paint_round_cap_stroke_premul(
            &mut canvas,
            grid_w,
            grid_h,
            (ax, ay),
            (bx, by),
            radius,
            stroke_rgb,
        );
    }

    let ink_reveal = smoothstep(0.55, 1.0, progress);
    if ink_reveal > 0.0
        && let Some(ink_buf) = &plan.picture.ink
    {
        for (cell, ink_px) in canvas.iter_mut().zip(ink_buf.iter()) {
            let ia = (f32::from(ink_px[3]) / 255.0) * ink_reveal;
            if ia > 0.0 {
                let inv = 1.0 - ia;
                cell[0] = f32::from(ink_px[0]) * ia + cell[0] * inv;
                cell[1] = f32::from(ink_px[1]) * ia + cell[1] * inv;
                cell[2] = f32::from(ink_px[2]) * ia + cell[2] * inv;
                cell[3] = ia + cell[3] * inv;
            }
        }
    }

    let is_haze = scene == DailyScene::Haze;
    let max_y = (grid_h.saturating_sub(1).max(1)) as f32;
    let max_x = (grid_w.saturating_sub(1).max(1)) as f32;
    let mut grid = Vec::with_capacity(canvas.len());

    for gy in 0..grid_h {
        let v = gy as f32 / max_y;
        let row_fade = monet_row_fade(is_haze, v);

        for gx in 0..grid_w {
            let cell = canvas[(gy as usize) * stride + (gx as usize)];
            let cov = cell[3].clamp(0.0, 1.0);
            if cov <= 1e-3 {
                grid.push([0, 0, 0, 0]);
                continue;
            }

            let inv_cov = 1.0 / cov;
            let raw_rgb = [
                (cell[0] * inv_cov).round().clamp(0.0, 255.0) as u8,
                (cell[1] * inv_cov).round().clamp(0.0, 255.0) as u8,
                (cell[2] * inv_cov).round().clamp(0.0, 255.0) as u8,
            ];
            let themed = adapt_rgb_for_mode(raw_rgb, dark, true);
            let side_fade = monet_side_fade(is_haze, gx as f32 / max_x);
            let alpha = (255.0 * cov * row_fade * side_fade)
                .round()
                .clamp(0.0, 255.0) as u8;
            if alpha == 0 {
                grid.push([0, 0, 0, 0]);
            } else {
                grid.push([themed[0], themed[1], themed[2], alpha]);
            }
        }
    }

    rgba_grid_to_render_image(&grid, grid_w, grid_h)
}

/// Renders one periodic frame `frame_idx` (`0..24`) of a [`DailyScene`]'s ambient shimmer
/// (lower-half water reflection ripple + breathing sunlit highlights + drifting mist).
fn render_daily_ambient_frame(
    scene: DailyScene,
    dark: bool,
    frame_idx: usize,
) -> Option<Arc<RenderImage>> {
    if !scene.has_ambient_loop() {
        return daily_art_image(scene, dark);
    }

    let plan = monet_scene_plan(scene)?;
    let base_canvas = monet_finished_base_canvas(scene)?;
    let grid_w = plan.grid_w;
    let grid_h = plan.grid_h;
    let stride = grid_w as usize;
    let max_y = (grid_h.saturating_sub(1).max(1)) as f32;
    let max_x = (grid_w.saturating_sub(1).max(1)) as f32;
    let level = plan.picture.level as f32;
    let shore_y = ((level * grid_h as f32).round() as u32).min(grid_h);
    let theta = std::f32::consts::TAU
        * ((frame_idx % AMBIENT_LOOP_FRAMES) as f32 / AMBIENT_LOOP_FRAMES as f32);

    let mut grid = Vec::with_capacity(base_canvas.len());

    for gy in 0..grid_h {
        let v = gy as f32 / max_y;
        let row_fade = monet_row_fade(false, v);
        let in_water = gy >= shore_y;

        let row_shift = if in_water {
            let depth = ((gy - shore_y) as f32 / (grid_h as f32 * 0.34).max(1.0)).clamp(0.0, 1.0);
            let reach = 0.5 + 1.8 * depth;
            let wave = reach * (gy as f32 * 0.58 + theta + 0.4).sin()
                + 0.55 * (gy as f32 * 0.15 - 2.0 * theta + 0.2).sin();
            (wave.round() as i32).clamp(-2, 2)
        } else {
            0
        };

        let horizon_band = (1.0 - (v - level).abs() / 0.18).clamp(0.0, 1.0);

        for gx in 0..grid_w {
            let sx = if row_shift != 0 {
                (gx as i32 + row_shift).clamp(0, grid_w as i32 - 1) as usize
            } else {
                gx as usize
            };

            let src = base_canvas[(gy as usize) * stride + sx];
            let r = src[0];
            let g = src[1];
            let b = src[2];
            let lum = (0.30 * r + 0.59 * g + 0.11 * b) / 255.0;
            let warm = ((r - b) / 255.0).max(0.0);
            let spread = (r.max(g).max(b) - r.min(g).min(b)) / 255.0;

            let mut light = 1.0_f32;

            if in_water {
                let run_seed = pixel_hash_f32(gx / 2, gy) * std::f32::consts::TAU;
                let ripple_glint =
                    0.045 * (theta + run_seed).cos() + 0.025 * (3.0 * theta + run_seed * 1.3).sin();
                light *= 1.0 + ripple_glint;

                if (warm > 0.14 && lum > 0.35) || lum > 0.58 {
                    light *= 1.0 + 0.075 * (theta + run_seed * 0.7).cos();
                }
            } else if warm > 0.06 {
                let sun_weight = (warm * 2.4).clamp(0.0, 1.0);
                light *= 1.0 + 0.065 * theta.cos() * sun_weight;
            }

            if (spread < 0.20 && lum > 0.24) || horizon_band > 0.0 {
                let mist_wave =
                    (gx as f32 * 0.045 - theta + (gy as f32 * 0.12 + theta).sin() * 1.5).sin()
                        * (gx as f32 * 0.015 + gy as f32 * 0.04 + theta).cos();
                let mist_strength = if spread < 0.20 && lum > 0.24 {
                    0.055
                } else {
                    0.04 * horizon_band
                };
                light *= 1.0 + mist_strength * mist_wave;
            }

            let raw_rgb = [
                (r * light).round().clamp(0.0, 255.0) as u8,
                (g * light).round().clamp(0.0, 255.0) as u8,
                (b * light).round().clamp(0.0, 255.0) as u8,
            ];
            let themed = adapt_rgb_for_mode(raw_rgb, dark, true);
            let side_fade = monet_side_fade(false, gx as f32 / max_x);
            let alpha = (255.0 * row_fade * side_fade).round().clamp(0.0, 255.0) as u8;
            grid.push([themed[0], themed[1], themed[2], alpha]);
        }
    }

    rgba_grid_to_render_image(&grid, grid_w, grid_h)
}

fn rail_themed_grid(scene: RailScene, dark: bool) -> Option<Arc<Vec<[u8; 4]>>> {
    {
        let guard = rail_grid_cache()
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = guard.get(&(scene, dark)) {
            return Some(Arc::clone(existing));
        }
    }

    let _build_guard = SCENE_BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    {
        let guard = rail_grid_cache()
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = guard.get(&(scene, dark)) {
            return Some(Arc::clone(existing));
        }
    }

    let tree = parse_embedded_svg(scene.svg_bytes())?;
    let src_w = tree.size().width();
    let src_h = tree.size().height();

    let mut native =
        rasterize_region_rgba(&tree, 0.0, 0.0, src_w, src_h, RAIL_NATIVE_W, RAIL_NATIVE_H)?;

    let w = RAIL_NATIVE_W as usize;
    let h = RAIL_NATIVE_H as usize;
    let max_y = (h.saturating_sub(1).max(1)) as f32;

    for gy in 0..h {
        let v = gy as f32 / max_y;
        let top_fade = smoothstep(0.0, 0.14, v);
        let bottom_fade = 1.0 - smoothstep(0.84, 1.0, v);
        let row_fade = top_fade * bottom_fade;

        for cell in &mut native[gy * w..(gy + 1) * w] {
            if cell[3] == 0 {
                *cell = [0, 0, 0, 0];
            } else {
                let themed = adapt_rgb_for_mode([cell[0], cell[1], cell[2]], dark, false);
                let alpha = (f32::from(cell[3]) * row_fade).round().clamp(0.0, 255.0) as u8;
                *cell = [themed[0], themed[1], themed[2], alpha];
            }
        }
    }

    let built = Arc::new(native);
    let mut guard = rail_grid_cache()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard
        .entry((scene, dark))
        .or_insert_with(|| Arc::clone(&built));
    Some(Arc::clone(entry))
}

/// Rasterizes a `240x426` `RailScene` portrait pixel-art SVG directly at native `1:1` pixel-art
/// dimensions (`240x426`) with smooth top and bottom edge fade.
fn render_rail_scene(scene: RailScene, dark: bool) -> Option<Arc<RenderImage>> {
    let native = rail_themed_grid(scene, dark)?;
    rgba_grid_to_render_image(&native, RAIL_NATIVE_W, RAIL_NATIVE_H)
}

fn render_pixel_dissolve_grid(
    native: &[[u8; 4]],
    grid_w: u32,
    grid_h: u32,
    done: f32,
) -> Option<Arc<RenderImage>> {
    let d = done.clamp(0.20, 1.0);
    let reach = d * d * (3.0 - 2.0 * d);
    let w = grid_w as usize;
    let h = grid_h as usize;
    let max_y = (h.saturating_sub(1).max(1)) as f32;
    let mut frame = vec![[0u8; 4]; native.len()];

    for gy in 0..h {
        let bottom_bias = 0.28 * (1.0 - (gy as f32 / max_y));
        let src_row = &native[gy * w..(gy + 1) * w];
        let dst_row = &mut frame[gy * w..(gy + 1) * w];

        for (gx, (src, dst)) in src_row.iter().zip(dst_row.iter_mut()).enumerate() {
            if src[3] == 0 {
                continue;
            }
            let threshold = 0.72 * pixel_hash_f32(gx as u32, gy as u32) + bottom_bias;
            if threshold <= reach {
                if (reach - threshold) < 0.045 {
                    *dst = [
                        (f32::from(src[0]) * 1.45).round().min(255.0) as u8,
                        (f32::from(src[1]) * 1.45).round().min(255.0) as u8,
                        (f32::from(src[2]) * 1.45).round().min(255.0) as u8,
                        src[3],
                    ];
                } else {
                    *dst = *src;
                }
            }
        }
    }

    rgba_grid_to_render_image(&frame, grid_w, grid_h)
}

fn render_rail_dissolve_frame(scene: RailScene, dark: bool, done: f32) -> Option<Arc<RenderImage>> {
    let native = rail_themed_grid(scene, dark)?;
    render_pixel_dissolve_grid(&native, RAIL_NATIVE_W, RAIL_NATIVE_H, done)
}

fn horizon_themed_grid(scene: HorizonScene, dark: bool) -> Option<Arc<Vec<[u8; 4]>>> {
    {
        let guard = horizon_themed_grid_cache()
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = guard.get(&(scene, dark)) {
            return Some(Arc::clone(existing));
        }
    }

    let _build_guard = SCENE_BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    {
        let guard = horizon_themed_grid_cache()
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = guard.get(&(scene, dark)) {
            return Some(Arc::clone(existing));
        }
    }

    let tree = parse_embedded_svg(scene.svg_bytes())?;
    let src_w = tree.size().width();
    let src_h = tree.size().height();

    let mut native = rasterize_region_rgba(
        &tree,
        0.0,
        0.0,
        src_w,
        src_h,
        HORIZON_NATIVE_W,
        HORIZON_NATIVE_H,
    )?;

    let w = HORIZON_NATIVE_W as usize;
    let h = HORIZON_NATIVE_H as usize;
    let max_y = (h.saturating_sub(1).max(1)) as f32;
    let max_x = (w.saturating_sub(1).max(1)) as f32;

    for gy in 0..h {
        let v = gy as f32 / max_y;
        let top_fade = 0.25 + 0.75 * smoothstep(0.0, 0.16, v);
        let bottom_fade = 1.0 - smoothstep(0.72, 1.0, v);
        let row_fade = top_fade * bottom_fade;

        for (gx, cell) in native[gy * w..(gy + 1) * w].iter_mut().enumerate() {
            if cell[3] == 0 {
                *cell = [0, 0, 0, 0];
            } else {
                let u = gx as f32 / max_x;
                let side_fade = (0.35 + 0.65 * smoothstep(0.0, 0.06, u))
                    * (0.35 + 0.65 * (1.0 - smoothstep(0.94, 1.0, u)));
                let themed = adapt_rgb_for_mode([cell[0], cell[1], cell[2]], dark, false);
                let alpha = (f32::from(cell[3]) * row_fade * side_fade)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                *cell = [themed[0], themed[1], themed[2], alpha];
            }
        }
    }

    let built = Arc::new(native);
    let mut guard = horizon_themed_grid_cache()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard
        .entry((scene, dark))
        .or_insert_with(|| Arc::clone(&built));
    Some(Arc::clone(entry))
}

fn render_horizon_dissolve_frame(
    scene: HorizonScene,
    dark: bool,
    done: f32,
) -> Option<Arc<RenderImage>> {
    let native = horizon_themed_grid(scene, dark)?;
    render_pixel_dissolve_grid(&native, HORIZON_NATIVE_W, HORIZON_NATIVE_H, done)
}

/// Rasterizes a `640x360` `HorizonScene` pixel-art SVG directly at its native `320x180` block grid
/// with smooth edge alpha fade and zero CPU software upscaling.
fn render_horizon_scene(scene: HorizonScene, dark: bool) -> Option<Arc<RenderImage>> {
    let native = horizon_themed_grid(scene, dark)?;
    rgba_grid_to_render_image(&native, HORIZON_NATIVE_W, HORIZON_NATIVE_H)
}

/// Decodes a [`HorizonScene`] SVG and builds its per-pixel animation mask (`lamp` connected patches,
/// `star` seeds, `signal` beacons, `mist` bands, `data-sky`, and `data-water`), matching
/// `studyHorizon()` in `painted-art.tsx`.
fn study_horizon(scene: HorizonScene) -> Option<Arc<StudiedHorizon>> {
    {
        let guard = studied_horizon_cache()
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = guard.get(&scene) {
            return Some(Arc::clone(existing));
        }
    }

    let svg_bytes = scene.svg_bytes();
    let svg_str = std::str::from_utf8(svg_bytes).ok()?;
    let tree = parse_embedded_svg(svg_bytes)?;
    let src_w = tree.size().width();
    let src_h = tree.size().height();

    let base_rgba = rasterize_region_rgba(
        &tree,
        0.0,
        0.0,
        src_w,
        src_h,
        HORIZON_NATIVE_W,
        HORIZON_NATIVE_H,
    )?;

    let rasterize_class = |cls: &str| -> Option<Vec<[u8; 4]>> {
        let sub_svg = svg_only_root_class(svg_str, cls)?;
        let sub_tree = parse_embedded_svg(sub_svg.as_bytes())?;
        rasterize_region_rgba(
            &sub_tree,
            0.0,
            0.0,
            src_w,
            src_h,
            HORIZON_NATIVE_W,
            HORIZON_NATIVE_H,
        )
    };

    let lamps = rasterize_class("lamp");
    let stars = rasterize_class("star");
    let signals = rasterize_class("signal");
    let mists = rasterize_class("mist");

    let w = HORIZON_NATIVE_W as usize;
    let h = HORIZON_NATIVE_H as usize;
    let count = w * h;

    let mut lamp_group_ids = vec![-1_i32; count];
    if let Some(ref lamp_buf) = lamps {
        let mut groups = 0_i32;
        let mut stack = Vec::new();
        for p in 0..count {
            if lamp_group_ids[p] != -1 || lamp_buf[p][3] == 0 {
                continue;
            }
            lamp_group_ids[p] = groups;
            stack.push(p);
            while let Some(q) = stack.pop() {
                let qx = (q % w) as i32;
                let qy = (q / w) as i32;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let nx = qx + dx;
                        let ny = qy + dy;
                        if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                            continue;
                        }
                        let n = (ny as usize) * w + (nx as usize);
                        if lamp_group_ids[n] == -1 && lamp_buf[n][3] > 0 {
                            lamp_group_ids[n] = groups;
                            stack.push(n);
                        }
                    }
                }
            }
            groups += 1;
        }
    }

    let y_scale = HORIZON_NATIVE_H as f32 / src_h.max(1.0);
    let sky_y = svg_root_i32_attr(svg_str, "data-sky")
        .filter(|&v| v > 0)
        .map(|v| ((v as f32 * y_scale).round() as u32).min(HORIZON_NATIVE_H))
        .unwrap_or(HORIZON_NATIVE_H / 2);
    let water_y = svg_root_i32_attr(svg_str, "data-water")
        .filter(|&v| v >= 0)
        .map(|v| (v as f32 * y_scale).round() as u32)
        .filter(|&wy| wy < HORIZON_NATIVE_H);

    let mut masks = vec![HorizonPixelMask::default(); count];
    let mut star_count = 0_u32;

    for (idx, mask) in masks.iter_mut().enumerate() {
        let gid = lamp_group_ids[idx];
        if gid >= 0 {
            mask.lamp_group = (((gid as u32) * 37) % 253 + 1) as u8;
        }
        if stars.as_ref().is_some_and(|buf| buf[idx][3] > 0) {
            star_count = star_count.wrapping_add(1);
            mask.star_seed = ((star_count.wrapping_mul(53)) % 253 + 1) as u8;
        }
        let mut flags = 0_u8;
        if mists.as_ref().is_some_and(|buf| buf[idx][3] > 0) {
            flags |= HORIZON_FLAG_MIST;
        }
        if signals.as_ref().is_some_and(|buf| buf[idx][3] > 0) {
            flags |= HORIZON_FLAG_SIGNAL;
        }
        mask.flags = flags;
    }

    let studied = Arc::new(StudiedHorizon {
        base_rgba,
        masks,
        sky_y,
        water_y,
    });

    let mut guard = studied_horizon_cache()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard.entry(scene).or_insert_with(|| Arc::clone(&studied));
    Some(Arc::clone(entry))
}

/// Renders one periodic frame `frame_idx` (`0..24`) of a [`HorizonScene`]'s live pixel-art ambient
/// loop (water ripples, twinkling stars, flickering warm lights, blinking red signal beacons,
/// and drifting horizon mist wisps).
fn render_horizon_ambient_frame(
    scene: HorizonScene,
    dark: bool,
    frame_idx: usize,
) -> Option<Arc<RenderImage>> {
    let studied = study_horizon(scene)?;
    let w = HORIZON_NATIVE_W as usize;
    let h = HORIZON_NATIVE_H as usize;
    let max_y = (h.saturating_sub(1).max(1)) as f32;
    let max_x = (w.saturating_sub(1).max(1)) as f32;
    let theta = std::f32::consts::TAU
        * ((frame_idx % AMBIENT_LOOP_FRAMES) as f32 / AMBIENT_LOOP_FRAMES as f32);
    let beacon_on = smoothstep(0.25, 0.55, theta.cos());

    let mut native = vec![[0u8; 4]; w * h];

    for gy in 0..h {
        let v = gy as f32 / max_y;
        let top_fade = 0.25 + 0.75 * smoothstep(0.0, 0.16, v);
        let bottom_fade = 1.0 - smoothstep(0.72, 1.0, v);
        let row_fade = top_fade * bottom_fade;

        let is_water_row = studied.water_y.is_some_and(|wy| (gy as u32) >= wy);
        let row_shift = if let Some(wy) = studied.water_y
            && (gy as u32) >= wy
        {
            let depth = ((gy as f32 - wy as f32) / 30.0).clamp(0.0, 1.0);
            let wave = (0.55 + 0.75 * depth) * (gy as f32 * 0.90 + theta + 0.6).sin()
                + 0.325 * (gy as f32 * 0.34 - 2.0 * theta + 0.3).sin();
            (wave.round() as i32).clamp(-1, 1)
        } else {
            0
        };

        let horizon_band = (1.0 - (gy as f32 - studied.sky_y as f32).abs() / 11.0).clamp(0.0, 1.0);
        let dst_row = &mut native[gy * w..(gy + 1) * w];

        for (gx, dst) in dst_row.iter_mut().enumerate() {
            let sx = if row_shift != 0 {
                (gx as i32 + row_shift).clamp(0, w as i32 - 1) as usize
            } else {
                gx
            };
            let src_idx = gy * w + sx;
            let base_px = studied.base_rgba[src_idx];
            if base_px[3] == 0 {
                continue;
            }

            let mask = studied.masks[src_idx];
            let mut light = 1.0_f32;

            if is_water_row {
                let cell_phase = pixel_hash_f32((gx as u32) / 5, gy as u32) * std::f32::consts::TAU;
                light *= 1.0 + 0.085 * (theta + cell_phase).cos();
            }

            if mask.lamp_group > 0 {
                let gseed = pixel_hash_f32(u32::from(mask.lamp_group), 137);
                let phase = gseed * std::f32::consts::TAU;
                let flicker =
                    0.90 + 0.16 * (theta + phase).cos() + 0.05 * (3.0 * theta + phase * 1.7).sin();
                light *= flicker;
            }

            if (mask.flags & HORIZON_FLAG_MIST) != 0 || horizon_band > 0.0 {
                let wisp = (gx as f32 * 0.024 - theta + (gy as f32 * 0.08 + theta).sin() * 1.4)
                    .sin()
                    * (gx as f32 * 0.009 + gy as f32 * 0.03 + theta).cos();
                if (mask.flags & HORIZON_FLAG_MIST) != 0 {
                    light *= 1.0 + (wisp * 4.0).round() * 0.04;
                } else {
                    light *= 1.0 + horizon_band * wisp * 0.045;
                }
            }

            if mask.star_seed > 0 {
                let sseed = pixel_hash_f32(u32::from(mask.star_seed), 73);
                let harmonic = if (mask.star_seed & 1) == 0 { 1.0 } else { 3.0 };
                let raw_twinkle =
                    0.5 + 0.5 * (harmonic * theta + sseed * std::f32::consts::TAU).cos();
                let stepped = (raw_twinkle * 3.0).round() / 3.0;
                light *= 0.36 + 0.68 * stepped;
            }

            if (mask.flags & HORIZON_FLAG_SIGNAL) != 0 {
                light *= 0.22 + (1.16 - 0.22) * beacon_on;
            }

            let lit_rgb = [
                (f32::from(base_px[0]) * light).round().clamp(0.0, 255.0) as u8,
                (f32::from(base_px[1]) * light).round().clamp(0.0, 255.0) as u8,
                (f32::from(base_px[2]) * light).round().clamp(0.0, 255.0) as u8,
            ];
            let themed = adapt_rgb_for_mode(lit_rgb, dark, false);
            let u = gx as f32 / max_x;
            let side_fade = (0.35 + 0.65 * smoothstep(0.0, 0.06, u))
                * (0.35 + 0.65 * (1.0 - smoothstep(0.94, 1.0, u)));
            let alpha = (f32::from(base_px[3]) * row_fade * side_fade)
                .round()
                .clamp(0.0, 255.0) as u8;
            *dst = [themed[0], themed[1], themed[2], alpha];
        }
    }

    rgba_grid_to_render_image(&native, HORIZON_NATIVE_W, HORIZON_NATIVE_H)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use gpui_kit::RenderImage;

    use super::{
        AMBIENT_LOOP_FRAMES, ART_SVG_PARSE_CALLS, ArtCacheKey, CacheLookup, DAILY_GRID_H,
        DAILY_GRID_W, DailyScene, HAZE_GRID_H, HAZE_GRID_W, HORIZON_NATIVE_H, HORIZON_NATIVE_W,
        HorizonScene, IN_FLIGHT, PaintedArtKind, RAIL_BACKDROP_HEIGHT_PX, RAIL_NATIVE_H,
        RAIL_NATIVE_W, RailScene, art_cache, daily_ambient_frame, daily_art_image,
        daily_reveal_image, horizon_ambient_frame, horizon_art_image, lay_strokes,
        lookup_or_spawn_art, project_hash, rail_art_image, render_rail_dissolve_frame,
    };

    fn assert_valid_faded_art(
        image: &Arc<RenderImage>,
        expected_w: u32,
        expected_h: u32,
        block_scale: u32,
        min_coverage_divisor: usize,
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
            non_transparent > (expected_w as usize) * (expected_h as usize) / min_coverage_divisor,
            "{label}: expected rich pixel coverage, got {non_transparent} pixels"
        );

        // Lower-middle band (60% down, across skyline/water/strokes) must be visible,
        // while the bottom-most row fades smoothly to alpha 0.
        let sample_y = ((expected_h as usize) * 3) / 5;
        let sample_row = &bytes[sample_y * stride..(sample_y + 1) * stride];
        let sample_alpha_sum: u64 = sample_row
            .as_chunks::<4>()
            .0
            .iter()
            .map(|px| u64::from(px[3]))
            .sum();
        assert!(
            sample_alpha_sum > 0,
            "{label}: focal scanline should have visible alpha"
        );

        let near_bottom_y = (expected_h as usize) - (block_scale as usize) * 2;
        let near_bottom_row = &bytes[near_bottom_y * stride..(near_bottom_y + 1) * stride];
        let near_bottom_alpha_sum: u64 = near_bottom_row
            .as_chunks::<4>()
            .0
            .iter()
            .map(|px| u64::from(px[3]))
            .sum();
        assert!(
            near_bottom_alpha_sum < sample_alpha_sum,
            "{label}: near-bottom row alpha ({near_bottom_alpha_sum}) must fade below focal row ({sample_alpha_sum})"
        );

        let last_y = (expected_h as usize) - 1;
        let bottom_row = &bytes[last_y * stride..(last_y + 1) * stride];
        assert!(
            bottom_row.as_chunks::<4>().0.iter().all(|px| px[3] == 0),
            "{label}: bottom edge row must fade completely to alpha 0"
        );

        // Verify exact nearest-neighbor `block_scale x block_scale` pixel block uniformity.
        let block = block_scale as usize;
        let sample_bx = (expected_w as usize / block) / 2;
        let sample_by = ((expected_h as usize / block) * 3) / 5;
        let origin_idx = (sample_by * block) * stride + (sample_bx * block) * 4;
        let origin_px = &bytes[origin_idx..origin_idx + 4];
        for dy in 0..block {
            for dx in 0..block {
                let idx = (sample_by * block + dy) * stride + (sample_bx * block + dx) * 4;
                assert_eq!(
                    &bytes[idx..idx + 4],
                    origin_px,
                    "{label}: nearest-neighbor {block}x{block} block must have uniform BGRA pixels"
                );
            }
        }
    }

    #[test]
    fn monet_lay_strokes_is_deterministic_and_levels_out_on_water() {
        let a = lay_strokes(492.0, 280.0, DailyScene::Haze.brush(), 1.0);
        let b = lay_strokes(492.0, 280.0, DailyScene::Haze.brush(), 1.0);
        assert_eq!(a.len(), b.len());
        assert!(a.len() > 3_000, "expected thousands of Monet brush strokes");
        for (sa, sb) in a.iter().zip(b.iter()) {
            assert_eq!(sa.x.to_bits(), sb.x.to_bits());
            assert_eq!(sa.y.to_bits(), sb.y.to_bits());
            assert_eq!(sa.tilt.to_bits(), sb.tilt.to_bits());
            assert_eq!(sa.tint.to_bits(), sb.tint.to_bits());
        }

        let sunrise_strokes = lay_strokes(1280.0, 512.0, DailyScene::Sunrise.brush(), 0.58);
        for s in &sunrise_strokes {
            if s.y / 512.0 > 0.58 {
                assert!(
                    s.tilt.abs() <= 0.060_001,
                    "water strokes below data-level must lie nearly level, got tilt {}",
                    s.tilt
                );
            }
        }
    }

    #[test]
    fn haze_backdrop_renders_at_246x140_with_bottom_45_percent_fade() {
        assert_eq!(RAIL_BACKDROP_HEIGHT_PX, 140.0);
        assert_eq!((HAZE_GRID_W, HAZE_GRID_H), (246, 140));
        for dark in [true, false] {
            let label = format!("haze:dark={dark}");
            let img_first =
                daily_art_image(DailyScene::Haze, dark).expect("haze image must render");
            assert_valid_faded_art(&img_first, HAZE_GRID_W, HAZE_GRID_H, 1, 3, &label);

            let bytes = img_first.as_bytes(0).expect("haze bytes");
            let stride = (HAZE_GRID_W as usize) * 4;
            // Top scanline behind traffic lights and "Beep" must be fully opaque (`alpha == 255`).
            let top_row = &bytes[..stride];
            assert!(
                top_row.as_chunks::<4>().0.iter().all(|px| px[3] == 255),
                "{label}: top haze scanline should have full 255 alpha before outer layer opacity"
            );

            let img_cached = daily_art_image(DailyScene::Haze, dark).expect("cached haze image");
            assert!(Arc::ptr_eq(&img_first, &img_cached));
        }
    }

    #[test]
    fn all_five_rail_scenes_parse_rasterize_at_native_240x426_and_cache() {
        assert_eq!((RAIL_NATIVE_W, RAIL_NATIVE_H), (240, 426));

        for scene in RailScene::ALL {
            for dark in [true, false] {
                let label = format!("rail:{}:dark={dark}", scene.slug());
                let img_first =
                    rail_art_image(scene, dark).unwrap_or_else(|| panic!("{label} failed"));
                assert_valid_faded_art(&img_first, RAIL_NATIVE_W, RAIL_NATIVE_H, 1, 20, &label);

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
    fn all_five_daily_scenes_parse_paint_monet_strokes_fade_and_cache() {
        assert_eq!((DAILY_GRID_W, DAILY_GRID_H), (320, 128));
        for scene in DailyScene::ALL {
            let (expected_w, expected_h) = if scene == DailyScene::Haze {
                (HAZE_GRID_W, HAZE_GRID_H)
            } else {
                (DAILY_GRID_W, DAILY_GRID_H)
            };

            for dark in [true, false] {
                let label = format!("daily:{}:dark={dark}", scene.slug());
                let img_first =
                    daily_art_image(scene, dark).unwrap_or_else(|| panic!("{label} failed"));
                assert_valid_faded_art(&img_first, expected_w, expected_h, 1, 3, &label);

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
    fn all_thirteen_horizon_scenes_parse_rasterize_at_native_320x180_and_cache() {
        assert_eq!((HORIZON_NATIVE_W, HORIZON_NATIVE_H), (320, 180));

        for scene in HorizonScene::ALL {
            for dark in [true, false] {
                let label = format!("horizon:{}:dark={dark}", scene.slug());
                let img_first =
                    horizon_art_image(scene, dark).unwrap_or_else(|| panic!("{label} failed"));
                assert_valid_faded_art(
                    &img_first,
                    HORIZON_NATIVE_W,
                    HORIZON_NATIVE_H,
                    1,
                    25,
                    &label,
                );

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

    #[test]
    fn rwlock_art_cache_hits_return_shared_arc_with_zero_svg_reparsing() {
        use std::sync::atomic::Ordering;

        let haze = daily_art_image(DailyScene::Haze, true).expect("haze");
        let horizon = horizon_art_image(HorizonScene::Harbor, true).expect("harbor");
        let rail = rail_art_image(RailScene::Sunrise, true).expect("rail sunrise");

        let before = ART_SVG_PARSE_CALLS.load(Ordering::Relaxed);
        for _ in 0..32 {
            assert!(Arc::ptr_eq(
                &haze,
                &daily_art_image(DailyScene::Haze, true).expect("haze hit")
            ));
            assert!(Arc::ptr_eq(
                &horizon,
                &horizon_art_image(HorizonScene::Harbor, true).expect("harbor hit")
            ));
            assert!(Arc::ptr_eq(
                &rail,
                &rail_art_image(RailScene::Sunrise, true).expect("rail hit")
            ));
        }
        assert_eq!(ART_SVG_PARSE_CALLS.load(Ordering::Relaxed), before);
    }

    fn count_painted_pixels(image: &RenderImage) -> usize {
        image
            .as_bytes(0)
            .expect("frame 0 bytes")
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 0 && (px[0] > 0 || px[1] > 0 || px[2] > 0))
            .count()
    }

    #[test]
    fn project_rail_scene_for_beep_renders_rich_portrait_pixel_art() {
        let scene = RailScene::for_key("flashmind-labs/beep");
        let img = rail_art_image(scene, true).expect("project rail art must render");
        let size = img.size(0);
        let w = i32::from(size.width);
        let h = i32::from(size.height);
        assert_eq!(
            (w, h),
            (240, 426),
            "expected native portrait pixel-art dimensions"
        );
        assert!(h > w, "rail art must be portrait");

        let bytes = img.as_bytes(0).expect("rail art pixel bytes");
        let mut distinct_rgb = std::collections::HashSet::new();
        let mut min_lum = u32::MAX;
        let mut max_lum = 0_u32;
        let mut non_empty = 0_usize;

        for &[b, g, r, a] in bytes.as_chunks::<4>().0 {
            if a >= 32 {
                non_empty += 1;
                distinct_rgb.insert([r / 8, g / 8, b / 8]);
                let lum = u32::from(r) * 3 + u32::from(g) * 6 + u32::from(b);
                min_lum = min_lum.min(lum);
                max_lum = max_lum.max(lum);
            }
        }

        assert!(non_empty > 10_000, "expected non-empty portrait pixel art");
        assert!(
            distinct_rgb.len() >= 12,
            "expected rich multi-color palette variance, got {} quantized colors",
            distinct_rgb.len()
        );
        assert!(
            max_lum.saturating_sub(min_lum) > 800,
            "expected wide tonal contrast across portrait scene"
        );

        let dissolve_start =
            render_rail_dissolve_frame(scene, true, 0.24).expect("initial dissolve frame");
        let dissolve_mid =
            render_rail_dissolve_frame(scene, true, 0.60).expect("mid dissolve frame");
        let c_start = count_painted_pixels(&dissolve_start);
        let c_mid = count_painted_pixels(&dissolve_mid);
        let c_full = count_painted_pixels(&img);
        assert!(
            c_start > 0 && c_start < c_mid && c_mid < c_full,
            "rail pixel dissolve must progress monotonically: {c_start} -> {c_mid} -> {c_full}"
        );
    }

    #[test]
    fn horizon_ambient_loop_frames_animate_water_stars_lights_and_beacons() {
        let expected_w = HORIZON_NATIVE_W as i32;
        let expected_h = HORIZON_NATIVE_H as i32;

        for scene in [
            HorizonScene::Harbor,
            HorizonScene::Bridge,
            HorizonScene::for_project("flashmind-labs/beep"),
        ] {
            let f0 = horizon_ambient_frame(scene, true, 0).expect("horizon frame 0");
            let f12 = horizon_ambient_frame(scene, true, 12).expect("horizon frame 12");
            let f0_cached =
                horizon_ambient_frame(scene, true, AMBIENT_LOOP_FRAMES).expect("wrapped frame 0");

            assert!(
                Arc::ptr_eq(&f0, &f0_cached),
                "24-frame cyclic loop must wrap and hit cached frame 0 in O(1)"
            );
            assert_eq!(f0.size(0), f12.size(0));
            assert_eq!(i32::from(f0.size(0).width), expected_w);
            assert_eq!(i32::from(f0.size(0).height), expected_h);

            assert!(count_painted_pixels(&f0) > 2_500);
            assert!(count_painted_pixels(&f12) > 2_500);

            let b0 = f0.as_bytes(0).expect("f0 bytes");
            let b12 = f12.as_bytes(0).expect("f12 bytes");
            let differing_pixels = b0
                .as_chunks::<4>()
                .0
                .iter()
                .zip(b12.as_chunks::<4>().0.iter())
                .filter(|(a, b)| a != b)
                .count();
            assert!(
                differing_pixels > 20,
                "horizon {} frame 0 vs frame 12 must animate water/stars/lights/beacons, got {differing_pixels} changed pixels",
                scene.slug()
            );
        }
    }

    #[test]
    fn daily_scene_stroke_reveal_progresses_monotonically_to_full_painting() {
        for scene in DailyScene::ROTATION {
            let p25 = daily_reveal_image(scene, true, 0.25).expect("reveal 0.25");
            let p60 = daily_reveal_image(scene, true, 0.60).expect("reveal 0.60");
            let p100 = daily_reveal_image(scene, true, 1.0).expect("reveal 1.0");

            let c25 = count_painted_pixels(&p25);
            let c60 = count_painted_pixels(&p60);
            let c100 = count_painted_pixels(&p100);

            assert!(
                c25 > 0 && c25 < c60 && c60 < c100,
                "daily:{} stroke reveal must increase painted pixels monotonically: 0.25={c25}, 0.60={c60}, 1.0={c100}",
                scene.slug()
            );

            let amb0 = daily_ambient_frame(scene, true, 0).expect("daily ambient 0");
            let amb12 = daily_ambient_frame(scene, true, 12).expect("daily ambient 12");
            assert_eq!(amb0.size(0), amb12.size(0));
            assert_eq!(i32::from(amb0.size(0).width), DAILY_GRID_W as i32);
            assert_eq!(i32::from(amb0.size(0).height), DAILY_GRID_H as i32);
            assert_ne!(
                amb0.as_bytes(0),
                amb12.as_bytes(0),
                "daily:{} ambient shimmer frames 0 and 12 must differ",
                scene.slug()
            );
        }
    }

    #[test]
    fn non_blocking_cache_miss_spawns_background_bake_and_settles_at_native_sizes() {
        let key = ArtCacheKey::Reveal(PaintedArtKind::Daily(DailyScene::Sunrise), true, 3);
        art_cache()
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&key);

        let t0 = Instant::now();
        let first = lookup_or_spawn_art(key, false);
        let call_elapsed = t0.elapsed();
        assert!(
            call_elapsed < Duration::from_millis(5),
            "non-blocking lookup_or_spawn_art took {call_elapsed:?}"
        );
        assert!(
            matches!(first, CacheLookup::InFlight | CacheLookup::Hit(_)),
            "cold miss must spawn background bake without failing"
        );

        // Concurrent lookup for the same key must deduplicate without blocking.
        let second = lookup_or_spawn_art(key, false);
        assert!(matches!(
            second,
            CacheLookup::InFlight | CacheLookup::Hit(_)
        ));

        // Wait for background thread to complete and clear IN_FLIGHT.
        let deadline = Instant::now() + Duration::from_secs(3);
        let baked = loop {
            match lookup_or_spawn_art(key, true) {
                CacheLookup::Hit(img) => break img,
                CacheLookup::InFlight => {
                    assert!(
                        Instant::now() < deadline,
                        "background art bake did not finish within deadline"
                    );
                    std::thread::yield_now();
                }
                CacheLookup::Failed => panic!("background art bake failed"),
            }
        };

        assert!(
            !IN_FLIGHT
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains(&key),
            "completed background bake must clear IN_FLIGHT so animation frames stop"
        );
        assert_eq!(
            (
                i32::from(baked.size(0).width),
                i32::from(baked.size(0).height)
            ),
            (320, 128)
        );
    }

    #[test]
    fn haze_art_stays_completely_static() {
        assert!(!DailyScene::Haze.is_animated());
        assert!(!DailyScene::Haze.has_ambient_loop());
        assert!(!PaintedArtKind::Haze.is_animated());
        assert!(!PaintedArtKind::Haze.has_ambient_loop());
        assert!(!PaintedArtKind::Daily(DailyScene::Haze).is_animated());

        for scene in RailScene::ALL {
            assert!(scene.is_animated());
            assert!(!scene.has_ambient_loop());
            assert!(PaintedArtKind::Rail(scene).is_animated());
            assert!(!PaintedArtKind::Rail(scene).has_ambient_loop());
        }

        for scene in HorizonScene::ALL {
            assert!(scene.is_animated());
            assert!(scene.has_ambient_loop());
            assert!(PaintedArtKind::Horizon(scene).is_animated());
            assert!(PaintedArtKind::Horizon(scene).has_ambient_loop());
        }

        for scene in DailyScene::ROTATION {
            assert!(scene.is_animated());
            assert!(scene.has_ambient_loop());
            assert!(PaintedArtKind::Daily(scene).is_animated());
            assert!(PaintedArtKind::Daily(scene).has_ambient_loop());
        }
    }

    #[test]
    fn low_fps_ambient_pacing_and_background_ambient_bake_settle_cleanly() {
        use super::{AMBIENT_LOOP_DURATION_MS, AMBIENT_MAX_FPS};

        const {
            assert!(AMBIENT_MAX_FPS <= 4.0);
            assert!(AMBIENT_LOOP_DURATION_MS / (AMBIENT_LOOP_FRAMES as u64) >= 240);
        }

        let key = ArtCacheKey::HorizonAmbient(HorizonScene::Harbor, true, 5);
        art_cache()
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&key);

        let first = lookup_or_spawn_art(key, false);
        assert!(matches!(first, CacheLookup::InFlight | CacheLookup::Hit(_)));

        let deadline = Instant::now() + Duration::from_secs(3);
        let baked = loop {
            match lookup_or_spawn_art(key, false) {
                CacheLookup::Hit(img) => break img,
                CacheLookup::InFlight => {
                    assert!(
                        Instant::now() < deadline,
                        "background ambient art bake did not finish within deadline"
                    );
                    std::thread::yield_now();
                }
                CacheLookup::Failed => panic!("background ambient art bake failed"),
            }
        };

        assert_eq!(
            (
                i32::from(baked.size(0).width),
                i32::from(baked.size(0).height)
            ),
            (HORIZON_NATIVE_W as i32, HORIZON_NATIVE_H as i32)
        );
    }
}
