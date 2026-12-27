use crate::theme::BeepPalette;
use beep_controller::{ControllerHandle, FlshQuantization, FlshSort, ModelId, SharedChange};
use gpui_kit::component::{
    input::{Input, InputState},
    scroll::ScrollableElement as _,
};
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

pub(crate) struct SharedSettings {
    controller: ControllerHandle,
    skills: bool,
    available: bool,
    repository: Entity<InputState>,
    models: Vec<(&'static str, Entity<InputState>)>,
    sort: Option<FlshSort>,
    precisions: Vec<FlshQuantization>,
    confirm: Option<(String, SharedChange)>,
    busy: bool,
    notice: String,
}

impl SharedSettings {
    pub(crate) fn new(
        controller: ControllerHandle,
        skills: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let settings = controller.desktop_settings();
        let available = settings.is_some();
        let saved = settings.unwrap_or_default();
        let repository = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Git repository URL without credentials")
        });
        let models = ["claude", "codex", "opencode", "agy", "hermes", "pi", "flsh"]
            .into_iter()
            .map(|id| {
                let model = saved.models.get(id).cloned().unwrap_or_default();
                (
                    id,
                    cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder("Agent default")
                            .default_value(model)
                    }),
                )
            })
            .collect();
        Self {
            controller,
            skills,
            available,
            repository,
            models,
            sort: saved.provider_sort.and_then(|s| s.parse().ok()),
            precisions: saved
                .quantizations
                .iter()
                .filter_map(|s| s.parse().ok())
                .collect(),
            confirm: None,
            busy: false,
            notice: String::new(),
        }
    }
    fn save(&mut self, change: SharedChange, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.notice.clear();
        let rx = self.controller.change_shared_setting(change);
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = rx
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Save interrupted")));
            let _ = weak.update(cx, |this, cx| {
                this.busy = false;
                this.notice = match result {
                    Ok(()) => "Saved.".into(),
                    Err(e) => e.to_string(),
                };
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for SharedSettings {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let mut root = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .h(px(430.))
            .text_size(px(13.));
        if self.busy {
            return root.child("Saving changes…");
        }
        if !self.available {
            return root.child("Connect to your mesh to manage settings.");
        }
        if !self.notice.is_empty() {
            root = root.child(self.notice.clone());
        }
        if let Some((message, _)) = &self.confirm {
            return root
                .child(message.clone())
                .child(
                    div()
                        .id("confirm-library")
                        .cursor_pointer()
                        .text_color(palette.accent)
                        .child("Confirm")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some((_, change)) = this.confirm.take() {
                                this.save(change, cx);
                            }
                        })),
                )
                .child(
                    div()
                        .id("cancel-library")
                        .cursor_pointer()
                        .child("Cancel")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                );
        }
        let mut list = div()
            .id("shared-settings")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar();
        if self.skills {
            root = root
                .child("Only install trusted skills. New libraries start disabled.")
                .child(
                    div()
                        .flex()
                        .gap(px(10.))
                        .child(div().flex_1().child(Input::new(&self.repository)))
                        .child(
                            div()
                                .id("add-library")
                                .cursor_pointer()
                                .text_color(palette.accent)
                                .child("Add repository")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let url = this.repository.read(cx).value().trim().to_owned();
                                    if !url.is_empty() {
                                        this.save(SharedChange::AddLibrary(url), cx);
                                    }
                                })),
                        ),
                );
            for (idx, (name, skills)) in
                self.controller.library_selections().into_iter().enumerate()
            {
                let mut row = div()
                    .flex()
                    .gap(px(14.))
                    .py(px(8.))
                    .child(div().flex_1().child(name.clone()));
                let update = name.clone();
                row = row.child(
                    div()
                        .id(("update-lib", idx))
                        .cursor_pointer()
                        .text_color(palette.accent)
                        .child("Update")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.confirm = Some((
                                format!("Update {update} on all machines to the latest revision?"),
                                SharedChange::UpdateLibrary(update.clone()),
                            ));
                            cx.notify();
                        })),
                );
                for (label, all) in [("Install all", true), ("Disable all", false)] {
                    let library = name.clone();
                    let message = if all {
                        format!("Install all current and future {library} skills globally?")
                    } else {
                        format!("Disable {library} globally? Project selections stay unchanged.")
                    };
                    let button = div()
                        .id((label, idx))
                        .cursor_pointer()
                        .text_color(palette.accent)
                        .child(label);
                    row = row.child(button.on_click(cx.listener(move |this, _, _, cx| {
                        let change = SharedChange::GlobalSkills {
                            name: library.clone(),
                            all,
                        };
                        this.confirm = Some((message.clone(), change));
                        cx.notify();
                    })));
                }
                let source = name.clone();
                row = row.child(
                    div()
                        .id(("remove-lib", idx))
                        .cursor_pointer()
                        .text_color(palette.err)
                        .child("Remove")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.confirm = Some((
                                format!("Remove {name} and uninstall its skills on all machines?"),
                                SharedChange::RemoveLibrary(name.clone()),
                            ));
                            cx.notify();
                        })),
                );
                list = list.child(row);
                for (index, (skill, global)) in skills.into_iter().enumerate() {
                    let library = source.clone();
                    let label = if global { "Disable" } else { "Install" };
                    let message = format!(
                        "{label} {skill} globally? Only selected skills will be installed."
                    );
                    let selected = skill.clone();
                    let action = div()
                        .id(gpui_kit::SharedString::from(format!("skill-{idx}-{index}")))
                        .cursor_pointer()
                        .text_color(palette.accent)
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let change = SharedChange::SelectSkill {
                                name: library.clone(),
                                skill: selected.clone(),
                                enabled: !global,
                            };
                            this.confirm = Some((message.clone(), change));
                            cx.notify();
                        }));
                    list = list.child(
                        div()
                            .flex()
                            .gap(px(12.))
                            .py(px(4.))
                            .child(div().flex_1().text_color(palette.muted).child(skill))
                            .child(action),
                    );
                }
            }
        } else {
            let mut sort = div().flex().gap(px(12.)).child("Sort providers");
            for (label, value) in [
                ("Default", None),
                ("Price", Some(FlshSort::Price)),
                ("Latency", Some(FlshSort::Latency)),
                ("Throughput", Some(FlshSort::Throughput)),
            ] {
                sort = sort.child(
                    div()
                        .id(label)
                        .cursor_pointer()
                        .text_color(if self.sort == value {
                            palette.accent
                        } else {
                            palette.muted
                        })
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.sort = value;
                            this.notice.clear();
                            cx.notify();
                        })),
                );
            }
            let mut choices = div().flex().flex_wrap().gap(px(10.));
            for q in [
                FlshQuantization::Int4,
                FlshQuantization::Int8,
                FlshQuantization::Fp4,
                FlshQuantization::Fp6,
                FlshQuantization::Fp8,
                FlshQuantization::Fp16,
                FlshQuantization::Bf16,
                FlshQuantization::Fp32,
                FlshQuantization::Unknown,
            ] {
                let label: &'static str = q.into();
                choices = choices.child(
                    div()
                        .id(label)
                        .cursor_pointer()
                        .text_color(if self.precisions.contains(&q) {
                            palette.accent
                        } else {
                            palette.muted
                        })
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.precisions.contains(&q) {
                                this.precisions.retain(|p| *p != q);
                            } else {
                                this.precisions.push(q);
                            }
                            this.notice.clear();
                            cx.notify();
                        })),
                );
            }
            root = root
                .child(sort)
                .child("Allowed precisions · leave all unselected to allow any")
                .child(choices)
                .child(
                    div()
                        .id("save-routing")
                        .cursor_pointer()
                        .text_color(palette.accent)
                        .child("Save routing")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.save(
                                SharedChange::Routing {
                                    sort: this.sort,
                                    precisions: this.precisions.clone(),
                                },
                                cx,
                            )
                        })),
                )
                .child("Default models · clear a field and save to restore the agent default");
            for (idx, (agent, input)) in self.models.iter().enumerate() {
                let agent = *agent;
                let field = input.clone();
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .py(px(4.))
                        .child(div().w(px(90.)).child(agent))
                        .child(div().flex_1().child(Input::new(input)))
                        .child(
                            div()
                                .id(("save-model", idx))
                                .cursor_pointer()
                                .text_color(palette.accent)
                                .child("Save")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let value = field.read(cx).value().trim().to_owned();
                                    this.save(
                                        SharedChange::DefaultModel {
                                            agent: agent.into(),
                                            model: (!value.is_empty())
                                                .then(|| ModelId::from(value)),
                                        },
                                        cx,
                                    );
                                })),
                        ),
                );
            }
        }
        root.child(list)
    }
}
