//! The page a drawing is made on: white paper, pens, and the ways into a message.

use std::cell::RefCell;
use std::rc::Rc;

use beep_controller::state::ImageAttachment;
use gpui_kit::component::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Bounds, Context, EventEmitter, FocusHandle, Hsla, InteractiveElement as _, IntoElement,
    LineCap, LineJoin, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement,
    PathBuilder, PathStyle, Pixels, Point, Render, StatefulInteractiveElement as _, StrokeOptions,
    Styled, Window, canvas, div, fill, point, px, rgb,
};
use resvg::tiny_skia;

use crate::icons::{self, UiGlyph};
use crate::theme::{BeepPalette, RADIUS_MD, RADIUS_SM, sans_font};

const COLORS: [(&str, u32); 5] = [
    ("Black", 0x1b1f1d),
    ("Red", 0xe03131),
    ("Blue", 0x1971c2),
    ("Green", 0x2f9e44),
    ("Orange", 0xf08c00),
];
const SIZES: [(&str, f32); 3] = [("Thin", 4.0), ("Medium", 8.0), ("Thick", 16.0)];
const PAPER: u32 = 0xffffff;
/// An eraser is wider than the pen it replaces.
const ERASER_SCALE: f32 = 4.0;
/// How far a new point follows the pen, which evens out a shaking hand.
const FOLLOW: f32 = 0.6;
/// The margin around what is sent.
const MARGIN: f32 = 24.0;
/// A small sketch keeps some paper around it rather than filling the picture.
const LEAST: f32 = 240.0;
/// The longest side of the picture sent, in pixels.
const PICTURE_SIDE: f32 = 1536.0;

/// What draws a stroke: a pen of one color, or the eraser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Pen(u32),
    Eraser,
}

#[derive(Clone, Debug)]
pub struct Stroke {
    tool: Tool,
    width: f32,
    /// Where the pen was, in the paper's units.
    points: Vec<(f32, f32)>,
}

impl Stroke {
    fn color(&self) -> u32 {
        match self.tool {
            Tool::Pen(color) => color,
            Tool::Eraser => PAPER,
        }
    }

    fn follow(&mut self, (x, y): (f32, f32)) {
        let (last_x, last_y) = self.points.last().copied().unwrap_or((x, y));
        self.points.push((
            last_x + (x - last_x) * FOLLOW,
            last_y + (y - last_y) * FOLLOW,
        ));
    }

    /// The curves through the middles, so the line shows no corners: each a control point
    /// and an end.
    fn curves(&self) -> impl Iterator<Item = ((f32, f32), (f32, f32))> + '_ {
        let last = self.points.len().saturating_sub(1);
        (1..self.points.len()).map(move |at| {
            let (x, y) = self.points[at];
            let end = match self.points.get(at + 1) {
                Some(&(next_x, next_y)) if at < last => ((x + next_x) / 2.0, (y + next_y) / 2.0),
                _ => (x, y),
            };
            ((x, y), end)
        })
    }
}

/// A drawing in progress, with what it was before each change and what each undo took back.
#[derive(Default)]
struct Drawing {
    strokes: Vec<Rc<Stroke>>,
    past: Vec<Vec<Rc<Stroke>>>,
    future: Vec<Vec<Rc<Stroke>>>,
    /// What every stroke so far covered, those undone too, so a stroke never moves what is
    /// drawn.
    known: Option<[f32; 4]>,
}

impl Drawing {
    fn change(&mut self, strokes: Vec<Rc<Stroke>>) {
        self.past
            .push(std::mem::replace(&mut self.strokes, strokes));
        self.future.clear();
    }

    fn add(&mut self, stroke: Stroke) {
        self.known = [self.known, ink_bounds([&stroke])]
            .into_iter()
            .flatten()
            .reduce(around);
        let mut strokes = self.strokes.clone();
        strokes.push(Rc::new(stroke));
        self.change(strokes);
    }

    fn clear(&mut self) {
        if !self.strokes.is_empty() {
            self.change(Vec::new());
        }
    }

    fn undo(&mut self) {
        if let Some(before) = self.past.pop() {
            self.future
                .push(std::mem::replace(&mut self.strokes, before));
        }
    }

    fn redo(&mut self) {
        if let Some(after) = self.future.pop() {
            self.past.push(std::mem::replace(&mut self.strokes, after));
        }
    }

    fn drawn(&self) -> bool {
        self.strokes
            .iter()
            .any(|stroke| matches!(stroke.tool, Tool::Pen(_)))
    }
}

/// The left, top, right and bottom of what the pens covered.
fn ink_bounds<'a>(strokes: impl IntoIterator<Item = &'a Stroke>) -> Option<[f32; 4]> {
    strokes
        .into_iter()
        .filter(|stroke| matches!(stroke.tool, Tool::Pen(_)))
        .flat_map(|stroke| {
            let half = stroke.width / 2.0;
            stroke
                .points
                .iter()
                .map(move |&(x, y)| [x - half, y - half, x + half, y + half])
        })
        .reduce(around)
}

/// The bounds around both.
fn around(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

/// The picture of the drawing, cropped to what is drawn; `None` when nothing is.
fn picture(strokes: &[Rc<Stroke>]) -> Option<ImageAttachment> {
    let [left, top, right, bottom] = ink_bounds(strokes.iter().map(Rc::as_ref))?;
    let width = (right - left + 2.0 * MARGIN).max(LEAST);
    let height = (bottom - top + 2.0 * MARGIN).max(LEAST);
    let (x, y) = ((left + right - width) / 2.0, (top + bottom - height) / 2.0);
    let scale = (PICTURE_SIDE / width.max(height)).min(2.0);

    // Positive and at most `PICTURE_SIDE`, so the casts hold them.
    let mut pixmap = tiny_skia::Pixmap::new(
        (width * scale).round() as u32,
        (height * scale).round() as u32,
    )?;
    pixmap.fill(tiny_skia::Color::WHITE);
    let transform = tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, -x * scale, -y * scale);

    for stroke in strokes {
        let &(first_x, first_y) = stroke.points.first()?;
        let [_, red, green, blue] = stroke.color().to_be_bytes();
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(red, green, blue, 255);
        paint.anti_alias = true;

        let mut path = tiny_skia::PathBuilder::new();
        if stroke.points.len() == 1 {
            path.push_circle(first_x, first_y, stroke.width / 2.0);
            pixmap.fill_path(
                &path.finish()?,
                &paint,
                tiny_skia::FillRule::Winding,
                transform,
                None,
            );
            continue;
        }

        path.move_to(first_x, first_y);
        for ((cx, cy), (to_x, to_y)) in stroke.curves() {
            path.quad_to(cx, cy, to_x, to_y);
        }
        // A pen that did not move leaves no path to stroke.
        let Some(path) = path.finish() else {
            continue;
        };
        let line = tiny_skia::Stroke {
            width: stroke.width,
            line_cap: tiny_skia::LineCap::Round,
            line_join: tiny_skia::LineJoin::Round,
            ..tiny_skia::Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &line, transform, None);
    }

    let (width, height) = (pixmap.width(), pixmap.height());
    // Opaque all over, so premultiplied and straight alpha are the same bytes.
    let pixels = image::RgbaImage::from_raw(width, height, pixmap.take())?;
    let mut data = std::io::Cursor::new(Vec::new());
    pixels.write_to(&mut data, image::ImageFormat::Png).ok()?;

    Some(ImageAttachment {
        name: "Drawing.png".to_owned(),
        mime: "image/png".to_owned(),
        data: data.into_inner(),
    })
}

pub enum DrawEvent {
    Close,
    /// Puts the picture in the message.
    Add(ImageAttachment),
    /// Sends the message with the picture at once.
    Send(ImageAttachment),
}

/// Where the paper is on screen, and how much smaller the drawing shows on it.
#[derive(Clone, Copy, Default)]
struct Paper {
    bounds: Bounds<Pixels>,
    scale: f32,
}

/// The drawing page. It keeps its drawing while closed, until it is sent or cleared.
pub struct DrawView {
    drawing: Drawing,
    tool: Tool,
    size: f32,
    current: Option<Stroke>,
    paper: Rc<RefCell<Paper>>,
    focus: FocusHandle,
}

impl EventEmitter<DrawEvent> for DrawView {}

impl DrawView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            drawing: Drawing::default(),
            tool: Tool::Pen(COLORS[0].1),
            size: SIZES[1].1,
            current: None,
            paper: Rc::default(),
            focus: cx.focus_handle(),
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        self.drawing.undo();
        cx.notify();
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        self.drawing.redo();
        cx.notify();
    }

    pub fn send(&mut self, cx: &mut Context<Self>) {
        self.give(DrawEvent::Send, cx);
    }

    fn give(&mut self, to: fn(ImageAttachment) -> DrawEvent, cx: &mut Context<Self>) {
        if self.drawing.drawn()
            && let Some(picture) = picture(&self.drawing.strokes)
        {
            cx.emit(to(picture));
        }
    }

    /// Lets go of the drawing once its picture is in a message.
    pub fn forget(&mut self) {
        self.drawing = Drawing::default();
        self.current = None;
    }

    fn at(&self, position: Point<Pixels>) -> (f32, f32) {
        let paper = *self.paper.borrow();
        let inside = |at: Pixels, from: Pixels, side: Pixels| {
            f32::from(at - from).clamp(0.0, f32::from(side).max(0.0))
                / paper.scale.max(f32::EPSILON)
        };

        (
            inside(position.x, paper.bounds.origin.x, paper.bounds.size.width),
            inside(position.y, paper.bounds.origin.y, paper.bounds.size.height),
        )
    }

    fn begin(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let width = match self.tool {
            Tool::Eraser => self.size * ERASER_SCALE,
            Tool::Pen(_) => self.size,
        };
        self.current = Some(Stroke {
            tool: self.tool,
            width,
            points: vec![self.at(event.position)],
        });
        cx.notify();
    }

    fn extend(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The button was let go outside the window.
        if event.pressed_button != Some(MouseButton::Left) {
            return self.end(window, cx);
        }
        let to = self.at(event.position);
        if let Some(stroke) = &mut self.current {
            stroke.follow(to);
            cx.notify();
        }
    }

    fn end(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(stroke) = self.current.take() {
            self.drawing.add(stroke);
            cx.notify();
        }
    }

    fn paper(&self) -> impl IntoElement {
        let strokes = self.drawing.strokes.clone();
        let current = self.current.clone();
        let known = self.drawing.known;
        let paper = Rc::clone(&self.paper);

        canvas(
            move |bounds, _, _| {
                let mut paper = paper.borrow_mut();
                // Only a new paper size changes the scale.
                if paper.bounds.size != bounds.size {
                    paper.scale = known.map_or(1.0, |[_, _, right, bottom]| {
                        (f32::from(bounds.size.width) / right.max(1.0))
                            .min(f32::from(bounds.size.height) / bottom.max(1.0))
                            .min(1.0)
                    });
                }
                paper.bounds = bounds;
                paper.scale
            },
            move |bounds, scale, window, _| {
                for stroke in strokes.iter().map(Rc::as_ref).chain(&current) {
                    paint_stroke(stroke, bounds.origin, scale, window);
                }
            },
        )
        .absolute()
        .inset_0()
        .size_full()
    }

    fn tool_button(
        &self,
        id: &'static str,
        on: bool,
        mark: impl IntoElement,
        palette: BeepPalette,
        pick: impl Fn(&mut Self) + 'static,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(id)
            .debug_selector(move || format!("draw-{id}"))
            .size(px(32.0))
            .rounded(px(RADIUS_MD))
            .border_2()
            .border_color(if on {
                palette.accent
            } else {
                gpui_kit::transparent_black()
            })
            .cursor_pointer()
            .hover(move |s| s.bg(palette.hover))
            .flex()
            .items_center()
            .justify_center()
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(id).build(window, cx)
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                pick(this);
                cx.notify();
            }))
            .child(mark)
    }
}

fn paint_stroke(stroke: &Stroke, origin: Point<Pixels>, scale: f32, window: &mut Window) {
    let Some(&first) = stroke.points.first() else {
        return;
    };
    let place = |(x, y): (f32, f32)| point(origin.x + px(x * scale), origin.y + px(y * scale));
    let color = Hsla::from(rgb(stroke.color()));
    let width = px(stroke.width * scale);

    if stroke.points.len() == 1 {
        let center = place(first);
        let dot = Bounds {
            origin: point(center.x - width / 2.0, center.y - width / 2.0),
            size: gpui_kit::size(width, width),
        };
        window.paint_quad(fill(dot, color).corner_radii(width / 2.0));
        return;
    }

    let mut path = PathBuilder::stroke(width).with_style(PathStyle::Stroke(StrokeOptions {
        line_width: f32::from(width),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..StrokeOptions::default()
    }));
    path.move_to(place(first));
    for (control, end) in stroke.curves() {
        path.curve_to(place(end), place(control));
    }
    // A pen that did not move leaves no path to stroke.
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

impl Render for DrawView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let drawn = self.drawing.drawn();
        let height = (f32::from(window.viewport_size().height) - 48.0).min(720.0);

        let head_button = |id: &'static str, glyph, name: &'static str, enabled: bool| {
            Button::new(id)
                .ghost()
                .size(px(28.0))
                .tooltip(name)
                .disabled(!enabled)
                .child(icons::render_glyph(
                    glyph,
                    14.0,
                    if enabled { palette.fg } else { palette.dim },
                ))
        };
        let head = div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .child(div().flex_1().px(px(4.0)).text_size(px(14.0)).child("Draw"))
            .child(
                head_button(
                    "draw-undo",
                    UiGlyph::Undo,
                    "Undo",
                    !self.drawing.past.is_empty(),
                )
                .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
            )
            .child(
                head_button(
                    "draw-redo",
                    UiGlyph::Redo,
                    "Redo",
                    !self.drawing.future.is_empty(),
                )
                .on_click(cx.listener(|this, _, _, cx| this.redo(cx))),
            )
            .child(
                head_button(
                    "draw-clear",
                    UiGlyph::Trash,
                    "Clear",
                    !self.drawing.strokes.is_empty(),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.drawing.clear();
                    cx.notify();
                })),
            )
            .child(
                div().ml(px(10.0)).child(
                    head_button("draw-close", UiGlyph::Close, "Close", true)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(DrawEvent::Close))),
                ),
            );

        let paper = div()
            .id("draw-paper")
            .debug_selector(|| "draw-paper".into())
            .flex_1()
            .min_h_0()
            .relative()
            .overflow_hidden()
            .rounded(px(RADIUS_SM))
            .bg(rgb(PAPER))
            .border_1()
            .border_color(palette.border)
            .cursor_crosshair()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::begin))
            .child(self.paper())
            .when(
                self.drawing.strokes.is_empty() && self.current.is_none(),
                |paper| {
                    paper.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(13.0))
                            .text_color(rgb(0x767676))
                            .child("Draw here"),
                    )
                },
            );

        let mut colors = div().flex().gap(px(2.0));
        for (name, value) in COLORS {
            let dot = div()
                .size(px(18.0))
                .rounded_full()
                .bg(rgb(value))
                .border_1()
                .border_color(palette.fg.opacity(0.25));
            colors = colors.child(self.tool_button(
                name,
                self.tool == Tool::Pen(value),
                dot,
                palette,
                move |this| this.tool = Tool::Pen(value),
                cx,
            ));
        }
        colors = colors.child(self.tool_button(
            "Eraser",
            self.tool == Tool::Eraser,
            icons::render_glyph(UiGlyph::Eraser, 18.0, palette.muted),
            palette,
            |this| this.tool = Tool::Eraser,
            cx,
        ));
        let mut sizes = div().flex().gap(px(2.0));
        for (name, value) in SIZES {
            let dot = div().size(px(value)).rounded_full().bg(palette.muted);
            sizes = sizes.child(self.tool_button(
                name,
                self.size == value,
                dot,
                palette,
                move |this| this.size = value,
                cx,
            ));
        }

        let sheet = div()
            .id("draw-sheet")
            .w_full()
            .max_w(px(880.0))
            .h(px(height))
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .rounded(px(RADIUS_MD))
            .border_1()
            .border_color(palette.border)
            .bg(palette.bg_surface)
            .text_color(palette.fg)
            .font_family(sans_font())
            .child(head)
            .child(paper)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap(px(12.0))
                    .child(colors)
                    .child(sizes),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.0))
                    .child(
                        div().debug_selector(|| "draw-add".into()).child(
                            Button::new("draw-add")
                                .label("Add to message")
                                .disabled(!drawn)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.give(DrawEvent::Add, cx)),
                                ),
                        ),
                    )
                    .child(
                        Button::new("draw-send")
                            .primary()
                            .label("Send")
                            .disabled(!drawn)
                            .on_click(cx.listener(|this, _, _, cx| this.send(cx))),
                    ),
            );

        div()
            .id("draw-page")
            .track_focus(&self.focus)
            .size_full()
            .p(px(24.0))
            .flex()
            .items_center()
            .justify_center()
            // A stroke goes on where the pen leaves the paper.
            .on_mouse_move(cx.listener(Self::extend))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, window, cx| this.end(window, cx)),
            )
            .child(sheet)
    }
}

#[cfg(test)]
#[path = "tests/draw_view.rs"]
mod tests;
