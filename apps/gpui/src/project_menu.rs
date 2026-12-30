//! What a project's menus offer: the page's own, and the one a right-click on its row opens.

use crate::platform::editors::{self, Editor};
use beep_controller::{ControllerHandle, ProjectSummary};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::{App, Window};
use std::rc::Rc;
use url::Url;

/// Something a user does to a project from its menus or its header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectAction {
    TogglePin,
    NewWindow,
    OpenIn(Editor),
    /// Its repository's web page.
    OpenPage,
    Rename,
    Remotes,
    History,
    Actions,
    SyncSettings,
    Skills,
    Harnesses,
    Routines,
    Remove,
}

/// Runs an action on the project of that id.
pub type RunProjectAction = Rc<dyn Fn(&str, ProjectAction, &mut Window, &mut App)>;

/// The menus of every project in a window.
#[derive(Clone)]
pub struct ProjectMenus {
    pub controller: ControllerHandle,
    /// Whether the window holds one project only, so opening another for it means nothing.
    pub alone: bool,
    pub run: RunProjectAction,
}

impl ProjectMenus {
    /// The `...` menu of a project's page.
    pub fn page(&self, menu: PopupMenu, id: &str) -> PopupMenu {
        self.fill(menu, id, page_items)
    }

    /// The right-click menu of a project's row or card.
    pub fn row(&self, menu: PopupMenu, id: &str) -> PopupMenu {
        self.fill(menu, id, row_items)
    }

    fn fill(
        &self,
        menu: PopupMenu,
        id: &str,
        items: impl FnOnce(&ProjectSummary, bool, &[Editor]) -> Vec<Item>,
    ) -> PopupMenu {
        // Read as the menu opens, so it never offers what a push has since changed.
        let projects = self.controller.projects_arc();
        let Some(project) = projects.iter().find(|project| project.id == id) else {
            return menu;
        };

        items(project, self.alone, &editors::installed())
            .into_iter()
            .fold(menu, |menu, item| match item {
                Item::Separator => menu.separator(),
                Item::Section(label) => menu.label(label),
                Item::Do(label, action) => {
                    let (run, id) = (Rc::clone(&self.run), id.to_owned());
                    let item = PopupMenuItem::new(label)
                        .on_click(move |_, window, cx| run(&id, action, window, cx));
                    menu.item(if action == ProjectAction::Remove {
                        item.danger()
                    } else {
                        item
                    })
                }
            })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Item {
    Do(String, ProjectAction),
    Separator,
    Section(&'static str),
}

fn act(label: impl Into<String>, action: ProjectAction) -> Item {
    Item::Do(label.into(), action)
}

fn page_items(project: &ProjectSummary, alone: bool, _: &[Editor]) -> Vec<Item> {
    let pin = if project.pinned { "Unpin" } else { "Pin" };

    [act(pin, ProjectAction::TogglePin)]
        .into_iter()
        .chain((!alone).then(|| act("New window", ProjectAction::NewWindow)))
        .chain([
            act("Rename", ProjectAction::Rename),
            act("Git remotes", ProjectAction::Remotes),
            act("Git history", ProjectAction::History),
            act("Actions", ProjectAction::Actions),
            act("Sync on all machines", ProjectAction::SyncSettings),
            Item::Separator,
            Item::Section("Agents"),
            act("Skills", ProjectAction::Skills),
            act("Harnesses", ProjectAction::Harnesses),
            act("Routines", ProjectAction::Routines),
            Item::Separator,
            act("Remove project", ProjectAction::Remove),
        ])
        .collect()
}

fn row_items(project: &ProjectSummary, _: bool, editors: &[Editor]) -> Vec<Item> {
    let pin = if project.pinned {
        "Unpin"
    } else {
        "Pin to top"
    };
    let editor = editors.first().filter(|_| project.local_path.is_some());
    let page = project.url.as_deref().and_then(open_on_label);

    [
        act("New window", ProjectAction::NewWindow),
        act(pin, ProjectAction::TogglePin),
    ]
    .into_iter()
    .chain(editor.map(|editor| act("Open in editor", ProjectAction::OpenIn(*editor))))
    .chain(page.map(|label| act(label, ProjectAction::OpenPage)))
    .chain([
        act("Rename", ProjectAction::Rename),
        Item::Separator,
        act("Remove project", ProjectAction::Remove),
    ])
    .collect()
}

/// The host of a web page's address, with its port; `None` for anything else.
pub fn web_host(url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?;

    Some(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    })
}

/// "Open on GitHub", or "Open on <host>" for another host's page.
fn open_on_label(url: &str) -> Option<String> {
    let host = web_host(url)?;
    let name = if host == "github.com" {
        "GitHub"
    } else {
        &host
    };

    Some(format!("Open on {name}"))
}

/// What the header's button for a repository's page says: "GitHub" or "Forgejo".
pub fn forge_label(url: &str) -> Option<&'static str> {
    let host = web_host(url)?;

    Some(if host == "github.com" {
        "GitHub"
    } else {
        "Forgejo"
    })
}

#[cfg(test)]
#[path = "tests/project_menu.rs"]
mod tests;
