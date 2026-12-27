use super::*;
use tempfile::TempDir;

async fn run(root: &Path, args: &[&str]) -> String {
    let out = git(root).args(args).output().await.unwrap();
    assert!(out.status.success(), "{args:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

#[tokio::test]
async fn offline_remote_changes_add_move_remove_and_do_not_clobber_manual_edits() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    run(root, &["init", "-q"]).await;

    let changes = [
        RemoteChange {
            name: "origin".into(),
            from: None,
            to: Some("https://github.com/team/app.git".into()),
        },
        RemoteChange {
            name: "origin".into(),
            from: Some("https://github.com/team/app.git".into()),
            to: Some("https://forge.example.com/team/app.git".into()),
        },
        RemoteChange {
            name: "mirror".into(),
            from: None,
            to: Some("https://github.com/team/mirror.git".into()),
        },
        RemoteChange {
            name: "mirror".into(),
            from: Some("https://github.com/team/mirror.git".into()),
            to: None,
        },
    ];

    apply_changes(root, &changes).await.unwrap();
    apply_changes(root, &changes).await.unwrap();
    assert_eq!(
        run(root, &["remote", "get-url", "origin"]).await,
        "https://forge.example.com/team/app.git"
    );
    let list = run(root, &["remote"]).await;
    assert_eq!(list, "origin");

    // A manual edit on this machine is preserved on later syncs.
    run(
        root,
        &[
            "remote",
            "set-url",
            "origin",
            "git@other.example.com:me/app.git",
        ],
    )
    .await;
    apply_changes(root, &changes).await.unwrap();
    assert_eq!(
        run(root, &["remote", "get-url", "origin"]).await,
        "git@other.example.com:me/app.git"
    );
}
