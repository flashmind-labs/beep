//! Native zero-webview PDF document rasterizer (`hayro`) and GPUI preview pane.
//!
//! Rasterizes PDF pages on GPUI's background executor into straight-BGRA8 `RenderImage`
//! buffers and retains at most `DEFAULT_MAX_CACHED_PAGES` (8) rendered pages in an LRU cache.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result, bail, ensure};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, ElementId, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, RenderImage, ScrollDelta, ScrollEvent, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div, img, px,
};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};

use crate::icons::{self, UiGlyph};
use crate::theme::{BeepPalette, RADIUS_XS, mono_font, sans_font};

/// Fixed quiet Linear-dark header height for the PDF preview pane (`34px`).
pub const PDF_TOOLBAR_HEIGHT_PX: f32 = 34.0;

/// Default maximum number of rasterized pages retained in memory per open PDF.
pub const DEFAULT_MAX_CACHED_PAGES: usize = 8;

/// Minimum PDF zoom multiplier (`25%`).
pub const PDF_MIN_ZOOM: f32 = 0.25;

/// Maximum PDF zoom multiplier (`300%`).
pub const PDF_MAX_ZOOM: f32 = 3.0;

/// Step applied by the `-` and `+` zoom buttons (`25%`).
pub const PDF_ZOOM_STEP: f32 = 0.25;

/// Ceiling on either rasterized page dimension in device pixels to bound memory per page.
const MAX_PDF_RASTER_DIM: f32 = 3600.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct PageCacheKey {
    page_index: usize,
    scale_milli: u32,
}

impl PageCacheKey {
    fn new(page_index: usize, scale: f32) -> Self {
        let scale_milli = (scale * 1000.0).round().max(1.0) as u32;
        Self {
            page_index,
            scale_milli,
        }
    }
}

struct BoundedPageCache {
    max_entries: usize,
    entries: VecDeque<(PageCacheKey, Arc<RenderImage>)>,
}

impl BoundedPageCache {
    fn new(max_entries: usize) -> Self {
        let cap = max_entries.max(1);
        Self {
            max_entries: cap,
            entries: VecDeque::with_capacity(cap),
        }
    }

    fn get(&mut self, key: PageCacheKey) -> Option<Arc<RenderImage>> {
        let pos = self.entries.iter().position(|(k, _)| *k == key)?;
        let entry = self.entries.remove(pos)?;
        let image = entry.1.clone();
        self.entries.push_back(entry);
        Some(image)
    }

    fn contains(&self, key: PageCacheKey) -> bool {
        self.entries.iter().any(|(k, _)| *k == key)
    }

    fn insert(&mut self, key: PageCacheKey, image: Arc<RenderImage>) {
        if let Some(pos) = self.entries.iter().position(|(k, _)| *k == key) {
            self.entries.remove(pos);
        } else {
            while self.entries.len() >= self.max_entries {
                self.entries.pop_front();
            }
        }
        self.entries.push_back((key, image));
    }

    fn len(&self) -> usize {
        self.entries.len()
    }

    fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Converts premultiplied RGBA8 pixels in place into straight BGRA8 pixels for `RenderImage`.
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

/// Thread-safe PDF wrapper around `hayro` with a bounded LRU rendered-page cache.
#[derive(Clone)]
pub struct PdfDocument {
    pdf: Arc<Pdf>,
    cache: Arc<Mutex<BoundedPageCache>>,
    max_cached_pages: usize,
}

impl PdfDocument {
    /// Parses a PDF document from raw bytes with the default 8-page bounded render cache.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        Self::with_cache_limit(bytes, DEFAULT_MAX_CACHED_PAGES)
    }

    /// Reads and parses a PDF document from `path` with the default 8-page bounded render cache.
    pub fn from_path(path: impl AsRef<Path>) -> Result<Self> {
        let path_ref = path.as_ref();
        let bytes = std::fs::read(path_ref)
            .with_context(|| format!("failed to read PDF file {}", path_ref.display()))?;
        Self::from_bytes(bytes)
    }

    /// Parses a PDF document from raw bytes using a bounded LRU cache of `max_cached_pages` entries.
    pub fn with_cache_limit(bytes: Vec<u8>, max_cached_pages: usize) -> Result<Self> {
        ensure!(!bytes.is_empty(), "PDF byte buffer is empty");
        ensure!(
            max_cached_pages > 0,
            "PDF page cache limit must be at least 1"
        );

        let pdf = Pdf::new(bytes).map_err(|err| anyhow::anyhow!("failed to load PDF: {err}"))?;
        ensure!(!pdf.pages().is_empty(), "PDF document contains zero pages");

        Ok(Self {
            pdf: Arc::new(pdf),
            cache: Arc::new(Mutex::new(BoundedPageCache::new(max_cached_pages))),
            max_cached_pages,
        })
    }

    /// Total number of pages in the loaded PDF.
    pub fn page_count(&self) -> usize {
        self.pdf.pages().len()
    }

    /// Maximum number of rendered pages kept in the LRU cache.
    pub fn cache_limit(&self) -> usize {
        self.max_cached_pages
    }

    /// Current number of rasterized pages stored in the cache.
    pub fn cached_page_count(&self) -> usize {
        self.cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    /// True if `(page_index, scale)` is currently present in the LRU cache.
    pub fn is_page_cached(&self, page_index: usize, scale: f32) -> bool {
        let key = PageCacheKey::new(page_index, scale);
        self.cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(key)
    }

    /// Looks up `(page_index, scale)` in the cache and promotes it as most-recently-used.
    pub fn get_cached_page(&self, page_index: usize, scale: f32) -> Option<Arc<RenderImage>> {
        let key = PageCacheKey::new(page_index, scale);
        self.cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(key)
    }

    /// Drops all cached page images immediately.
    pub fn clear_cache(&self) {
        self.cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    /// Intrinsic unscaled `(width, height)` in PDF points for `page_index`.
    pub fn page_dimensions(&self, page_index: usize) -> Result<(f32, f32)> {
        let pages = self.pdf.pages();
        let Some(page) = pages.get(page_index) else {
            bail!(
                "PDF page index {page_index} out of bounds (page count: {})",
                pages.len()
            );
        };
        Ok(page.render_dimensions())
    }

    /// Rasterizes zero-based `page_index` at `scale` into a straight-BGRA8 `RenderImage`,
    /// returning a cached frame on hit or inserting into the bounded LRU cache on miss.
    pub fn render_page(&self, page_index: usize, scale: f32) -> Result<Arc<RenderImage>> {
        ensure!(
            scale > 0.0 && scale.is_finite(),
            "PDF render scale must be finite and positive"
        );

        let pages = self.pdf.pages();
        let total = pages.len();
        let Some(page) = pages.get(page_index) else {
            bail!("PDF page index {page_index} out of bounds (page count: {total})");
        };

        let key = PageCacheKey::new(page_index, scale);
        if let Some(cached) = self
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(key)
        {
            return Ok(cached);
        }

        let (base_w, base_h) = page.render_dimensions();
        ensure!(
            base_w > 0.0 && base_h > 0.0 && base_w.is_finite() && base_h.is_finite(),
            "PDF page {page_index} has invalid dimensions ({base_w}x{base_h})"
        );

        let max_side = (base_w * scale).max(base_h * scale);
        let effective_scale = if max_side > MAX_PDF_RASTER_DIM {
            scale * (MAX_PDF_RASTER_DIM / max_side)
        } else {
            scale
        };
        let min_scale = (1.0_f32 / base_w.min(base_h)).max(0.01);
        let clamped_scale = effective_scale.max(min_scale);

        let render_cache = RenderCache::new();
        let interpreter_settings = InterpreterSettings::default();
        let render_settings = RenderSettings::default();
        let pixmap_settings = PixmapSettings {
            x_scale: clamped_scale,
            y_scale: clamped_scale,
            bg_color: WHITE,
        };

        let pixmap = hayro::render(
            page,
            &render_cache,
            &interpreter_settings,
            &render_settings,
            &pixmap_settings,
        );

        let width = u32::from(pixmap.width());
        let height = u32::from(pixmap.height());
        ensure!(
            width > 0 && height > 0,
            "rasterized PDF page produced empty pixmap"
        );

        let mut raw = pixmap.data_as_u8_slice().to_vec();
        premultiplied_rgba_to_straight_bgra(&mut raw);

        let buffer = image::RgbaImage::from_raw(width, height, raw)
            .context("PDF pixmap byte count did not match dimensions")?;
        let image = Arc::new(RenderImage::new([image::Frame::new(buffer)]));

        self.cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key, image.clone());

        Ok(image)
    }

    /// Spawns a dedicated background worker thread to rasterize `page_index` at `scale`.
    pub fn render_page_on_background_thread(
        &self,
        page_index: usize,
        scale: f32,
    ) -> std::thread::JoinHandle<Result<Arc<RenderImage>>> {
        let doc = self.clone();
        std::thread::spawn(move || doc.render_page(page_index, scale))
    }
}

/// Native GPUI PDF viewer pane with a 34px quiet header, page navigation, zoom, and
/// asynchronous background rasterization.
pub struct PdfPreviewPane {
    open: bool,
    title: SharedString,
    document: Option<PdfDocument>,
    current_page: usize,
    zoom: f32,
    rendered_page: Option<Arc<RenderImage>>,
    loading: bool,
    error: Option<String>,
    generation: u64,
    render_task: Option<Task<()>>,
}

impl Default for PdfPreviewPane {
    fn default() -> Self {
        Self::new()
    }
}

impl PdfPreviewPane {
    /// Creates a closed PDF preview pane with no loaded document or page buffers.
    pub fn new() -> Self {
        Self {
            open: false,
            title: SharedString::default(),
            document: None,
            current_page: 0,
            zoom: 1.0,
            rendered_page: None,
            loading: false,
            error: None,
            generation: 0,
            render_task: None,
        }
    }

    /// True while the PDF pane is open (displaying a document, loading state, or error).
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Current toolbar filename or document title.
    pub fn title(&self) -> &str {
        self.title.as_ref()
    }

    /// Zero-based active page index.
    pub fn current_page(&self) -> usize {
        self.current_page
    }

    /// Total page count of the loaded PDF, or `0` if none is open.
    pub fn page_count(&self) -> usize {
        self.document.as_ref().map_or(0, PdfDocument::page_count)
    }

    /// Current zoom multiplier (`1.0` = `100%`).
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// True while a background rasterization task is in flight for the active page.
    pub fn is_loading(&self) -> bool {
        self.loading
    }

    /// Latest load or render error message, if any.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Reference to the loaded `PdfDocument`, if open and valid.
    pub fn document(&self) -> Option<&PdfDocument> {
        self.document.as_ref()
    }

    /// Opens a PDF file from disk, parsing metadata on a background thread before rendering page 1.
    pub fn open_file(&mut self, path: impl AsRef<Path>, cx: &mut Context<Self>) {
        let path_buf = path.as_ref().to_path_buf();
        let label = path_buf
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .unwrap_or("Document.pdf")
            .to_owned();

        self.prepare_for_new_load(SharedString::from(label));
        let generation = self.generation;

        let bg = cx.background_spawn(async move {
            let doc = PdfDocument::from_path(&path_buf)?;
            let first_page = doc.render_page(0, 1.0)?;
            anyhow::Ok((doc, first_page))
        });

        self.render_task = Some(cx.spawn(async move |weak, cx| {
            let result = bg.await;
            let _ = weak.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok((doc, image)) => {
                        this.document = Some(doc);
                        this.rendered_page = Some(image);
                        this.error = None;
                    }
                    Err(err) => {
                        this.document = None;
                        this.rendered_page = None;
                        this.error = Some(format!("{err:#}"));
                    }
                }
                cx.notify();
            });
        }));

        cx.notify();
    }

    /// Opens an in-memory PDF byte buffer, parsing and rasterizing page 1 on a background thread.
    pub fn open_bytes(
        &mut self,
        title: impl Into<SharedString>,
        bytes: Vec<u8>,
        cx: &mut Context<Self>,
    ) {
        self.prepare_for_new_load(title.into());
        let generation = self.generation;

        let bg = cx.background_spawn(async move {
            let doc = PdfDocument::from_bytes(bytes)?;
            let first_page = doc.render_page(0, 1.0)?;
            anyhow::Ok((doc, first_page))
        });

        self.render_task = Some(cx.spawn(async move |weak, cx| {
            let result = bg.await;
            let _ = weak.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok((doc, image)) => {
                        this.document = Some(doc);
                        this.rendered_page = Some(image);
                        this.error = None;
                    }
                    Err(err) => {
                        this.document = None;
                        this.rendered_page = None;
                        this.error = Some(format!("{err:#}"));
                    }
                }
                cx.notify();
            });
        }));

        cx.notify();
    }

    /// Opens an already-parsed `PdfDocument` directly at page 1.
    pub fn open_document(
        &mut self,
        title: impl Into<SharedString>,
        document: PdfDocument,
        cx: &mut Context<Self>,
    ) {
        self.open = true;
        self.title = title.into();
        self.document = Some(document);
        self.current_page = 0;
        self.zoom = 1.0;
        self.rendered_page = None;
        self.error = None;
        self.schedule_active_page_render(cx);
    }

    /// Navigates to the previous page if not already on page 1.
    pub fn prev_page(&mut self, cx: &mut Context<Self>) {
        if self.current_page > 0 {
            self.go_to_page(self.current_page - 1, cx);
        }
    }

    /// Navigates to the next page if one exists.
    pub fn next_page(&mut self, cx: &mut Context<Self>) {
        let count = self.page_count();
        if count > 0 && self.current_page + 1 < count {
            self.go_to_page(self.current_page + 1, cx);
        }
    }

    /// Jumps to zero-based `page_index` and schedules background rendering on cache miss.
    pub fn go_to_page(&mut self, page_index: usize, cx: &mut Context<Self>) {
        let count = self.page_count();
        if count == 0 {
            return;
        }
        let clamped = page_index.min(count - 1);
        if clamped == self.current_page && self.rendered_page.is_some() {
            return;
        }
        self.current_page = clamped;
        self.schedule_active_page_render(cx);
    }

    /// Increases zoom by `25%` and re-renders the active page.
    pub fn zoom_in(&mut self, cx: &mut Context<Self>) {
        self.set_zoom(self.zoom + PDF_ZOOM_STEP, cx);
    }

    /// Decreases zoom by `25%` and re-renders the active page.
    pub fn zoom_out(&mut self, cx: &mut Context<Self>) {
        self.set_zoom(self.zoom - PDF_ZOOM_STEP, cx);
    }

    /// Resets zoom to `100%`.
    pub fn reset_zoom(&mut self, cx: &mut Context<Self>) {
        self.set_zoom(1.0, cx);
    }

    /// Sets zoom within `[PDF_MIN_ZOOM, PDF_MAX_ZOOM]` and triggers background rasterization.
    pub fn set_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        let clamped = (zoom.clamp(PDF_MIN_ZOOM, PDF_MAX_ZOOM) * 100.0).round() / 100.0;
        if (clamped - self.zoom).abs() < f32::EPSILON {
            return;
        }
        self.zoom = clamped;
        if self.document.is_some() {
            self.schedule_active_page_render(cx);
        } else {
            cx.notify();
        }
    }

    /// Closes the PDF preview pane, cancelling any in-flight render and freeing cached pages.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        self.render_task = None;
        if let Some(doc) = self.document.take() {
            doc.clear_cache();
        }
        self.rendered_page = None;
        self.open = false;
        self.loading = false;
        self.title = SharedString::default();
        self.current_page = 0;
        self.zoom = 1.0;
        self.error = None;
        cx.notify();
    }

    fn prepare_for_new_load(&mut self, title: SharedString) {
        self.generation = self.generation.wrapping_add(1);
        self.render_task = None;
        self.open = true;
        self.title = title;
        self.document = None;
        self.current_page = 0;
        self.zoom = 1.0;
        self.rendered_page = None;
        self.loading = true;
        self.error = None;
    }

    fn schedule_active_page_render(&mut self, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        self.render_task = None;

        let Some(doc) = self.document.clone() else {
            return;
        };

        let page_index = self.current_page;
        let scale = self.zoom;

        if let Some(cached) = doc.get_cached_page(page_index, scale) {
            self.rendered_page = Some(cached);
            self.loading = false;
            self.error = None;
            cx.notify();
            return;
        }

        self.loading = true;
        self.error = None;
        let generation = self.generation;

        let bg = cx.background_spawn(async move { doc.render_page(page_index, scale) });

        self.render_task = Some(cx.spawn(async move |weak, cx| {
            let result = bg.await;
            let _ = weak.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(image) => {
                        this.rendered_page = Some(image);
                        this.error = None;
                    }
                    Err(err) => {
                        this.rendered_page = None;
                        this.error = Some(format!("{err:#}"));
                    }
                }
                cx.notify();
            });
        }));

        cx.notify();
    }
}

impl Render for PdfPreviewPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }

        let palette = BeepPalette::current(cx);
        let page_count = self.page_count();
        let has_doc = page_count > 0;
        let zoom_pct = (self.zoom * 100.0).round() as u32;

        let mut left = div()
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
            );

        if has_doc {
            let page_label = format!("Page {}/{}", self.current_page + 1, page_count);
            left = left.child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child(SharedString::from(page_label)),
            );
        } else if self.loading {
            left = left.child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child("PDF"),
            );
        }

        let can_prev = has_doc && self.current_page > 0;
        let can_next = has_doc && self.current_page + 1 < page_count;
        let can_zoom_out = has_doc && self.zoom > PDF_MIN_ZOOM;
        let can_zoom_in = has_doc && self.zoom < PDF_MAX_ZOOM;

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
            .child(render_pdf_text_button(
                "pdf-preview-prev",
                "Prev",
                false,
                can_prev,
                &palette,
                cx.listener(|this, _, _, cx| this.prev_page(cx)),
            ))
            .child(render_pdf_text_button(
                "pdf-preview-next",
                "Next",
                false,
                can_next,
                &palette,
                cx.listener(|this, _, _, cx| this.next_page(cx)),
            ))
            .child(render_pdf_icon_button(
                "pdf-preview-zoom-out",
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
            .child(render_pdf_text_button(
                "pdf-preview-zoom-reset",
                &format!("{zoom_pct}%"),
                true,
                has_doc,
                &palette,
                cx.listener(|this, _, _, cx| this.reset_zoom(cx)),
            ))
            .child(render_pdf_icon_button(
                "pdf-preview-zoom-in",
                icons::render_glyph(UiGlyph::Plus, 11.0, zoom_in_icon_color),
                can_zoom_in,
                &palette,
                cx.listener(|this, _, _, cx| this.zoom_in(cx)),
            ))
            .child(render_pdf_icon_button(
                "pdf-preview-close",
                icons::render_glyph(UiGlyph::Close, 11.0, palette.muted),
                true,
                &palette,
                cx.listener(|this, _, _, cx| this.close(cx)),
            ));

        let toolbar = div()
            .h(px(PDF_TOOLBAR_HEIGHT_PX))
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

        let body = if let Some(err) = &self.error {
            render_pdf_placeholder("Unable to load PDF", Some(err), &palette)
        } else if let Some(render_image) = &self.rendered_page {
            let size = render_image.size(0);
            let w = i32::from(size.width).max(1) as f32;
            let h = i32::from(size.height).max(1) as f32;

            let page_frame = div()
                .border_1()
                .border_color(palette.border)
                .overflow_hidden()
                .child(img(render_image.clone()).w(px(w)).h(px(h)));

            div()
                .id("pdf-preview-canvas")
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
                            this.set_zoom(this.zoom + dy.signum() * PDF_ZOOM_STEP, cx);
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
                        .child(page_frame),
                )
                .into_any_element()
        } else {
            let status_text = if self.loading {
                format!("Rendering page {}...", self.current_page + 1)
            } else {
                "No PDF open".to_owned()
            };
            render_pdf_placeholder(&status_text, None, &palette)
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

fn render_pdf_text_button(
    id: &'static str,
    label: &str,
    mono: bool,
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
        .font_family(if mono { mono_font() } else { sans_font() })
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

fn render_pdf_icon_button(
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

fn render_pdf_placeholder(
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
    use super::{DEFAULT_MAX_CACHED_PAGES, PDF_TOOLBAR_HEIGHT_PX, PdfDocument, PdfPreviewPane};

    /// Builds a valid minimal multi-page PDF-1.4 byte buffer where each page fills a 100x80 pt
    /// canvas with its given RGB color in `[0.0, 1.0]`.
    fn build_synthetic_pdf(page_colors: &[[f32; 3]]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"%PDF-1.4\n");

        let mut offsets = Vec::new();
        let push_obj = |buf: &mut Vec<u8>, offs: &mut Vec<usize>, id: usize, body: &str| {
            offs.push(buf.len());
            buf.extend_from_slice(format!("{id} 0 obj\n{body}\nendobj\n").as_bytes());
        };

        // Object 1: Catalog -> Pages (2 0 R)
        push_obj(
            &mut out,
            &mut offsets,
            1,
            "<< /Type /Catalog /Pages 2 0 R >>",
        );

        let page_count = page_colors.len();
        let mut kids = String::new();
        for idx in 0..page_count {
            let page_obj_id = 3 + idx * 2;
            if !kids.is_empty() {
                kids.push(' ');
            }
            kids.push_str(&format!("{page_obj_id} 0 R"));
        }

        // Object 2: Pages root
        push_obj(
            &mut out,
            &mut offsets,
            2,
            &format!("<< /Type /Pages /Kids [{kids}] /Count {page_count} >>"),
        );

        // Pairs of (Page object, Content stream object)
        for (idx, &[r, g, b]) in page_colors.iter().enumerate() {
            let page_obj_id = 3 + idx * 2;
            let stream_obj_id = page_obj_id + 1;
            let stream_data = format!("{r:.3} {g:.3} {b:.3} rg 0 0 100 80 re f\n");

            push_obj(
                &mut out,
                &mut offsets,
                page_obj_id,
                &format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 80] /Contents {stream_obj_id} 0 R >>"
                ),
            );
            push_obj(
                &mut out,
                &mut offsets,
                stream_obj_id,
                &format!(
                    "<< /Length {} >>\nstream\n{}endstream",
                    stream_data.len(),
                    stream_data
                ),
            );
        }

        let xref_offset = out.len();
        let total_objs = offsets.len() + 1;
        out.extend_from_slice(format!("xref\n0 {total_objs}\n").as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for off in &offsets {
            out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {total_objs} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n"
            )
            .as_bytes(),
        );
        out
    }

    #[test]
    fn enforces_bounded_lru_page_cache_eviction() {
        assert_eq!(DEFAULT_MAX_CACHED_PAGES, 8);
        assert_eq!(PDF_TOOLBAR_HEIGHT_PX, 34.0);

        let colors: Vec<[f32; 3]> = (0..11)
            .map(|i| [i as f32 / 10.0, 0.25, 1.0 - (i as f32 / 10.0)])
            .collect();
        let pdf_bytes = build_synthetic_pdf(&colors);

        let doc = PdfDocument::from_bytes(pdf_bytes).expect("synthetic 11-page PDF should load");
        assert_eq!(doc.page_count(), 11);
        assert_eq!(doc.cache_limit(), 8);
        assert_eq!(doc.cached_page_count(), 0);

        // Render pages 0..8 to fill the 8-page cache completely.
        for page in 0..8 {
            let img = doc.render_page(page, 1.0).expect("page should render");
            let size = img.size(0);
            assert_eq!((i32::from(size.width), i32::from(size.height)), (100, 80));
        }
        assert_eq!(doc.cached_page_count(), 8);
        assert!(doc.is_page_cached(0, 1.0));

        // Promote page 0 so page 1 becomes the least-recently-used entry.
        let promoted = doc.get_cached_page(0, 1.0);
        assert!(promoted.is_some());

        // Rendering pages 8, 9, and 10 must evict pages 1, 2, and 3 while keeping page 0.
        for page in 8..11 {
            doc.render_page(page, 1.0).expect("new page should render");
            assert_eq!(doc.cached_page_count(), 8);
        }

        assert!(
            doc.is_page_cached(0, 1.0),
            "promoted page 0 must survive LRU eviction"
        );
        assert!(!doc.is_page_cached(1, 1.0), "LRU page 1 should be evicted");
        assert!(!doc.is_page_cached(2, 1.0), "LRU page 2 should be evicted");
        assert!(!doc.is_page_cached(3, 1.0), "LRU page 3 should be evicted");
        assert!(
            doc.is_page_cached(10, 1.0),
            "newest page 10 should be cached"
        );

        doc.clear_cache();
        assert_eq!(doc.cached_page_count(), 0);
    }

    #[test]
    fn renders_on_background_thread_into_bgra_render_image() {
        // Pure red `[1.0, 0.0, 0.0]` in PDF must land as `[B=0, G=0, R=255, A=255]` in GPUI BGRA8.
        let pdf_bytes = build_synthetic_pdf(&[[1.0, 0.0, 0.0]]);
        let doc = PdfDocument::from_bytes(pdf_bytes).expect("single-page PDF should parse");

        let image = doc
            .render_page_on_background_thread(0, 1.0)
            .join()
            .expect("background render thread should not panic")
            .expect("background render should succeed");

        let bytes = image
            .as_bytes(0)
            .expect("rendered frame bytes should exist");
        assert_eq!(&bytes[0..4], &[0, 0, 255, 255]);
    }

    #[test]
    fn handles_invalid_pdf_and_out_of_bounds_requests_gracefully() {
        assert!(PdfDocument::from_bytes(Vec::new()).is_err());
        assert!(PdfDocument::from_bytes(b"not a pdf file".to_vec()).is_err());
        assert!(PdfDocument::from_bytes(b"%PDF-1.4\ncorrupt xref".to_vec()).is_err());

        let valid = build_synthetic_pdf(&[[0.2, 0.4, 0.8]]);
        assert!(PdfDocument::with_cache_limit(valid.clone(), 0).is_err());

        let doc = PdfDocument::from_bytes(valid).expect("valid PDF should parse");
        assert!(doc.render_page(1, 1.0).is_err());
        assert!(doc.render_page(0, 0.0).is_err());
        assert!(doc.render_page(0, -1.0).is_err());
        assert!(doc.page_dimensions(5).is_err());

        let pane = PdfPreviewPane::new();
        assert!(!pane.is_open());
        assert_eq!(pane.page_count(), 0);
    }
}
