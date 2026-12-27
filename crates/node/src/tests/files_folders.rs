use super::*;
use std::{fs, os::unix::fs::symlink};

#[test]
fn nothing_outside_the_shared_folders_is_reachable() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let shared = dir.path().join("shared");
    let outside = dir.path().join("outside");
    fs::create_dir_all(shared.join("src")).expect("made");
    fs::create_dir_all(&outside).expect("made");
    fs::write(shared.join("notes.txt"), "hello\nworld\n").expect("written");
    fs::write(outside.join("secret.txt"), "nope").expect("written");
    let folders = Folders::new(std::slice::from_ref(&shared));
    let shared = paths::canonicalize(shared).expect("exists");
    let outside = paths::canonicalize(outside).expect("exists");

    let secret = shown(&outside.join("secret.txt"));
    let err = folders.resolve(&secret).expect_err("outside");
    assert!(format!("{err:#}").contains("outside the shared folders"));
    assert!(folders.resolve("../outside/secret.txt").is_err());

    symlink(&secret, shared.join("link.txt")).expect("linked");
    assert!(folders.resolve("link.txt").is_err());

    symlink(outside.join("missing.txt"), shared.join("dangling.txt")).expect("linked");
    assert_eq!(
        folders.resolve("dangling.txt").expect("parent in shared"),
        shared.join("dangling.txt")
    );

    symlink(&outside, shared.join("out")).expect("linked");
    assert!(folders.resolve("out/new.txt").is_err());
    assert!(folders.resolve("out").is_err());
    assert_eq!(
        folders.resolve("notes.txt").expect("in shared"),
        shared.join("notes.txt")
    );
}
