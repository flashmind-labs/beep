use super::*;
use std::fs;
use tempfile::TempDir;

#[test]
fn reads_reach_further_than_writes() {
    let work = TempDir::new().unwrap();
    let logs = TempDir::new().unwrap();
    let reach = Reached {
        work: vec![work.path().to_owned()],
        read: vec![logs.path().to_owned()],
        no_write: Vec::new(),
        ..Reached::default()
    };
    let in_logs = real(&logs.path().join("a.jsonl")).unwrap();
    assert!(reach.holds(&in_logs, Access::Read));
    assert!(!reach.holds(&in_logs, Access::Write));
    let in_work = real(&work.path().join("src")).unwrap();
    assert!(reach.holds(&in_work, Access::Write));
    assert!(!reach.holds(Path::new("/etc"), Access::Read));
}

/// `asked` checked as `reachable` does, without the sessions found in
/// the harnesses' logs.
fn check(reach: &Reached, asked: &Path, access: Access) -> Result<PathBuf> {
    let asked = asked.to_str().expect("temp paths are UTF-8");
    let found = real(&resolve(asked, None)?)?;
    if reach.holds(&found, access) {
        Ok(found)
    } else {
        Err(refused(asked, access))
    }
}

#[cfg(unix)]
fn project_reach(project: &TempDir) -> Reached {
    Reached {
        work: vec![project.path().to_owned()],
        ..Reached::default()
    }
}

#[cfg(unix)]
#[test]
fn a_symlink_escape_is_refused() {
    let project = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    fs::write(outside.path().join("id_key"), "secret").unwrap();
    std::os::unix::fs::symlink(outside.path(), project.path().join("out")).unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("id_key"),
        project.path().join("key.png"),
    )
    .unwrap();
    let reach = project_reach(&project);

    for asked in ["out", "out/id_key", "key.png", "out/not-yet.png"] {
        let e = check(&reach, &project.path().join(asked), Access::Read).unwrap_err();
        assert!(
            e.to_string().contains("outside the folders"),
            "{asked}: {e:#}"
        );
    }
}

#[test]
fn antigravity_brain_is_read_only_and_sibling_files_stay_refused() {
    let agy_root = TempDir::new().unwrap();
    let brain = agy_root.path().join("brain");
    let session = brain.join("session-1");
    fs::create_dir_all(&session).unwrap();
    let artifact = session.join("mock.html");
    let token = agy_root.path().join("antigravity-oauth-token");
    fs::write(&artifact, "<p>mock</p>").unwrap();
    fs::write(&token, "secret").unwrap();

    let reach = Reached {
        work: vec![brain.clone()],
        read: vec![brain.clone()],
        no_write: vec![brain],
        ..Reached::default()
    };
    assert!(check(&reach, &artifact, Access::Read).is_ok());
    assert!(check(&reach, &artifact, Access::Write).is_err());
    assert!(check(&reach, &token, Access::Read).is_err());

    let live = Reach::default().reached(Vec::new());
    let expected = crate::logs::found::agy::brain_dir();
    assert_eq!(
        expected.as_ref().map(|dir| live.read.contains(dir)),
        expected.as_ref().map(|_| true)
    );
    assert_eq!(
        expected.as_ref().map(|dir| live.no_write.contains(dir)),
        expected.as_ref().map(|_| true)
    );
}

#[test]
fn the_root_folder_is_never_a_reach() {
    let reach = Reached {
        work: vec![PathBuf::from("/")],
        ..Reached::default()
    };
    assert!(!reach.holds(Path::new("/etc/passwd"), Access::Read));
}

#[test]
fn a_discovered_repository_only_grants_reads_in_registered_checkouts() {
    let dir = TempDir::new().expect("scratch folder");
    let repo = dir.path().join("repo");
    let other = dir.path().join("other");
    let checkout = dir.path().join("linked");
    fs::create_dir(&repo).unwrap();
    fs::create_dir(&other).unwrap();
    for args in [
        &["init"][..],
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.test",
            "commit",
            "--allow-empty",
            "-m",
            "test",
        ],
        &["worktree", "add", "--detach", "../linked"],
    ] {
        assert!(
            std::process::Command::new("git")
                .current_dir(&repo)
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    let checkout = paths::canonicalize(&checkout).expect("resolved linked checkout");
    let other = paths::canonicalize(&other).expect("resolved unrelated directory");
    let sessions = vec![repo];
    for access in [Access::Read, Access::Diff] {
        assert!(linked_checkout(&sessions, &checkout, access));
        assert!(!linked_checkout(&sessions, &other, access));
    }
    for access in [Access::Write, Access::Device, Access::Work] {
        assert!(!linked_checkout(&sessions, &checkout, access));
    }
}
