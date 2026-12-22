use super::*;
use crate::agents::Parts;
use crate::link::Offers;

// Two lookups of one source overlap: the one that started first finishes last
// and must not put its older answer over the newer one.
#[cfg(unix)]
#[tokio::test]
async fn an_older_lookup_that_lands_last_does_not_replace_a_newer_one() {
    let shared = tempfile::tempdir().unwrap();
    let old = shared.path().join("old");
    let new = shared.path().join("new");
    std::fs::create_dir(&old).unwrap();
    std::fs::create_dir(&new).unwrap();
    let link = shared.path().join("link");
    std::os::unix::fs::symlink(&old, &link).unwrap();
    let offers = Offers::from_parts(Parts {
        folders: vec![shared.path().to_owned()],
        ..Parts::default()
    });
    let topic = Topic::keyed("files", link.to_str().unwrap());
    let source = Source::new(&offers, &topic).await.unwrap();
    let before = crate::lock(&source.roots).clone();
    assert_eq!(before.values().next(), Some(&old.canonicalize().unwrap()));

    let (reached, reached_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release) = tokio::sync::oneshot::channel();
    *crate::lock(&source.after_lookup) = Some(Gate {
        root: PathBuf::new(),
        reached,
        release,
    });
    let source = Arc::new(source);
    let first = tokio::spawn({
        let (source, offers) = (source.clone(), offers.clone());
        async move { source.resolve(&offers).await }
    });
    // The first lookup has the old folder and is held before it stores.
    reached_rx.await.unwrap();

    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&new, &link).unwrap();
    source.resolve(&offers).await.unwrap();
    release_tx.send(()).unwrap();
    first.await.unwrap().unwrap();

    let roots = crate::lock(&source.roots).clone();
    assert_eq!(roots.values().next(), Some(&new.canonicalize().unwrap()));
}

// The device list is read for the two topics that say it changed, while a
// stream holds their source, and for no other.
#[tokio::test]
async fn only_the_device_topics_follow_the_devices() {
    let offers = Offers::default();
    let followed = |name: &'static str| {
        let offers = offers.clone();
        async move {
            let source = Source::new(&offers, &Topic::new(name)).await.unwrap();
            source._devices.is_some()
        }
    };

    assert!(followed("device-list").await);
    assert!(followed("devices").await);
    assert!(!followed("*").await);
}

#[test]
fn another_worktrees_git_files_are_not_named_as_the_folders_own() {
    let root = Path::new("/srv/project/.worktrees/fix");
    let common = Path::new("/srv/project/.git");
    let own = common.join("worktrees/fix");
    let git = [
        own.join("HEAD"),
        own.join("index"),
        common.join("refs"),
        common.join("worktrees"),
    ];
    let named = |path: PathBuf| touched_of(root, &git, Some(&[path])).into_list();

    assert_eq!(
        named(common.join("worktrees/other/index.lock")),
        [".git/worktrees"]
    );
    assert_eq!(named(own.join("index")), [".git"]);
    assert_eq!(named(common.join("refs/heads/main")), [".git"]);

    // A subfolder of the main checkout has no worktree of its own under `worktrees`.
    let git = [common.join("HEAD"), common.join("worktrees")];
    let touched = touched_of(
        Path::new("/srv/project/sub"),
        &git,
        Some(&[common.join("worktrees/other/HEAD")]),
    );
    assert_eq!(touched.into_list(), [".git/worktrees"]);
}
