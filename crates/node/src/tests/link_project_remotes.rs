use super::*;
use tempfile::TempDir;

async fn run(root: &Path, args: &[&str]) -> String {
    let out = git(root).args(args).output().await.unwrap();
    assert!(out.status.success(), "{args:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

#[tokio::test]
async fn offline_renames_update_fetch_and_push_urls_and_keep_forks_and_worktrees() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    run(root, &["init", "-q"]).await;
    run(
        root,
        &["remote", "add", "upstream", "git@github.com:team/old.git"],
    )
    .await;
    run(
        root,
        &[
            "config",
            "remote.upstream.pushurl",
            "ssh://git@github.com/team/old.git",
        ],
    )
    .await;
    run(
        root,
        &["remote", "add", "origin", "https://github.com/fork/old.git"],
    )
    .await;
    run(
        root,
        &[
            "remote",
            "add",
            "forge",
            "https://forge.example.com/team/old.git",
        ],
    )
    .await;
    run(
        root,
        &[
            "config",
            "remote.forge.pushurl",
            "git@forge.example.com:team/old.git",
        ],
    )
    .await;
    run(
        root,
        &[
            "-c",
            "user.name=Example",
            "-c",
            "user.email=example@example.com",
            "commit",
            "--allow-empty",
            "-qm",
            "Initial",
        ],
    )
    .await;
    let linked = root.join("linked");
    run(
        root,
        &[
            "worktree",
            "add",
            "-qb",
            "feature",
            linked.to_str().unwrap(),
        ],
    )
    .await;
    let renames = [
        RemoteRename {
            from: "https://github.com/team/old".into(),
            to: "https://github.com/team/middle".into(),
        },
        RemoteRename {
            from: "https://github.com/team/middle".into(),
            to: "https://github.com/team/new".into(),
        },
        RemoteRename {
            from: "https://forge.example.com/team/old".into(),
            to: "https://forge.example.com/team/mirror".into(),
        },
    ];
    update(root, &renames).await.unwrap();
    update(root, &renames).await.unwrap();
    assert_eq!(
        run(root, &["remote", "get-url", "upstream"]).await,
        "git@github.com:team/new.git"
    );
    assert_eq!(
        run(root, &["remote", "get-url", "--push", "upstream"]).await,
        "ssh://git@github.com/team/new.git"
    );
    assert_eq!(
        run(root, &["remote", "get-url", "origin"]).await,
        "https://github.com/fork/old.git"
    );
    assert_eq!(
        run(&linked, &["remote", "get-url", "upstream"]).await,
        "git@github.com:team/new.git"
    );
    assert_eq!(
        run(root, &["remote", "get-url", "forge"]).await,
        "https://forge.example.com/team/mirror.git"
    );
    assert_eq!(
        run(root, &["remote", "get-url", "--push", "forge"]).await,
        "git@forge.example.com:team/mirror.git"
    );
    assert_eq!(
        run(&linked, &["remote", "get-url", "forge"]).await,
        "https://forge.example.com/team/mirror.git"
    );
    assert_eq!(run(&linked, &["branch", "--show-current"]).await, "feature");
    // A later clone or restored config also gets the saved renames.
    run(
        root,
        &[
            "remote",
            "set-url",
            "upstream",
            "https://github.com/team/old.git",
        ],
    )
    .await;
    update(root, &renames).await.unwrap();
    assert_eq!(
        run(root, &["remote", "get-url", "upstream"]).await,
        "https://github.com/team/new.git"
    );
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
