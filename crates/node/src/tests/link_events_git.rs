use super::*;
use crate::agents::{Agents, Parts};
use std::path::Path;
use tokio::process::Command;

async fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-c")
        .arg("user.name=Example")
        .arg("-c")
        .arg("user.email=developer@example.test")
        .args(args)
        .current_dir(root)
        .output()
        .await
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[tokio::test]
async fn git_reads_validate_revisions_authorize_roots_and_leave_refs_unchanged() {
    assert!(
        !script("/srv/project", GitRead::State)
            .unwrap()
            .contains("git fetch")
    );
    assert!(
        script(
            "/srv/project",
            GitRead::Files {
                commit: "HEAD; false".into()
            }
        )
        .is_err()
    );
    assert!(
        script(
            "/srv/project",
            GitRead::History {
                revision: Some("HEAD".into()),
                offset: 0,
                search: String::new()
            }
        )
        .is_err()
    );
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    git(root.path(), &["init", "--initial-branch=main"]).await;
    let agents = Agents::new(Parts {
        folders: vec![root.path().to_owned()],
        ..Parts::default()
    });
    assert!(
        read(
            &agents.reach,
            outside.path().to_str().unwrap(),
            GitRead::State
        )
        .await
        .is_err()
    );
    let before = std::fs::read(root.path().join(".git/HEAD")).unwrap();
    let output = read(&agents.reach, root.path().to_str().unwrap(), GitRead::State)
        .await
        .unwrap();
    let state = checkout_sync::parse_state(&output.output).unwrap();
    assert_eq!(state.branch.as_deref(), Some("main"));
    assert_eq!(
        std::fs::read(root.path().join(".git/HEAD")).unwrap(),
        before
    );
    assert!(!root.path().join(".git/FETCH_HEAD").exists());
}
