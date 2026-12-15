//! Lazy native webview wrapper with zero webview allocation while closed.
//!
//! `LazyHtmlPreview` holds `Option<Entity<gpui_webview::WebView>>` and only
//! builds the child webview when `open_url` or `open_html` is invoked. Calling
//! `close` hides and drops the entity so webview memory returns to baseline.

use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Window, div, px,
};
use gpui_webview::WebView;

use crate::theme::{BeepPalette, RADIUS_MD, mono_font, sans_font};

/// Toolbar height above an open webview preview.
pub const PREVIEW_TOOLBAR_HEIGHT_PX: f32 = 36.0;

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

        let mut left = div().flex().items_center().gap(px(8.0)).min_w_0().child(
            div()
                .flex_shrink_0()
                .font_family(sans_font())
                .text_size(px(12.5))
                .text_color(palette.fg)
                .child(self.title.clone()),
        );

        if let Some(subtitle) = &self.subtitle {
            left = left.child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(mono_font())
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .child(subtitle.clone()),
            );
        }

        let toolbar = div()
            .h(px(PREVIEW_TOOLBAR_HEIGHT_PX))
            .flex_shrink_0()
            .w_full()
            .px(px(12.0))
            .bg(palette.frame)
            .border_b_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(left)
            .child(
                Button::new("lazy-html-preview-close")
                    .ghost()
                    .xsmall()
                    .label("Close")
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            );

        let body = if let Some(webview) = &self.webview {
            div().flex_1().min_h_0().w_full().child(webview.clone())
        } else if let Some(error) = &self.error {
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.0))
                .child(
                    div()
                        .max_w(px(340.0))
                        .p(px(16.0))
                        .rounded(px(RADIUS_MD))
                        .bg(palette.elevated)
                        .border_1()
                        .border_color(palette.border)
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .font_family(sans_font())
                                .text_size(px(13.5))
                                .text_color(palette.err)
                                .child("Preview unavailable"),
                        )
                        .child(
                            div()
                                .font_family(mono_font())
                                .text_size(px(11.5))
                                .text_color(palette.muted)
                                .child(SharedString::from(error.clone())),
                        ),
                )
        } else {
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.0))
                .child(
                    div()
                        .max_w(px(340.0))
                        .p(px(16.0))
                        .rounded(px(RADIUS_MD))
                        .bg(palette.elevated)
                        .border_1()
                        .border_color(palette.border)
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .font_family(sans_font())
                                .text_size(px(13.5))
                                .text_color(palette.fg)
                                .child("No preview loaded"),
                        )
                        .child(
                            div()
                                .font_family(sans_font())
                                .text_size(px(12.5))
                                .line_height(px(18.0))
                                .text_color(palette.muted)
                                .child(
                                    "Click an HTML, PDF, SVG, or 3D file in the Files dock or chat to open it here.",
                                ),
                        ),
                )
        };

        div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(palette.sheet)
            .border_l_1()
            .border_color(palette.border)
            .child(toolbar)
            .child(body)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{LazyHtmlPreview, PREVIEW_TOOLBAR_HEIGHT_PX};

    #[test]
    fn starts_idle_with_no_live_webview() {
        let preview = LazyHtmlPreview::new();
        assert!(!preview.is_open());
        assert!(!preview.has_live_webview());
        assert_eq!(PREVIEW_TOOLBAR_HEIGHT_PX, 36.0);
    }
}
