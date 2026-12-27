use super::*;
use crate::fs::paths;
use std::io::Write;

/// A temporary folder and its real path, which the checks compare against.
fn temp_dir() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("made");
    let real = paths::canonicalize(dir.path()).expect("exists");
    (dir, real)
}

fn target(dir: &Path, folder: &str) -> Arc<Folder> {
    let folders = Folders::new(&[dir.to_owned()]);
    Arc::new(open_target(&folders, dir.join(folder).to_str().unwrap()).unwrap())
}

/// Writes `data` as `name` in a new partial folder of `target`.
fn written(journal: &Journal, target: &Arc<Folder>, name: &str, data: &str) -> Partial {
    let partial = journal.start(target.clone()).unwrap();
    let mut file = partial.dir().create_file(OsStr::new(name), false).unwrap();
    file.write_all(data.as_bytes()).unwrap();
    partial
}

#[test]
fn names_from_the_source_are_plain() {
    assert_eq!(plain_name("render.png").unwrap(), "render.png");

    for bad in ["", ".", "..", "a/b", "/abs", "a/", "../x"] {
        assert!(plain_name(bad).is_err(), "{bad:?}");
    }

    assert_eq!(
        relative_path("frames/0001.png").unwrap(),
        PathBuf::from("frames/0001.png")
    );

    for bad in ["", "/etc/passwd", "../out", "a/../../b", "a/./b", "a//b"] {
        assert!(relative_path(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn placing_keeps_both_and_never_replaces() {
    let (_temp, dir) = temp_dir();
    let folder = dir.join("in");
    fs::create_dir_all(&folder).expect("made");
    fs::write(folder.join("render.png"), "old").expect("written");
    fs::write(folder.join("render (2).png"), "older").expect("written");
    let journal = Journal::open(dir.join("journal")).unwrap();
    let target = target(&dir, "in");

    let partial = written(&journal, &target, "render.png", "new");
    let placed = place(&partial, "render.png", ContentKind::File).unwrap();
    partial.finish().unwrap();
    assert_eq!(placed, folder.join("render (3).png"));
    assert_eq!(
        fs::read_to_string(folder.join("render.png")).unwrap(),
        "old"
    );
    assert_eq!(fs::read_to_string(&placed).unwrap(), "new");

    // A folder never lands on a folder, empty or not, or on a file.
    fs::create_dir_all(folder.join("frames")).expect("made");
    fs::write(folder.join("frames (2)"), "a file").expect("written");
    let partial = journal.start(target.clone()).unwrap();
    let frames = make_dir_at(partial.dir(), OsStr::new("frames")).unwrap();
    frames.create_file(OsStr::new("1.png"), false).unwrap();
    let placed = place(&partial, "frames", ContentKind::Folder).unwrap();
    partial.finish().unwrap();
    assert_eq!(placed, folder.join("frames (3)"));
    assert!(placed.join("1.png").is_file());
    assert_eq!(fs::read_dir(dir.join("journal")).unwrap().count(), 0);
}

#[test]
fn room_counts_one_disk_twice() {
    let disk = |free, device| Volume {
        device,
        free,
        total: free,
    };
    let fits = |need, store, folder| {
        Arc::new(Room::default())
            .reserve(need, store, folder, 10)
            .is_ok()
    };
    assert!(fits(40, disk(100, 1), disk(100, 1)));
    assert!(!fits(50, disk(100, 1), disk(100, 1)));
    assert!(fits(50, disk(100, 1), disk(100, 2)));
    assert!(!fits(95, disk(100, 1), disk(200, 2)));
    assert!(!fits(95, disk(200, 1), disk(100, 2)));
    assert!(!fits(u64::MAX, disk(100, 1), disk(100, 1)));
}
