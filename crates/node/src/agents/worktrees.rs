//! The worktrees of the repository holding a folder: the list the apps'
//! worktree menu shows (`list`), and whether a path lies in one that a
//! session's repository lists (`listed_in`), which opens it to reads like a
//! session's own folder. Read-only: nothing here changes a checkout.

#[cfg(test)]
pub(super) use crate::fs::git_read::{checkout_of, listed_in};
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

    #[test]
    fn the_porcelain_list_reads_branches_and_detached_heads() {
        let text = "worktree /srv/project\nHEAD 0123456789abcdef\nbranch refs/heads/main\n\n\
                    worktree /srv/project/.worktrees/fix\nHEAD fedcba9876543210\ndetached\n\n\
                    worktree /srv/bare\nbare\n";
        let found = parse(text);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].branch.as_deref(), Some("main"));
        assert_eq!(found[0].head, "0123456");
        assert_eq!(found[1].path, "/srv/project/.worktrees/fix");
        assert_eq!(found[1].branch, None);
    }

    #[test]
    fn a_folder_that_is_no_repository_has_no_worktrees() {
        let dir = TempDir::new().unwrap();
        assert!(
            list(&paths::canonicalize(dir.path()).unwrap(), &[], &[])
                .unwrap()
                .is_empty()
        );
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
    fn the_list_marks_the_worktree_holding_the_folder() {
        let (_dir, main, other) = repo_with_worktree();
        fs::create_dir(main.join("src")).unwrap();
        let trees = list(&main.join("src"), &[], &[]).unwrap();
        assert_eq!(trees.len(), 2);
        let own: Vec<_> = trees.iter().filter(|tree| tree.own).collect();
        assert_eq!(own.len(), 1);
        assert_eq!(own[0].path, main.to_str().unwrap());
        assert!(
            trees
                .iter()
                .any(|tree| tree.path == other.to_str().unwrap())
        );
    }

    #[test]
    fn a_worktree_made_since_a_time_is_found_and_marked_as_created() {
        let before = SystemTime::now() - std::time::Duration::from_secs(5);
        let (_dir, main, other) = repo_with_worktree();
        let other = other.to_str().unwrap().to_owned();
        let added = ["git worktree add -b side ../other".to_owned()];
        assert_eq!(made_since(&main, before, &added), vec![other.clone()]);
        let elsewhere = ["git worktree add ../another".to_owned()];
        assert!(made_since(&main, before, &elsewhere).is_empty());
        let later = SystemTime::now() + std::time::Duration::from_secs(60);
        assert!(made_since(&main, later, &added).is_empty());

        let created = |made: &[String]| {
            list(&main, made, &[])
                .unwrap()
                .into_iter()
                .filter(|tree| tree.created)
                .map(|tree| tree.path)
                .collect::<Vec<_>>()
        };
        assert_eq!(created(std::slice::from_ref(&other)), vec![other.clone()]);
        assert!(created(&[main.to_str().unwrap().to_owned()]).is_empty());
        assert!(created(&[]).is_empty());
    }

    #[test]
    fn a_list_asked_for_no_session_says_which_sessions_created_each_worktree() {
        let (_dir, main, other) = repo_with_worktree();
        let other = other.to_str().unwrap().to_owned();
        let makers = [
            (SessionId::from("a"), vec![other.clone()]),
            (SessionId::from("b"), vec![other.clone()]),
            (SessionId::from("c"), Vec::new()),
        ];
        let trees = list(&main, &[], &makers).unwrap();
        let made = trees.iter().find(|tree| tree.path == other).unwrap();

        assert_eq!(
            made.created_by,
            [SessionId::from("a"), SessionId::from("b")]
        );
        assert!(
            trees
                .iter()
                .filter(|tree| tree.path != other)
                .all(|tree| tree.created_by.is_empty())
        );
    }

    #[test]
    fn only_the_two_worktree_folders_name_a_checkout() {
        let of = |path: &str| checkout_of(Path::new(path));
        assert_eq!(of("/srv/project/.worktrees/x"), Some("/srv/project".into()));
        assert_eq!(of("/srv/p/.worktrees/x/src"), Some("/srv/p".into()));
        assert_eq!(of("/srv/p/.claude/worktrees/x"), Some("/srv/p".into()));
        assert_eq!(of("/srv/p/.worktrees"), None);
        assert_eq!(of("/srv/p/.claude/worktrees"), None);
        assert_eq!(of("/srv/p/.claude/x"), None);
        assert_eq!(of("/srv/p/trees/x"), None);
        assert_eq!(of("/.worktrees/x"), None);
    }

    /// A repository whose worktree in `dir` was made and then removed.
    pub(in crate::agents) fn repo_with_removed_worktree(dir: &str) -> (TempDir, PathBuf, PathBuf) {
        let tmp = TempDir::new().unwrap();
        let main = paths::canonicalize(tmp.path()).unwrap().join("project");
        fs::create_dir(&main).unwrap();
        git_in(&main, &["init", "-q", "-b", "main"]);
        git_in(&main, &["commit", "-q", "--allow-empty", "-m", "first"]);
        let gone = main.join(dir).join("x");
        let at = gone.to_str().unwrap();
        git_in(&main, &["worktree", "add", "-q", "-b", "side", at]);
        git_in(&main, &["worktree", "remove", at]);
        (tmp, main, gone)
    }

    #[test]
    fn a_removed_worktree_lists_its_main_checkout_as_own() {
        for dir in [".worktrees", ".claude/worktrees"] {
            let (_tmp, main, gone) = repo_with_removed_worktree(dir);
            let trees = list(&gone, &[], &[]).unwrap();
            let own: Vec<_> = trees.iter().filter(|tree| tree.own).collect();
            assert_eq!(own.len(), 1, "{dir}");
            assert_eq!(own[0].path, main.to_str().unwrap());
        }
    }

    #[test]
    fn a_removed_folder_outside_the_worktree_names_lists_nothing() {
        let (_tmp, main, _gone) = repo_with_removed_worktree(".worktrees");
        assert!(list(&main.join("elsewhere/x"), &[], &[]).is_err());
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

    #[test]
    fn git_is_asked_again_only_once_the_worktrees_change() {
        let (dir, main, other) = repo_with_worktree();
        let session = [main.clone()];
        assert!(listed_in(&session, &other));

        // Git cannot read the repository now, but nothing it lists changed:
        // rewritten in place, `HEAD` leaves both folders' stamps alone.
        let head = main.join(".git/HEAD");
        let saved = fs::read(&head).unwrap();
        fs::write(&head, "broken").unwrap();
        assert!(listed_in(&session, &other));

        fs::write(&head, saved).unwrap();
        let third = paths::canonicalize(dir.path()).unwrap().join("third");
        let at = third.to_str().unwrap();
        git_in(&main, &["worktree", "add", "-q", "-b", "third", at]);
        assert!(listed_in(&session, &third));
    }
}
