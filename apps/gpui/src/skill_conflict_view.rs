//! Skill-conflict resolution panel ("Keep this one"): shows each copy of a conflicting skill
//! across machines and lets the user keep one version for the whole mesh.

use crate::theme::{BeepPalette, RADIUS_SM, chrome_font, mono_font, sans_font};
use anyhow::anyhow;
use beep_controller::ControllerHandle;
use beep_proto::node::skills::Conflict;
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    scroll::ScrollableElement as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window, div, px,
};

pub(crate) struct SkillConflictView {
    controller: ControllerHandle,
    focus_name: Option<String>,
    loading: bool,
    keeping: Option<String>,
    conflicts: Vec<Conflict>,
    error: Option<String>,
    message: Option<String>,
}

impl SkillConflictView {
    pub(crate) fn new(
        controller: ControllerHandle,
        focus_name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self {
            controller,
            focus_name,
            loading: false,
            keeping: None,
            conflicts: Vec::new(),
            error: None,
            message: None,
        };
        view.refresh(window, cx);
        view
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        self.error = None;
        let rx = self.controller.skill_conflicts();
        cx.notify();
        cx.spawn_in(window, async move |weak, cx| {
            let result = rx
                .await
                .unwrap_or_else(|_| Err(anyhow!("Could not read skill conflicts.")));
            let _ = weak.update_in(cx, |this, _window, cx| {
                this.loading = false;
                match result {
                    Ok(conflicts) => this.conflicts = conflicts,
                    Err(err) => this.error = Some(err.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn keep(
        &mut self,
        machine: String,
        name: String,
        hash: String,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.keeping.is_some() {
            return;
        }
        self.keeping = Some(format!("{name}:{hash}"));
        self.error = None;
        self.message = None;
        let rx = self
            .controller
            .keep_skill_conflict(machine, name.clone(), hash);
        cx.notify();
        cx.spawn_in(window, async move |weak, cx| {
            let result = rx
                .await
                .unwrap_or_else(|_| Err(anyhow!("Could not keep skill copy.")));
            let _ = weak.update_in(cx, |this, window, cx| {
                this.keeping = None;
                match result {
                    Ok(()) => {
                        this.message = Some(format!(
                            "Kept {name} from {label}. Syncing to all machines."
                        ));
                        this.refresh(window, cx);
                    }
                    Err(err) => this.error = Some(err.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for SkillConflictView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let visible: Vec<&Conflict> = if let Some(target) = &self.focus_name {
            let matched: Vec<&Conflict> = self
                .conflicts
                .iter()
                .filter(|c| c.name == *target)
                .collect();
            if matched.is_empty() {
                self.conflicts.iter().collect()
            } else {
                matched
            }
        } else {
            self.conflicts.iter().collect()
        };

        let mut list = div()
            .id("skill-conflicts-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(px(12.0));

        if self.loading && visible.is_empty() {
            list = list.child(
                div()
                    .text_size(px(13.0))
                    .text_color(palette.dim)
                    .child("Checking skill copies across machines…"),
            );
        } else if visible.is_empty() {
            list = list.child(
                div()
                    .text_size(px(13.0))
                    .text_color(palette.dim)
                    .child("No skill conflicts remain."),
            );
        } else {
            for (c_idx, conflict) in visible.iter().enumerate() {
                let mut card = div()
                    .rounded(px(RADIUS_SM))
                    .border_1()
                    .border_color(palette.border)
                    .p(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.fg)
                            .child(conflict.title()),
                    );

                for (h_idx, held) in conflict.held.iter().enumerate() {
                    let short_hash: String = held.hash.chars().take(8).collect();
                    let machine = held.machine.to_string();
                    let name = conflict.name.clone();
                    let hash = held.hash.clone();
                    let label = held.label.clone();
                    let busy = self.keeping.is_some();
                    card =
                        card.child(
                            div()
                                .pt(px(6.0))
                                .when(h_idx > 0, |row| {
                                    row.border_t_1().border_color(palette.border)
                                })
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(palette.fg)
                                                .child(held.label.clone()),
                                        )
                                        .child(
                                            div()
                                                .font_family(mono_font())
                                                .text_size(px(11.0))
                                                .text_color(palette.dim)
                                                .truncate()
                                                .child(format!(
                                                    "{} · {} B · {}",
                                                    held.folder, held.bytes, short_hash
                                                )),
                                        ),
                                )
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "keep-skill-{c_idx}-{h_idx}"
                                    )))
                                    .primary()
                                    .xsmall()
                                    .disabled(busy)
                                    .label("Keep this one")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.keep(
                                            machine.clone(),
                                            name.clone(),
                                            hash.clone(),
                                            label.clone(),
                                            window,
                                            cx,
                                        );
                                    })),
                                ),
                        );
                }

                list = list.child(card);
            }
        }

        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .h(px(360.0))
            .font_family(sans_font())
            .child(
                div()
                    .font_family(chrome_font())
                    .text_size(px(12.0))
                    .text_color(palette.muted)
                    .child("Pick which copy to keep. It will replace the other copies on every machine."),
            )
            .when_some(self.error.clone(), |root, err| {
                root.child(div().text_size(px(12.0)).text_color(palette.err).child(err))
            })
            .when_some(self.message.clone(), |root, msg| {
                root.child(div().text_size(px(12.0)).text_color(palette.ok).child(msg))
            })
            .child(list)
    }
}
