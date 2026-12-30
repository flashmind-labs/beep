use super::task::Reason;
use super::{
    fetch::copy_store,
    list::{Merged, merge_peer, plan},
    shared::Shared,
    state::{Saved, Seen, State},
    task::Task,
};
use crate::files::sync::{
    Pace, Parts,
    disk::{Found, Stat},
    map::{Entry, FileMeta, Map, Order, Version},
    rules::Rules,
    scan,
    watch::{Mode, Watcher},
};
use crate::fs::paths;
use crate::{
    files::Folders,
    files::place::{Journal, open_target},
};
use beep_proto::node::sync::Keep;
use beep_proto::node::sync::Project as Named;
use iroh::{Endpoint, endpoint::presets};
use iroh_blobs::store::fs::FsStore;
use std::{fs, io::Write as _, path::PathBuf, sync::Arc};
use tempfile::TempDir;
use tokio::fs::File as AsyncFile;
use tokio_util::sync::CancellationToken;

/// A project task over a folder of files, scanned once, driven by
/// hand: no watcher wakes it and no timer runs.
struct Project {
    _dir: TempDir,
    base: PathBuf,
    folder: PathBuf,
    task: Task,
}

impl Project {
    async fn new(files: &[&str]) -> Self {
        let dir = TempDir::new().unwrap();
        let base = paths::canonicalize(dir.path()).unwrap();
        let folder = base.join("game");

        for file in files {
            let path = folder.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, file).unwrap();
        }

        let folders = Folders::new(std::slice::from_ref(&base));
        let root = open_target(&folders, &folder.to_string_lossy()).unwrap();
        let parts = Parts {
            endpoint: Endpoint::builder(presets::Minimal).bind().await.unwrap(),
            store: FsStore::load(base.join("store")).await.unwrap(),
            store_dir: base.join("store"),
            journal: Journal::open(base.join("partial")).unwrap(),
            room: Arc::default(),
            scans: Arc::new(tokio::sync::Semaphore::new(2)),
            pace: Pace::REAL,
        };
        let shared = Shared::load(
            Named {
                name: "game".into(),
                folder: String::new(),
                peers: Vec::new(),
                paused: false,
                rules: String::new(),
            },
            1,
            Arc::new(root),
            base.join("state"),
            crate::occupancy::Occupancy::default(),
        )
        .unwrap();
        let watcher = Watcher::with_budget(None, None);
        let mut task = Task::new(shared, parts, watcher, Mode::Watching);
        task.scan(Reason::Request).await;
        assert_eq!(task.error, None);
        Self {
            _dir: dir,
            base,
            folder,
            task,
        }
    }

    fn path(&self, path: &str) -> PathBuf {
        self.folder.join(path)
    }

    async fn stop(self) {
        self.task.parts.store.shutdown().await.ok();
        self.task.parts.endpoint.close().await;
    }
}

const COPY: &str = "docs/notes (conflict 1a2b3c4d).txt";

#[tokio::test]
async fn consecutive_crashes_do_not_reuse_a_published_edit() {
    let mut project = Project::new(&["a"]).await;
    let checkout = project.task.shared.head().await.unwrap();
    assert!(project.task.save(true).await);
    let mut published = project.task.shared.changes(0, 1, checkout).await.unwrap();

    for content in ["first edit after restart", "second edit after restart"] {
        let old = &project.task.shared;
        let shared = Shared::load(
            Named {
                name: old.name.clone(),
                folder: String::new(),
                peers: Vec::new(),
                paused: false,
                rules: String::new(),
            },
            old.key,
            old.root.clone(),
            old.file.clone(),
            crate::occupancy::Occupancy::default(),
        )
        .unwrap();
        project.task = Task::new(
            shared.clone(),
            project.task.parts.clone(),
            project.task.watcher.clone(),
            Mode::Watching,
        );
        fs::write(project.path("a"), content).unwrap();
        project.task.scan(Reason::Startup).await;

        assert!(
            shared
                .changes(published.upto, 1, checkout)
                .await
                .unwrap()
                .entries
                .is_empty()
        );
        assert!(project.task.save(true).await);
        let page = shared.changes(published.upto, 1, checkout).await.unwrap();
        assert_eq!(page.entries[0].path, "a");
        assert!(page.upto > published.upto);
        assert_eq!(
            page.entries[0]
                .version
                .compare(&published.entries[0].version),
            Order::Newer
        );
        published = page;
    }

    project.stop().await;
}

#[tokio::test]
async fn only_an_unchanged_conflict_copy_is_settled() {
    let project = Project::new(&["a.txt", COPY]).await;
    let shared = &project.task.shared;
    let error = shared.resolve("a.txt", Keep::Copy).await.unwrap_err();
    assert!(error.to_string().contains("not a conflict copy"), "{error}");
    let error = shared.resolve("../x (conflict 1a2b3c4d)", Keep::Copy).await;
    assert!(error.is_err());
    // Edited since the scan: left alone.
    fs::write(project.path(COPY), "edited meanwhile").unwrap();
    let error = shared.resolve(COPY, Keep::Original).await.unwrap_err();
    assert!(error.to_string().contains("changed"), "{error}");
    assert!(project.path(COPY).exists());
    project.stop().await;
}

fn meta(hash: u8) -> FileMeta {
    FileMeta {
        hash: [hash; 32],
        size: 1,
        mtime_ms: 1,
        executable: false,
    }
}

/// Entries a peer made, one per path.
fn from_peer(paths: &[&str], hash: u8) -> Vec<Entry> {
    let mut peer = Map::new(7);

    for path in paths {
        peer.edit(path, &Version::default(), Some(meta(hash)));
    }

    peer.since(0, usize::MAX).entries
}

#[test]
fn a_peer_cannot_name_paths_outside_the_folder_or_in_git() {
    let bad = [
        ".git/hooks/pre-commit",
        "src/.GIT/config",
        "../x",
        "a/../../x",
        "./a",
        "/etc/passwd",
        "",
        "a/",
        "a//b",
        "a\\b",
        "a\0b",
        ".beep-1.partial",
    ];
    let mut map = Map::new(1);
    let mut entries = from_peer(&bad, 1);
    entries.extend(from_peer(&["src/ok.rs"], 2));
    let merged = merge_peer(&mut map, &entries);
    assert_eq!(
        merged,
        Merged {
            changed: true,
            refused: bad.len()
        }
    );
    let paths: Vec<_> = map.entries().map(|entry| entry.path.as_str()).collect();
    assert_eq!(paths, ["src/ok.rs"]);

    // Sent again, they are refused again and leave nothing to do, so
    // nothing is retried.
    let again = merge_peer(&mut map, &entries);
    assert!(!again.changed);
    let dir = tempfile::TempDir::new().unwrap();
    let state = State::new(Saved {
        map,
        ..Saved::default()
    });
    let work = plan(&state, &Rules::load(dir.path(), "").unwrap());
    let paths: Vec<_> = work.iter().map(|work| work.path.as_str()).collect();
    assert_eq!(paths, ["src/ok.rs"]);
}

#[test]
fn only_refs_are_removed_from_git_and_git_comes_in_the_order_it_needs() {
    let mut map = Map::new(1);
    let dir = TempDir::new().unwrap();
    let rules = Rules::load(dir.path(), "").unwrap();
    let seen_here = [
        ".git/objects/ab/0123456789012345678901234567890123456f",
        ".git/config",
        ".git/HEAD",
        ".git/refs/heads/gone",
    ];
    let mut state = State::new(Saved::default());

    for path in seen_here {
        map.edit(path, &Version::default(), Some(meta(1)));
        state.set_seen(
            path,
            Seen {
                stat: Stat {
                    size: 1,
                    mtime_ns: 0,
                    ctime_ns: 0,
                    inode: 1,
                    device: 1,
                    executable: false,
                },
                hash: [1; 32],
                version: map.get(path).unwrap().version.clone(),
            },
        );
    }
    // A peer deleted all of it, as `git gc` or `rm -rf .git` would.
    for path in seen_here {
        let base = map.get(path).unwrap().version.clone();
        map.edit(path, &base, None);
    }

    state.saved.map = map;
    let planned = plan(&state, &rules);
    let paths: Vec<_> = planned.iter().map(|work| work.path.as_str()).collect();
    assert_eq!(paths, [".git/refs/heads/gone"]);

    let mut map = Map::new(1);
    for path in [
        ".git/refs/heads/a",
        ".git/HEAD",
        ".git/objects/pack/pack-0a.idx",
        ".git/objects/pack/pack-0a.pack",
        "src/lib.rs",
    ] {
        map.edit(path, &Version::default(), Some(meta(2)));
    }
    let state = State::new(Saved {
        map,
        ..Saved::default()
    });
    let planned = plan(&state, &rules);
    let paths: Vec<_> = planned.iter().map(|work| work.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            ".git/objects/pack/pack-0a.pack",
            ".git/objects/pack/pack-0a.idx",
            "src/lib.rs",
            ".git/HEAD",
            ".git/refs/heads/a",
        ]
    );
}

#[test]
fn a_saved_file_written_as_maps_is_still_read() {
    let dir = TempDir::new().expect("a temp dir");
    let file = dir.path().join("state");
    let mut saved = Saved::default();
    saved.cursors.insert(
        "peer".to_owned(),
        super::state::Cursor {
            replica: Default::default(),
            seq: 7,
        },
    );
    std::fs::write(&file, rmp_serde::to_vec_named(&saved).expect("encodes")).expect("written");
    let (read, on_disk) = super::state::read_saved(&file, None).unwrap();
    assert!(on_disk);
    assert_eq!(read.cursors["peer"].seq, 7);
    assert!(file.exists(), "a readable file is not set aside");
}

#[tokio::test]
async fn state_that_cannot_be_read_back_is_not_replaced() {
    let mut project = Project::new(&["a.txt"]).await;
    assert!(project.task.save(true).await);
    assert!(project.task.shared.evict_state());
    let state = project.base.join("state");
    let away = project.base.join("state-away");
    fs::rename(&state, &away).unwrap();
    // Reading a folder as a file fails, as a disk error would.
    fs::create_dir(&state).unwrap();

    assert!(project.task.shared.ensure_loaded().await.is_err());
    project.task.scan(Reason::Changes).await;
    assert!(project.task.scan_failed);
    project.task.apply().await;
    project.task.send_deletes().await;
    assert!(!crate::lock(&project.task.shared.state).is_loaded());
    // Whatever still changes the state meanwhile is not saved over the file.
    project.task.shared.lock().unsaved = true;
    project.task.save(true).await;
    assert!(state.is_dir());

    fs::remove_dir(&state).unwrap();
    fs::rename(&away, &state).unwrap();
    project.task.scan(Reason::Changes).await;
    assert!(!project.task.scan_failed);
    assert_eq!(project.task.shared.status_counts().1, 1);
    project.stop().await;
}

#[tokio::test]
async fn a_file_changed_under_the_store_is_not_copied_as_its_old_content() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = iroh_blobs::store::fs::FsStore::load(dir.path().join("store"))
        .await
        .unwrap();
    let path = dir.path().join("a.txt");
    // Big enough that the store reads it in place, not a copy.
    fs::write(&path, vec![b'a'; 100_000]).unwrap();
    let found = Found {
        path: "a.txt".into(),
        abs: path.clone(),
        stat: Stat::from(&fs::metadata(&path).unwrap()),
    };
    let tag = scan::import(&store, &found).await.unwrap();
    let hash = tag.hash();
    let stop = CancellationToken::new();
    let copy = |name: &str| {
        let file = fs::File::create(dir.path().join(name)).unwrap();
        AsyncFile::from_std(file)
    };

    let mut out = copy("one");
    let copied = copy_store(&store, hash, &mut out, &stop).await.unwrap();
    assert_eq!(copied, *hash.as_bytes());

    // Edited in place: the same file and size, other bytes.
    let mut file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.write_all(b"b").unwrap();
    drop(file);
    let mut out = copy("two");
    let copied = copy_store(&store, hash, &mut out, &stop).await.unwrap();
    assert_ne!(copied, *hash.as_bytes(), "the change is noticed");
    drop(tag);
    store.shutdown().await.ok();
}
