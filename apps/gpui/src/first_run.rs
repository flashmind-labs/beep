use crate::theme::BeepPalette;
use beep_controller::ControllerHandle;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

pub(crate) struct FirstRun {
    controller: ControllerHandle,
    ticket: Entity<InputState>,
    busy: bool,
    error: Option<String>,
}

impl FirstRun {
    pub(crate) fn new(
        controller: ControllerHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let ticket = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Desktop invitation")
        });
        Self {
            controller,
            ticket,
            busy: false,
            error: None,
        }
    }

    fn choose(&mut self, join: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let value = self.ticket.read(cx).value();
        let request = self
            .controller
            .setup_desktop(join.then_some(value.as_ref()));
        cx.notify();
        let rx = match request {
            Ok(rx) => rx,
            Err(error) => {
                self.error = Some(error.to_string());
                return;
            }
        };
        self.busy = true;
        self.error = None;
        cx.spawn(async move |weak, cx| {
            let result = rx
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Setup interrupted")));
            let _ = weak.update(cx, |this, cx| {
                this.busy = false;
                this.error = result.err().map(|error| error.to_string());
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for FirstRun {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let mut card = div()
            .flex()
            .flex_col()
            .w(px(450.))
            .max_w(gpui_kit::relative(0.94))
            .gap(px(16.))
            .p(px(24.))
            .bg(palette.bg_surface)
            .border_1()
            .border_color(palette.border)
            .rounded(px(8.))
            .text_size(px(14.))
            .text_color(palette.fg)
            .child(div().text_size(px(24.)).child("Welcome to Beep"));
        if self.busy {
            card = card.child("Connecting this desktop…");
        } else {
            card=card.child("Set up your first computer or connect to a Beep desktop you trust.")
.child(div().id("create-mesh").cursor_pointer().text_color(palette.accent).child("Start a new mesh").on_click(cx.listener(|this,_,_,cx|this.choose(false,cx))))
.child(div().text_color(palette.muted).child("On your other desktop, open Machines and choose Link another desktop. Paste the invitation below."))
.child(Input::new(&self.ticket).w_full())
.child(div().id("join-mesh").cursor_pointer().text_color(palette.accent).child("Join existing mesh").on_click(cx.listener(|this,_,_,cx|this.choose(true,cx))));
            if let Some(error) = &self.error {
                card = card.child(div().text_color(palette.err).child(error.clone()));
            }
        }
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(palette.code_background())
            .child(card)
    }
}
