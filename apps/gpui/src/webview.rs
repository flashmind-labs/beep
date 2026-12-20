//! Lazy native webview wrapper with zero webview allocation while closed.
//!
//! `LazyHtmlPreview` holds `Option<Entity<gpui_webview::WebView>>` and only
//! builds the child webview when `open_url` or `open_html` is invoked. Calling
//! `close` hides and drops the entity so webview memory returns to baseline.

use gpui_kit::{
    AnyElement, AppContext as _, Context, ElementId, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};
use gpui_webview::WebView;

use crate::icons::{self, UiGlyph};
use crate::theme::{BeepPalette, RADIUS_XS, mono_font, sans_font};

/// Fixed quiet Linear-dark header height above an open webview preview (`34px`).
pub const PREVIEW_TOOLBAR_HEIGHT_PX: f32 = 34.0;

/// Lazily-constructed native HTML/URL preview pane.
pub struct LazyHtmlPreview {
    webview: Option<Entity<WebView>>,
    open: bool,
    title: SharedString,
    subtitle: Option<SharedString>,
    error: Option<String>,
}

impl Default for LazyHtmlPreview {
    fn default() -> Self {
        Self::new()
    }
}

impl LazyHtmlPreview {
    /// Creates a closed preview with no allocated webview.
    pub fn new() -> Self {
        Self {
            webview: None,
            open: false,
            title: SharedString::default(),
            subtitle: None,
            error: None,
        }
    }

    /// True while the preview pane is open (showing either a webview or load error).
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// True only while a live native `WebView` entity is allocated.
    pub fn has_live_webview(&self) -> bool {
        self.webview.is_some()
    }

    /// Current toolbar title.
    pub fn title(&self) -> &str {
        self.title.as_ref()
    }

    /// Opens the preview pane in its Calm empty state without allocating a child webview.
    pub fn open_empty(&mut self, cx: &mut Context<Self>) {
        if let Some(webview) = self.webview.take() {
            webview.update(cx, |wv, _| wv.hide());
        }
        self.open = true;
        self.title = SharedString::from("Preview");
        self.subtitle = None;
        self.error = None;
        cx.notify();
    }

    /// Opens or navigates the lazy webview to `url`.
    pub fn open_url(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open = true;
        self.title = SharedString::from("Preview");
        self.subtitle = Some(SharedString::from(url.clone()));
        self.error = None;

        let dark = BeepPalette::current(cx).dark;

        if let Some(webview) = &self.webview {
            webview.update(cx, |wv, _| {
                let _ = wv.set_theme(wry_theme(dark));
                wv.show();
                wv.load_url(&url);
            });
            cx.notify();
            return;
        }

        let builder = wry::WebViewBuilder::new().with_url(&url);
        self.mount_builder(builder, dark, window, cx);
        cx.notify();
    }

    /// Opens or replaces the lazy webview content with raw HTML.
    pub fn open_html(
        &mut self,
        title: String,
        html: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open = true;
        self.title = SharedString::from(title);
        self.subtitle = None;
        self.error = None;

        let dark = BeepPalette::current(cx).dark;

        if let Some(webview) = &self.webview {
            webview.update(cx, |wv, _| {
                let _ = wv.set_theme(wry_theme(dark));
                wv.show();
                if let Err(err) = wv.raw().load_html(&html) {
                    tracing::warn!("failed to load preview html: {err}");
                }
            });
            cx.notify();
            return;
        }

        let builder = wry::WebViewBuilder::new().with_html(&html);
        self.mount_builder(builder, dark, window, cx);
        cx.notify();
    }

    pub(crate) fn sync_visibility(&self, visible: bool, cx: &mut Context<Self>) {
        if let Some(webview) = &self.webview
            && webview.read(cx).visible() != visible
        {
            webview.update(
                cx,
                |view, _| if visible { view.show() } else { view.hide() },
            );
        }
    }

    /// Hides and drops the child webview so memory returns to baseline.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        if let Some(webview) = self.webview.take() {
            webview.update(cx, |wv, _| wv.hide());
        }
        self.open = false;
        self.title = SharedString::default();
        self.subtitle = None;
        self.error = None;
        cx.notify();
    }

    fn mount_builder(
        &mut self,
        builder: wry::WebViewBuilder,
        dark: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match WebView::build(builder, window, cx) {
            Ok(wv) => {
                let _ = wv.set_theme(wry_theme(dark));
                self.webview = Some(cx.new(|_| wv));
                self.error = None;
            }
            Err(err) => {
                tracing::warn!("failed to create native webview: {err}");
                self.webview = None;
                self.error = Some(err.to_string());
            }
        }
    }
}

fn wry_theme(dark: bool) -> wry::Theme {
    if dark {
        wry::Theme::Dark
    } else {
        wry::Theme::Light
    }
}

impl Render for LazyHtmlPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }

        let palette = BeepPalette::current(cx);
        let leading_glyph = if self.subtitle.is_some() {
            UiGlyph::ExternalLink
        } else {
            UiGlyph::Artifacts
        };

        let mut title_el = div()
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(12.0))
            .text_color(palette.fg)
            .child(self.title.clone());
        if self.subtitle.is_some() {
            title_el = title_el.flex_shrink_0();
        } else {
            title_el = title_el.min_w_0().truncate();
        }

        let mut left = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .min_w_0()
            .child(icons::render_glyph(leading_glyph, 12.5, palette.dim))
            .child(title_el);

        if let Some(subtitle) = &self.subtitle {
            left = left.child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child(subtitle.clone()),
            );
        } else if self.webview.is_some() {
            left = left.child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child("HTML"),
            );
        }

        let close_btn = render_preview_close_button(
            "lazy-html-preview-close",
            &palette,
            cx.listener(|this, _, _, cx| this.close(cx)),
        );

        let toolbar = div()
            .h(px(PREVIEW_TOOLBAR_HEIGHT_PX))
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
            .child(close_btn);

        let body = if let Some(webview) = &self.webview {
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .bg(palette.bg_base)
                .child(webview.clone())
                .into_any_element()
        } else if let Some(error) = &self.error {
            render_html_placeholder("Preview unavailable", Some(error), true, &palette)
        } else {
            render_html_placeholder(
                "No preview loaded",
                Some("Select an HTML, PDF, SVG, or 3D file to preview."),
                false,
                &palette,
            )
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

fn render_preview_close_button(
    id: &'static str,
    palette: &BeepPalette,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let palette = *palette;
    div()
        .id(ElementId::Name(SharedString::from(id)))
        .w(px(24.0))
        .h(px(24.0))
        .rounded(px(RADIUS_XS))
        .bg(palette.bg_surface)
        .border_1()
        .border_color(palette.border)
        .cursor_pointer()
        .hover(move |s| s.bg(palette.bg_hover).border_color(palette.border_strong))
        .flex()
        .items_center()
        .justify_center()
        .on_click(on_click)
        .child(icons::render_glyph(UiGlyph::Close, 11.0, palette.muted))
        .into_any_element()
}

fn render_html_placeholder(
    headline: &str,
    detail: Option<&str>,
    mono_detail: bool,
    palette: &BeepPalette,
) -> AnyElement {
    let mut stack = div()
        .max_w(px(300.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(5.0))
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
                .font_family(if mono_detail {
                    mono_font()
                } else {
                    sans_font()
                })
                .font_weight(FontWeight::NORMAL)
                .text_size(px(if mono_detail { 11.0 } else { 11.5 }))
                .line_height(px(16.5))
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
    use super::{LazyHtmlPreview, PREVIEW_TOOLBAR_HEIGHT_PX};

    #[test]
    fn starts_idle_with_no_live_webview() {
        let preview = LazyHtmlPreview::new();
        assert!(!preview.is_open());
        assert!(!preview.has_live_webview());
        assert_eq!(PREVIEW_TOOLBAR_HEIGHT_PX, 34.0);
    }
}
