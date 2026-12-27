//! How a screen sits in the window. Calm puts the title row on the window and the screen below it
//! on a card; Linear fills the pane with both.

use crate::theme::{BeepPalette, RADIUS_MD, Skin};
use gpui_kit::{
    AnyElement, Div, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    WindowControlArea, div, linear_color_stop, linear_gradient, px,
};

/// The gap between the window's frame and the cards on it.
pub(crate) const SHEET_INSET_PX: f32 = 6.;

const TITLE_ROW_PX: f32 = 34.;

/// Content on the window's frame: a bordered card with round corners.
pub(crate) fn sheet(content: Div, palette: &BeepPalette) -> Div {
    content
        .rounded(px(RADIUS_MD))
        .border_1()
        .border_color(palette.border)
        .bg(palette.sheet)
        .overflow_hidden()
}

/// A screen's title row, which also drags the window. Linear draws it `linear_height` high.
pub(crate) fn title_row(linear_height: f32, palette: &BeepPalette) -> Div {
    let row = div()
        .flex_shrink_0()
        .w_full()
        .window_control_area(WindowControlArea::Drag)
        .flex()
        .items_center();

    match Skin::current() {
        Skin::Calm => row.h(px(TITLE_ROW_PX)).pl(px(6.)).pr(px(4.)),
        Skin::Linear => row
            .h(px(linear_height))
            .px(px(16.))
            .bg(palette.bg_base)
            .border_b_1()
            .border_color(palette.border),
    }
}

/// A screen of one card under `header`.
pub(crate) fn page(header: AnyElement, body: impl IntoElement, palette: &BeepPalette) -> Div {
    let body = div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .child(body);

    match Skin::current() {
        Skin::Calm => page_of_cards(header, sheet(body, palette), palette),
        Skin::Linear => page_of_cards(header, body, palette),
    }
}

/// A screen under `header` whose body draws its own cards in Calm.
pub(crate) fn page_of_cards(header: AnyElement, body: Div, palette: &BeepPalette) -> Div {
    let page = div().flex_1().min_w_0().h_full().flex().flex_col();
    let page = match Skin::current() {
        Skin::Calm => page
            .bg(palette.frame)
            .pt(px(SHEET_INSET_PX))
            .pr(px(SHEET_INSET_PX))
            .pb(px(SHEET_INSET_PX)),
        Skin::Linear => page.bg(palette.sheet),
    };

    page.child(header).child(body)
}

/// The light along a card's top edge, which fades to both corners. Calm has none.
pub(crate) fn lit_edge(palette: &BeepPalette) -> Option<AnyElement> {
    if Skin::current() == Skin::Calm {
        return None;
    }
    let peak = if palette.dark {
        palette.fg.opacity(0.18)
    } else {
        palette.accent.opacity(0.16)
    };
    let half = |from: gpui_kit::Hsla, to: gpui_kit::Hsla| {
        div().flex_1().h_full().bg(linear_gradient(
            90.,
            linear_color_stop(from, 0.),
            linear_color_stop(to, 1.),
        ))
    };

    Some(
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(1.))
            .flex()
            .child(half(peak.opacity(0.), peak))
            .child(half(peak, peak.opacity(0.)))
            .into_any_element(),
    )
}
