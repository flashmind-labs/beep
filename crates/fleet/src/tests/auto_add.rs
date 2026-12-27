use super::{Probe, probe_script, read_probe, safe_name};
use beep_projects::imports::folder::FolderPath;
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};
use tempfile::TempDir;

fn probed(folder: &Path) -> Probe {
    let ran = Command::new("sh")
        .arg("-c")
        .arg(probe_script(
            &FolderPath::parse(folder.to_str().expect("a path"))
                .expect("a path")
                .expect("a path"),
        ))
        .output()
        .expect("sh runs");

    read_probe(&String::from_utf8_lossy(&ran.stdout))
        .unwrap_or_else(|| panic!("{}", String::from_utf8_lossy(&ran.stderr)))
}

#[test]
fn only_a_missing_or_empty_folder_is_free() {
    let dir = TempDir::new().expect("a folder");
    let root = dir.path().canonicalize().expect("a real path");
    let at = |name: &str| root.join(name);
    let path = |name: &str| at(name).display().to_string();
    fs::create_dir(at("empty")).expect("made");

    for (name, file) in [("full", "a"), ("hidden", ".a"), ("checkout", ".git")] {
        fs::create_dir(at(name)).expect("made");
        fs::write(at(name).join(file), "a").expect("written");
    }
    fs::write(at("file"), "a").expect("written");

    for name in ["empty", "missing", "org/missing"] {
        let probe = probed(&at(name));
        assert_eq!(probe.folder, Some((path(name), true)), "{name}");
        assert!(probe.free > 0, "{name}");
    }
    for name in ["full", "hidden"] {
        assert_eq!(
            probed(&at(name)).folder,
            Some((path(name), false)),
            "{name}"
        );
    }
    // A file, and what is under one or inside a checkout.
    for name in ["file", "file/below", "checkout/below", "checkout/org/below"] {
        assert_eq!(probed(&at(name)).folder, None, "{name}");
    }
}

#[test]
fn a_link_is_never_free() {
    let dir = TempDir::new().expect("a folder");
    let root = dir.path().canonicalize().expect("a real path");
    let link = |to: &str, name: &str| {
        std::os::unix::fs::symlink(root.join(to), root.join(name)).expect("linked");
    };
    fs::create_dir(root.join("empty")).expect("made");
    link("empty", "to-empty");
    link("nowhere", "dangling");

    for name in ["to-empty", "dangling", "dangling/below"] {
        assert_eq!(probed(&root.join(name)).folder, None, "{name}");
    }
    // A link above it is followed, and the path it leads to is the one told.
    link("empty", "parent");
    let told = root.join("empty/new").display().to_string();
    assert_eq!(probed(&root.join("parent/new")).folder, Some((told, true)));
}

#[test]
fn a_folder_that_cannot_be_read_is_not_free() {
    let dir = TempDir::new().expect("a folder");
    let closed = dir.path().join("closed");
    fs::create_dir(&closed).expect("made");
    fs::write(closed.join("a"), "a").expect("written");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o100)).expect("closed");
    // Root reads it all the same.
    let readable = fs::read_dir(&closed).is_ok();

    let folder = probed(&closed).folder;

    fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).expect("opened");
    assert!(readable || folder.is_none(), "{folder:?}");
}

#[test]
fn a_project_named_to_lead_elsewhere_is_no_name() {
    assert!(safe_name("acme/widget"));

    for name in [
        "../widget",
        "acme/..",
        "acme/.",
        "/widget",
        "a\\b/c",
        "a",
        "a/b/c",
    ] {
        assert!(!safe_name(name), "{name}");
    }
}

#[test]
fn a_folder_with_only_the_sync_mark_is_free() {
    let dir = TempDir::new().expect("a folder");
    let root = dir.path().canonicalize().expect("a real path");
    let folder = root.join("left");
    fs::create_dir(&folder).expect("made");
    fs::write(folder.join(".beep-sync"), "mark").expect("written");
    let told = folder.display().to_string();

    assert_eq!(probed(&folder).folder, Some((told.clone(), true)));
    fs::write(folder.join("kept.txt"), "kept").expect("written");
    assert_eq!(probed(&folder).folder, Some((told, false)));
}
