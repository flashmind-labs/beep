//! Native right-dock device mirror pane (`DeviceMirrorPane`) for viewing and driving
//! Android emulators and iOS simulators.
//!
//! Renders a `34px` Linear-dark hairline header (`#131416`, `#212226` bottom border),
//! `FontWeight::NORMAL` device list rows with `6px` online/offline dots, quiet `24px`
//! hairline action controls (`Refresh`, `Boot`, `Shot`, `Home`, `Back`, `Close`), and
//! an aspect-fitted `RenderImage` screen mirror on a `#0b0c0e` frame canvas with
//! normalized `[0.0, 1.0]` click-to-tap coordinates.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use anyhow::{Context as _, Result};
use beep_app::{DeviceKind, DeviceSummary};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, Bounds, ClickEvent, Context, ElementId, EventEmitter, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, ParentElement as _, Pixels,
    Render, RenderImage, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    img, px, rgb,
};

use crate::icons::{self, UiGlyph};
use crate::theme::{BeepPalette, RADIUS_XS, mono_font, sans_font};

/// Fixed Linear-dark hairline header height for the device mirror pane (`34px`).
pub const DEVICE_TOOLBAR_HEIGHT_PX: f32 = 34.0;

/// Compact single-line height for device list rows (`26px`).
const DEVICE_ROW_HEIGHT_PX: f32 = 26.0;

/// Quiet hairline action button height (`24px`).
const ACTION_CONTROL_HEIGHT_PX: f32 = 24.0;

/// Bottom hardware button and metadata bar height (`32px`).
const DEVICE_FOOTER_HEIGHT_PX: f32 = 32.0;

/// Padding around the mirrored device screen inside the `#0b0c0e` frame canvas.
const STAGE_PADDING_PX: f32 = 14.0;

/// Default stage viewport dimensions before the first GPUI prepaint pass.
const DEFAULT_STAGE_SIZE: (f32, f32) = (392.0, 580.0);

/// Crisp Linear-dark header surface (`#131416`).
const DARK_HEADER_HEX: u32 = 0x131416;

/// Crisp Linear-dark hairline border (`#212226`).
const DARK_HAIRLINE_HEX: u32 = 0x212226;

/// Crisp Linear-dark `--deep` frame canvas (`#0b0c0e`).
const DARK_CANVAS_HEX: u32 = 0x0B0C0E;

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
    Screenshot(String),
    Tap { device_id: String, nx: f32, ny: f32 },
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
            list_expanded: true,
            screenshot: None,
            status_note: None,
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
        if self.selected_device_id.as_deref() == Some(target.as_str()) {
            return;
        }
        if self.devices.iter().any(|d| d.id == target) {
            self.selected_device_id = Some(target);
            self.screenshot = None;
            self.image_bounds.set(None);
            self.last_tap = None;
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
            cx.emit(DevicePaneEvent::Boot(id));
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
        let avail_w = (f32::from(bounds.size.width) - STAGE_PADDING_PX * 2.0).max(64.0);
        let avail_h = (f32::from(bounds.size.height) - STAGE_PADDING_PX * 2.0).max(64.0);
        if (avail_w - self.viewport_size.0).abs() > 1.0
            || (avail_h - self.viewport_size.1).abs() > 1.0
        {
            self.viewport_size = (avail_w, avail_h);
            cx.notify();
        }
    }

    fn handle_screen_click(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some(device) = self.selected_device() else {
            return;
        };
        if !device.booted || self.screenshot.is_none() {
            return;
        }
        let Some(bounds) = self.image_bounds.get() else {
            return;
        };

        let click_x = f32::from(event.position.x);
        let click_y = f32::from(event.position.y);
        let origin_x = f32::from(bounds.origin.x);
        let origin_y = f32::from(bounds.origin.y);
        let width = f32::from(bounds.size.width);
        let height = f32::from(bounds.size.height);

        if let Some((nx, ny)) =
            normalize_tap_in_bounds(click_x, click_y, origin_x, origin_y, width, height)
        {
            let device_id = device.id.clone();
            self.last_tap = Some((nx, ny));
            cx.emit(DevicePaneEvent::Tap { device_id, nx, ny });
            cx.notify();
        }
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

        let body = match (&selected, &self.screenshot) {
            (Some(device), Some(render_image)) if device.booted => {
                self.render_screen_stage(render_image, tokens, cx)
            }
            (Some(device), None) if device.booted => self.render_empty_state(
                &device.name,
                "Booted. Take a shot to inspect and tap the screen.",
                "Shot",
                Some(UiGlyph::Refresh),
                EmptyAction::Screenshot,
                tokens,
                &palette,
                cx,
            ),
            (Some(device), _) => {
                let subtitle = format!(
                    "{} · {} is off.",
                    device.platform_label, device.machine_name
                );
                self.render_empty_state(
                    &device.name,
                    &subtitle,
                    "Boot",
                    None,
                    EmptyAction::Boot,
                    tokens,
                    &palette,
                    cx,
                )
            }
            (None, _) => self.render_empty_state(
                "No simulators or emulators",
                "Start or pair a machine with Android SDK or Xcode simulators.",
                "Refresh",
                Some(UiGlyph::Refresh),
                EmptyAction::Refresh,
                tokens,
                &palette,
                cx,
            ),
        };

        let footer = self.render_footer(selected.as_ref(), is_booted, tokens, &palette, cx);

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
            None => "Devices".to_owned(),
        };

        let mut left = div()
            .id("device-pane-header-toggle")
            .h(px(ACTION_CONTROL_HEIGHT_PX))
            .px(px(6.0))
            .rounded(px(RADIUS_XS))
            .min_w_0()
            .cursor_pointer()
            .hover(move |s| s.bg(palette_copy.hover))
            .flex()
            .items_center()
            .gap(px(6.0))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_list(cx)));

        if !self.devices.is_empty() {
            let chevron = if self.list_expanded {
                UiGlyph::ChevronDown
            } else {
                UiGlyph::ChevronRight
            };
            left = left.child(icons::render_glyph(chevron, 10.0, palette.dim));
        }

        left = left.child(render_status_dot(is_booted, palette)).child(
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
            left = left.child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child(SharedString::from(self.devices.len().to_string())),
            );
        }

        let controls = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .flex_shrink_0()
            .child(render_hairline_action(
                "device-pane-refresh",
                Some((UiGlyph::Refresh, 11.5)),
                None,
                true,
                tokens,
                palette,
                cx.listener(|this, _, _, cx| this.request_refresh(cx)),
            ))
            .child(render_hairline_action(
                "device-pane-boot",
                None,
                Some("Boot"),
                has_device && !is_booted,
                tokens,
                palette,
                cx.listener(|this, _, _, cx| this.request_boot(cx)),
            ))
            .child(render_hairline_action(
                "device-pane-screenshot",
                None,
                Some("Shot"),
                is_booted,
                tokens,
                palette,
                cx.listener(|this, _, _, cx| this.request_screenshot(cx)),
            ))
            .child(render_hairline_action(
                "device-pane-close",
                Some((UiGlyph::Close, 11.0)),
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
            .gap(px(6.0))
            .child(left)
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
            .px(px(4.0))
            .py(px(3.0))
            .flex()
            .flex_col()
            .gap(px(1.0));

        for (idx, device) in self.devices.iter().enumerate() {
            let is_selected = selected_id == Some(device.id.as_str());
            let device_id = device.id.clone();
            let palette_copy = *palette;

            let meta = if device.platform_label.is_empty() {
                device.machine_name.clone()
            } else if device.machine_name.is_empty() {
                device.platform_label.clone()
            } else {
                format!("{} · {}", device.platform_label, device.machine_name)
            };

            let mut row = div()
                .id(ElementId::NamedInteger(
                    "device-pane-row".into(),
                    idx as u64,
                ))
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
                row = row.bg(palette.bg_selected);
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
                .max_w(px(150.0))
                .truncate()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(10.5))
                .text_color(palette.dim)
                .child(SharedString::from(meta));

            rows = rows.child(row.child(left).child(right));
        }

        div()
            .id("device-pane-list-scroll")
            .w_full()
            .max_h(px(120.0))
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
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.handle_screen_click(event, cx);
                }),
            )
            .child(img(render_image.clone()).w(px(fitted_w)).h(px(fitted_h)));

        let hairline_frame = div()
            .border_1()
            .border_color(tokens.hairline)
            .on_children_prepainted(move |bounds_list, _window, _cx| {
                bounds_slot.set(bounds_list.first().copied());
            })
            .child(screen_surface);

        let stage_inner = div()
            .size_full()
            .p(px(STAGE_PADDING_PX))
            .bg(tokens.canvas_bg)
            .flex()
            .items_center()
            .justify_center()
            .child(hairline_frame);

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
        action_glyph: Option<UiGlyph>,
        action: EmptyAction,
        tokens: DeviceChromeTokens,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.image_bounds.set(None);

        let action_btn = render_hairline_action(
            "device-pane-empty-action",
            action_glyph.map(|g| (g, 11.5)),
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
                    .max_w(px(280.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .font_family(sans_font())
                            .font_weight(FontWeight::NORMAL)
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
                "device-pane-home",
                Some((UiGlyph::Home, 11.5)),
                Some("Home"),
                is_booted,
                tokens,
                palette,
                cx.listener(|this, _, _, cx| this.press_home(cx)),
            ))
            .child(render_hairline_action(
                "device-pane-back",
                None,
                Some("Back"),
                is_booted,
                tokens,
                palette,
                cx.listener(|this, _, _, cx| this.press_back(cx)),
            ));

        let meta_label = if let Some(note) = self.status_note.as_deref() {
            note.to_owned()
        } else if let Some(dev) = selected {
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
                    .text_color(if self.status_note.is_some() {
                        palette.muted
                    } else {
                        palette.dim
                    })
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

fn render_hairline_action(
    id: &'static str,
    glyph: Option<(UiGlyph, f32)>,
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

    if let Some((kind, size_px)) = glyph {
        btn = btn.child(icons::render_glyph(kind, size_px, fg_color));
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
                s.bg(palette_copy.bg_hover)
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
        let summary = beep_app::DeviceSummary {
            id: "emu-1".into(),
            name: "Pixel 9".into(),
            machine_id: "m-1".into(),
            machine_name: "build-box".into(),
            kind: beep_app::DeviceKind::AndroidEmulator,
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
    }
}
