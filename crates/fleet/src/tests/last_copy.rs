//! The listing scripts, run by this machine's `sh` over real repositories.

use super::*;
use async_trait::async_trait;
use beep_projects::ShellOutput;
use std::{fs, path::Path, process::Command};
use tempfile::TempDir;

struct Local;

#[async_trait]
impl Shell for Local {
    async fn run(&self, script: &str, _: Duration) -> anyhow::Result<ShellOutput> {
        let ran = Command::new("sh").arg("-c").arg(script).output()?;

        Ok(ShellOutput {
            exit_code: ran.status.code(),
            timed_out: false,
            output: String::from_utf8_lossy(&ran.stdout).into_owned(),
        })
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let ran = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "protocol.file.allow=always"])
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        ran.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&ran.stderr)
    );
    String::from_utf8_lossy(&ran.stdout).trim().to_owned()
}

fn write(dir: &Path, path: &str, text: &str) {
    let path = dir.join(path);
    fs::create_dir_all(path.parent().expect("a parent")).expect("made");
    fs::write(path, text).expect("written");
}

fn commit(dir: &Path, file: &str) {
    write(dir, file, file);
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", file]);
}

/// A repository with a space and a quote in its path, and its copy.
fn pair() -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    let base = TempDir::new().expect("a temp folder");
    let a = base.path().join("a b's");
    let b = base.path().join("copy");
    fs::create_dir(&a).expect("made");
    git(&a, &["init", "-q", "-b", "main"]);
    write(&a, ".gitignore", "*.log\nout/\n");
    commit(&a, "readme.md");
    git(base.path(), &["clone", "-q", "a b's", "copy"]);

    (base, a, b)
}

async fn held(folder: &Path, synced: &[String]) -> Repository {
    repository(&Local, "a-box", &folder.to_string_lossy(), synced)
        .await
        .expect("listed")
}

async fn missing(folder: &Path, repository: &Repository) -> Option<Vec<String>> {
    let only = compare(&Local, "b-box", &folder.to_string_lossy(), repository)
        .await
        .ok()?;

    Some(only.into_iter().map(|only| only.text).collect())
}

fn texts(repository: &Repository) -> Vec<&str> {
    repository
        .local
        .iter()
        .map(|only| only.text.as_str())
        .collect()
}

#[tokio::test]
async fn a_clean_copy_lists_nothing() {
    let (_base, a, b) = pair();

    let held = held(&a, &[]).await;

    assert_eq!(texts(&held), Vec::<&str>::new());
    assert_eq!(missing(&b, &held).await, Some(Vec::new()));
}

#[tokio::test]
async fn what_git_keeps_to_one_machine_is_listed() {
    let (base, a, _) = pair();
    write(&a, "readme.md", "changed");
    write(&a, "staged.rs", "fn main() {}");
    git(&a, &["add", "staged.rs"]);
    write(&a, "new.txt", "new");
    write(&a, "run.log", "12345");
    // The mark sync keeps is no file of the user's.
    write(&a, ".git/info/exclude", ".beep-sync\n");
    write(&a, ".beep-sync", "mark");
    write(&a, "out/a.bin", "123");
    write(&a, "out/b.bin", "12");

    let held = held(&a, &[]).await;

    assert_eq!(
        texts(&held),
        [
            "2 changed or staged files: readme.md, staged.rs",
            "1 untracked file: new.txt",
            "3 ignored files (10 B): out/a.bin, out/b.bin, run.log",
        ]
    );
    drop(base);
}

#[tokio::test]
async fn synced_ignored_folders_are_not_listed_as_this_machines_alone() {
    let (_base, a, _) = pair();
    write(&a, "out/a.bin", "123");

    let held = held(&a, &["out".to_owned()]).await;

    assert_eq!(texts(&held), Vec::<&str>::new());
}

#[tokio::test]
async fn stashes_and_changed_worktrees_are_listed() {
    let (base, a, _) = pair();
    write(&a, "readme.md", "stash me");
    git(&a, &["stash"]);
    git(&a, &["worktree", "add", "-q", "-b", "side", "../side"]);
    write(&base.path().join("side"), "wip.txt", "wip");

    let held = held(&a, &[]).await;

    assert_eq!(texts(&held), ["1 stash", "1 linked worktree with changes"]);
}

#[tokio::test]
async fn branches_and_tags_only_it_has_are_listed() {
    let (_base, a, b) = pair();
    git(&a, &["branch", "kept-there"]);
    git(&a, &["checkout", "-q", "-b", "feature/x"]);
    commit(&a, "x.txt");
    git(&a, &["checkout", "-q", "main"]);
    git(&a, &["tag", "-a", "-m", "v1", "v1"]);

    let held = held(&a, &[]).await;

    // `kept-there` names a commit the copy has, `feature/x` one it lacks.
    assert_eq!(
        missing(&b, &held).await,
        Some(vec![
            "2 branches or tags no other machine has: feature/x, v1".to_owned()
        ])
    );
}

#[tokio::test]
async fn a_copy_without_a_commit_sync_carries_is_no_copy() {
    let (_base, a, b) = pair();
    commit(&a, "later.txt");

    assert_eq!(missing(&b, &held(&a, &[]).await).await, None);
}

/// The checked-out branch travels only to a copy that has a branch of that name.
#[tokio::test]
async fn a_checked_out_branch_counts_where_the_copy_has_it() {
    let (_base, a, b) = pair();
    git(&a, &["checkout", "-q", "-b", "topic"]);
    commit(&a, "topic.txt");
    let held = held(&a, &[]).await;

    assert_eq!(
        missing(&b, &held).await,
        Some(vec![
            "1 branch or tag no other machine has: topic".to_owned()
        ])
    );

    git(&b, &["branch", "topic"]);
    assert_eq!(missing(&b, &held).await, None);
}

#[tokio::test]
async fn a_detached_commit_only_it_has_is_listed() {
    let (_base, a, b) = pair();
    git(&a, &["checkout", "-q", "--detach"]);
    commit(&a, "loose.txt");

    assert_eq!(
        missing(&b, &held(&a, &[]).await).await,
        Some(vec![
            "1 branch or tag no other machine has: the detached HEAD".to_owned()
        ])
    );
}

#[tokio::test]
async fn a_folder_that_is_no_repository_lists_nothing_and_says_so() {
    let base = TempDir::new().expect("a temp folder");
    let folder = base.path().to_string_lossy().into_owned();

    assert!(repository(&Local, "a-box", &folder, &[]).await.is_err());
}

/// A Windows machine takes a whole script in one environment variable, of 32,767
/// characters at most.
struct Windows;

#[async_trait]
impl Shell for Windows {
    async fn run(&self, script: &str, limit: Duration) -> anyhow::Result<ShellOutput> {
        anyhow::ensure!(script.len() < 30_000, "{} characters", script.len());
        Local.run(script, limit).await
    }
}

/// `count` branches in `dir`, each on a commit of its own.
fn branches(dir: &Path, count: usize) {
    let tree = git(dir, &["rev-parse", "HEAD^{tree}"]);
    let parent = git(dir, &["rev-parse", "HEAD"]);

    for n in 0..count {
        let commit = git(
            dir,
            &["commit-tree", &tree, "-p", &parent, "-m", &format!("b{n}")],
        );
        git(dir, &["update-ref", &format!("refs/heads/b{n}"), &commit]);
    }
}

#[tokio::test]
async fn a_repository_with_many_branches_is_compared_in_scripts_every_machine_takes() {
    let (_base, a, b) = pair();
    branches(&a, 900);
    let held = held(&a, &[]).await;

    let listed = compare(&Windows, "b-box", &b.to_string_lossy(), &held)
        .await
        .ok()
        .map(|only| only.into_iter().map(|only| only.text).collect::<Vec<_>>());

    assert!(
        listed
            .as_ref()
            .is_some_and(|only| only[0].starts_with("900 branches or tags")),
        "{listed:?}"
    );
    git(
        &b,
        &["fetch", "-q", "../a b's", "refs/heads/*:refs/remotes/a/*"],
    );
    assert_eq!(missing(&b, &held).await, Some(Vec::new()));
}

#[tokio::test]
async fn a_shallow_copy_of_a_whole_repository_is_no_copy() {
    let (base, a, _) = pair();
    commit(&a, "two.txt");
    git(
        base.path(),
        &[
            "clone",
            "-q",
            "--depth",
            "1",
            &format!("file://{}", a.display()),
            "shallow",
        ],
    );

    assert_eq!(
        missing(&base.path().join("shallow"), &held(&a, &[]).await).await,
        None
    );
}

#[tokio::test]
async fn a_partial_clone_is_no_copy() {
    let (base, a, _) = pair();
    git(&a, &["config", "uploadpack.allowFilter", "true"]);
    git(
        base.path(),
        &[
            "clone",
            "-q",
            "--filter=blob:none",
            &format!("file://{}", a.display()),
            "partial",
        ],
    );

    assert_eq!(
        missing(&base.path().join("partial"), &held(&a, &[]).await).await,
        None
    );
}

#[tokio::test]
async fn large_files_are_listed_as_not_checked() {
    let (_base, a, _) = pair();
    write(
        &a,
        "assets/.gitattributes",
        "*.bin filter=lfs diff=lfs merge=lfs -text\n",
    );
    commit(&a, "assets/readme");

    assert_eq!(texts(&held(&a, &[]).await), ["large files (LFS)"]);
}

#[tokio::test]
async fn what_a_remote_has_is_not_this_machines_alone() {
    let (_base, a, b) = pair();
    let tree = git(&a, &["rev-parse", "HEAD^{tree}"]);
    let theirs = git(&a, &["commit-tree", &tree, "-m", "theirs"]);
    git(&a, &["update-ref", "refs/remotes/origin/theirs", &theirs]);

    assert_eq!(missing(&b, &held(&a, &[]).await).await, Some(Vec::new()));
}
