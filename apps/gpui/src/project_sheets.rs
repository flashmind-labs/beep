//! The sheets that change a project itself: its name, the harnesses it allows, and removing it.

use crate::{
    composer::display_agent_name,
    project_skills::PanelEvent,
    theme::{BeepPalette, sans_font},
};
use anyhow::{Result, anyhow};
use beep_controller::{
    ControllerHandle, IgnoredSync, ProjectSummary, RenameRepositoryTarget, RepositoryRename,
    RepositoryRenameResult,
};
use gpui_kit::component::{
    Disableable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
};
use gpui_kit::{
    AppContext as _, Context, Div, Entity, EventEmitter, Hsla, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Subscription, Window, div, px,
};

/// The harnesses a project's sheet lists, besides those saved for it.
const HARNESSES: [&str; 6] = ["claude", "codex", "pi", "agy", "flsh", "opencode"];

fn sheet(palette: &BeepPalette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .font_family(sans_font())
        .text_size(px(13.0))
        .text_color(palette.fg)
}

fn line(text: impl Into<SharedString>, color: Hsla) -> Div {
    div()
        .text_size(px(12.0))
        .line_height(px(17.0))
        .text_color(color)
        .child(text.into())
}

fn footer(buttons: [Button; 2]) -> Div {
    div()
        .pt(px(4.0))
        .flex()
        .justify_end()
        .gap(px(8.0))
        .children(buttons)
}

/// One hosted copy of the project's repository.
struct Repository {
    target: RenameRepositoryTarget,
    name: Entity<InputState>,
    picked: bool,
    renamed: bool,
    error: Option<String>,
}

enum Repositories {
    Loading,
    Ready(Vec<Repository>),
    Failed(String),
}

pub(crate) struct RenameProject {
    controller: ControllerHandle,
    /// The project's identity, which a rename leaves as it is.
    project: String,
    /// The label as last saved.
    saved: String,
    name: Entity<InputState>,
    repositories: Repositories,
    busy: bool,
    error: Option<String>,
    _typed: Subscription,
}

impl EventEmitter<PanelEvent> for RenameProject {}

impl RenameProject {
    pub(crate) fn new(
        controller: ControllerHandle,
        project: &ProjectSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let saved = project.label().to_owned();
        let name = cx.new(|cx| InputState::new(window, cx).default_value(saved.clone()));
        name.update(cx, |name, cx| name.focus(window, cx));
        let typed = cx.subscribe_in(&name, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.save(window, cx),
            InputEvent::Change => cx.notify(),
            InputEvent::Focus | InputEvent::Blur => {}
        });
        let mut view = Self {
            controller,
            project: project.name.clone(),
            saved,
            name,
            repositories: Repositories::Loading,
            busy: false,
            error: None,
            _typed: typed,
        };
        view.load(window, cx);
        view
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.repositories = Repositories::Loading;
        let asked = self.controller.rename_repositories(self.project.clone());
        cx.notify();
        cx.spawn_in(window, async move |weak, cx| {
            let found = asked
                .await
                .unwrap_or_else(|_| Err(anyhow!("The search stopped.")));
            let _ = weak.update_in(cx, |this, window, cx| {
                this.repositories = match found {
                    Ok(targets) => Repositories::Ready(
                        targets
                            .into_iter()
                            .map(|target| Repository {
                                name: cx.new(|cx| {
                                    InputState::new(window, cx).default_value(target.name.clone())
                                }),
                                target,
                                picked: false,
                                renamed: false,
                                error: None,
                            })
                            .collect(),
                    ),
                    Err(error) => Repositories::Failed(error.to_string()),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn picked(&self) -> impl Iterator<Item = &Repository> {
        let rows = match &self.repositories {
            Repositories::Ready(rows) => rows.as_slice(),
            Repositories::Loading | Repositories::Failed(_) => &[],
        };
        rows.iter().filter(|row| row.picked && !row.renamed)
    }

    fn typed(&self, cx: &Context<Self>) -> String {
        self.name.read(cx).value().trim().to_owned()
    }

    fn can_save(&self, cx: &Context<Self>) -> bool {
        let name = self.typed(cx);
        !self.busy && !name.is_empty() && (name != self.saved || self.picked().next().is_some())
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_save(cx) {
            return;
        }
        let name = self.typed(cx);
        let repositories = self
            .picked()
            .map(|row| RepositoryRename {
                url: row.target.url.clone(),
                name: row.name.read(cx).value().trim().to_owned(),
            })
            .collect();
        self.busy = true;
        self.error = None;
        let saving =
            self.controller
                .rename_project(self.project.clone(), name.clone(), repositories);
        cx.notify();
        cx.spawn_in(window, async move |weak, cx| {
            let result = saving
                .await
                .unwrap_or_else(|_| Err(anyhow!("The rename stopped.")));
            let _ = weak.update_in(cx, |this, _, cx| {
                this.busy = false;
                match result {
                    Ok(results) => {
                        this.saved = name;
                        if this.take(results) {
                            cx.emit(PanelEvent::Close);
                        }
                    }
                    Err(error) => this.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows how each host answered; whether every one renamed its copy.
    fn take(&mut self, results: Vec<RepositoryRenameResult>) -> bool {
        let Repositories::Ready(rows) = &mut self.repositories else {
            return true;
        };
        let mut all = true;

        for result in results {
            let url = match &result {
                RepositoryRenameResult::Renamed { from, .. } => from,
                RepositoryRenameResult::Failed { url, .. } => url,
            };
            let Some(row) = rows.iter_mut().find(|row| row.target.url == *url) else {
                continue;
            };
            match result {
                RepositoryRenameResult::Renamed { to, .. } => {
                    row.target.url = to;
                    row.renamed = true;
                    row.error = None;
                }
                RepositoryRenameResult::Failed { message, .. } => {
                    row.error = Some(message);
                    all = false;
                }
            }
        }

        all
    }

    fn render_repository(
        &self,
        index: usize,
        row: &Repository,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let page = row
            .target
            .url
            .trim_start_matches("https://")
            .trim_start_matches("http://");

        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        Checkbox::new(("rename-repository", index))
                            .label(row.target.host.clone())
                            .checked(row.picked || row.renamed)
                            .disabled(self.busy || row.renamed)
                            .on_click(cx.listener(move |this, on: &bool, _, cx| {
                                if let Repositories::Ready(rows) = &mut this.repositories
                                    && let Some(row) = rows.get_mut(index)
                                {
                                    row.picked = *on;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        line(page.to_owned(), palette.muted)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .children(row.renamed.then(|| line("Renamed", palette.muted))),
            )
            .children((row.picked && !row.renamed).then(|| {
                div()
                    .pl(px(24.0))
                    .child(Input::new(&row.name).disabled(self.busy))
            }))
            .children(row.error.clone().map(|error| line(error, palette.err)))
    }
}

impl Render for RenameProject {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let mut root = sheet(&palette)
            .child(line("Project name", palette.muted))
            .child(Input::new(&self.name).disabled(self.busy));

        root = match &self.repositories {
            Repositories::Loading => {
                root.child(line("Looking for repository copies…", palette.muted))
            }
            Repositories::Failed(error) => root.child(line(error.clone(), palette.err)).child(
                div().child(
                    Button::new("rename-look-again")
                        .ghost()
                        .label("Try again")
                        .disabled(self.busy)
                        .on_click(cx.listener(|this, _, window, cx| this.load(window, cx))),
                ),
            ),
            Repositories::Ready(rows) if rows.is_empty() => root,
            Repositories::Ready(rows) => {
                let rows: Vec<Div> = rows
                    .iter()
                    .enumerate()
                    .map(|(index, row)| self.render_repository(index, row, &palette, cx))
                    .collect();
                root.child(line("Also rename repositories", palette.muted))
                    .children(rows)
            }
        };
        if self.picked().next().is_some() {
            root = root.child(line(
                "Git remotes update when machines reconnect. Folders stay unchanged.",
                palette.muted,
            ));
        }

        let failed = self.picked().any(|row| row.error.is_some());
        let action = if self.busy {
            "Renaming…"
        } else if failed {
            "Retry failed"
        } else {
            "Rename"
        };
        root.children(self.error.clone().map(|error| line(error, palette.err)))
            .child(footer([
                Button::new("rename-cancel")
                    .ghost()
                    .label("Cancel")
                    .disabled(self.busy)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PanelEvent::Close))),
                Button::new("rename-save")
                    .primary()
                    .label(action)
                    .disabled(!self.can_save(cx))
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            ]))
    }
}

pub(crate) struct ProjectHarnesses {
    controller: ControllerHandle,
    project: String,
    shown: Vec<String>,
    /// The harnesses that may run; `None` is every one.
    allowed: Option<Vec<String>>,
    busy: bool,
    error: Option<String>,
}

impl EventEmitter<PanelEvent> for ProjectHarnesses {}

/// The harnesses to list for a project that allows `saved`. No start can pick Hermes.
fn listed_harnesses(saved: Option<&[String]>) -> Vec<String> {
    let mut shown: Vec<String> = HARNESSES.map(str::to_owned).into();
    for agent in saved.unwrap_or_default() {
        if agent != "hermes" && !shown.contains(agent) {
            shown.push(agent.clone());
        }
    }

    shown
}

/// `allowed` with `agent` turned on or off; `None` once every one of `shown` is on.
fn toggle_harness(
    shown: &[String],
    allowed: Option<&[String]>,
    agent: &str,
) -> Option<Vec<String>> {
    let on = |name: &String| allowed.is_none_or(|allowed| allowed.contains(name));
    let picked: Vec<String> = shown
        .iter()
        .filter(|name| on(name) != (*name == agent))
        .cloned()
        .collect();

    (picked.len() < shown.len()).then_some(picked)
}

impl ProjectHarnesses {
    pub(crate) fn new(controller: ControllerHandle, project: &ProjectSummary) -> Self {
        let allowed = project.harnesses.clone();

        Self {
            controller,
            project: project.name.clone(),
            shown: listed_harnesses(allowed.as_deref()),
            allowed,
            busy: false,
            error: None,
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.error = None;
        let saving = self
            .controller
            .save_project_harnesses(self.project.clone(), self.allowed.clone());
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = saving
                .await
                .unwrap_or_else(|_| Err(anyhow!("Save interrupted")));
            let _ = weak.update(cx, |this, cx| {
                this.busy = false;
                close_or_show(result, &mut this.error, PanelEvent::Close, cx);
            });
        })
        .detach();
    }
}

/// Emits `done` when the work went through, else keeps the sheet open with why not.
fn close_or_show<V: EventEmitter<PanelEvent>>(
    result: Result<()>,
    error: &mut Option<String>,
    done: PanelEvent,
    cx: &mut Context<V>,
) {
    match result {
        Ok(()) => cx.emit(done),
        Err(failed) => *error = Some(failed.to_string()),
    }
    cx.notify();
}

impl Render for ProjectHarnesses {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let boxes: Vec<Checkbox> = self
            .shown
            .iter()
            .map(|agent| {
                let on = self.allowed.as_ref().is_none_or(|all| all.contains(agent));
                let slug = agent.clone();
                Checkbox::new(SharedString::from(format!("harness-{agent}")))
                    .label(display_agent_name(agent))
                    .checked(on)
                    .disabled(self.busy)
                    .on_click(cx.listener(move |this, _: &bool, _, cx| {
                        this.allowed = toggle_harness(&this.shown, this.allowed.as_deref(), &slug);
                        cx.notify();
                    }))
            })
            .collect();
        let note = match self.allowed.as_deref() {
            None => "Every harness may run in this project.",
            Some([]) => "No session starts in this project.",
            Some(_) => "Sessions of other harnesses do not start in this project, on any machine.",
        };

        sheet(&palette)
            .children(boxes)
            // Room for two lines, so a tick never moves the boxes under the pointer.
            .child(line(note, palette.muted).min_h(px(34.0)))
            .children(self.error.clone().map(|error| line(error, palette.err)))
            .child(footer([
                Button::new("harnesses-cancel")
                    .ghost()
                    .label("Cancel")
                    .disabled(self.busy)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PanelEvent::Close))),
                Button::new("harnesses-save")
                    .primary()
                    .label(if self.busy { "Saving…" } else { "Save" })
                    .disabled(self.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            ]))
    }
}

pub(crate) struct RemoveProject {
    controller: ControllerHandle,
    id: String,
    project: String,
    busy: bool,
    error: Option<String>,
}

impl EventEmitter<PanelEvent> for RemoveProject {}

impl RemoveProject {
    pub(crate) fn new(controller: ControllerHandle, project: &ProjectSummary) -> Self {
        Self {
            controller,
            id: project.id.clone(),
            project: project.name.clone(),
            busy: false,
            error: None,
        }
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.error = None;
        let removing = self.controller.remove_project(self.project.clone());
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = removing
                .await
                .unwrap_or_else(|_| Err(anyhow!("The removal stopped.")));
            let _ = weak.update(cx, |this, cx| {
                this.busy = false;
                let done = PanelEvent::ProjectRemoved(this.id.clone());
                close_or_show(result, &mut this.error, done, cx);
            });
        })
        .detach();
    }
}

impl Render for RemoveProject {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);

        sheet(&palette)
            .child("Beep forgets it and stops syncing it.")
            .child(line("Files on your machines stay.", palette.muted))
            .children(self.error.clone().map(|error| line(error, palette.err)))
            .child(footer([
                Button::new("remove-cancel")
                    .ghost()
                    .label("Cancel")
                    .disabled(self.busy)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PanelEvent::Close))),
                Button::new("remove-project")
                    .danger()
                    .label(if self.busy {
                        "Removing…"
                    } else {
                        "Remove project"
                    })
                    .disabled(self.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.remove(cx))),
            ]))
    }
}

/// Project-wide sync settings applied on all imported machines.
pub(crate) struct ProjectSyncSheet {
    controller: ControllerHandle,
    project: String,
    loading: bool,
    busy: bool,
    error: Option<String>,
    git_auto_recovery: bool,
    ignored_enabled: bool,
    ignored_folders: Entity<InputState>,
    sync_rules: Entity<TextareaState>,
    syncthing_mode: Option<bool>,
}

impl EventEmitter<PanelEvent> for ProjectSyncSheet {}

impl ProjectSyncSheet {
    pub(crate) fn new(
        controller: ControllerHandle,
        project: &ProjectSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let ignored_folders = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Comma-separated folders, e.g. .env, .cache")
        });
        let sync_rules = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 8)
                .placeholder("Extra .gitignore rules applied after .beepignore")
        });
        let mut view = Self {
            controller,
            project: project.name.clone(),
            loading: true,
            busy: false,
            error: None,
            git_auto_recovery: false,
            ignored_enabled: false,
            ignored_folders,
            sync_rules,
            syncthing_mode: None,
        };
        view.load(window, cx);
        view
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.loading = true;
        self.error = None;
        let rx_recovery = self
            .controller
            .project_git_auto_recovery(self.project.clone(), None);
        let rx_ignored = self
            .controller
            .project_ignored_sync(self.project.clone(), None);
        let rx_rules = self
            .controller
            .project_sync_rules(self.project.clone(), None);
        let rx_syncthing = self
            .controller
            .project_syncthing_mode(self.project.clone(), None);
        cx.notify();

        cx.spawn_in(window, async move |weak, cx| {
            let recovery = rx_recovery.await;
            let ignored = rx_ignored.await;
            let rules = rx_rules.await;
            let syncthing = rx_syncthing.await;
            let _ = weak.update_in(cx, |this, window, cx| {
                this.loading = false;
                if let Ok(Ok(val)) = recovery {
                    this.git_auto_recovery = val;
                }
                if let Ok(Ok(val)) = ignored {
                    this.ignored_enabled = val.enabled;
                    let joined = val.folders.join(", ");
                    this.ignored_folders
                        .update(cx, |input, cx| input.set_value(joined, window, cx));
                }
                if let Ok(Ok(val)) = rules {
                    this.sync_rules
                        .update(cx, |input, cx| input.set_value(val, window, cx));
                }
                if let Ok(Ok(val)) = syncthing {
                    this.syncthing_mode = val;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.loading {
            return;
        }
        self.busy = true;
        self.error = None;

        let folders: Vec<String> = self
            .ignored_folders
            .read(cx)
            .value()
            .split([',', '\n'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        let ignored = IgnoredSync {
            enabled: self.ignored_enabled,
            folders,
        };
        let rules = self.sync_rules.read(cx).value().to_string();
        let rx_recovery = self
            .controller
            .project_git_auto_recovery(self.project.clone(), Some(self.git_auto_recovery));
        let rx_ignored = self
            .controller
            .project_ignored_sync(self.project.clone(), Some(ignored));
        let rx_rules = self
            .controller
            .project_sync_rules(self.project.clone(), Some(rules));
        let rx_syncthing = self.syncthing_mode.map(|mode| {
            self.controller
                .project_syncthing_mode(self.project.clone(), Some(mode))
        });
        cx.notify();

        cx.spawn(async move |weak, cx| {
            let recovery = rx_recovery.await;
            let ignored = rx_ignored.await;
            let rules = rx_rules.await;
            let syncthing = match rx_syncthing {
                Some(rx) => rx
                    .await
                    .unwrap_or_else(|_| Err(anyhow!("Could not save Syncthing mode.")))
                    .map(|_| ()),
                None => Ok(()),
            };
            let result = recovery
                .unwrap_or_else(|_| Err(anyhow!("Could not save Git recovery.")))
                .and_then(|_| {
                    ignored.unwrap_or_else(|_| Err(anyhow!("Could not save ignored folders.")))
                })
                .and_then(|_| rules.unwrap_or_else(|_| Err(anyhow!("Could not save sync rules."))))
                .and(syncthing);

            let _ = weak.update(cx, |this, cx| {
                this.busy = false;
                close_or_show(result, &mut this.error, PanelEvent::Close, cx);
            });
        })
        .detach();
    }
}

impl Render for ProjectSyncSheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let disabled = self.loading || self.busy;

        let mut body = sheet(&palette)
            .child(
                Checkbox::new("sync-git-auto-recovery")
                    .label("Preserve edits before Git sync")
                    .checked(self.git_auto_recovery)
                    .disabled(disabled)
                    .on_click(cx.listener(|this, checked, _, cx| {
                        this.git_auto_recovery = *checked;
                        cx.notify();
                    })),
            )
            .child(line(
                "Stash local edits before updating an idle checkout, then restore them.",
                palette.muted,
            ))
            .child(
                Checkbox::new("sync-ignored-enabled")
                    .label("Sync ignored folders")
                    .checked(self.ignored_enabled)
                    .disabled(disabled)
                    .on_click(cx.listener(|this, checked, _, cx| {
                        this.ignored_enabled = *checked;
                        cx.notify();
                    })),
            );

        if self.ignored_enabled {
            body = body.child(Input::new(&self.ignored_folders).disabled(disabled));
        }

        body = body
            .child(line("Sync rules (.gitignore syntax)", palette.muted))
            .child(Textarea::new(&self.sync_rules).disabled(disabled));

        if let Some(syncthing_on) = self.syncthing_mode {
            body = body.child(
                Checkbox::new("sync-syncthing-mode")
                    .label("Sync files with Syncthing")
                    .checked(syncthing_on)
                    .disabled(disabled)
                    .on_click(cx.listener(|this, checked, _, cx| {
                        this.syncthing_mode = Some(*checked);
                        cx.notify();
                    })),
            );
        }

        body.children(self.error.clone().map(|error| line(error, palette.err)))
            .child(footer([
                Button::new("sync-cancel")
                    .ghost()
                    .label("Cancel")
                    .disabled(self.busy)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PanelEvent::Close))),
                Button::new("sync-save")
                    .primary()
                    .label(if self.busy { "Saving…" } else { "Save" })
                    .disabled(disabled)
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            ]))
    }
}

#[cfg(test)]
#[path = "tests/project_sheets.rs"]
mod tests;
