//! Native right-dock device mirror pane (`DeviceMirrorPane`) for viewing and driving
//! Android emulators and iOS simulators.
//!
//! Renders a `34px` Linear-dark hairline toolbar (`#131416`, `#212226` bottom border)
//! with device selector picker, `"on"` / `"off"` power state chip, `Boot` / `Shut down`
//! and `Screenshot` actions, an aspect-fitted `RenderImage` screen mirror inside a crisp
//! device frame on a `#0b0c0e` stage canvas with normalized `[0.0, 1.0]` click-to-tap
//! coordinates, and a `.agdevkeys` hardware controls bar (`Home`, `Back`, `Power`).

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, OnceLock, RwLock};

use anyhow::{Context as _, Result};
use beep_controller::{DeviceKind, DeviceSummary};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, Bounds, ClickEvent, Context, ElementId, EventEmitter, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseUpEvent,
    ParentElement as _, Pixels, Render, RenderImage, Rgba, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, img, px, rgb,
};

use crate::icons::{self, UiGlyph};
use crate::theme::{BeepPalette, RADIUS_MD, RADIUS_SM, RADIUS_XS, mono_font, sans_font};

/// Fixed Linear-dark hairline header height for the device mirror pane (`34px`).
pub const DEVICE_TOOLBAR_HEIGHT_PX: f32 = 34.0;

/// Compact single-line height for device list rows (`26px`).
const DEVICE_ROW_HEIGHT_PX: f32 = 26.0;

/// Quiet hairline action button height (`24px`).
const ACTION_CONTROL_HEIGHT_PX: f32 = 24.0;

/// Bottom hardware button and metadata bar height (`32px`).
const DEVICE_FOOTER_HEIGHT_PX: f32 = 32.0;

/// Padding around the mirrored device screen inside the `#0b0c0e` frame canvas.
const STAGE_PADDING_PX: f32 = 16.0;

/// Extra bezel clearance around the inner screen surface (`6px` per side).
const DEVICE_BEZEL_INSET_PX: f32 = 6.0;

/// Default stage viewport dimensions before the first GPUI prepaint pass.
const DEFAULT_STAGE_SIZE: (f32, f32) = (380.0, 568.0);

/// Crisp Linear-dark header surface (`#131416`).
const DARK_HEADER_HEX: u32 = 0x131416;

/// Crisp Linear-dark hairline border (`#212226`).
const DARK_HAIRLINE_HEX: u32 = 0x212226;

/// Crisp Linear-dark `--deep` frame canvas (`#0b0c0e`).
const DARK_CANVAS_HEX: u32 = 0x0B0C0E;

/// Crisp Linear-dark device chassis bezel surface (`#16181d`).
const DARK_BEZEL_HEX: u32 = 0x16181D;

// Exact device hardware & tab SVG marks from `f53195ef8^:apps/desktop/src/ui/icons.tsx`.
const SVG_PANE_DEVICE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round"><rect x="7" y="3" width="10" height="18" rx="2"/><path d="M11 18h2"/></svg>"##;
const SVG_DEV_HOME: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2"><circle cx="12" cy="12" r="7"/></svg>"##;
const SVG_DEV_BACK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linejoin="round"><path d="M16 5L7 12l9 7z"/></svg>"##;
const SVG_DEV_POWER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round"><path d="M12 3v8M6.3 7.3a8 8 0 1 0 11.4 0"/></svg>"##;
const SVG_DEV_SCREENSHOT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 8V6a2 2 0 0 1 2-2h2M16 4h2a2 2 0 0 1 2 2v2M20 16v2a2 2 0 0 1-2 2h-2M8 20H6a2 2 0 0 1-2-2v-2"/><circle cx="12" cy="12" r="3"/></svg>"##;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum DeviceGlyph {
    Phone,
    Home,
    Back,
    Power,
    Screenshot,
}

impl DeviceGlyph {
    const fn svg_bytes(self) -> &'static [u8] {
        match self {
            Self::Phone => SVG_PANE_DEVICE,
            Self::Home => SVG_DEV_HOME,
            Self::Back => SVG_DEV_BACK,
            Self::Power => SVG_DEV_POWER,
            Self::Screenshot => SVG_DEV_SCREENSHOT,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct DeviceIconCacheKey {
    glyph: DeviceGlyph,
    raster_px: u32,
    color_rgba: u32,
}

static DEVICE_ICON_CACHE: OnceLock<RwLock<HashMap<DeviceIconCacheKey, Arc<RenderImage>>>> =
    OnceLock::new();

fn render_device_glyph(glyph: DeviceGlyph, size_px: f32, color: Hsla) -> AnyElement {
    if let Some(rendered) = cached_device_glyph_image(glyph, size_px, color) {
        img(rendered)
            .w(px(size_px))
            .h(px(size_px))
            .flex_shrink_0()
            .into_any_element()
    } else {
        div()
            .w(px(size_px))
            .h(px(size_px))
            .flex_shrink_0()
            .into_any_element()
    }
}

fn cached_device_glyph_image(
    glyph: DeviceGlyph,
    size_px: f32,
    color: Hsla,
) -> Option<Arc<RenderImage>> {
    let raster_px = if size_px.is_finite() && size_px > 0.0 {
        ((size_px * 2.0).round() as u32).clamp(2, 256)
    } else {
        28
    };
    let rgba = Rgba::from(color);
    let tint = [
        (rgba.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba.a.clamp(0.0, 1.0) * 255.0).round() as u8,
    ];
    let key = DeviceIconCacheKey {
        glyph,
        raster_px,
        color_rgba: u32::from_be_bytes(tint),
    };

    let cache = DEVICE_ICON_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    {
        let guard = cache
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(hit) = guard.get(&key) {
            return Some(Arc::clone(hit));
        }
    }

    let options = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(glyph.svg_bytes(), &options).ok()?;
    let src_w = tree.size().width();
    let src_h = tree.size().height();
    if !(src_w > 0.0 && src_h > 0.0) {
        return None;
    }

    let mut pixmap = resvg::tiny_skia::Pixmap::new(raster_px, raster_px)?;
    let scale = (raster_px as f32 / src_w).min(raster_px as f32 / src_h);
    let offset_x = (raster_px as f32 - src_w * scale) * 0.5;
    let offset_y = (raster_px as f32 - src_h * scale) * 0.5;
    let transform =
        resvg::tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, offset_x, offset_y);
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    let mut raw = pixmap.take();
    let [tr, tg, tb, ta] = tint;
    for px_bytes in raw.as_chunks_mut::<4>().0 {
        let mask_a = u32::from(px_bytes[3]);
        let out_a = ((mask_a * u32::from(ta) + 127) / 255) as u8;
        if out_a == 0 {
            *px_bytes = [0, 0, 0, 0];
        } else {
            *px_bytes = [tb, tg, tr, out_a];
        }
    }

    let buffer = image::RgbaImage::from_raw(raster_px, raster_px, raw)?;
    let rendered = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
    let mut guard = cache
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard.entry(key).or_insert_with(|| Arc::clone(&rendered));
    Some(Arc::clone(entry))
}

#[derive(Clone, Copy)]
enum ActionIcon {
    Ui(UiGlyph, f32),
    Device(DeviceGlyph, f32),
}

/// Self-contained summary of a simulator or emulator available on a local or mesh machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevicePaneItem {
    pub id: String,
    pub name: String,
    pub machine_id: String,
    pub machine_name: String,
    pub platform_label: String,
    pub booted: bool,
}

impl From<&DeviceSummary> for DevicePaneItem {
    fn from(summary: &DeviceSummary) -> Self {
        let platform_label = summary
            .os_version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| match summary.kind {
                DeviceKind::IosSimulator => "iOS Simulator".to_owned(),
                DeviceKind::AndroidEmulator => "Android Emulator".to_owned(),
                DeviceKind::PhysicalDevice => "Physical Device".to_owned(),
            });

        Self {
            id: summary.id.clone(),
            name: summary.name.clone(),
            machine_id: summary.machine_id.clone(),
            machine_name: summary.machine_name.clone(),
            platform_label,
            booted: summary.booted,
        }
    }
}

impl From<DeviceSummary> for DevicePaneItem {
    fn from(summary: DeviceSummary) -> Self {
        Self::from(&summary)
    }
}

/// Decodes encoded PNG/JPEG/WebP device screenshot bytes into a straight-BGRA8 GPUI [`RenderImage`].
pub fn decode_frame_render_image(bytes: &[u8]) -> Result<Arc<RenderImage>> {
    let decoded =
        image::load_from_memory(bytes).context("failed to decode device screenshot image")?;
    let mut bgra = decoded.into_rgba8();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Ok(Arc::new(RenderImage::new([image::Frame::new(bgra)])))
}

/// Events emitted by [`DeviceMirrorPane`] to the parent workspace/controller.
#[derive(Debug, Clone, PartialEq)]
pub enum DevicePaneEvent {
    Refresh,
    Boot(String),
    Shutdown(String),
    Swipe {
        device_id: String,
        start: (f32, f32),
        end: (f32, f32),
    },
    Screenshot(String),
    Tap {
        device_id: String,
        nx: f32,
        ny: f32,
    },
    Paste {
        machine_id: String,
        device_id: String,
    },
    SelectionChanged,
    PressHome(String),
    PressBack(String),
    Close,
}

/// Clamps a normalized coordinate into `0.0..=1.0`, mapping `NaN` to `0.0` and normalizing `-0.0`.
pub fn clamp_normalized_coord(value: f32) -> f32 {
    if value.is_nan() {
        return 0.0;
    }
    let clamped = value.clamp(0.0, 1.0);
    if clamped == 0.0 { 0.0 } else { clamped }
}

/// Converts local pixel offsets `(local_x, local_y)` within a `width x height` image rectangle
/// into normalized `(nx, ny)` tap coordinates clamped to `0.0..=1.0`.
///
/// Returns `None` when `width` or `height` is non-positive or non-finite, or when either click
/// coordinate is `NaN`.
pub fn normalize_tap_coordinates(
    local_x: f32,
    local_y: f32,
    width: f32,
    height: f32,
) -> Option<(f32, f32)> {
    if !width.is_finite()
        || !height.is_finite()
        || width <= 0.0
        || height <= 0.0
        || local_x.is_nan()
        || local_y.is_nan()
    {
        return None;
    }

    let nx = clamp_normalized_coord(local_x / width);
    let ny = clamp_normalized_coord(local_y / height);
    Some((nx, ny))
}

/// Converts window-space click coordinates `(click_x, click_y)` against an element rectangle
/// `(origin_x, origin_y, width, height)` into normalized `0.0..=1.0` tap coordinates.
pub fn normalize_tap_in_bounds(
    click_x: f32,
    click_y: f32,
    origin_x: f32,
    origin_y: f32,
    width: f32,
    height: f32,
) -> Option<(f32, f32)> {
    if !origin_x.is_finite() || !origin_y.is_finite() {
        return None;
    }
    normalize_tap_coordinates(click_x - origin_x, click_y - origin_y, width, height)
}

/// Computes aspect-preserving display dimensions `(width, height)` fitting an `image_width x image_height`
/// screenshot inside `(max_width, max_height)`.
pub fn fit_screenshot_dimensions(
    image_width: u32,
    image_height: u32,
    max_width: f32,
    max_height: f32,
) -> Option<(f32, f32)> {
    if image_width == 0
        || image_height == 0
        || !max_width.is_finite()
        || !max_height.is_finite()
        || max_width <= 0.0
        || max_height <= 0.0
    {
        return None;
    }

    let src_w = image_width as f32;
    let src_h = image_height as f32;
    let scale = (max_width / src_w).min(max_height / src_h);
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }

    Some(((src_w * scale).max(1.0), (src_h * scale).max(1.0)))
}

/// Native GPUI right-dock pane for viewing and controlling Android emulators and iOS simulators.
pub struct DeviceMirrorPane {
    open: bool,
    devices: Vec<DevicePaneItem>,
    selected_device_id: Option<String>,
    list_expanded: bool,
    screenshot: Option<Arc<RenderImage>>,
    status_note: Option<String>,
    gesture_start: Option<(String, f32, f32)>,
    last_tap: Option<(f32, f32)>,
    viewport_size: (f32, f32),
    image_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl Default for DeviceMirrorPane {
    fn default() -> Self {
        Self::new()
    }
}

impl EventEmitter<DevicePaneEvent> for DeviceMirrorPane {}

impl DeviceMirrorPane {
    /// Creates a closed device mirror pane with no loaded screenshot buffer.
    pub fn new() -> Self {
        Self {
            open: false,
            devices: Vec::new(),
            selected_device_id: None,
            list_expanded: false,
            screenshot: None,
            status_note: None,
            gesture_start: None,
            last_tap: None,
            viewport_size: DEFAULT_STAGE_SIZE,
            image_bounds: Rc::new(Cell::new(None)),
        }
    }

    /// Creates an open device mirror pane populated with `devices`.
    pub fn with_devices(devices: Vec<DevicePaneItem>) -> Self {
        let mut pane = Self::new();
        pane.open = true;
        pane.apply_devices_list(devices);
        pane
    }

    /// True while the device mirror pane is open.
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// Opens the pane and notifies GPUI.
    pub fn open(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            self.open = true;
            cx.notify();
        }
    }

    /// Closes the pane, releases the screenshot buffer, and emits [`DevicePaneEvent::Close`].
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.list_expanded = false;
        self.screenshot = None;
        self.image_bounds.set(None);
        self.last_tap = None;
        self.status_note = None;
        cx.emit(DevicePaneEvent::Close);
        cx.notify();
    }

    /// Current list of known devices across machines.
    pub fn devices(&self) -> &[DevicePaneItem] {
        &self.devices
    }

    /// Currently selected device item, if one exists.
    pub fn selected_device(&self) -> Option<&DevicePaneItem> {
        let id = self.selected_device_id.as_deref()?;
        self.devices.iter().find(|d| d.id == id)
    }

    /// Currently selected device identifier, if any.
    pub fn selected_device_id(&self) -> Option<&str> {
        self.selected_device_id.as_deref()
    }

    /// Updates the device catalog while keeping the current selection valid (preferring a booted
    /// device when selecting a default).
    pub fn set_devices(&mut self, devices: Vec<DevicePaneItem>, cx: &mut Context<Self>) {
        let prev_id = self.selected_device_id.clone();
        self.apply_devices_list(devices);
        if self.selected_device_id != prev_id {
            self.screenshot = None;
            self.image_bounds.set(None);
            self.last_tap = None;
        }
        cx.notify();
    }

    /// Selects a specific device by `device_id`.
    pub fn select_device(&mut self, device_id: impl Into<String>, cx: &mut Context<Self>) {
        let target = device_id.into();
        self.list_expanded = false;
        if self.selected_device_id.as_deref() == Some(target.as_str()) {
            cx.notify();
            return;
        }
        if self.devices.iter().any(|d| d.id == target) {
            self.selected_device_id = Some(target);
            cx.emit(DevicePaneEvent::SelectionChanged);
            self.screenshot = None;
            self.image_bounds.set(None);
            self.last_tap = None;
            self.status_note = None;
            cx.notify();
        }
    }

    /// Cycles the active device selection to the next known device, or requests a refresh
    /// when the device list is empty.
    pub fn cycle_device(&mut self, cx: &mut Context<Self>) {
        if self.devices.is_empty() {
            cx.emit(DevicePaneEvent::Refresh);
            return;
        }

        let next_idx = self
            .selected_device_id
            .as_deref()
            .and_then(|id| self.devices.iter().position(|d| d.id == id))
            .map(|idx| (idx + 1) % self.devices.len())
            .unwrap_or(0);

        let next_id = self.devices[next_idx].id.clone();
        if self.selected_device_id.as_deref() != Some(next_id.as_str()) {
            self.selected_device_id = Some(next_id);
            cx.emit(DevicePaneEvent::SelectionChanged);
            self.screenshot = None;
            self.image_bounds.set(None);
            self.last_tap = None;
            cx.notify();
        }
    }

    /// Replaces or clears the latest mirrored screenshot for the selected device.
    pub fn set_screenshot(&mut self, image: Option<Arc<RenderImage>>, cx: &mut Context<Self>) {
        self.screenshot = image;
        if self.screenshot.is_none() {
            self.image_bounds.set(None);
        }
        cx.notify();
    }

    /// Updates the screenshot only when `device_id` matches the currently selected device.
    pub fn set_device_screenshot(
        &mut self,
        device_id: &str,
        image: Arc<RenderImage>,
        cx: &mut Context<Self>,
    ) {
        if self.selected_device_id.as_deref() == Some(device_id) {
            self.screenshot = Some(image);
            self.status_note = None;
            cx.notify();
        }
    }

    /// Latest rendered screenshot buffer, if available.
    pub fn screenshot(&self) -> Option<&Arc<RenderImage>> {
        self.screenshot.as_ref()
    }

    /// Sets or clears an informational or error status line (such as `"Booting simulator..."`).
    pub fn set_status_note(&mut self, note: Option<String>, cx: &mut Context<Self>) {
        self.status_note = note.filter(|s| !s.trim().is_empty());
        cx.notify();
    }

    /// Current status or error message, if any.
    pub fn status_note(&self) -> Option<&str> {
        self.status_note.as_deref()
    }

    /// Last normalized `(nx, ny)` tap emitted by a click on the screenshot.
    pub const fn last_tap(&self) -> Option<(f32, f32)> {
        self.last_tap
    }

    /// Emits [`DevicePaneEvent::Refresh`].
    pub fn request_refresh(&mut self, cx: &mut Context<Self>) {
        cx.emit(DevicePaneEvent::Refresh);
    }

    /// Emits [`DevicePaneEvent::Boot`] for the active device when one is selected.
    pub fn request_boot(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_device_id.clone() {
            if let Some(dev) = self.devices.iter().find(|d| d.id == id) {
                self.status_note = Some(format!("Booting {}...", dev.name));
            }
            cx.emit(DevicePaneEvent::Boot(id));
            cx.notify();
        }
    }

    pub fn request_shutdown(&mut self, cx: &mut Context<Self>) {
        if let Some(device) = self.selected_device().filter(|d| d.booted) {
            cx.emit(DevicePaneEvent::Shutdown(device.id.clone()));
        }
    }

    /// Emits [`DevicePaneEvent::Screenshot`] for the active device when one is selected.
    pub fn request_screenshot(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_device_id.clone() {
            cx.emit(DevicePaneEvent::Screenshot(id));
        }
    }

    /// Emits [`DevicePaneEvent::PressHome`] for the active booted device.
    pub fn press_home(&mut self, cx: &mut Context<Self>) {
        if let Some(device) = self.selected_device()
            && device.booted
        {
            cx.emit(DevicePaneEvent::PressHome(device.id.clone()));
        }
    }

    /// Emits [`DevicePaneEvent::PressBack`] for the active booted device.
    pub fn press_back(&mut self, cx: &mut Context<Self>) {
        if let Some(device) = self.selected_device()
            && device.booted
        {
            cx.emit(DevicePaneEvent::PressBack(device.id.clone()));
        }
    }

    /// Toggles device power from the bottom hardware bar (`Boot` when off, `Shut down` when on).
    pub fn press_power(&mut self, cx: &mut Context<Self>) {
        let Some(is_booted) = self.selected_device().map(|d| d.booted) else {
            return;
        };
        if is_booted {
            self.request_shutdown(cx);
        } else {
            self.request_boot(cx);
        }
    }

    fn toggle_list(&mut self, cx: &mut Context<Self>) {
        if self.devices.is_empty() {
            cx.emit(DevicePaneEvent::Refresh);
            return;
        }
        self.list_expanded = !self.list_expanded;
        cx.notify();
    }

    fn apply_devices_list(&mut self, devices: Vec<DevicePaneItem>) {
        let keep_existing = self
            .selected_device_id
            .as_deref()
            .is_some_and(|id| devices.iter().any(|d| d.id == id));

        if !keep_existing {
            self.selected_device_id = devices
                .iter()
                .find(|d| d.booted)
                .or_else(|| devices.first())
                .map(|d| d.id.clone());
        }

        if let Some(selected) = self
            .selected_device_id
            .as_deref()
            .and_then(|id| devices.iter().find(|d| d.id == id))
            && !selected.booted
        {
            self.screenshot = None;
            self.image_bounds.set(None);
        }

        self.devices = devices;
    }

    fn apply_stage_bounds(&mut self, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        let inset = (STAGE_PADDING_PX + DEVICE_BEZEL_INSET_PX) * 2.0;
        let avail_w = (f32::from(bounds.size.width) - inset).max(64.0);
        let avail_h = (f32::from(bounds.size.height) - inset - 14.0).max(64.0);
        if (avail_w - self.viewport_size.0).abs() > 1.0
            || (avail_h - self.viewport_size.1).abs() > 1.0
        {
            self.viewport_size = (avail_w, avail_h);
            cx.notify();
        }
    }

    fn screen_point(&self, x: Pixels, y: Pixels) -> Option<(String, f32, f32)> {
        let device = self.selected_device().filter(|d| d.booted)?;
        self.screenshot.as_ref()?;
        let bounds = self.image_bounds.get()?;
        let (nx, ny) = normalize_tap_in_bounds(
            x.into(),
            y.into(),
            bounds.origin.x.into(),
            bounds.origin.y.into(),
            bounds.size.width.into(),
            bounds.size.height.into(),
        )?;
        Some((device.id.clone(), nx, ny))
    }

    fn finish_gesture(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some((id, x, y)) = self.gesture_start.take() else {
            return;
        };
        let Some((device_id, nx, ny)) = self.screen_point(event.position.x, event.position.y)
        else {
            return;
        };
        if id != device_id {
            return;
        }
        if (x - nx).hypot(y - ny) > 0.015 {
            self.last_tap = None;
            cx.emit(DevicePaneEvent::Swipe {
                device_id,
                start: (x, y),
                end: (nx, ny),
            });
        } else {
            self.last_tap = Some((nx, ny));
            cx.emit(DevicePaneEvent::Tap { device_id, nx, ny });
        }
        cx.notify();
    }
}

#[derive(Clone, Copy)]
struct DeviceChromeTokens {
    header_bg: Hsla,
    hairline: Hsla,
    canvas_bg: Hsla,
}

impl DeviceChromeTokens {
    fn resolve(palette: &BeepPalette) -> Self {
        if palette.dark {
            Self {
                header_bg: Hsla::from(rgb(DARK_HEADER_HEX)),
                hairline: Hsla::from(rgb(DARK_HAIRLINE_HEX)),
                canvas_bg: Hsla::from(rgb(DARK_CANVAS_HEX)),
            }
        } else {
            Self {
                header_bg: palette.bg_sidebar,
                hairline: palette.border,
                canvas_bg: palette.bg_base,
            }
        }
    }
}

impl Render for DeviceMirrorPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }

        let palette = BeepPalette::current(cx);
        let tokens = DeviceChromeTokens::resolve(&palette);
        let selected = self.selected_device().cloned();
        let has_device = selected.is_some();
        let is_booted = selected.as_ref().is_some_and(|d| d.booted);

        let header = self.render_header(
            selected.as_ref(),
            has_device,
            is_booted,
            tokens,
            &palette,
            cx,
        );

        let device_list = if self.list_expanded && !self.devices.is_empty() {
            Some(self.render_device_list(tokens, &palette, cx))
        } else {
            None
        };

        let status_banner = self.status_note.as_deref().map(|note| {
            div()
                .w_full()
                .px(px(10.0))
                .py(px(4.5))
                .flex_shrink_0()
                .bg(tokens.header_bg)
                .border_b_1()
                .border_color(tokens.hairline)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(sans_font())
                        .text_size(px(11.5))
                        .text_color(palette.muted)
                        .child(SharedString::from(note.to_owned())),
                )
                .into_any_element()
        });

        let body = match (&selected, &self.screenshot) {
            (Some(device), Some(render_image)) if device.booted => {
                self.render_screen_stage(render_image, tokens, &palette, cx)
            }
            (Some(device), None) if device.booted => {
                let subtitle = format!(
                    "{} · {} is running. Capture a screenshot to inspect and tap the screen.",
                    device.platform_label, device.machine_name
                );
                self.render_empty_state(
                    &device.name,
                    &subtitle,
                    "Screenshot",
                    Some(ActionIcon::Device(DeviceGlyph::Screenshot, 12.0)),
                    EmptyAction::Screenshot,
                    true,
                    tokens,
                    &palette,
                    cx,
                )
            }
            (Some(device), _) => {
                let title = format!("{} is off.", device.name);
                let subtitle = format!("{} · {}", device.platform_label, device.machine_name);
                self.render_empty_state(
                    &title,
                    &subtitle,
                    "Boot",
                    Some(ActionIcon::Device(DeviceGlyph::Power, 11.5)),
                    EmptyAction::Boot,
                    false,
                    tokens,
                    &palette,
                    cx,
                )
            }
            (None, _) => self.render_empty_state(
                "No emulator or simulator",
                "Start or pair a machine with Android Studio emulators or Xcode simulators.",
                "Refresh",
                Some(ActionIcon::Ui(UiGlyph::Refresh, 11.5)),
                EmptyAction::Refresh,
                false,
                tokens,
                &palette,
                cx,
            ),
        };

        let footer = self.render_footer(
            selected.as_ref(),
            has_device,
            is_booted,
            tokens,
            &palette,
            cx,
        );

        let mut root = div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(tokens.canvas_bg)
            .child(header);

        if let Some(list) = device_list {
            root = root.child(list);
        }
        if let Some(banner) = status_banner {
            root = root.child(banner);
        }

        root.child(body).child(footer).into_any_element()
    }
}

#[derive(Clone, Copy)]
enum EmptyAction {
    Refresh,
    Boot,
    Screenshot,
}

impl DeviceMirrorPane {
    fn render_header(
        &self,
        selected: Option<&DevicePaneItem>,
        has_device: bool,
        is_booted: bool,
        tokens: DeviceChromeTokens,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette_copy = *palette;
        let title_label = match selected {
            Some(device) => device.name.clone(),
            None => "Choose a device".to_owned(),
        };

        let mut picker = div()
            .id("device-pane-header-toggle")
            .h(px(ACTION_CONTROL_HEIGHT_PX))
            .px(px(7.0))
            .rounded(px(RADIUS_XS))
            .bg(palette.bg_hover)
            .border_1()
            .border_color(tokens.hairline)
            .min_w_0()
            .cursor_pointer()
            .hover(move |s| {
                s.bg(palette_copy.bg_selected)
                    .border_color(palette_copy.border_strong)
            })
            .flex()
            .items_center()
            .gap(px(6.0))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_list(cx)))
            .child(render_device_glyph(
                DeviceGlyph::Phone,
                12.5,
                if has_device {
                    palette.muted
                } else {
                    palette.dim
                },
            ))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.0))
                    .text_color(if has_device {
                        palette.fg
                    } else {
                        palette.muted
                    })
                    .child(SharedString::from(title_label)),
            );

        if !self.devices.is_empty() {
            picker = picker.child(icons::chevron(self.list_expanded, palette.dim));
        }

        let mut left_group = div()
            .min_w_0()
            .flex_1()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(picker);

        if has_device {
            left_group = left_group.child(render_power_chip(is_booted, tokens, palette));
        }

        let power_btn = if is_booted {
            render_hairline_action(
                "device-pane-shutdown",
                None,
                Some("Shut down"),
                has_device,
                tokens,
                palette,
                cx.listener(|this, _, _, cx| this.request_shutdown(cx)),
            )
        } else {
            render_hairline_action(
                "device-pane-boot",
                None,
                Some("Boot"),
                has_device,
                tokens,
                palette,
                cx.listener(|this, _, _, cx| this.request_boot(cx)),
            )
        };

        let controls = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .flex_shrink_0()
            .child(power_btn)
            .child(render_hairline_action(
                "device-pane-screenshot",
                Some(ActionIcon::Device(DeviceGlyph::Screenshot, 11.5)),
                Some("Screenshot"),
                is_booted,
                tokens,
                palette,
                cx.listener(|this, _, _, cx| this.request_screenshot(cx)),
            ))
            .child(render_hairline_action(
                "device-pane-refresh",
                Some(ActionIcon::Ui(UiGlyph::Refresh, 11.5)),
                None,
                true,
                tokens,
                palette,
                cx.listener(|this, _, _, cx| this.request_refresh(cx)),
            ))
            .child(render_hairline_action(
                "device-pane-close",
                Some(ActionIcon::Ui(UiGlyph::Close, 11.0)),
                None,
                true,
                tokens,
                palette,
                cx.listener(|this, _, _, cx| this.close(cx)),
            ));

        div()
            .h(px(DEVICE_TOOLBAR_HEIGHT_PX))
            .flex_shrink_0()
            .w_full()
            .px(px(8.0))
            .bg(tokens.header_bg)
            .border_b_1()
            .border_color(tokens.hairline)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(left_group)
            .child(controls)
            .into_any_element()
    }

    fn render_device_list(
        &self,
        tokens: DeviceChromeTokens,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected_id = self.selected_device_id.as_deref();
        let mut rows = div()
            .w_full()
            .px(px(5.0))
            .py(px(4.0))
            .flex()
            .flex_col()
            .gap(px(1.0));

        let mut last_machine = "";
        for (idx, device) in self.devices.iter().enumerate() {
            if !device.machine_name.is_empty() && device.machine_name != last_machine {
                last_machine = device.machine_name.as_str();
                rows = rows.child(
                    div()
                        .w_full()
                        .px(px(8.0))
                        .pt(px(if idx == 0 { 2.0 } else { 6.0 }))
                        .pb(px(2.0))
                        .font_family(mono_font())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(10.0))
                        .text_color(palette.dim)
                        .child(SharedString::from(device.machine_name.to_ascii_uppercase())),
                );
            }

            let is_selected = selected_id == Some(device.id.as_str());
            let device_id = device.id.clone();
            let palette_copy = *palette;

            let mut row = div()
                .id(ElementId::NamedInteger(
                    "device-pane-row".into(),
                    idx as u64,
                ))
                .relative()
                .overflow_hidden()
                .w_full()
                .h(px(DEVICE_ROW_HEIGHT_PX))
                .px(px(8.0))
                .rounded(px(RADIUS_XS))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_device(device_id.clone(), cx);
                }));

            if is_selected {
                row = row.bg(palette.bg_selected).child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(2.0))
                        .bg(palette.accent),
                );
            } else {
                row = row.hover(move |s| s.bg(palette_copy.bg_hover));
            }

            let left = div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(7.0))
                .child(render_status_dot(device.booted, palette))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(sans_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(12.0))
                        .text_color(if is_selected || device.booted {
                            palette.fg
                        } else {
                            palette.muted
                        })
                        .child(SharedString::from(device.name.clone())),
                );

            let right = div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .max_w(px(130.0))
                        .truncate()
                        .font_family(mono_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(10.5))
                        .text_color(palette.dim)
                        .child(SharedString::from(device.platform_label.clone())),
                )
                .child(render_power_chip(device.booted, tokens, palette));

            rows = rows.child(row.child(left).child(right));
        }

        div()
            .id("device-pane-list-scroll")
            .w_full()
            .max_h(px(156.0))
            .flex_shrink_0()
            .bg(tokens.header_bg)
            .border_b_1()
            .border_color(tokens.hairline)
            .overflow_y_scrollbar()
            .child(rows)
            .into_any_element()
    }

    fn render_screen_stage(
        &self,
        render_image: &Arc<RenderImage>,
        tokens: DeviceChromeTokens,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let size = render_image.size(0);
        let raw_w = i32::from(size.width).max(1) as u32;
        let raw_h = i32::from(size.height).max(1) as u32;
        let (fitted_w, fitted_h) =
            fit_screenshot_dimensions(raw_w, raw_h, self.viewport_size.0, self.viewport_size.1)
                .unwrap_or((240.0, 420.0));

        let bounds_slot = Rc::clone(&self.image_bounds);
        let screen_surface = div()
            .id("device-pane-screen-target")
            .w(px(fitted_w))
            .h(px(fitted_h))
            .cursor_pointer()
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, _| {
                    this.gesture_start = this.screen_point(event.position.x, event.position.y);
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event, _, cx| this.finish_gesture(event, cx)),
            )
            .child(img(render_image.clone()).w(px(fitted_w)).h(px(fitted_h)));

        let screen_aperture = div()
            .rounded(px(RADIUS_SM))
            .overflow_hidden()
            .border_1()
            .border_color(tokens.hairline)
            .on_children_prepainted(move |bounds_list, _window, _cx| {
                bounds_slot.set(bounds_list.first().copied());
            })
            .child(screen_surface);

        let bezel_bg = if palette.dark {
            Hsla::from(rgb(DARK_BEZEL_HEX))
        } else {
            palette.bg_elevated
        };
        let speaker_bg = if palette.dark {
            Hsla::from(rgb(0x282B33))
        } else {
            palette.border_strong
        };

        let device_frame = div()
            .p(px(DEVICE_BEZEL_INSET_PX))
            .pt(px(DEVICE_BEZEL_INSET_PX + 5.0))
            .pb(px(DEVICE_BEZEL_INSET_PX + 3.0))
            .rounded(px(RADIUS_MD + 4.0))
            .bg(bezel_bg)
            .border_1()
            .border_color(tokens.hairline)
            .shadow_lg()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(5.0))
            .child(div().w(px(30.0)).h(px(3.0)).rounded_full().bg(speaker_bg))
            .child(screen_aperture);

        let stage_inner = div()
            .size_full()
            .p(px(STAGE_PADDING_PX))
            .bg(tokens.canvas_bg)
            .flex()
            .items_center()
            .justify_center()
            .child(device_frame);

        let weak = cx.entity().downgrade();
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .bg(tokens.canvas_bg)
            .overflow_hidden()
            .on_children_prepainted(move |bounds_list, _window, cx| {
                if let Some(bounds) = bounds_list.first().copied() {
                    let _ = weak.update(cx, |this, cx| {
                        this.apply_stage_bounds(bounds, cx);
                    });
                }
            })
            .child(stage_inner)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_empty_state(
        &self,
        title: &str,
        subtitle: &str,
        action_label: &'static str,
        action_icon: Option<ActionIcon>,
        action: EmptyAction,
        device_is_on: bool,
        tokens: DeviceChromeTokens,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.image_bounds.set(None);

        let action_btn = render_hairline_action(
            "device-pane-empty-action",
            action_icon,
            Some(action_label),
            true,
            tokens,
            palette,
            cx.listener(move |this, _, _, cx| match action {
                EmptyAction::Refresh => this.request_refresh(cx),
                EmptyAction::Boot => this.request_boot(cx),
                EmptyAction::Screenshot => this.request_screenshot(cx),
            }),
        );

        let badge_border = if device_is_on {
            palette.ok.opacity(0.32)
        } else {
            tokens.hairline
        };
        let badge_bg = if device_is_on {
            palette.ok.opacity(0.10)
        } else {
            tokens.header_bg
        };
        let badge_fg = if device_is_on {
            palette.ok
        } else {
            palette.muted
        };

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .p(px(20.0))
            .bg(tokens.canvas_bg)
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .max_w(px(272.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(9.0))
                    .child(
                        div()
                            .w(px(40.0))
                            .h(px(40.0))
                            .rounded(px(RADIUS_MD))
                            .bg(badge_bg)
                            .border_1()
                            .border_color(badge_border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(render_device_glyph(DeviceGlyph::Phone, 18.0, badge_fg)),
                    )
                    .child(
                        div()
                            .font_family(sans_font())
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(12.5))
                            .text_color(palette.fg)
                            .text_center()
                            .child(SharedString::from(title.to_owned())),
                    )
                    .child(
                        div()
                            .font_family(sans_font())
                            .font_weight(FontWeight::NORMAL)
                            .text_size(px(11.5))
                            .line_height(px(16.5))
                            .text_color(palette.muted)
                            .text_center()
                            .child(SharedString::from(subtitle.to_owned())),
                    )
                    .child(div().pt(px(2.0)).child(action_btn)),
            )
            .into_any_element()
    }

    fn render_footer(
        &self,
        selected: Option<&DevicePaneItem>,
        has_device: bool,
        is_booted: bool,
        tokens: DeviceChromeTokens,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let nav_controls = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .flex_shrink_0()
            .child(render_hairline_action(
                "device-pane-paste",
                None,
                Some("Paste"),
                is_booted,
                tokens,
                palette,
                cx.listener(|this, _, _, cx| {
                    if let Some(device) = this.selected_device()
                        && device.booted
                    {
                        cx.emit(DevicePaneEvent::Paste {
                            machine_id: device.machine_id.clone(),
                            device_id: device.id.clone(),
                        });
                    }
                }),
            ))
            .child(render_hairline_action(
                "device-pane-home",
                Some(ActionIcon::Device(DeviceGlyph::Home, 12.0)),
                Some("Home"),
                is_booted,
                tokens,
                palette,
                cx.listener(|this, _, _, cx| this.press_home(cx)),
            ))
            .child(render_hairline_action(
                "device-pane-back",
                Some(ActionIcon::Device(DeviceGlyph::Back, 12.0)),
                Some("Back"),
                is_booted,
                tokens,
                palette,
                cx.listener(|this, _, _, cx| this.press_back(cx)),
            ))
            .child(render_hairline_action(
                "device-pane-power",
                Some(ActionIcon::Device(DeviceGlyph::Power, 12.0)),
                Some("Power"),
                has_device,
                tokens,
                palette,
                cx.listener(|this, _, _, cx| this.press_power(cx)),
            ));

        let meta_label = if let Some(dev) = selected {
            match self.last_tap {
                Some((nx, ny)) => format!(
                    "tap {nx:.2},{ny:.2} · {} · {}",
                    dev.platform_label, dev.machine_name
                ),
                None => format!("{} · {}", dev.platform_label, dev.machine_name),
            }
        } else {
            "No active device".to_owned()
        };

        div()
            .h(px(DEVICE_FOOTER_HEIGHT_PX))
            .flex_shrink_0()
            .w_full()
            .px(px(8.0))
            .bg(tokens.header_bg)
            .border_t_1()
            .border_color(tokens.hairline)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(nav_controls)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(10.5))
                    .text_color(palette.dim)
                    .child(SharedString::from(meta_label)),
            )
            .into_any_element()
    }
}

fn render_status_dot(online: bool, palette: &BeepPalette) -> AnyElement {
    div()
        .w(px(6.0))
        .h(px(6.0))
        .flex_shrink_0()
        .rounded_full()
        .bg(if online { palette.ok } else { palette.dim })
        .into_any_element()
}

fn render_power_chip(
    booted: bool,
    tokens: DeviceChromeTokens,
    palette: &BeepPalette,
) -> AnyElement {
    let (bg, border, fg, label) = if booted {
        (
            palette.ok.opacity(0.14),
            palette.ok.opacity(0.32),
            palette.ok,
            "on",
        )
    } else {
        (palette.bg_hover, tokens.hairline, palette.muted, "off")
    };

    div()
        .flex_shrink_0()
        .px(px(5.5))
        .py(px(1.5))
        .rounded(px(RADIUS_XS))
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex()
        .items_center()
        .gap(px(4.0))
        .child(div().w(px(5.0)).h(px(5.0)).rounded_full().bg(if booted {
            palette.ok
        } else {
            palette.dim
        }))
        .child(
            div()
                .font_family(mono_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(10.0))
                .text_color(fg)
                .child(label),
        )
        .into_any_element()
}

fn render_hairline_action(
    id: &'static str,
    icon: Option<ActionIcon>,
    label: Option<&'static str>,
    enabled: bool,
    tokens: DeviceChromeTokens,
    palette: &BeepPalette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let palette_copy = *palette;
    let icon_only = label.is_none();
    let fg_color = if enabled {
        palette.muted
    } else {
        palette.dim.opacity(0.42)
    };
    let border_color = if enabled {
        tokens.hairline
    } else {
        tokens.hairline.opacity(0.55)
    };

    let mut btn = div()
        .id(id)
        .h(px(ACTION_CONTROL_HEIGHT_PX))
        .rounded(px(RADIUS_XS))
        .bg(if enabled {
            palette.bg_hover
        } else {
            tokens.header_bg
        })
        .border_1()
        .border_color(border_color)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.5));

    if icon_only {
        btn = btn.w(px(ACTION_CONTROL_HEIGHT_PX));
    } else {
        btn = btn.px(px(7.0));
    }

    match icon {
        Some(ActionIcon::Ui(kind, size_px)) => {
            btn = btn.child(icons::render_glyph(kind, size_px, fg_color));
        }
        Some(ActionIcon::Device(kind, size_px)) => {
            btn = btn.child(render_device_glyph(kind, size_px, fg_color));
        }
        None => {}
    }

    if let Some(text) = label {
        btn = btn.child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.5))
                .text_color(if enabled { palette.fg } else { fg_color })
                .child(text),
        );
    }

    if enabled {
        btn = btn
            .cursor_pointer()
            .hover(move |s| {
                s.bg(palette_copy.bg_selected)
                    .border_color(palette_copy.border_strong)
            })
            .on_click(on_click);
    }

    btn.into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Hsla, rgb};

    use crate::theme::BeepPalette;

    use super::{
        ACTION_CONTROL_HEIGHT_PX, DARK_CANVAS_HEX, DARK_HAIRLINE_HEX, DARK_HEADER_HEX,
        DEVICE_TOOLBAR_HEIGHT_PX, DeviceChromeTokens, DeviceMirrorPane, DevicePaneItem,
        clamp_normalized_coord, fit_screenshot_dimensions, normalize_tap_coordinates,
        normalize_tap_in_bounds,
    };

    #[test]
    fn clamps_normalized_tap_coordinates_to_unit_interval() {
        assert_eq!(DEVICE_TOOLBAR_HEIGHT_PX, 34.0);
        assert_eq!(ACTION_CONTROL_HEIGHT_PX, 24.0);

        let dark_tokens = DeviceChromeTokens::resolve(&BeepPalette::dark());
        assert_eq!(dark_tokens.header_bg, Hsla::from(rgb(DARK_HEADER_HEX)));
        assert_eq!(dark_tokens.hairline, Hsla::from(rgb(DARK_HAIRLINE_HEX)));
        assert_eq!(dark_tokens.canvas_bg, Hsla::from(rgb(DARK_CANVAS_HEX)));

        // Exact center and corners.
        assert_eq!(
            normalize_tap_coordinates(150.0, 300.0, 300.0, 600.0),
            Some((0.5, 0.5))
        );
        assert_eq!(
            normalize_tap_coordinates(0.0, 0.0, 300.0, 600.0),
            Some((0.0, 0.0))
        );
        assert_eq!(
            normalize_tap_coordinates(300.0, 600.0, 300.0, 600.0),
            Some((1.0, 1.0))
        );

        // Out-of-range negative and overflowing offsets clamp strictly to 0.0..=1.0.
        assert_eq!(
            normalize_tap_coordinates(-24.0, 750.0, 300.0, 600.0),
            Some((0.0, 1.0))
        );
        assert_eq!(
            normalize_tap_coordinates(420.0, -0.5, 300.0, 600.0),
            Some((1.0, 0.0))
        );

        // Window-space bounds translation + clamping.
        assert_eq!(
            normalize_tap_in_bounds(160.0, 250.0, 100.0, 50.0, 200.0, 400.0),
            Some((0.3, 0.5))
        );
        assert_eq!(
            normalize_tap_in_bounds(80.0, 520.0, 100.0, 50.0, 200.0, 400.0),
            Some((0.0, 1.0))
        );
    }

    #[test]
    fn rejects_invalid_or_zero_viewport_dimensions_and_nan_clicks() {
        assert_eq!(normalize_tap_coordinates(10.0, 10.0, 0.0, 400.0), None);
        assert_eq!(normalize_tap_coordinates(10.0, 10.0, 200.0, -5.0), None);
        assert_eq!(
            normalize_tap_coordinates(10.0, 10.0, f32::INFINITY, 400.0),
            None
        );
        assert_eq!(
            normalize_tap_coordinates(f32::NAN, 10.0, 200.0, 400.0),
            None
        );
        assert_eq!(
            normalize_tap_coordinates(10.0, f32::NAN, 200.0, 400.0),
            None
        );
        assert_eq!(
            normalize_tap_in_bounds(10.0, 20.0, f32::NAN, 0.0, 100.0, 100.0),
            None
        );

        assert_eq!(clamp_normalized_coord(f32::NAN), 0.0);
        assert_eq!(clamp_normalized_coord(-0.0), 0.0);
        assert_eq!(clamp_normalized_coord(1.75), 1.0);
        assert_eq!(clamp_normalized_coord(-2.5), 0.0);
    }

    #[test]
    fn fits_screenshot_aspect_ratio_and_prefers_booted_default_device() {
        let fitted =
            fit_screenshot_dimensions(1080, 2400, 360.0, 600.0).expect("valid dimensions fit");
        assert!((fitted.0 - 270.0).abs() < 0.01);
        assert!((fitted.1 - 600.0).abs() < 0.01);
        assert_eq!(fit_screenshot_dimensions(0, 2400, 360.0, 600.0), None);

        let devices = vec![
            DevicePaneItem {
                id: "sim-shutdown".into(),
                name: "iPhone 15".into(),
                machine_id: "m-mac".into(),
                machine_name: "build-box".into(),
                platform_label: "iOS 18.2".into(),
                booted: false,
            },
            DevicePaneItem {
                id: "emu-booted".into(),
                name: "Pixel 8 API 35".into(),
                machine_id: "m-linux".into(),
                machine_name: "gpu-box".into(),
                platform_label: "Android 15".into(),
                booted: true,
            },
        ];

        let pane = DeviceMirrorPane::with_devices(devices);
        assert!(pane.is_open());
        assert_eq!(pane.selected_device_id(), Some("emu-booted"));
    }

    #[test]
    fn converts_device_summary_and_decodes_png_frames() {
        let summary = beep_controller::DeviceSummary {
            id: "emu-1".into(),
            name: "Pixel 9".into(),
            machine_id: "m-1".into(),
            machine_name: "build-box".into(),
            kind: beep_controller::DeviceKind::AndroidEmulator,
            booted: true,
            os_version: None,
        };
        let item = DevicePaneItem::from(summary);
        assert_eq!(item.platform_label, "Android Emulator");
        assert!(item.booted);

        let mut png_1x1 = Vec::new();
        let img = image::RgbaImage::from_pixel(1, 1, image::Rgba([0x4C, 0xB7, 0x82, 0xFF]));
        img.write_to(
            &mut std::io::Cursor::new(&mut png_1x1),
            image::ImageFormat::Png,
        )
        .expect("encode 1x1 PNG");
        let rendered = super::decode_frame_render_image(&png_1x1).expect("valid 1x1 PNG decodes");
        let sz = rendered.size(0);
        assert_eq!(i32::from(sz.width), 1);
        assert_eq!(i32::from(sz.height), 1);

        let mut jpg_2x2 = Vec::new();
        let rgb = image::RgbImage::from_pixel(2, 2, image::Rgb([0x5E, 0x6A, 0xD2]));
        rgb.write_to(
            &mut std::io::Cursor::new(&mut jpg_2x2),
            image::ImageFormat::Jpeg,
        )
        .expect("encode 2x2 JPEG");
        let rendered_jpg =
            super::decode_frame_render_image(&jpg_2x2).expect("valid 2x2 JPEG thumbnail decodes");
        let jpg_sz = rendered_jpg.size(0);
        assert_eq!(i32::from(jpg_sz.width), 2);
        assert_eq!(i32::from(jpg_sz.height), 2);
    }
}
