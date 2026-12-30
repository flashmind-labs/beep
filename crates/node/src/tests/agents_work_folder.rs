use super::*;
use tempfile::TempDir;

fn root_in(dir: &TempDir) -> WorkRoot {
    WorkRoot::at(&paths::canonicalize(dir.path()).expect("a temp folder resolves"))
        .expect("a temp folder is a root")
}

#[cfg(unix)]
#[test]
fn a_symlink_out_of_the_root_is_refused() {
    let dir = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    fs::write(outside.path().join("secret.txt"), "secret").unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.path().join("out")).unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("secret.txt"),
        dir.path().join("link.txt"),
    )
    .unwrap();
    let root = root_in(&dir);
    for e in [
        list(&root, "out", true, None).unwrap_err(),
        read(&root, "out/secret.txt", 0, 10).unwrap_err(),
        read(&root, "link.txt", 0, 10).unwrap_err(),
        write(&root, "out/dropped.txt", 0, 2, b"hi").unwrap_err(),
    ] {
        assert!(e.to_string().contains("outside"), "{e:#}");
    }
    assert!(!outside.path().join("dropped.txt").exists());
}

#[test]
fn a_file_in_parts_shows_once_its_last_part_is_in() {
    let dir = TempDir::new().unwrap();
    let root = root_in(&dir);
    let at = write(&root, "src/data.bin", 0, 6, b"abc").unwrap();
    assert_eq!(at, "src/data.bin");
    assert!(!dir.path().join("src/data.bin").exists());
    // A part out of order is refused, and the next one goes on.
    assert!(write(&root, &at, 4, 6, b"ef").is_err());
    assert_eq!(write(&root, &at, 3, 6, b"def").unwrap(), at);
    assert_eq!(
        fs::read(dir.path().join("src/data.bin")).unwrap(),
        b"abcdef"
    );
    assert!(!dir.path().join("src/.data.bin.beep-part").exists());
    // No `.gitignore` outside `.beep`.
    assert!(!dir.path().join("src/.gitignore").exists());
}

#[test]
fn uploads_land_in_beep_uploads_under_a_free_name() {
    let dir = TempDir::new().unwrap();
    let root = root_in(&dir);
    let first = write(&root, ".beep/uploads/build.log", 0, 3, b"one").unwrap();
    assert_eq!(first, ".beep/uploads/build.log");
    let second = write(&root, ".beep/uploads/build.log", 0, 3, b"two").unwrap();
    assert_eq!(second, ".beep/uploads/build 2.log");
    assert_eq!(
        fs::read(dir.path().join(".beep/uploads/build 2.log")).unwrap(),
        b"two"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join(".beep/.gitignore")).unwrap(),
        "*\n"
    );
}
