use super::*;
use std::path::PathBuf;

fn project() -> ProjectSummary {
    ProjectSummary {
        id: "widget".to_owned(),
        name: "acme/widget".to_owned(),
        local_path: Some(PathBuf::from("/srv/widget")),
        group: None,
        active_count: 0,
        needs_you_count: 0,
        pinned: false,
        color_index: 0,
        machine_count: 1,
        primary_machine_name: None,
        synced: false,
        last_activity_ms: 0,
        display_name: None,
        url: Some("https://git.example.com/acme/widget".to_owned()),
        harnesses: None,
    }
}

fn labels(items: Vec<Item>) -> Vec<String> {
    items
        .into_iter()
        .map(|item| match item {
            Item::Do(label, _) => label,
            Item::Separator => "-".to_owned(),
            Item::Section(label) => label.to_uppercase(),
        })
        .collect()
}

#[test]
fn the_page_menu_ends_with_removing_the_project() {
    let shown = labels(page_items(&project(), false, &[]));

    assert_eq!(
        shown,
        [
            "Pin",
            "New window",
            "Rename",
            "Git remotes",
            "Git history",
            "Actions",
            "Sync on all machines",
            "-",
            "AGENTS",
            "Skills",
            "Harnesses",
            "Routines",
            "-",
            "Remove project"
        ]
    );
    assert!(!labels(page_items(&project(), true, &[])).contains(&"New window".to_owned()));
}

#[test]
fn a_row_offers_only_what_the_project_has() {
    let shown = labels(row_items(&project(), false, &[Editor::Zed]));
    assert!(shown.contains(&"Open in editor".to_owned()));
    assert!(shown.contains(&"Open on git.example.com".to_owned()));

    let bare = ProjectSummary {
        local_path: None,
        url: None,
        ..project()
    };
    assert_eq!(
        labels(row_items(&bare, false, &[Editor::Zed])),
        ["New window", "Pin to top", "Rename", "-", "Remove project"]
    );
}

#[test]
fn a_page_is_named_by_its_host() {
    assert_eq!(
        forge_label("https://github.com/acme/widget"),
        Some("GitHub")
    );
    assert_eq!(forge_label("https://git.example.com/a/b"), Some("Forgejo"));
    assert_eq!(forge_label("git@github.com:acme/widget"), None);
    assert_eq!(
        open_on_label("https://GitHub.com/acme/widget").as_deref(),
        Some("Open on GitHub")
    );
}
