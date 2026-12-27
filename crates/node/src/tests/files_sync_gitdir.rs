use super::*;

#[test]
fn only_what_means_the_same_everywhere_travels() {
    for (path, want) in [
        (".git/HEAD", Some(Kind::Head)),
        (".git/shallow", Some(Kind::Shared)),
        (".git/config", Some(Kind::Once)),
        (".git/info/exclude", Some(Kind::Once)),
        (".git/refs/heads/a/b", Some(Kind::Ref)),
        (".git/refs/stash", Some(Kind::Ref)),
        (
            ".git/objects/ab/0123456789012345678901234567890123456f",
            Some(Kind::Object),
        ),
        (".git/objects/pack/pack-0a1b.pack", Some(Kind::Object)),
        (".git/objects/pack/pack-0a1b.idx", Some(Kind::Object)),
        (
            ".git/lfs/objects/e7/78/e778ae087305a34cd6957fcf9b29670f0a2a01be96bad89c79b83286496ec45f",
            Some(Kind::Object),
        ),
        (
            ".git/lfs/objects/aa/78/e778ae087305a34cd6957fcf9b29670f0a2a01be96bad89c79b83286496ec45f",
            None,
        ),
        (
            ".git/lfs/objects/e7/78/e778ae087305a34cd6957fcf9b29670f0a2a01be96bad89c79b83286496ec45f.tmp",
            None,
        ),
        (
            ".git/lfs/tmp/e778ae087305a34cd6957fcf9b29670f0a2a01be96bad89c79b83286496ec45f",
            None,
        ),
        (
            ".git/lfs/incomplete/e778ae087305a34cd6957fcf9b29670f0a2a01be96bad89c79b83286496ec45f",
            None,
        ),
        (".git/lfs/logs/20261201T164550.log", None),
        // Temporary, a lock, or a cache that names this machine's packs.
        (".git/objects/ab/tmp_obj_x", None),
        (".git/objects/pack/tmp_pack_x", None),
        (".git/objects/pack/.tmp-1-pack-0a1b.pack", None),
        (".git/objects/pack/pack-0a1b.keep", None),
        (".git/objects/pack/pack-0a1b.bitmap", None),
        (".git/objects/pack/multi-pack-index", None),
        (".git/objects/info/commit-graph", None),
        (".git/objects/info/alternates", None),
        (".git/refs/heads/main.lock", None),
        (".git/refs/heads/a.lock/b", None),
        (".git/refs/bisect/bad", None),
        (".git/index", None),
        (".git/index.lock", None),
        (".git/packed-refs", None),
        (".git/FETCH_HEAD", None),
        (".git/ORIG_HEAD", None),
        (".git/MERGE_HEAD", None),
        (".git/logs/HEAD", None),
        (".git/worktrees/x/HEAD", None),
        (".git/modules/x/HEAD", None),
        (".git/hooks/pre-commit", None),
        ("HEAD", None),
    ] {
        assert_eq!(kind(path), want, "{path}");
    }
}

#[test]
fn a_batch_owns_the_index_lock_and_never_removes_another_operations_lock() {
    let dir = tempfile::TempDir::new().unwrap();
    fs::create_dir(dir.path().join(GIT)).unwrap();
    let checkout = Checkout::read(dir.path());
    let guard = WriteGuard::acquire(dir.path(), Some(checkout)).unwrap();
    assert!(is_busy(dir.path()));
    assert!(WriteGuard::acquire(dir.path(), Some(checkout)).is_err());
    assert!(dir.path().join(GIT).join("index.lock").exists());
    drop(guard);
    assert!(!is_busy(dir.path()));
    fs::write(dir.path().join(GIT).join("index.lock"), "another operation").unwrap();
    assert!(WriteGuard::acquire(dir.path(), Some(checkout)).is_err());
    assert_eq!(
        fs::read_to_string(dir.path().join(GIT).join("index.lock")).unwrap(),
        "another operation"
    );
}

/// A new repository in a temporary folder, with an identity to commit as.
pub(in crate::files::sync) fn init() -> (tempfile::TempDir, Repo) {
    let temp = tempfile::tempdir().unwrap();
    let repo = Repo {
        root: temp.path().to_owned(),
    };
    repo.run(&["init", "-q", "-b", "main"]).unwrap();
    repo.run(&["config", "user.name", "Test"]).unwrap();
    repo.run(&["config", "user.email", "test@example.invalid"])
        .unwrap();
    (temp, repo)
}

/// Commits what is staged, or nothing at all, and names the new commit.
pub(in crate::files::sync) fn commit(repo: &Repo, message: &str) -> Oid {
    repo.run(&[
        "commit",
        "--no-gpg-sign",
        "-q",
        "--allow-empty",
        "-m",
        message,
    ])
    .unwrap();
    repo.head().unwrap()
}
