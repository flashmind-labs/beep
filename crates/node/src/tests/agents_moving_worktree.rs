use super::*;
use std::{fs, path::PathBuf};
use tempfile::TempDir;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// A checkout with one commit on `main` and a worktree on `feat` with
/// a changed file, a staged new file, a deleted file and an untracked
/// one.
fn source() -> (TempDir, PathBuf) {
    let dir = TempDir::new().expect("a temp folder");
    let main = dir.path().join("main");
    fs::create_dir(&main).expect("a folder");
    git(&main, &["init", "-q", "--initial-branch=main"]);
    // A user's own diff settings must not change what moves.
    git(&main, &["config", "diff.noprefix", "true"]);
    fs::write(main.join("a.txt"), "one\n").expect("a file");
    fs::write(main.join("gone.txt"), "bye\n").expect("a file");
    fs::write(main.join("bin.dat"), [0u8, 1, 2, 3]).expect("a file");
    git(&main, &["add", "."]);
    git(&main, &["commit", "-q", "-m", "first"]);
    let wt = dir.path().join("wt");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feat",
            wt.to_str().expect("utf8"),
        ],
    );
    fs::write(wt.join("a.txt"), "two\n").expect("a change");
    fs::write(wt.join("bin.dat"), [9u8, 8, 7]).expect("a change");
    fs::write(wt.join("staged.txt"), "s\n").expect("a file");
    git(&wt, &["add", "staged.txt"]);
    fs::remove_file(wt.join("gone.txt")).expect("a deletion");
    fs::write(wt.join("new.txt"), "n\n").expect("an untracked file");
    (dir, wt)
}

#[test]
fn a_branch_with_other_commits_here_is_refused() {
    let (dir, wt) = source();
    let main = dir.path().join("main");
    let work = snapshot(&wt).expect("a snapshot");
    git(&wt, &["checkout", "-q", "--detach"]);
    git(&main, &["checkout", "-q", "feat"]);
    fs::write(main.join("side.txt"), "x\n").expect("a file");
    git(&main, &["add", "side.txt"]);
    git(&main, &["commit", "-q", "-m", "side"]);
    git(&main, &["checkout", "-q", "main"]);
    let target = dir.path().join("target-wt");
    let failed = attach(&main, &target, "feat", &work).expect_err("diverged");
    assert!(format!("{failed:#}").contains("has commits"), "{failed:#}");
    assert!(!target.exists());
}

/// Puts the changes the session left behind out of a detached worktree.
fn clean(wt: &Path) {
    git(wt, &["checkout", "-q", "--force", "--detach"]);
    git(wt, &["clean", "-fdq"]);
}

/// A stash entry of the user's own, on the checkout.
fn foreign_stash(main: &Path) -> String {
    fs::write(main.join("a.txt"), "mine\n").expect("a change");
    git(main, &["stash", "push", "-q", "-m", "the user's own"]);
    git(main, &["stash", "list"])
}

#[test]
fn a_dirty_detached_worktree_is_refused_by_name_and_left_alone() {
    let (dir, wt) = source();
    let main = dir.path().join("main");
    let work = snapshot(&wt).expect("a snapshot");
    detach(&wt).expect("detached");
    let failed = check(&main, &wt, "feat").expect_err("dirty");
    assert!(
        format!("{failed:#}").contains(&wt.display().to_string()),
        "{failed:#}"
    );
    assert!(attach(&main, &wt, "feat", &work).is_err());
    assert_eq!(fs::read_to_string(wt.join("a.txt")).unwrap(), "two\n");
    assert!(run(&wt, &["symbolic-ref", "-q", "HEAD"], None).is_err());
}

#[test]
fn a_clean_detached_worktree_is_reused_and_the_stash_is_never_touched() {
    let (dir, wt) = source();
    let main = dir.path().join("main");
    let work = snapshot(&wt).expect("a snapshot");
    detach(&wt).expect("detached");
    clean(&wt);
    let stash = foreign_stash(&main);
    let placed = attach(&main, &wt, "feat", &work).expect("reused");
    assert!(matches!(placed, Placed::Reused { .. }));
    assert_eq!(git(&wt, &["symbolic-ref", "--short", "HEAD"]), "feat");
    assert_eq!(fs::read_to_string(wt.join("a.txt")).unwrap(), "two\n");
    assert_eq!(git(&main, &["stash", "list"]), stash);
}

#[test]
fn a_patch_that_does_not_apply_puts_a_reused_worktree_back_as_it_was() {
    let (dir, wt) = source();
    let main = dir.path().join("main");
    let mut work = snapshot(&wt).expect("a snapshot");
    work.patch = b"diff --git a/zzz b/zzz\n--- a/zzz\n+++ b/zzz\n@@ -1 +1 @@\n-x\n+y\n".to_vec();
    detach(&wt).expect("detached");
    clean(&wt);
    let at = git(&wt, &["rev-parse", "HEAD"]);
    let failed = attach(&main, &wt, "feat", &work).expect_err("does not apply");
    assert!(format!("{failed:#}").contains("do not apply"), "{failed:#}");
    assert!(
        run(&wt, &["symbolic-ref", "-q", "HEAD"], None).is_err(),
        "detached again"
    );
    assert_eq!(git(&wt, &["rev-parse", "HEAD"]), at);
    assert_eq!(git(&wt, &["status", "--porcelain"]), "");
}

#[test]
fn a_repository_of_its_own_among_the_new_files_is_refused_by_name_not_dropped() {
    let (dir, wt) = source();
    let nested = wt.join("vendor/lib");
    fs::create_dir_all(&nested).expect("a folder");
    git(&nested, &["init", "-q"]);
    fs::write(nested.join("f.txt"), "x\n").expect("a file");
    let failed = snapshot(&wt).expect_err("a nested repository");
    assert!(format!("{failed:#}").contains("vendor/lib"), "{failed:#}");
    drop(dir);
}

#[test]
fn a_landed_worktree_is_cleaned_only_if_it_still_holds_what_was_sent() {
    let (dir, wt) = source();
    let _ = dir;
    let sent = snapshot(&wt).expect("a snapshot").fingerprint();
    assert!(detach_clean(&wt, Some(&sent)).expect("detached"));
    assert_eq!(git(&wt, &["status", "--porcelain"]), "");
    assert!(run(&wt, &["symbolic-ref", "-q", "HEAD"], None).is_err());

    let (_dir2, wt2) = source();
    let sent = snapshot(&wt2).expect("a snapshot").fingerprint();
    fs::write(wt2.join("a.txt"), "edited after it was sent\n").expect("an edit");
    assert!(!detach_clean(&wt2, Some(&sent)).expect("detached"));
    assert_eq!(
        fs::read_to_string(wt2.join("a.txt")).unwrap(),
        "edited after it was sent\n"
    );
    // Nothing known of what was sent (a restart): detached, left as it is.
    let (_dir3, wt3) = source();
    assert!(!detach_clean(&wt3, None).expect("detached"));
    assert!(wt3.join("new.txt").exists());
}

#[test]
fn taking_back_removes_a_made_worktree_unchanged_since_and_leaves_one_with_edits() {
    let (dir, wt) = source();
    let main = dir.path().join("main");
    let work = snapshot(&wt).expect("a snapshot");
    detach(&wt).expect("detached");
    let target = dir.path().join("target-wt");
    let placed = attach(&main, &target, "feat", &work).expect("made");
    let applied = fingerprint(&target).expect("a fingerprint");
    take_back(&main, &target, &placed, &applied, None).expect("taken back");
    assert!(!target.exists());
    assert!(!git(&main, &["worktree", "list"]).contains("target-wt"));

    let placed = attach(&main, &target, "feat", &work).expect("made again");
    let applied = fingerprint(&target).expect("a fingerprint");
    fs::write(target.join("a.txt"), "edited since\n").expect("an edit");
    assert!(take_back(&main, &target, &placed, &applied, None).is_err());
    assert_eq!(
        fs::read_to_string(target.join("a.txt")).unwrap(),
        "edited since\n"
    );
}
