//! What a node says of how far it has come, which decides whether another machine's folder
//! may be deleted: it has all of that folder only when it surely does.

use super::*;
use beep_proto::node::sync::Held;

async fn scanned(node: &Node) -> ProjectStatus {
    node.running()
        .transfers
        .syncs()
        .rescan(PROJECT)
        .await
        .expect("scanned")
}

/// What `node` says it holds, after a scan, or why it cannot say.
async fn holds(node: &Node) -> Result<Held, String> {
    scanned(node).await;
    let mut said = node
        .running()
        .transfers
        .syncs()
        .holdings(PROJECT, &[])
        .await;
    let said = said.pop().expect("one dataset");

    said.held.ok_or_else(|| said.why.expect("says why"))
}

/// Whether `b` surely has everything `a` has, as a remover of `a`'s folder asks.
async fn covers(a: &Node, b: &Node) -> bool {
    let (of_a, of_b) = (holds(a).await, holds(b).await);

    of_a.is_ok() && of_a == of_b
}

async fn covered(a: &Node, b: &Node, what: &str) {
    let waited = timeout(Duration::from_secs(30), async {
        while !covers(a, b).await {
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert!(waited.is_ok(), "{what}");
}

/// Says for a while that `b` does not have all of `a`.
async fn never_covered(a: &Node, b: &Node) {
    // A node that cannot say waits a while before it answers so.
    for _ in 0..3 {
        assert!(!covers(a, b).await, "{:?} of {:?}", b.status(), a.status());
        sleep(Duration::from_secs(1)).await;
    }
}

async fn paused(node: &Node) -> bool {
    node.status().state == State::Paused
}

/// Says for a while that `b` does not have all of `a`, once a file written beside has come.
async fn never_with_the_file_beside(a: &Node, b: &Node) {
    write(&a.path("beside.txt"), "comes");
    eventually("the file beside to come", || {
        read(&b.path("beside.txt")).is_some()
    })
    .await;
    never_covered(a, b).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_machine_in_step_has_all_of_the_other() {
    let (mut a, mut b) = pair().await;
    write(&a.path("src/main.rs"), "fn main() {}");

    covered(&a, &b, "b to have all of a").await;

    assert_eq!(read(&b.path("src/main.rs")), read(&a.path("src/main.rs")));
    a.stop().await;
    b.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_written_just_before_the_scan_is_counted() {
    let (mut a, mut b) = pair().await;
    write(&a.path("first.txt"), "one");
    covered(&a, &b, "the first file").await;
    let before = holds(&b).await;

    write(&a.path("late.txt"), data(8 << 20, 3));

    assert_ne!(holds(&a).await, before);
    covered(&a, &b, "the late file").await;
    assert_eq!(read(&b.path("late.txt")), Some(data(8 << 20, 3)));
    a.stop().await;
    b.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paused_machine_has_not_all_of_the_other() {
    let (mut a, mut b) = pair().await;
    write(&a.path("first.txt"), "one");
    covered(&a, &b, "the first file").await;

    b.pause(&a, true).await;
    while !paused(&b).await {
        sleep(Duration::from_millis(25)).await;
    }
    write(&a.path("late.txt"), "two");

    let said = b.running().transfers.syncs().holdings(PROJECT, &[]).await;
    assert_eq!(said[0].held, None, "{said:?}");
    b.pause(&a, false).await;
    covered(&a, &b, "b to catch up").await;
    assert_eq!(read(&b.path("late.txt")), Some(b"two".to_vec()));
    a.stop().await;
    b.stop().await;
}

/// A name the other cannot write: its disk has a folder there.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_machine_that_cannot_write_a_file_has_not_all_of_the_other() {
    use std::os::unix::fs::PermissionsExt;

    let (mut a, mut b) = pair().await;
    write(&a.path("locked/first.txt"), "one");
    covered(&a, &b, "the first file").await;
    let locked = b.path("locked");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
    write(&a.path("locked/second.txt"), "two");

    never_with_the_file_beside(&a, &b).await;

    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    a.stop().await;
    b.stop().await;
}

/// `.stignore` is each machine's own, so one side can leave out what the other lists.
#[tokio::test(flavor = "multi_thread")]
async fn a_machine_that_leaves_a_file_out_has_not_all_of_the_other() {
    let (mut a, mut b) = pair().await;
    write(&b.path(".stignore"), "secret.txt\n");
    scanned(&b).await;
    write(&a.path("secret.txt"), "only here");

    never_with_the_file_beside(&a, &b).await;

    assert_eq!(read(&b.path("secret.txt")), None);
    a.stop().await;
    b.stop().await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_cannot_be_read_is_told() {
    use std::os::unix::fs::PermissionsExt;

    let (mut a, mut b) = pair().await;
    write(&a.path("first.txt"), "one");
    covered(&a, &b, "the first file").await;
    write(&a.path("closed.txt"), "secret");
    fs::set_permissions(a.path("closed.txt"), fs::Permissions::from_mode(0o000)).unwrap();

    let said = holds(&a).await.expect_err("it cannot say");

    assert!(said.contains("closed.txt"), "{said}");
    fs::set_permissions(a.path("closed.txt"), fs::Permissions::from_mode(0o600)).unwrap();
    covered(&a, &b, "the file once it reads").await;
    assert_eq!(read(&b.path("closed.txt")), Some(b"secret".to_vec()));
    a.stop().await;
    b.stop().await;
}

/// A link does not sync, so it is listed as this machine's alone.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_link_is_listed_as_left_out() {
    let (mut a, mut b) = pair().await;
    write(&a.path("kept.txt"), "kept");
    std::os::unix::fs::symlink("kept.txt", a.path("link")).unwrap();
    scanned(&a).await;

    let skipped = a
        .running()
        .transfers
        .syncs()
        .skipped(PROJECT, 100)
        .await
        .expect("listed");

    let paths: Vec<&str> = skipped.paths.iter().map(|p| p.path.as_str()).collect();
    assert_eq!(paths, ["link"]);
    a.stop().await;
    b.stop().await;
}

/// What the rules leave out is listed, for who is about to delete the folder.
#[tokio::test(flavor = "multi_thread")]
async fn a_node_lists_what_its_rules_leave_out() {
    let (mut a, mut b) = pair().await;
    write(&a.path(".beepignore"), "*.log\n");
    write(&a.path("run.log"), "noise");
    write(&a.path("kept.txt"), "kept");
    scanned(&a).await;

    let skipped = a
        .running()
        .transfers
        .syncs()
        .skipped(PROJECT, 100)
        .await
        .expect("listed");

    let paths: Vec<&str> = skipped.paths.iter().map(|p| p.path.as_str()).collect();
    assert_eq!(paths, ["run.log"]);
    assert!(!skipped.truncated);
    a.stop().await;
    b.stop().await;
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A copy of a stopped node's state and project folder, to put back.
struct Backup(TempDir);

impl Backup {
    fn of(node: &Node) -> Self {
        let dir = TempDir::new().unwrap();
        copy_tree(node.state.path(), &dir.path().join("state"));
        copy_tree(&node.folder(), &dir.path().join("folder"));
        Self(dir)
    }

    /// The folder itself stays, as a restored volume's mount point does.
    fn restore(&self, node: &Node) {
        fs::remove_dir_all(node.state.path().join("sync")).unwrap();
        fs::remove_dir_all(node.state.path().join("blobs")).ok();
        copy_tree(&self.0.path().join("state"), node.state.path());
        for entry in fs::read_dir(node.folder()).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                fs::remove_dir_all(path).unwrap();
            } else {
                fs::remove_file(path).unwrap();
            }
        }
        copy_tree(&self.0.path().join("folder"), &node.folder());
    }
}

/// A restored node hands out change numbers its peers already passed, so they never ask for
/// its new files: no count of changes says whether they have them.
#[tokio::test(flavor = "multi_thread")]
async fn a_machine_restored_from_a_copy_is_not_covered_by_one_that_lacks_its_new_files() {
    let (mut a, mut b) = pair().await;
    write(&a.path("first.txt"), "one");
    covered(&a, &b, "the first file").await;
    a.stop().await;
    let backup = Backup::of(&a);
    // A restart moves the numbers on, far past those of the copy.
    a.start().await;
    a.sync_with(&b).await;
    for n in 0..5 {
        write(&a.path(&format!("since-{n}.txt")), "since");
    }
    covered(&a, &b, "the files since the copy").await;
    a.stop().await;
    b.stop().await;
    backup.restore(&a);
    // The new file is listed before the node hears what it missed, under a number that the
    // other has passed.
    a.start().await;
    write(&a.path("new.txt"), "only on a");
    scanned(&a).await;
    b.start().await;
    a.sync_with(&b).await;
    b.sync_with(&a).await;
    eventually("a to have the files it lacked", || {
        read(&a.path("since-4.txt")).is_some()
    })
    .await;

    never_covered(&a, &b).await;

    assert_eq!(read(&b.path("new.txt")), None);
    a.stop().await;
    b.stop().await;
}

/// A repository's files travel through Git, so both hold the same: none of the synced ones.
#[tokio::test(flavor = "multi_thread")]
async fn two_checkouts_of_a_repository_are_both_sure_of_what_they_hold() {
    let (mut a, mut b) = synced_repo().await;

    for round in 0..3 {
        let (of_a, of_b) = (holds(&a).await, holds(&b).await);
        assert_eq!(
            of_a.as_ref().map(|held| held.files),
            Ok(0),
            "{:?}",
            a.status()
        );
        assert_eq!(of_a, of_b, "{:?}", b.status());
        commit(&b, "more.txt", &format!("more {round}\n"));
        sleep(Duration::from_secs(1)).await;
    }
    a.stop().await;
    b.stop().await;
}

/// After `beep-node restored` a node put back from a backup acts as one that was off since
/// then: what the others did since wins, and its own new files reach them.
#[tokio::test(flavor = "multi_thread")]
async fn a_restored_node_takes_what_the_others_did_and_sends_what_it_does_after() {
    let (mut a, mut b) = pair().await;
    for name in ["edited.txt", "deleted.txt", "kept.txt"] {
        write(&a.path(name), "before the backup");
    }
    covered(&a, &b, "the files before the backup").await;
    a.stop().await;
    let backup = Backup::of(&a);
    // A restart, as a machine has over time: its numbers go far past the backup's.
    a.start().await;
    a.sync_with(&b).await;
    write(&b.path("edited.txt"), "edited on b");
    fs::remove_file(b.path("deleted.txt")).unwrap();
    write(&b.path("added.txt"), "added on b");
    write(&a.path("since.txt"), "since");
    covered(&a, &b, "the changes since the backup").await;
    a.stop().await;
    b.stop().await;
    backup.restore(&a);
    beep_node::files::sync::mark_restored(a.state.path(), "`--dir`").expect("marked");
    a.start().await;
    assert!(!a.state.path().join("sync/restored").exists(), "done once");
    // Edited while the other cannot be reached, so under numbers it has passed.
    write(&a.path("kept.txt"), "edited on a after the restore");
    scanned(&a).await;
    b.start().await;
    a.sync_with(&b).await;
    b.sync_with(&a).await;

    covered(&a, &b, "both to hold the same").await;
    for node in [&a, &b] {
        assert_eq!(
            files(&node.folder()),
            ["added.txt", "edited.txt", "kept.txt", "since.txt"]
        );
        assert_eq!(
            read(&node.path("edited.txt")),
            Some(b"edited on b".to_vec())
        );
        assert_eq!(
            read(&node.path("kept.txt")),
            Some(b"edited on a after the restore".to_vec())
        );
    }
    a.stop().await;
    b.stop().await;
}

/// The same with a machine between the two, which passed what `a` did on to `b`.
#[tokio::test(flavor = "multi_thread")]
async fn a_restored_machine_is_not_covered_by_one_behind_another() {
    let (mut a, mut c, mut b) = (Node::new().await, Node::new().await, Node::new().await);
    a.sync_with(&c).await;
    c.configure(vec![a.addr(), b.addr()]).await;
    b.sync_with(&c).await;
    write(&a.path("first.txt"), "one");
    covered(&a, &b, "the first file").await;
    a.stop().await;
    let backup = Backup::of(&a);
    a.start().await;
    a.sync_with(&c).await;
    c.configure(vec![a.addr(), b.addr()]).await;
    for n in 0..5 {
        write(&a.path(&format!("since-{n}.txt")), "since");
    }
    covered(&a, &b, "the files since the copy").await;
    a.stop().await;
    c.stop().await;
    backup.restore(&a);
    a.start().await;
    write(&a.path("new.txt"), "only on a");
    scanned(&a).await;
    c.start().await;
    a.sync_with(&c).await;
    c.configure(vec![a.addr(), b.addr()]).await;
    b.sync_with(&c).await;
    eventually("a to have the files it lacked", || {
        read(&a.path("since-4.txt")).is_some()
    })
    .await;

    never_covered(&a, &b).await;

    assert_eq!(read(&b.path("new.txt")), None);
    a.stop().await;
    b.stop().await;
    c.stop().await;
}
