use super::*;
use std::{path::Path, process::Command};

fn parse(input: &str) -> Result<Option<FolderPath>, ImportError> {
    FolderPath::parse(input)
}

#[test]
fn takes_absolute_and_home_paths_only() {
    assert_eq!(parse("  "), Ok(None));
    assert_eq!(
        parse("/srv//code/./app/"),
        Ok(Some(FolderPath::Absolute("/srv/code/app".into())))
    );
    assert_eq!(parse("/"), Ok(Some(FolderPath::Absolute("/".into()))));
    assert_eq!(
        parse("~/Documents/my code"),
        Ok(Some(FolderPath::Home("Documents/my code".into())))
    );
    assert_eq!(parse("~"), Ok(Some(FolderPath::Home(String::new()))));
    for bad in [
        "code/app",
        "~user/code",
        "/srv/../etc",
        "/srv/a\nb",
        r"C:\code",
    ] {
        assert_eq!(parse(bad), Err(ImportError::BadFolder), "{bad:?}");
    }
    assert_eq!(
        parse(&format!("/{}", "a".repeat(MAX_PATH))),
        Err(ImportError::BadFolder)
    );
}

#[test]
fn the_path_stays_one_shell_word() {
    let path = FolderPath::Absolute("/srv/it's $(rm -rf ~)".into());
    // The shell reads it back as the one path, running nothing.
    let read = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("printf %s {}", path.shell_word()))
        .output()
        .expect("sh runs");
    assert_eq!(read.stdout, b"/srv/it's $(rm -rf ~)");
    assert_eq!(FolderPath::Home(String::new()).shell_word(), "\"$HOME\"");
    assert_eq!(
        FolderPath::Home("a b".into()).shell_word(),
        "\"$HOME\"/'a b'"
    );
}

fn first(output: &str) -> Option<Seen> {
    read(output).into_iter().next()
}

fn run(script: &str, home: &Path) -> String {
    let out = Command::new("bash")
        .arg("-c")
        .arg("exec 2>&1; eval \"$BEEP_SCRIPT\" < /dev/null")
        .env("BEEP_SCRIPT", script)
        .env("HOME", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("bash runs");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn lists_a_real_folder() {
    let root = tempfile::tempdir().expect("a temp folder");
    let home = &root.path().canonicalize().expect("a real path");
    std::fs::create_dir_all(home.join("Documents/b dir")).expect("folders");
    std::fs::create_dir_all(home.join("Documents/a")).expect("folders");
    std::fs::create_dir_all(home.join("Documents/clone/.git")).expect("folders");
    std::fs::create_dir_all(home.join("Documents/.hidden")).expect("folders");
    std::fs::write(home.join("Documents/notes.txt"), "x").expect("a file");
    let Some(Seen::Folder(seen)) = first(&run(
        &script(&FolderPath::Home("Documents".into()), 0),
        home,
    )) else {
        panic!("a folder");
    };
    assert_eq!(seen.path, home.join("Documents").to_string_lossy());
    assert_eq!(seen.folders, ["a", "b dir", "clone"]);
    assert_eq!(seen.repos, ["clone"]);
    assert!(!seen.empty && seen.origin.is_none());

    let Some(Seen::Folder(empty)) = first(&run(
        &script(&FolderPath::Home("Documents/a".into()), 0),
        home,
    )) else {
        panic!("a folder");
    };
    assert!(empty.empty && empty.folders.is_empty());

    let gone = script(&FolderPath::Home("nope".into()), 0);
    let Some(Seen::Folder(gone)) = first(&run(&gone, home)) else {
        panic!("a missing folder");
    };
    assert!(!gone.exists);
    assert_eq!(gone.path, home.join("nope").to_string_lossy());

    let file = script(&FolderPath::Home("Documents/notes.txt".into()), 0);
    assert!(matches!(first(&run(&file, home)), Some(Seen::File(_))));

    if Command::new("git").arg("--version").output().is_err() {
        eprintln!("skipped the checkout: no git");
        return;
    }

    let repo = home.join("Documents/b dir");
    for args in [
        &["init", "-q"][..],
        &["remote", "add", "origin", "https://example.com/o/r.git"][..],
    ] {
        let ok = Command::new("git")
            .args(args)
            .current_dir(&repo)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", home)
            .status()
            .expect("git runs")
            .success();
        assert!(ok, "git {args:?}");
    }
    let Some(Seen::Folder(checkout)) = first(&run(
        &script(&FolderPath::Home("Documents/b dir".into()), 0),
        home,
    )) else {
        panic!("a checkout");
    };
    assert_eq!(
        checkout.origin.as_deref(),
        Some("https://example.com/o/r.git")
    );
}

#[test]
fn reads_three_levels_in_one_run() {
    let root = tempfile::tempdir().expect("a temp folder");
    let home = &root.path().canonicalize().expect("a real path");
    for dir in [
        "work/app/src",
        "work/clone/.git/objects",
        "work/clone/lib",
        "notes",
    ] {
        std::fs::create_dir_all(home.join(dir)).expect("folders");
    }
    let seen = read(&run(&script(&FolderPath::Home(String::new()), 2), home));
    let paths: Vec<_> = seen
        .iter()
        .map(|seen| match seen {
            Seen::Folder(folder) => folder
                .path
                .strip_prefix(&*home.to_string_lossy())
                .unwrap_or(&folder.path)
                .to_owned(),
            other => panic!("a folder, not {other:?}"),
        })
        .collect();

    // The folder, the folders in it, then theirs; nothing inside a checkout, nothing deeper.
    assert_eq!(paths, ["", "/notes", "/work", "/work/app", "/work/clone"]);
    let Seen::Folder(work) = &seen[2] else {
        panic!("a folder");
    };
    assert_eq!(work.folders, ["app", "clone"]);
    assert_eq!(work.repos, ["clone"]);
}

#[test]
fn read_ahead_skips_pruned_trees_while_direct_open_lists_them() {
    let root = tempfile::tempdir().expect("a temp folder");
    let home = &root.path().canonicalize().expect("a real path");
    for dir in [
        "Library/Caches/item",
        "Pictures/Trips",
        "Projects/org/widget/.git",
        "Projects/node_modules/pkg",
        "Projects/target/debug",
    ] {
        std::fs::create_dir_all(home.join(dir)).expect("folders");
    }
    std::fs::write(
        home.join("Projects/org/widget/.git/config"),
        b"[core]\r\n\trepositoryformatversion = 0\r\n[remote \"origin\"] ; note\r\n\turl = https://example.com/org/widget.git  \r\n",
    )
    .expect("git config");

    let seen = read(&run(&script(&FolderPath::Home(String::new()), 2), home));
    let paths: Vec<_> = seen
        .iter()
        .map(|seen| match seen {
            Seen::Folder(folder) => folder
                .path
                .strip_prefix(&*home.to_string_lossy())
                .unwrap_or(&folder.path)
                .to_owned(),
            other => panic!("a folder, not {other:?}"),
        })
        .collect();
    assert_eq!(paths, ["", "/Projects", "/Projects/org"]);
    let Seen::Folder(top) = &seen[0] else {
        panic!("top folder");
    };
    assert_eq!(top.folders, ["Library", "Pictures", "Projects"]);

    let Some(Seen::Folder(library)) =
        first(&run(&script(&FolderPath::Home("Library".into()), 0), home))
    else {
        panic!("direct library open");
    };
    assert_eq!(library.folders, ["Caches"]);

    // Standard `.git/config` reads origin directly without invoking `git`.
    let out = Command::new("bash")
        .arg("-c")
        .arg("PATH=/nonexistent; exec 2>&1; eval \"$BEEP_SCRIPT\" < /dev/null")
        .env(
            "BEEP_SCRIPT",
            script(&FolderPath::Home("Projects/org/widget".into()), 0),
        )
        .env("HOME", home)
        .output()
        .expect("bash runs");
    let Some(Seen::Folder(widget)) = first(&String::from_utf8_lossy(&out.stdout)) else {
        panic!("widget checkout");
    };
    assert_eq!(
        widget.origin.as_deref(),
        Some("https://example.com/org/widget.git")
    );
}

// A folder reached through a link is stored as the folder it is: the agents' folders and the
// repository's main folder are real paths, so a link in the stored one would match none.
#[cfg(unix)]
#[test]
fn a_linked_folder_is_read_as_the_real_one() {
    let root = tempfile::tempdir().expect("a temp folder");
    let home = root.path().canonicalize().expect("a real path");
    std::fs::create_dir_all(home.join("real/app")).expect("folders");
    std::os::unix::fs::symlink(home.join("real"), home.join("link")).expect("a link");
    let Some(Seen::Folder(seen)) = first(&run(
        &script(&FolderPath::Home("link/app".into()), 0),
        &home,
    )) else {
        panic!("a folder");
    };
    assert_eq!(seen.path, home.join("real/app").to_string_lossy());
}

/// What Beep's sync leaves in a folder it was taken off does not fill it: the mark alone.
#[test]
fn a_folder_with_only_the_sync_mark_is_empty() {
    let home = tempfile::tempdir().expect("a folder");
    let dir = home.path().join("left");
    std::fs::create_dir(&dir).expect("made");
    let empty = |dir: &std::path::Path| {
        let folder = FolderPath::parse(dir.to_str().expect("a path"))
            .expect("a path")
            .expect("a path");
        match first(&run(&script(&folder, 0), home.path())) {
            Some(Seen::Folder(folder)) => folder.empty,
            other => panic!("{other:?}"),
        }
    };
    std::fs::write(dir.join(".beep-sync"), "mark").expect("written");
    assert!(empty(&dir));

    std::fs::write(dir.join("kept.txt"), "kept").expect("written");
    assert!(!empty(&dir));
    // A folder by that name is someone's.
    std::fs::remove_file(dir.join("kept.txt")).expect("removed");
    std::fs::remove_file(dir.join(".beep-sync")).expect("removed");
    std::fs::create_dir(dir.join(".beep-sync")).expect("made");
    assert!(!empty(&dir));
}
