//! A project's Skills sheet: which library skills its checkouts get on every machine.

use crate::theme::{BeepPalette, chrome_font, sans_font};
use beep_controller::{ControllerHandle, LibrarySkill, Pick, ProjectLibraries, SkillLibrary};
use gpui_kit::component::{
    Disableable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    scroll::ScrollableElement as _,
};
use gpui_kit::{
    Context, Div, EventEmitter, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div, px,
};
use std::collections::{BTreeMap, BTreeSet};

/// What a sheet asks of the window that holds it.
pub(crate) enum PanelEvent {
    Close,
    ManageSkills,
    /// The project of this id is gone.
    ProjectRemoved(String),
    OpenSession {
        machine: String,
        session: String,
    },
}

pub(crate) struct ProjectSkillsView {
    controller: ControllerHandle,
    project: String,
    loaded: Option<ProjectLibraries>,
    picks: BTreeMap<String, Pick>,
    keep_out_of_git: bool,
    /// The library whose skills are listed.
    open: Option<String>,
    busy: bool,
    error: String,
}

impl EventEmitter<PanelEvent> for ProjectSkillsView {}

/// "1 skill", "3 skills".
fn skills(count: usize) -> String {
    if count == 1 {
        "1 skill".to_owned()
    } else {
        format!("{count} skills")
    }
}

fn picked(pick: &Pick, skills: &[LibrarySkill]) -> usize {
    skills.iter().filter(|skill| pick.has(&skill.name)).count()
}

/// Whether `pick` covers every skill of a library that has some.
fn covers_all(pick: &Pick, skills: &[LibrarySkill]) -> bool {
    !skills.is_empty() && picked(pick, skills) == skills.len()
}

/// `pick` with `skill` turned on or off. `All` turned off for one skill keeps every other one.
fn toggle_skill(pick: &Pick, skill: &str, on: bool, skills: &[LibrarySkill]) -> Pick {
    let mut names: BTreeSet<String> = skills
        .iter()
        .filter(|item| pick.has(&item.name))
        .map(|item| item.name.clone())
        .collect();
    if on {
        names.insert(skill.to_owned());
    } else {
        names.remove(skill);
    }

    if names.is_empty() {
        Pick::None
    } else {
        Pick::Only(names)
    }
}

impl ProjectSkillsView {
    pub(crate) fn new(controller: ControllerHandle, project: String) -> Self {
        let loaded = controller.project_skills(&project);
        let picks = loaded
            .iter()
            .flat_map(|loaded| &loaded.libraries)
            .map(|(name, library)| {
                let pick = library.projects.get(&project).cloned().unwrap_or_default();
                (name.clone(), pick)
            })
            .collect();

        Self {
            keep_out_of_git: loaded.as_ref().is_none_or(|l| l.keep_out_of_git),
            controller,
            project,
            loaded,
            picks,
            open: None,
            busy: false,
            error: String::new(),
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error.clear();
        let saved = self.controller.save_project_skills(
            self.project.clone(),
            self.picks.clone(),
            self.keep_out_of_git,
        );
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = saved
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Save interrupted")));
            let _ = weak.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(()) => cx.emit(PanelEvent::Close),
                    Err(error) => this.error = error.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_library(&self, name: &str, library: &SkillLibrary, cx: &mut Context<Self>) -> Div {
        let palette = BeepPalette::current(cx);
        let title = |text: String| {
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(SharedString::from(text))
        };
        let sub = |text: String| {
            div()
                .min_w_0()
                .truncate()
                .text_size(px(12.0))
                .text_color(palette.muted)
                .child(SharedString::from(text))
        };
        let line = || div().flex().items_center().gap(px(8.0));
        let id = SharedString::from(format!("library-{name}"));

        // A library installed globally in full needs nothing in the project.
        if covers_all(&library.global, &library.skills) {
            return line()
                .child(Checkbox::new(id).checked(true).disabled(true))
                .child(title(name.to_owned()))
                .child(sub("Installed globally".to_owned()));
        }

        let pick = self.picks.get(name).cloned().unwrap_or_default();
        let count = picked(&pick, &library.skills);
        let all = covers_all(&pick, &library.skills);
        let covered = if count > 0 && !all {
            format!("{count} of {}", skills(library.skills.len()))
        } else {
            skills(library.skills.len())
        };
        let key = name.to_owned();
        let mut head = line()
            .child(
                Checkbox::new(id)
                    .checked(all)
                    .indeterminate(count > 0 && !all)
                    .disabled(self.busy)
                    .on_click(cx.listener(move |this, on: &bool, _, cx| {
                        let pick = if *on { Pick::All } else { Pick::None };
                        this.picks.insert(key.clone(), pick);
                        cx.notify();
                    })),
            )
            .child(title(name.to_owned()))
            .child(sub(covered))
            .child(div().flex_1());

        let shown = self.open.as_deref() == Some(name);
        if library.skills.len() > 1 {
            let key = name.to_owned();
            head = head.child(
                Button::new(SharedString::from(format!("choose-{name}")))
                    .ghost()
                    .label(if shown { "Hide" } else { "Choose skills" })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open = (!shown).then(|| key.clone());
                        cx.notify();
                    })),
            );
        }

        let mut block = div().flex().flex_col().gap(px(6.0)).child(head);
        if !shown {
            return block;
        }
        for skill in &library.skills {
            let (key, item) = (name.to_owned(), skill.name.clone());
            let skills = library.skills.clone();
            block = block.child(
                line()
                    .pl(px(24.0))
                    .child(
                        Checkbox::new(SharedString::from(format!("skill-{name}-{item}")))
                            .checked(pick.has(&skill.name))
                            .disabled(self.busy)
                            .on_click(cx.listener(move |this, on: &bool, _, cx| {
                                let pick = this.picks.entry(key.clone()).or_default();
                                *pick = toggle_skill(pick, &item, *on, &skills);
                                cx.notify();
                            })),
                    )
                    .child(div().child(SharedString::from(skill.name.clone())))
                    .child(sub(skill.description.clone())),
            );
        }

        block
    }
}

impl Render for ProjectSkillsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let note = |text: &'static str| {
            div()
                .font_family(chrome_font())
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(text)
        };
        let root = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .font_family(sans_font())
            .text_size(px(13.0))
            .text_color(palette.fg);
        let Some(loaded) = self.loaded.clone() else {
            return root.child("Connect to your mesh to manage skills.");
        };

        let mut list = div()
            .id("project-skills-list")
            .max_h(px(300.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .overflow_y_scrollbar();
        for (name, library) in &loaded.libraries {
            list = list.child(self.render_library(name, library, cx));
        }

        let mut root = root;
        if loaded.libraries.is_empty() {
            root = root.child(note("No skill libraries yet. Add one in Settings."));
        }
        root = root
            .child(list)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        Checkbox::new("keep-out-of-git")
                            .label("Keep out of Git")
                            .checked(self.keep_out_of_git)
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                this.keep_out_of_git = *on;
                                cx.notify();
                            })),
                    )
                    .child(note(if self.keep_out_of_git {
                        "Listed in .git/info/exclude"
                    } else {
                        "Installed skills show as changes you can commit"
                    })),
            )
            .child(note(
                "Installed in .claude/skills and .agents/skills on every machine with this project. Skills you wrote there stay.",
            ));
        if !self.error.is_empty() {
            root = root.child(
                div()
                    .text_color(palette.err)
                    .child(SharedString::from(self.error.clone())),
            );
        }

        root.child(
            div()
                .flex()
                .gap(px(8.0))
                .child(
                    Button::new("manage-libraries")
                        .ghost()
                        .label("Manage libraries…")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.busy {
                                cx.emit(PanelEvent::ManageSkills);
                            }
                        })),
                )
                .child(div().flex_1())
                .child(
                    Button::new("cancel-skills")
                        .ghost()
                        .label("Cancel")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.busy {
                                cx.emit(PanelEvent::Close);
                            }
                        })),
                )
                .child(
                    Button::new("save-skills")
                        .primary()
                        .label(if self.busy { "Saving…" } else { "Save" })
                        .disabled(self.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                ),
        )
    }
}

#[cfg(test)]
#[path = "tests/project_skills.rs"]
mod tests;
