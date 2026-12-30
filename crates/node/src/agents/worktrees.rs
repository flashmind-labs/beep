//! The worktrees of the repository holding a folder: the list the apps'
//! worktree menu shows (`list`), and whether a path lies in one that a
//! session's repository lists (`listed_in`), which opens it to reads like a
//! session's own folder. Read-only: nothing here changes a checkout.

#[cfg(test)]
pub(super) use crate::fs::git_read::listed_in;
pub(super) use crate::fs::git_read::{checkout_of_gone, parse_worktrees as parse};
use crate::fs::{
    git_read::{git, git_dir},
    paths,
};
use anyhow::Result;
use beep_proto::{SessionId, node::agent::Worktree};
use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// The worktrees of the repository holding `folder`, already resolved and
/// in reach; the one holding `folder` is marked `own`. When `folder` is a
/// removed worktree, those of its main checkout, which is `own`. None when
/// `folder` is not in a repository. The ones in `created` (a session's
/// `SessionInfo::worktrees`) are marked `created`, and `makers` (every session's) say which
/// sessions created each. Blocks on git and the
/// file system.
pub(super) fn list(
    folder: &Path,
    created: &[String],
    makers: &[(SessionId, Vec<String>)],
) -> Result<Vec<Worktree>> {
    if let Some(checkout) = checkout_of_gone(folder) {
        return list(&checkout, created, makers);
    }

    if git_dir(folder).is_none() {
        return Ok(Vec::new());
    }

    let text = match git(folder, &["worktree", "list", "--porcelain"]) {
        Ok(text) => text,
        Err(e) if format!("{e:#}").contains("not a git repository") => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut trees = parse(&text);
    // Git lists the main checkout first; only linked worktrees are made.
    let main = trees.first().map(|tree| tree.path.clone());
    // A synced `.git` lists the worktrees of other machines too.
    trees.retain(|tree| Path::new(&tree.path).is_dir());

    // The innermost one holding the folder: a worktree may sit inside the
    // main checkout.
    let own = trees
        .iter()
        .enumerate()
        .filter_map(|(at, tree)| Some((at, paths::canonicalize(&tree.path).ok()?)))
        .filter(|(_, path)| folder.starts_with(path))
        .max_by_key(|(_, path)| path.as_os_str().len())
        .map(|(at, _)| at);
    if let Some(tree) = own.and_then(|at| trees.get_mut(at)) {
        tree.own = true;
    }

    let created: Vec<PathBuf> = created
        .iter()
        .map(|path| paths::canonicalize(path).unwrap_or_else(|_| path.into()))
        .collect();

    for tree in trees
        .iter_mut()
        .filter(|tree| Some(&tree.path) != main.as_ref())
    {
        let path = paths::canonicalize(&tree.path).unwrap_or_else(|_| tree.path.clone().into());
        tree.created = created.contains(&path);
        tree.created_by = makers
            .iter()
            .filter(|(_, made)| {
                made.iter()
                    .any(|made| paths::canonicalize(made).unwrap_or_else(|_| made.into()) == path)
            })
            .map(|(session, _)| session.clone())
            .collect();
    }

    Ok(trees)
}

/// The linked worktrees of the repository holding `folder` that one of
/// `commands` names by its folder's name and that were made at or after
/// `since`, as the `commondir` file git writes once when it adds one says.
/// The main checkout has no `commondir`. Blocks on git and the file system.
pub(super) fn made_since(folder: &Path, since: SystemTime, commands: &[String]) -> Vec<String> {
    let Ok(trees) = list(folder, &[], &[]) else {
        return Vec::new();
    };

    trees
        .into_iter()
        .map(|tree| tree.path)
        .filter(|tree| {
            Path::new(tree)
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| commands.iter().any(|command| names(command, name)))
        })
        .filter(|tree| {
            git_dir(Path::new(tree))
                .and_then(|git| fs::metadata(git.join("commondir")).ok())
                .and_then(|meta| meta.modified().ok())
                .is_some_and(|made| made >= since)
        })
        .collect()
}

/// Whether `command` names `name` as a whole part of a path.
fn names(command: &str, name: &str) -> bool {
    command
        .split(|c: char| c.is_whitespace() || matches!(c, '/' | '\\' | '"' | '\''))
        .any(|part| part == name)
}

#[cfg(test)]
pub(in crate::agents) mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;
    use tempfile::TempDir;

    fn git_in(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(dir)
            .output()
            .expect("git runs");
        assert!(out.status.success(), "{args:?}: {out:?}");
    }

    /// A repository with a commit and a worktree outside it.
    fn repo_with_worktree() -> (TempDir, PathBuf, PathBuf) {
        let dir = TempDir::new().unwrap();
        let base = paths::canonicalize(dir.path()).unwrap();
        let main = base.join("main");
        let other = base.join("other");
        fs::create_dir(&main).unwrap();
        git_in(&main, &["init", "-q", "-b", "main"]);
        git_in(&main, &["commit", "-q", "--allow-empty", "-m", "first"]);
        git_in(
            &main,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "side",
                other.to_str().unwrap(),
            ],
        );
        (dir, main, other)
    }

    #[test]
    fn a_listed_worktree_is_reachable_and_another_folder_is_not() {
        let (dir, main, other) = repo_with_worktree();
        fs::write(other.join("notes.txt"), "x").unwrap();
        let session = [main];
        assert!(listed_in(&session, &other));
        assert!(listed_in(&session, &other.join("notes.txt")));
        let stranger = dir.path().join("stranger");
        fs::create_dir(&stranger).unwrap();
        let stranger = paths::canonicalize(stranger).unwrap();
        assert!(!listed_in(&session, &stranger));
        assert!(!listed_in(&session, Path::new("/etc")));
        // A folder beside the worktree, not in it.
        assert!(!listed_in(&session, other.parent().unwrap()));
    }
}
