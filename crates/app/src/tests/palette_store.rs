use super::*;
use crate::palette_store::places::Place;
use beep_proto::{ImportedProject, MachineSession};
use std::time::SystemTime;

#[test]
fn a_read_taken_before_a_removal_does_not_bring_the_project_back() {
    let project = |name: &str| ImportedProject {
        project: name.into(),
        machine_id: "build-box".into(),
        machine_name: "build-box".into(),
        folder: format!("/srv/{name}"),
        url: format!("https://example.com/{name}"),
        cloned: false,
        imported_at: SystemTime::UNIX_EPOCH,
        display_name: None,
    };
    let mut lists = PaletteLists::default();

    assert!(lists.read_projects(1, vec![project("acme/widget")]));
    // The removal is ticket 3; the read with ticket 2 started before it and still holds the project.
    lists.removed_at = 3;
    lists.forget_project("acme/widget");
    assert!(!lists.read_projects(2, vec![project("acme/widget")]));
    assert!(lists.forgotten_projects.contains("acme/widget"));

    // A read that started after it saw the removal.
    assert!(lists.read_projects(4, Vec::new()));
    assert!(lists.projects.as_deref().unwrap().is_empty());
}

#[test]
fn a_read_older_than_the_one_held_is_dropped() {
    let project = |name: &str| ImportedProject {
        project: name.into(),
        machine_id: "build-box".into(),
        machine_name: "build-box".into(),
        folder: format!("/srv/{name}"),
        url: format!("https://example.com/{name}"),
        cloned: false,
        imported_at: SystemTime::UNIX_EPOCH,
        display_name: None,
    };
    let mut lists = PaletteLists::default();

    assert!(lists.read_projects(3, vec![project("acme/other")]));
    assert!(lists.read_projects(5, Vec::new()));
    // A read that started earlier ends later and must not undo the newer one.
    assert!(!lists.read_projects(4, vec![project("acme/widget")]));
    assert!(lists.projects.as_deref().unwrap().is_empty());
}

fn opened_session(id: &str, cwd: &str) -> MachineSession {
    MachineSession {
        reply: None,
        changes: None,
        id: id.into(),
        machine_id: "build-box".into(),
        machine_name: "build-box".into(),
        agent: "codex".into(),
        title: Some(format!("Session {id}")),
        cwd: cwd.into(),
        status: beep_proto::AgentStatus::Ended {},
        doing: None,
        question: None,
        subagents: 0,
        model: None,
        external: false,
        started_at: SystemTime::UNIX_EPOCH,
        last_activity: SystemTime::UNIX_EPOCH,
        assistant: false,
        account: None,
        persona: None,
        place: None,
        continues: None,
    }
}

#[test]
fn a_session_in_a_place_that_left_is_not_kept_as_opened() {
    let place = ImportedProject {
        project: "acme/widget".into(),
        machine_id: "build-box".into(),
        machine_name: "build-box".into(),
        folder: "/srv/project".into(),
        url: "https://example.com/acme/widget".into(),
        cloned: false,
        imported_at: SystemTime::UNIX_EPOCH,
        display_name: None,
    };
    let mut lists = PaletteLists {
        // Listed too, it would be a place imported again, which is not retired.
        projects: Some(Vec::new()),
        retired_places: vec![Place::from(&place)],
        ..PaletteLists::default()
    };
    lists.open(opened_session("a", "/srv/project"));
    assert!(lists.opened.is_empty());
}
