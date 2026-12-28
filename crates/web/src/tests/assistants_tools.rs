//! The added tools on the backend as `beep-web` starts it: a mesh of its own, loopback only,
//! and a project with a git checkout on this machine.

use super::*;
use crate::config::{Config, Limits};
use std::{fs, os::unix::fs::symlink, path::Path, process::Command, time::Duration};

#[path = "../../../app/src/tests/scratch_home.rs"]
mod scratch_home;

/// Before `main`, on the only thread there is: the node of this process binds loopback alone,
/// fetches nothing and runs no coding agent installed here.
#[ctor::ctor(unsafe)]
fn test_node() {
    // SAFETY: nothing else reads the environment yet.
    unsafe {
        std::env::set_var("BEEP_TEST_BIND", "127.0.0.1:0");
        std::env::set_var("BEEP_NODE_TEST", "1");
        std::env::set_var("BEEP_TEST_NO_INSTALLS", "1");
        std::env::set_var("PATH", "/usr/bin:/bin");
        std::env::set_var("SHELL", "/bin/sh");
    }
}

fn git(folder: &Path, args: &[&str]) {
    let done = Command::new("git")
        .current_dir(folder)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .output()
        .expect("git runs");
    assert!(done.status.success(), "{args:?}: {done:?}");
}

/// A tool's text and whether it failed.
async fn asked(app: &App, tool: &str, args: Value) -> (String, bool) {
    let result = call(app, tool, args, &CancellationToken::new()).await;
    let text = result["content"][0]["text"].as_str().expect("a text");

    (text.to_owned(), result["isError"] == true)
}

#[tokio::test(flavor = "multi_thread")]
async fn files_and_changes_are_read_and_nothing_outside_the_project() {
    let dir = tempfile::tempdir().expect("a folder");
    let dir = dir.path().canonicalize().expect("a real folder");
    let projects = dir.join("projects");
    fs::create_dir(&projects).expect("made");
    let config = Config {
        listen: "127.0.0.1:0".parse().expect("an address"),
        data: dir.join("data"),
        url: None,
        allow_http: false,
        name: "web-box".into(),
        assets: dir.clone(),
        projects: Some(projects.clone()),
        limits: Limits::default(),
    };
    fs::create_dir(&config.data).expect("made");
    let (backend, running, _asked) = crate::host::start(&config).await.expect("it starts");
    let app = backend.app;
    let fleet: State<Arc<Fleet>> = app.state();
    let mut reach = fleet.reach().opened();
    tokio::time::timeout(
        Duration::from_secs(30),
        beep_proto::watched::wait_for(&mut reach, |state| {
            matches!(state, beep_fleet::MeshState::Open(_))
        }),
    )
    .await
    .expect("in time")
    .expect("a mesh");

    let session: State<Arc<beep_fleet::Session>> = app.state();
    let folder = serde_json::from_value(json!({
        "machine_id": fleet.id().to_string(),
        "folder": projects,
    }))
    .expect("a folder of a project");
    let create = beep_proto::CreateProject {
        name: "notes".into(),
        repository: None,
        machine_ids: vec![fleet.id().to_string()],
        folders: vec![folder],
    };
    let desk = session.desk().await.expect("a desk");
    let project = desk.create(&create).await.expect("created").project;

    let checkout = projects.join("notes");
    fs::write(checkout.join("notes.txt"), "first line\n").expect("written");
    git(&checkout, &["add", "."]);
    git(&checkout, &["commit", "-m", "Notes"]);
    fs::write(checkout.join("notes.txt"), "first line\nsecond line\n").expect("written");
    fs::write(dir.join("secret"), "outside the project").expect("written");
    symlink(dir.join("secret"), checkout.join("way-out")).expect("linked");

    let read = |path: &str| json!({ "project": project, "path": path });
    let (text, failed) = asked(&app, "read_file", read("notes.txt")).await;
    assert_eq!(
        (text.as_str(), failed),
        ("first line\nsecond line\n", false)
    );

    let absolute = dir.join("secret").to_string_lossy().into_owned();
    for path in ["../../secret", &absolute, "way-out"] {
        let (text, failed) = asked(&app, "read_file", read(path)).await;
        assert!(failed && text.contains("outside"), "{path}: {text}");
    }

    let (text, failed) = asked(&app, "git_history", json!({ "project": project })).await;
    assert!(!failed && text.contains("Notes"), "{text}");
    let (text, failed) = asked(&app, "work_diff", json!({ "project": project })).await;
    assert!(!failed && text.contains("+second line"), "{text}");

    // Revoked while the call looked things up: nothing is added.
    let revoked = CancellationToken::new();
    revoked.cancel();
    let add = json!({ "project": project, "machine": "web-box" });
    let result = call(&app, "add_project_to_machine", add, &revoked).await;
    assert_eq!(result["content"][0]["text"], REVOKED, "{result}");

    running.stop(Duration::from_secs(6)).await;
}
