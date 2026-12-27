use super::*;
use crate::palette_store::lists::PaletteLists;
use beep_proto::SessionId;
use beep_proto::{AgentStatus, ImportedProject, MachineSession};
use std::time::{Duration, SystemTime};

/// What the desktop app can do.
pub(in crate::palette) const DESKTOP: crate::Capabilities = crate::Capabilities {
    local_host: true,
    metrics_recording: true,
    autostart: true,
    image_clipboard: true,
    desktop_control: true,
    option_taps: true,
    native_files: true,
    syncthing: true,
    plugins: true,
    forwards: true,
    app_window: true,
    voice: true,
    reports: true,
    login_sessions: false,
    auto_projects: false,
};

fn imported(project: &str, machine: &str) -> ImportedProject {
    ImportedProject {
        project: project.to_owned(),
        url: format!("https://example.com/{project}"),
        machine_id: machine.to_owned(),
        machine_name: machine.to_owned(),
        folder: "/srv/project".to_owned(),
        cloned: false,
        imported_at: SystemTime::UNIX_EPOCH,
        display_name: None,
    }
}

fn agent_session(
    id: &str,
    title: Option<&str>,
    cwd: &str,
    machine: &str,
    at: u64,
) -> MachineSession {
    MachineSession {
        reply: None,
        changes: None,
        machine_id: machine.to_owned(),
        machine_name: machine.to_owned(),
        id: SessionId::from(id),
        agent: "claude".to_owned(),
        title: title.map(str::to_owned),
        cwd: cwd.to_owned(),
        status: AgentStatus::Working {},
        doing: None,
        started_at: SystemTime::UNIX_EPOCH,
        last_activity: SystemTime::UNIX_EPOCH + Duration::from_secs(at),
        external: false,
        question: None,
        subagents: 0,
        model: None,
        assistant: false,
        account: None,
        persona: None,
        place: None,
        continues: None,
    }
}

fn titles(entries: &[Entry]) -> Vec<&str> {
    entries.iter().map(|e| e.title.as_str()).collect()
}

#[test]
fn a_project_on_two_machines_is_listed_once() {
    let lists = PaletteLists {
        projects: Some(vec![
            imported("acme/widget", "build-box"),
            imported("acme/widget", "mac-box"),
            imported("acme/relay", "build-box"),
        ]),
        ..PaletteLists::default()
    };
    let projects = build_index(&lists, &[]).projects;
    assert_eq!(titles(&projects), ["acme/widget", "acme/relay"]);
    assert_eq!(projects[0].detail, "build-box");
    assert_eq!(projects[0].keys, ["acme/widget"]);
}

#[test]
fn a_folder_only_coding_agents_worked_in_is_a_project() {
    let sessions = vec![
        agent_session("1", Some("Desktop UI"), "/work/widget", "build-box", 5),
        agent_session("2", None, "/work/widget", "mac-box", 9),
    ];
    let lists = PaletteLists {
        projects: Some(vec![imported("acme/relay", "build-box")]),
        ..PaletteLists::default()
    };
    let projects = build_index(&lists, &sessions).projects;
    assert_eq!(titles(&projects), ["acme/relay", "widget"]);
    assert_eq!(projects[1].id, "widget");
    assert_eq!(
        projects[1].detail,
        "Not imported · 2 sessions · build-box, mac-box"
    );
}

#[test]
fn projects_are_listed_once_across_lists() {
    let sessions = vec![
        // Inside acme/relay's folder on its machine.
        agent_session("1", None, "/srv/project/sub", "build-box", 1),
        // A checkout named like acme/widget.
        agent_session("2", None, "/home/user/Widget", "mac-box", 2),
    ];
    let lists = PaletteLists {
        projects: Some(vec![
            imported("acme/relay", "build-box"),
            imported("acme/widget", "build-box"),
        ]),
        ..PaletteLists::default()
    };
    let index = build_index(&lists, &sessions);
    assert_eq!(titles(&index.projects), ["acme/relay", "acme/widget"]);
    // The newest session, in the checkout, names the project it lists under.
    assert_eq!(index.sessions[0].project.as_deref(), Some("acme/widget"));
}

#[test]
fn an_untitled_session_is_named_by_its_project() {
    let sessions = vec![agent_session(
        "s1",
        None,
        "/srv/project/src",
        "build-box",
        1,
    )];
    let lists = PaletteLists {
        projects: Some(vec![imported("acme/widget", "build-box")]),
        ..PaletteLists::default()
    };
    let index = build_index(&lists, &sessions);
    assert_eq!(index.sessions[0].title, "acme/widget");
    assert_eq!(index.sessions[0].detail, "acme/widget");
    assert_eq!(titles(&index.projects), ["acme/widget"]);
}

#[test]
fn a_page_in_a_browser_finds_nothing_it_cannot_do() {
    let desktop = DESKTOP;
    // A phone has no plugins and no login item, and keeps what its palette always listed.
    let phone = crate::Capabilities {
        plugins: false,
        autostart: false,
        ..desktop
    };
    let browser = crate::Capabilities {
        app_window: false,
        reports: false,
        ..phone
    };
    let found = |can| {
        let mut index = build_index(&PaletteLists::default(), &[]);
        index.fit(&can);
        [titles(&index.actions), titles(&index.settings)]
            .concat()
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };

    let all = found(desktop);
    assert_eq!(found(phone), all);
    let gone = ["Report a problem", "Plugins", "Launch at login"];
    let left: Vec<String> = all
        .into_iter()
        .filter(|title| !gone.contains(&title.as_str()))
        .collect();
    assert_eq!(found(browser), left);
}
