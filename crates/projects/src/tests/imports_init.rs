use super::*;
use std::{path::Path, process::Command};

fn run(folder: &Path, home: &Path) -> String {
    let out = Command::new("sh")
        .arg("-c")
        .arg(init_script(&folder.to_string_lossy()))
        .env("HOME", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("sh runs");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Sync leaves its mark in a folder a project was taken off; a folder with only that is empty.
#[test]
fn a_folder_with_only_the_sync_mark_becomes_a_repository() {
    let root = tempfile::tempdir().expect("a folder");
    let left = root.path().join("left it's");
    std::fs::create_dir(&left).expect("made");
    std::fs::write(left.join(".beep-sync"), "mark").expect("written");

    let said = run(&left, root.path());

    assert!(said.contains(&format!("{MARK} made")), "{said}");
    assert!(left.join(".git").is_dir());
    assert!(!left.join(".beep-sync").exists());
    let full = root.path().join("full");
    std::fs::create_dir(&full).expect("made");
    std::fs::write(full.join(".beep-sync"), "mark").expect("written");
    std::fs::write(full.join("kept.txt"), "kept").expect("written");

    let said = run(&full, root.path());

    assert!(said.contains(&format!("{MARK} occupied")), "{said}");
    assert!(full.join(".beep-sync").exists());
}
