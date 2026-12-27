//! Settings, Credentials: the saved git host tokens and API keys, and replacing one.

use crate::theme::{BeepPalette, RADIUS_SM, chrome_font, sans_font};
use beep_controller::{ControllerHandle, SavedCredential, SecretText, Service};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::{
    AppContext as _, Context, Div, ElementId, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, px,
};

pub(crate) struct CredentialSettings {
    controller: ControllerHandle,
    rows: Option<Vec<SavedCredential>>,
    /// The id of the row whose secret is being typed.
    editing: Option<String>,
    secret: Entity<InputState>,
    busy: bool,
    error: String,
    _enter: Subscription,
}

fn is_key(service: &Service) -> bool {
    matches!(service, Service::ApiKey { .. })
}

impl CredentialSettings {
    pub(crate) fn new(
        controller: ControllerHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let secret = cx.new(|cx| InputState::new(window, cx).masked(true));
        let enter = cx.subscribe_in(&secret, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.save(window, cx);
            }
        });

        Self {
            rows: controller.credentials(),
            controller,
            editing: None,
            secret,
            busy: false,
            error: String::new(),
            _enter: enter,
        }
    }

    /// Lists the credentials again, as one changed.
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        self.rows = self.controller.credentials();
        cx.notify();
    }

    /// Opens the form of row `id`, or closes it, with an empty field either way.
    fn edit(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let key = self
            .row(id.as_deref())
            .is_some_and(|row| is_key(&row.service));
        self.secret.update(cx, |input, cx| {
            input.set_value("", window, cx);
            let hint = if key {
                "Paste the key"
            } else {
                "Paste the token"
            };
            input.set_placeholder(hint, window, cx);
            if id.is_some() {
                input.focus(window, cx);
            }
        });
        self.editing = id;
        self.error.clear();
        cx.notify();
    }

    fn row(&self, id: Option<&str>) -> Option<&SavedCredential> {
        self.rows
            .iter()
            .flatten()
            .find(|row| Some(row.id.as_str()) == id)
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.row(self.editing.as_deref()) else {
            return;
        };
        if self.busy {
            return;
        }
        let (id, service) = (row.id.clone(), row.service.clone());
        let secret = SecretText::new(self.secret.read(cx).value().trim());
        if secret == SecretText::default() {
            self.error = if is_key(&service) {
                "Paste the key first.".into()
            } else {
                "Paste the token first.".into()
            };
            cx.notify();
            return;
        }

        self.busy = true;
        self.error.clear();
        let saved = self.controller.replace_credential(id, service, secret);
        cx.notify();
        cx.spawn_in(window, async move |weak, cx| {
            let result = saved
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Save interrupted")));
            let _ = weak.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(()) => {
                        this.edit(None, window, cx);
                        this.reload(cx);
                    }
                    Err(error) => {
                        this.error = error.to_string();
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn button(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        palette: &BeepPalette,
    ) -> gpui_kit::Stateful<Div> {
        let hover = palette.bg_hover;
        div()
            .id(id)
            .flex_shrink_0()
            .px(px(10.0))
            .py(px(4.0))
            .rounded(px(RADIUS_SM))
            .border_1()
            .border_color(palette.border)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .text_size(px(12.0))
            .child(label.into())
    }

    fn render_row(&self, row: &SavedCredential, cx: &mut Context<Self>) -> Div {
        let palette = BeepPalette::current(cx);
        let card = div()
            .w_full()
            .p(px(12.0))
            .rounded(px(RADIUS_SM))
            .bg(palette.bg_surface)
            .border_1()
            .border_color(palette.card_border())
            .flex()
            .flex_col()
            .gap(px(8.0));
        let note = |text: &str| {
            div()
                .font_family(chrome_font())
                .text_size(px(11.0))
                .text_color(palette.muted)
                .child(SharedString::from(text.to_owned()))
        };
        let title = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SharedString::from(row.name.clone())),
            )
            .child(note(&row.account));
        let id = row.id.clone();

        if self.editing.as_deref() == Some(row.id.as_str()) {
            let key = is_key(&row.service);
            let help = match &row.service {
                Service::GitHub => "Make one on GitHub with repo access.".to_owned(),
                Service::Forgejo { .. } => format!(
                    "Make one at {}, with repository and issue access.",
                    row.name
                ),
                Service::ApiKey { .. } | Service::Agent { .. } => String::new(),
            };
            let save = match (key, self.busy) {
                (true, false) => "Save",
                (true, true) => "Saving…",
                (false, false) => "Check and save",
                (false, true) => "Checking…",
            };
            let mut form = card
                .child(title.child(note(if key {
                    "Replace the key"
                } else {
                    "Replace the token"
                })))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(div().flex_1().child(Input::new(&self.secret)))
                        .child(
                            Self::button("credential-save", save, &palette)
                                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                        )
                        .child(
                            Self::button("credential-cancel", "Cancel", &palette).on_click(
                                cx.listener(|this, _, window, cx| this.edit(None, window, cx)),
                            ),
                        ),
                );
            if !help.is_empty() {
                form = form.child(note(&help));
            }
            if !self.error.is_empty() {
                form = form.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(palette.err)
                        .child(SharedString::from(self.error.clone())),
                );
            }
            return form;
        }

        let label = if is_key(&row.service) {
            "Replace key"
        } else {
            "Replace token"
        };
        let mut chips = div().flex().flex_wrap().gap(px(8.0));
        if row.unreadable {
            let again = if is_key(&row.service) {
                "Re-enter this key"
            } else {
                "Re-enter this token"
            };
            chips = chips.child(note(again).text_color(palette.err));
        }
        if row.default {
            chips = chips.child(note("default"));
        }
        if !row.env_var.is_empty() {
            chips = chips.child(note(&row.env_var));
        }

        card.child(
            div().flex().items_center().gap(px(8.0)).child(title).child(
                Self::button(
                    SharedString::from(format!("credential-edit-{}", row.id)),
                    label,
                    &palette,
                )
                .on_click(
                    cx.listener(move |this, _, window, cx| this.edit(Some(id.clone()), window, cx)),
                ),
            ),
        )
        .child(chips)
    }
}

impl Render for CredentialSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let root = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .font_family(sans_font())
            .text_size(px(13.0))
            .text_color(palette.fg);
        let Some(rows) = self.rows.clone() else {
            return root.child("Could not load your credentials.");
        };

        let heading = |text: &'static str| {
            div()
                .pt(px(8.0))
                .font_family(chrome_font())
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child(text)
        };
        let (keys, hosts): (Vec<_>, Vec<_>) =
            rows.into_iter().partition(|row| is_key(&row.service));
        let mut root = root;
        for (title, rows) in [("Git hosts", hosts), ("API keys", keys)] {
            root = root.child(heading(title));
            if rows.is_empty() {
                root = root.child(div().text_color(palette.muted).child("None saved"));
            }
            for row in &rows {
                root = root.child(self.render_row(row, cx));
            }
        }

        root
    }
}

#[cfg(test)]
#[path = "tests/credential_settings.rs"]
mod tests;
