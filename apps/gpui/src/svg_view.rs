//! Native zero-webview SVG, diagram, and pairing QR code rasterizer and preview pane.
//!
//! Rasterizes vector documents directly on the CPU with `resvg` into `gpui_kit::RenderImage`
//! buffers (straight BGRA8), re-rasterizing at vector resolution on zoom with zero work at rest.

use std::path::Path;
use std::sync::{Arc, OnceLock};

use anyhow::{Context as _, Result, ensure};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, Context, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, RenderImage, ScrollDelta, ScrollEvent, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, img, px,
};
use qrcode::QrCode;
use qrcode::render::svg;

use crate::icons::{self, UiGlyph};
use crate::theme::{BeepPalette, FONT_MONO, FONT_SANS, RADIUS_XS, mono_font, sans_font};

/// Fixed quiet Linear-dark header height for the SVG preview pane (`34px`).
pub const SVG_TOOLBAR_HEIGHT_PX: f32 = 34.0;

/// Minimum zoom multiplier (`25%`).
pub const SVG_MIN_ZOOM: f32 = 0.25;

/// Maximum zoom multiplier (`400%`).
pub const SVG_MAX_ZOOM: f32 = 4.0;

/// Step applied by the `-` and `+` toolbar controls (`25%`).
pub const SVG_ZOOM_STEP: f32 = 0.25;

/// Upper bound on either rasterized dimension so high zoom levels keep memory bounded.
const MAX_SVG_RASTER_DIM: u32 = 3072;

/// Floor applied to tiny intrinsic SVGs (such as raw QR modules or small icons) at 100% zoom.
const MIN_BASE_DISPLAY_DIM: f32 = 160.0;

/// Default 100% bounding box ceiling for large diagrams.
const DEFAULT_BASE_MAX_DIM: f32 = 960.0;

struct SvgFontEnv {
    db: Arc<resvg::usvg::fontdb::Database>,
    sans_family: String,
}

static SHARED_FONT_ENV: OnceLock<SvgFontEnv> = OnceLock::new();

fn pick_fontdb_family(db: &resvg::usvg::fontdb::Database, candidates: &[&str]) -> Option<String> {
    for &name in candidates {
        if name.is_empty() || name.starts_with('.') {
            continue;
        }
        let query = resvg::usvg::fontdb::Query {
            families: &[resvg::usvg::fontdb::Family::Name(name)],
            ..resvg::usvg::fontdb::Query::default()
        };
        if db.query(&query).is_some() {
            return Some(name.to_owned());
        }
    }
    None
}

fn shared_svg_font_env() -> &'static SvgFontEnv {
    SHARED_FONT_ENV.get_or_init(|| {
        let mut db = resvg::usvg::fontdb::Database::new();
        db.load_system_fonts();

        let resolved_sans = sans_font();
        let resolved_mono = mono_font();
        let sans_family = pick_fontdb_family(
            &db,
            &[
                resolved_sans.as_ref(),
                FONT_SANS,
                "SF Pro Text",
                "Helvetica Neue",
                "Helvetica",
                "Segoe UI",
                "Noto Sans",
                "DejaVu Sans",
                "Liberation Sans",
                "Arial",
            ],
        )
        .unwrap_or_else(|| FONT_SANS.to_owned());
        let mono_family = pick_fontdb_family(
            &db,
            &[
                resolved_mono.as_ref(),
                FONT_MONO,
                "SF Mono",
                "Menlo",
                "Monaco",
                "Cascadia Mono",
                "Consolas",
                "JetBrains Mono",
                "DejaVu Sans Mono",
                "Liberation Mono",
                "Courier New",
            ],
        )
        .unwrap_or_else(|| FONT_MONO.to_owned());

        db.set_sans_serif_family(&sans_family);
        db.set_monospace_family(&mono_family);
        SvgFontEnv {
            db: Arc::new(db),
            sans_family,
        }
    })
}

fn parse_svg_tree(svg_bytes: &[u8], resources_dir: Option<&Path>) -> Result<resvg::usvg::Tree> {
    ensure!(!svg_bytes.is_empty(), "SVG data is empty");

    let env = shared_svg_font_env();
    let options = resvg::usvg::Options {
        resources_dir: resources_dir.map(Path::to_path_buf),
        font_family: env.sans_family.clone(),
        fontdb: env.db.clone(),
        ..resvg::usvg::Options::default()
    };

    resvg::usvg::Tree::from_data(svg_bytes, &options).context("failed to parse SVG document")
}

/// Converts premultiplied RGBA8 pixels in place to straight BGRA8 pixels for `RenderImage`.
fn premultiplied_rgba_to_straight_bgra(bytes: &mut [u8]) {
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        let alpha = u32::from(pixel[3]);
        if alpha > 0 && alpha < 255 {
            pixel[0] = ((u32::from(pixel[0]) * 255 + alpha / 2) / alpha).min(255) as u8;
            pixel[1] = ((u32::from(pixel[1]) * 255 + alpha / 2) / alpha).min(255) as u8;
            pixel[2] = ((u32::from(pixel[2]) * 255 + alpha / 2) / alpha).min(255) as u8;
        }
    }
}

fn rasterize_parsed_tree(
    tree: &resvg::usvg::Tree,
    max_width: u32,
    max_height: u32,
) -> Result<(Arc<RenderImage>, u32, u32)> {
    ensure!(
        max_width > 0 && max_height > 0,
        "SVG target bounds must be positive"
    );

    let size = tree.size();
    let src_w = size.width();
    let src_h = size.height();
    ensure!(
        src_w > 0.0 && src_h > 0.0 && src_w.is_finite() && src_h.is_finite(),
        "SVG has invalid intrinsic dimensions ({src_w}x{src_h})"
    );

    let clamped_max_w = max_width.min(MAX_SVG_RASTER_DIM);
    let clamped_max_h = max_height.min(MAX_SVG_RASTER_DIM);
    let scale = (clamped_max_w as f32 / src_w).min(clamped_max_h as f32 / src_h);
    ensure!(
        scale > 0.0 && scale.is_finite(),
        "computed invalid SVG scale"
    );

    let target_w = ((src_w * scale).round() as u32).clamp(1, clamped_max_w);
    let target_h = ((src_h * scale).round() as u32).clamp(1, clamped_max_h);

    let mut pixmap = resvg::tiny_skia::Pixmap::new(target_w, target_h)
        .context("failed to allocate SVG raster pixmap")?;
    let transform =
        resvg::tiny_skia::Transform::from_scale(target_w as f32 / src_w, target_h as f32 / src_h);
    resvg::render(tree, transform, &mut pixmap.as_mut());

    let mut raw = pixmap.take();
    premultiplied_rgba_to_straight_bgra(&mut raw);

    let buffer = image::RgbaImage::from_raw(target_w, target_h, raw)
        .context("SVG pixmap dimensions did not match RGBA buffer")?;
    let render_image = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
    Ok((render_image, target_w, target_h))
}

/// Rasterizes raw SVG bytes into a GPUI `RenderImage` fitted within `(max_width, max_height)`
/// while preserving aspect ratio.
pub fn rasterize_svg_to_render_image(
    svg_bytes: &[u8],
    max_width: u32,
    max_height: u32,
) -> Result<Arc<RenderImage>> {
    let tree = parse_svg_tree(svg_bytes, None)?;
    let (image, _, _) = rasterize_parsed_tree(&tree, max_width, max_height)?;
    Ok(image)
}

/// Encodes `payload` as a crisp themed SVG QR code matching the Calm + Diri dark or light surface.
pub fn qr_svg(payload: &str, dark: bool) -> Result<String> {
    ensure!(!payload.is_empty(), "QR payload must not be empty");

    let code = QrCode::new(payload.as_bytes()).context("failed to encode QR code payload")?;
    let (fg, bg) = if dark {
        ("#E7E7E7", "#171717")
    } else {
        ("#18181B", "#FFFFFF")
    };

    let xml = code
        .render::<svg::Color<'_>>()
        .quiet_zone(true)
        .min_dimensions(256, 256)
        .dark_color(svg::Color(fg))
        .light_color(svg::Color(bg))
        .build();
    Ok(xml)
}

/// Encodes and rasterizes `payload` directly into a square `size_px` GPUI `RenderImage`
/// for native mesh pairing sheets without spawning a webview.
pub fn qr_render_image(payload: &str, size_px: u32, dark: bool) -> Result<Arc<RenderImage>> {
    ensure!(size_px > 0, "QR image size must be positive");
    let xml = qr_svg(payload, dark)?;
    rasterize_svg_to_render_image(xml.as_bytes(), size_px, size_px)
}

/// Native GPUI side-pane viewer for `.svg` files, generated diagrams, and pairing QR codes.
pub struct SvgPreviewPane {
    open: bool,
    title: SharedString,
    tree: Option<Arc<resvg::usvg::Tree>>,
    base_size: (f32, f32),
    zoom: f32,
    rendered: Option<Arc<RenderImage>>,
    rendered_dims: (u32, u32),
    error: Option<String>,
}

impl Default for SvgPreviewPane {
    fn default() -> Self {
        Self::new()
    }
}

impl SvgPreviewPane {
    /// Creates a closed SVG preview pane with zero allocated image buffers.
    pub fn new() -> Self {
        Self {
            open: false,
            title: SharedString::default(),
            tree: None,
            base_size: (0.0, 0.0),
            zoom: 1.0,
            rendered: None,
            rendered_dims: (0, 0),
            error: None,
        }
    }

    /// Creates an open pane initialized from an `.svg` file on disk.
    pub fn from_file(path: impl AsRef<Path>) -> Self {
        let mut pane = Self::new();
        pane.load_file_inner(path.as_ref());
        pane
    }

    /// Creates an open pane initialized from in-memory SVG bytes.
    pub fn from_svg_bytes(title: impl Into<SharedString>, svg_bytes: &[u8]) -> Self {
        let mut pane = Self::new();
        pane.load_bytes_inner(title.into(), svg_bytes, None);
        pane
    }

    /// Creates an open pane displaying a pairing QR code for `payload`.
    pub fn from_qr(title: impl Into<SharedString>, payload: &str, dark: bool) -> Self {
        let mut pane = Self::new();
        pane.load_qr_inner(title.into(), payload, dark);
        pane
    }

    /// True while the pane is open (either displaying a rendered SVG or an error state).
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Current toolbar title or filename.
    pub fn title(&self) -> &str {
        self.title.as_ref()
    }

    /// Current zoom multiplier (`1.0` = `100%`).
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// Current rasterized `RenderImage`, if loading succeeded.
    pub fn rendered_image(&self) -> Option<&Arc<RenderImage>> {
        self.rendered.as_ref()
    }

    /// Current error message when loading or parsing failed.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Loads an `.svg` file from disk and notifies GPUI.
    pub fn open_file(&mut self, path: impl AsRef<Path>, cx: &mut Context<Self>) {
        self.load_file_inner(path.as_ref());
        cx.notify();
    }

    /// Loads an in-memory SVG string and notifies GPUI.
    pub fn open_svg(
        &mut self,
        title: impl Into<SharedString>,
        svg_text: &str,
        cx: &mut Context<Self>,
    ) {
        self.load_bytes_inner(title.into(), svg_text.as_bytes(), None);
        cx.notify();
    }

    /// Loads raw SVG bytes and notifies GPUI.
    pub fn open_svg_bytes(
        &mut self,
        title: impl Into<SharedString>,
        svg_bytes: &[u8],
        cx: &mut Context<Self>,
    ) {
        self.load_bytes_inner(title.into(), svg_bytes, None);
        cx.notify();
    }

    /// Generates and opens a themed QR code for `payload` and notifies GPUI.
    pub fn open_qr(
        &mut self,
        title: impl Into<SharedString>,
        payload: &str,
        cx: &mut Context<Self>,
    ) {
        let dark = BeepPalette::current(cx).dark;
        self.load_qr_inner(title.into(), payload, dark);
        cx.notify();
    }

    /// Steps zoom up by `25%` and re-rasterizes vector paths at the new scale.
    pub fn zoom_in(&mut self, cx: &mut Context<Self>) {
        self.set_zoom(self.zoom + SVG_ZOOM_STEP, cx);
    }

    /// Steps zoom down by `25%` and re-rasterizes vector paths at the new scale.
    pub fn zoom_out(&mut self, cx: &mut Context<Self>) {
        self.set_zoom(self.zoom - SVG_ZOOM_STEP, cx);
    }

    /// Resets zoom to `100%`.
    pub fn reset_zoom(&mut self, cx: &mut Context<Self>) {
        self.set_zoom(1.0, cx);
    }

    /// Updates the zoom multiplier within `[SVG_MIN_ZOOM, SVG_MAX_ZOOM]` and re-rasterizes.
    pub fn set_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        let clamped = (zoom.clamp(SVG_MIN_ZOOM, SVG_MAX_ZOOM) * 100.0).round() / 100.0;
        if (clamped - self.zoom).abs() < f32::EPSILON {
            return;
        }
        self.zoom = clamped;
        self.rerasterize_current();
        cx.notify();
    }

    /// Closes the pane and releases the parsed vector tree and rasterized image buffer.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.title = SharedString::default();
        self.tree = None;
        self.base_size = (0.0, 0.0);
        self.zoom = 1.0;
        self.rendered = None;
        self.rendered_dims = (0, 0);
        self.error = None;
        cx.notify();
    }

    fn load_file_inner(&mut self, path: &Path) {
        let label = path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .unwrap_or("SVG")
            .to_owned();

        match std::fs::read(path) {
            Ok(bytes) => {
                self.load_bytes_inner(SharedString::from(label), &bytes, path.parent());
            }
            Err(err) => {
                self.open = true;
                self.title = SharedString::from(label);
                self.tree = None;
                self.rendered = None;
                self.rendered_dims = (0, 0);
                self.zoom = 1.0;
                self.error = Some(format!("Failed to read SVG file: {err}"));
            }
        }
    }

    fn load_qr_inner(&mut self, title: SharedString, payload: &str, dark: bool) {
        match qr_svg(payload, dark) {
            Ok(xml) => self.load_bytes_inner(title, xml.as_bytes(), None),
            Err(err) => {
                self.open = true;
                self.title = title;
                self.tree = None;
                self.rendered = None;
                self.rendered_dims = (0, 0);
                self.zoom = 1.0;
                self.error = Some(format!("{err:#}"));
            }
        }
    }

    fn load_bytes_inner(
        &mut self,
        title: SharedString,
        svg_bytes: &[u8],
        resources_dir: Option<&Path>,
    ) {
        self.open = true;
        self.title = title;
        self.zoom = 1.0;
        self.rendered = None;
        self.rendered_dims = (0, 0);
        self.error = None;

        match parse_svg_tree(svg_bytes, resources_dir) {
            Ok(tree) => {
                let raw_w = tree.size().width();
                let raw_h = tree.size().height();
                self.base_size = compute_base_display_size(raw_w, raw_h);
                self.tree = Some(Arc::new(tree));
                self.rerasterize_current();
            }
            Err(err) => {
                self.tree = None;
                self.error = Some(format!("{err:#}"));
            }
        }
    }

    fn rerasterize_current(&mut self) {
        let Some(tree) = &self.tree else {
            return;
        };

        let target_w =
            ((self.base_size.0 * self.zoom).round() as u32).clamp(16, MAX_SVG_RASTER_DIM);
        let target_h =
            ((self.base_size.1 * self.zoom).round() as u32).clamp(16, MAX_SVG_RASTER_DIM);

        match rasterize_parsed_tree(tree, target_w, target_h) {
            Ok((image, w, h)) => {
                self.rendered = Some(image);
                self.rendered_dims = (w, h);
                self.error = None;
            }
            Err(err) => {
                self.rendered = None;
                self.rendered_dims = (0, 0);
                self.error = Some(format!("{err:#}"));
            }
        }
    }
}

fn compute_base_display_size(raw_w: f32, raw_h: f32) -> (f32, f32) {
    if !(raw_w > 0.0 && raw_h > 0.0 && raw_w.is_finite() && raw_h.is_finite()) {
        return (320.0, 320.0);
    }

    let max_side = raw_w.max(raw_h);
    let scale = if max_side < MIN_BASE_DISPLAY_DIM {
        MIN_BASE_DISPLAY_DIM / max_side
    } else if max_side > DEFAULT_BASE_MAX_DIM {
        DEFAULT_BASE_MAX_DIM / max_side
    } else {
        1.0
    };

    (raw_w * scale, raw_h * scale)
}

impl Render for SvgPreviewPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }

        let palette = BeepPalette::current(cx);
        let has_svg = self.rendered.is_some();
        let zoom_pct = (self.zoom * 100.0).round() as u32;

        let meta_label = if has_svg && self.rendered_dims.0 > 0 {
            SharedString::from(format!(
                "SVG · {}x{}",
                self.rendered_dims.0, self.rendered_dims.1
            ))
        } else {
            SharedString::from("SVG")
        };

        let left = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .min_w_0()
            .child(icons::render_glyph(UiGlyph::File, 12.5, palette.dim))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.0))
                    .text_color(palette.fg)
                    .child(self.title.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child(meta_label),
            );

        let can_zoom_out = has_svg && self.zoom > SVG_MIN_ZOOM;
        let can_zoom_in = has_svg && self.zoom < SVG_MAX_ZOOM;
        let zoom_out_icon_color = if can_zoom_out {
            palette.muted
        } else {
            palette.dim.opacity(0.45)
        };
        let zoom_in_icon_color = if can_zoom_in {
            palette.muted
        } else {
            palette.dim.opacity(0.45)
        };

        let controls = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .flex_shrink_0()
            .child(render_svg_icon_button(
                "svg-preview-zoom-out",
                div()
                    .w(px(7.5))
                    .h(px(1.25))
                    .rounded(px(0.75))
                    .bg(zoom_out_icon_color)
                    .into_any_element(),
                can_zoom_out,
                &palette,
                cx.listener(|this, _, _, cx| this.zoom_out(cx)),
            ))
            .child(render_svg_zoom_reset_button(
                "svg-preview-zoom-reset",
                &format!("{zoom_pct}%"),
                has_svg,
                &palette,
                cx.listener(|this, _, _, cx| this.reset_zoom(cx)),
            ))
            .child(render_svg_icon_button(
                "svg-preview-zoom-in",
                icons::render_glyph(UiGlyph::Plus, 11.0, zoom_in_icon_color),
                can_zoom_in,
                &palette,
                cx.listener(|this, _, _, cx| this.zoom_in(cx)),
            ))
            .child(render_svg_icon_button(
                "svg-preview-close",
                icons::render_glyph(UiGlyph::Close, 11.0, palette.muted),
                true,
                &palette,
                cx.listener(|this, _, _, cx| this.close(cx)),
            ));

        let toolbar = div()
            .h(px(SVG_TOOLBAR_HEIGHT_PX))
            .flex_shrink_0()
            .w_full()
            .px(px(10.0))
            .bg(palette.bg_sidebar)
            .border_b_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(left)
            .child(controls);

        let body = if let Some(render_image) = &self.rendered {
            let (w, h) = self.rendered_dims;
            div()
                .id("svg-preview-canvas")
                .flex_1()
                .min_h_0()
                .w_full()
                .bg(palette.bg_base)
                .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                    if event.modifiers.control || event.modifiers.platform {
                        let dy = match event.delta {
                            ScrollDelta::Pixels(p) => f32::from(p.y) / 120.0,
                            ScrollDelta::Lines(p) => p.y,
                        };
                        if dy.abs() > 0.01 {
                            this.set_zoom(this.zoom + dy.signum() * SVG_ZOOM_STEP, cx);
                        }
                    }
                }))
                .overflow_scrollbar()
                .child(
                    div()
                        .min_w_full()
                        .min_h_full()
                        .p(px(16.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(img(render_image.clone()).w(px(w as f32)).h(px(h as f32))),
                )
                .into_any_element()
        } else if let Some(err) = &self.error {
            render_svg_placeholder("Unable to render SVG", Some(err), &palette)
        } else {
            render_svg_placeholder("No SVG open", None, &palette)
        };

        div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(palette.bg_base)
            .child(toolbar)
            .child(body)
            .into_any_element()
    }
}

fn render_svg_zoom_reset_button(
    id: &'static str,
    label: &str,
    enabled: bool,
    palette: &BeepPalette,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let palette = *palette;
    let mut btn = div()
        .id(ElementId::Name(SharedString::from(id)))
        .h(px(24.0))
        .px(px(7.0))
        .rounded(px(RADIUS_XS))
        .border_1()
        .flex()
        .items_center()
        .justify_center()
        .font_family(mono_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(11.0))
        .child(SharedString::from(label.to_owned()));

    if enabled {
        btn = btn
            .bg(palette.bg_surface)
            .border_color(palette.border)
            .text_color(palette.muted)
            .cursor_pointer()
            .hover(move |s| {
                s.bg(palette.bg_hover)
                    .border_color(palette.border_strong)
                    .text_color(palette.fg)
            })
            .on_click(on_click);
    } else {
        btn = btn
            .bg(palette.bg_sidebar)
            .border_color(palette.border.opacity(0.55))
            .text_color(palette.dim.opacity(0.45));
    }

    btn.into_any_element()
}

fn render_svg_icon_button(
    id: &'static str,
    icon: AnyElement,
    enabled: bool,
    palette: &BeepPalette,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let palette = *palette;
    let mut btn = div()
        .id(ElementId::Name(SharedString::from(id)))
        .w(px(24.0))
        .h(px(24.0))
        .rounded(px(RADIUS_XS))
        .border_1()
        .flex()
        .items_center()
        .justify_center()
        .child(icon);

    if enabled {
        btn = btn
            .bg(palette.bg_surface)
            .border_color(palette.border)
            .cursor_pointer()
            .hover(move |s| s.bg(palette.bg_hover).border_color(palette.border_strong))
            .on_click(on_click);
    } else {
        btn = btn
            .bg(palette.bg_sidebar)
            .border_color(palette.border.opacity(0.55));
    }

    btn.into_any_element()
}

fn render_svg_placeholder(
    headline: &str,
    detail: Option<&str>,
    palette: &BeepPalette,
) -> AnyElement {
    let mut stack = div()
        .max_w(px(320.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(palette.muted)
                .text_center()
                .child(SharedString::from(headline.to_owned())),
        );

    if let Some(msg) = detail.filter(|m| !m.is_empty()) {
        stack = stack.child(
            div()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.0))
                .text_color(palette.dim)
                .text_center()
                .child(SharedString::from(msg.to_owned())),
        );
    }

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .bg(palette.bg_base)
        .p(px(24.0))
        .flex()
        .items_center()
        .justify_center()
        .child(stack)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        SVG_TOOLBAR_HEIGHT_PX, SvgPreviewPane, qr_render_image, qr_svg,
        rasterize_svg_to_render_image,
    };

    #[test]
    fn rasterizes_svg_with_aspect_ratio_and_bgra_channel_order() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="16" viewBox="0 0 32 16">
            <rect x="0" y="0" width="32" height="16" fill="#FF2010"/>
        </svg>"##;

        let image = rasterize_svg_to_render_image(svg, 64, 64).expect("valid SVG should rasterize");
        assert_eq!(image.frame_count(), 1);
        let size = image.size(0);
        assert_eq!(i32::from(size.width), 64);
        assert_eq!(i32::from(size.height), 32);

        let bytes = image.as_bytes(0).expect("frame 0 bytes should exist");
        assert_eq!(bytes.len(), 64 * 32 * 4);
        // `#FF2010` in straight BGRA8 is `[B=0x10, G=0x20, R=0xFF, A=0xFF]`.
        assert_eq!(&bytes[0..4], &[0x10, 0x20, 0xFF, 0xFF]);
    }

    #[test]
    fn unpremultiplies_translucent_svg_pixels_to_straight_bgra() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16">
            <rect width="16" height="16" fill="#0000FF" fill-opacity="0.5"/>
        </svg>"##;

        let image =
            rasterize_svg_to_render_image(svg, 16, 16).expect("translucent SVG should rasterize");
        let bytes = image.as_bytes(0).expect("frame 0 bytes should exist");
        // Blue channel in BGRA8 is byte 0; straight alpha keeps B near 255 while A is ~128.
        assert!(
            bytes[0] >= 250,
            "expected straight blue >= 250, got {}",
            bytes[0]
        );
        assert_eq!(bytes[1], 0);
        assert_eq!(bytes[2], 0);
        assert!(
            (126..=129).contains(&bytes[3]),
            "unexpected alpha {}",
            bytes[3]
        );
    }

    #[test]
    fn qr_svg_and_render_image_produce_valid_non_empty_frames() {
        let payload = "beep://pair/ticket-0123456789abcdef";
        let dark_svg = qr_svg(payload, true).expect("dark QR SVG should generate");
        let light_svg = qr_svg(payload, false).expect("light QR SVG should generate");

        assert!(dark_svg.contains("<svg"));
        assert!(dark_svg.contains("#171717"));
        assert!(light_svg.contains("#FFFFFF"));
        assert_ne!(dark_svg, light_svg);

        let rendered =
            qr_render_image(payload, 256, true).expect("QR RenderImage should rasterize");
        let size = rendered.size(0);
        assert_eq!(i32::from(size.width), 256);
        assert_eq!(i32::from(size.height), 256);

        let bytes = rendered.as_bytes(0).expect("QR pixel bytes should exist");
        let has_dark = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[0] < 40 && px[3] == 255);
        let has_light = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[0] > 200 && px[3] == 255);
        assert!(
            has_dark && has_light,
            "QR image must contain both dark and light modules"
        );
    }

    #[test]
    fn handles_invalid_inputs_gracefully() {
        assert_eq!(SVG_TOOLBAR_HEIGHT_PX, 34.0);
        assert!(rasterize_svg_to_render_image(b"", 128, 128).is_err());
        assert!(rasterize_svg_to_render_image(b"<not-an-svg", 128, 128).is_err());
        assert!(
            rasterize_svg_to_render_image(b"<svg xmlns='http://www.w3.org/2000/svg'/>", 0, 64)
                .is_err()
        );
        assert!(qr_svg("", true).is_err());
        assert!(qr_render_image("hello", 0, false).is_err());

        let idle = SvgPreviewPane::new();
        assert!(!idle.is_open());
        assert!(idle.rendered_image().is_none());

        let broken = SvgPreviewPane::from_svg_bytes("broken.svg", b"<svg><unclosed");
        assert!(broken.is_open());
        assert!(broken.rendered_image().is_none());
        assert!(broken.error().is_some());
    }
}
