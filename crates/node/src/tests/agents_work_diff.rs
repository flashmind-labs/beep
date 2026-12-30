use super::*;
use crate::agents::checkout::tests::{has_git, run as run_git};
use tempfile::TempDir;

fn ask(base: &str, head: &str) -> DiffAsk {
    DiffAsk {
        root: String::new(),
        base: base.to_owned(),
        head: head.to_owned(),
        only: Vec::new(),
        lockfiles: false,
        context: 3,
    }
}

/// A checkout on `main` with two files committed, and a branch `work`
/// off it.
fn checkout() -> (TempDir, PathBuf) {
    let dir = TempDir::new().expect("a temp folder");
    let root = paths::canonicalize(dir.path()).expect("it resolves");
    run_git(&root, &["init", "-q", "-b", "main"]);
    fs::write(root.join("keep.txt"), "one\ntwo\nthree\n").unwrap();
    fs::write(root.join("old.txt"), "moved\nalong\nwith\nus\n").unwrap();
    fs::write(root.join("gone.txt"), "bye\n").unwrap();
    run_git(&root, &["add", "."]);
    run_git(&root, &["commit", "-q", "-m", "first"]);
    (dir, root)
}

#[test]
fn refuses_bad_names_and_folders_outside_a_checkout() {
    if !has_git() {
        return;
    }

    let (_dir, root) = checkout();

    for bad in ["--output=/tmp/x", "a..b", "a b"] {
        let e = read(&root, &ask(bad, "")).unwrap_err();
        assert!(e.to_string().contains("not a branch name"), "{bad}: {e:#}");
    }

    assert!(read(&root, &ask("nope", "")).is_err());
    let plain = TempDir::new().unwrap();
    let e = read(plain.path(), &ask("", "")).unwrap_err();
    assert!(e.to_string().contains("not in a git checkout"), "{e:#}");
}
