//! What a node says of how far it has come, which decides whether another machine's folder
//! may be deleted: it has all of that folder only when it surely does.

use super::*;

async fn scanned(node: &Node) -> ProjectStatus {
    node.running()
        .transfers
        .syncs()
        .rescan(PROJECT)
        .await
        .expect("scanned")
}

/// How `node` stands after it scanned its folder, once it can say how far it is.
async fn rescanned(node: &Node) -> ProjectStatus {
    scanned(node).await;
    eventually("the node to settle", || node.status().versions.is_some()).await;
    node.status()
}

async fn has_all(of: &ProjectStatus, node: &Node, what: &str) {
    let waited = timeout(Duration::from_secs(20), async {
        while !node.status().has_all_of(of) {
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await;
    assert!(waited.is_ok(), "{what}: {of:?} against {:?}", node.status());
}

/// Waits until `b` has what `a` wrote beside what it must not get, then says `b` does not
/// have all of `a`, now and for a while.
async fn never_has_all(a: &Node, b: &Node) {
    let source = rescanned(a).await;
    write(&a.path("beside.txt"), "comes");
    let source_after = rescanned(a).await;
    eventually("the file beside to come", || {
        read(&b.path("beside.txt")).is_some()
    })
    .await;

    for _ in 0..40 {
        let here = b.status();
        assert!(!here.has_all_of(&source), "{here:?} of {source:?}");
        assert!(!here.has_all_of(&source_after), "{here:?}");
        sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_machine_in_step_has_all_of_the_other() {
    let (mut a, mut b) = pair().await;
    write(&a.path("src/main.rs"), "fn main() {}");

    let source = rescanned(&a).await;

    has_all(&source, &b, "b to have all of a").await;
    assert_eq!(read(&b.path("src/main.rs")), read(&a.path("src/main.rs")));
    a.stop().await;
    b.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_written_just_before_the_scan_is_counted() {
    let (mut a, mut b) = pair().await;
    write(&a.path("first.txt"), "one");
    has_all(&rescanned(&a).await, &b, "the first file").await;
    let before = b.status();

    write(&a.path("late.txt"), data(8 << 20, 3));
    let source = rescanned(&a).await;

    assert!(!before.has_all_of(&source), "{before:?} of {source:?}");
    has_all(&source, &b, "the late file").await;
    assert_eq!(read(&b.path("late.txt")), Some(data(8 << 20, 3)));
    a.stop().await;
    b.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paused_machine_has_not_all_of_the_other() {
    let (mut a, mut b) = pair().await;
    write(&a.path("first.txt"), "one");
    has_all(&rescanned(&a).await, &b, "the first file").await;

    b.pause(&a, true).await;
    eventually("b to pause", || b.status().state == State::Paused).await;
    write(&a.path("late.txt"), "two");
    let source = rescanned(&a).await;

    assert!(!b.status().has_all_of(&source));
    b.pause(&a, false).await;
    has_all(&source, &b, "b to catch up").await;
    assert_eq!(read(&b.path("late.txt")), Some(b"two".to_vec()));
    a.stop().await;
    b.stop().await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_machine_that_cannot_write_a_file_has_not_all_of_the_other() {
    use std::os::unix::fs::PermissionsExt;

    let (mut a, mut b) = pair().await;
    write(&a.path("locked/first.txt"), "one");
    has_all(&rescanned(&a).await, &b, "the first file").await;
    let locked = b.path("locked");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
    write(&a.path("locked/second.txt"), "two");

    never_has_all(&a, &b).await;

    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    a.stop().await;
    b.stop().await;
}

/// `.stignore` is each machine's own, so one side can leave out what the other lists.
#[tokio::test(flavor = "multi_thread")]
async fn a_machine_that_leaves_a_file_out_has_not_all_of_the_other() {
    let (mut a, mut b) = pair().await;
    write(&b.path(".stignore"), "secret.txt\n");
    b.running().transfers.syncs().rescan(PROJECT).await.unwrap();
    write(&a.path("secret.txt"), "only here");

    never_has_all(&a, &b).await;

    assert_eq!(read(&b.path("secret.txt")), None);
    a.stop().await;
    b.stop().await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_file_the_source_cannot_read_leaves_it_without_a_position() {
    use std::os::unix::fs::PermissionsExt;

    let (mut a, mut b) = pair().await;
    write(&a.path("first.txt"), "one");
    has_all(&rescanned(&a).await, &b, "the first file").await;
    write(&a.path("closed.txt"), "secret");
    fs::set_permissions(a.path("closed.txt"), fs::Permissions::from_mode(0o000)).unwrap();

    let source = scanned(&a).await;

    assert_eq!(source.versions, None, "{source:?}");
    assert!(!b.status().has_all_of(&source));
    fs::set_permissions(a.path("closed.txt"), fs::Permissions::from_mode(0o600)).unwrap();
    has_all(&rescanned(&a).await, &b, "the file once it reads").await;
    assert_eq!(read(&b.path("closed.txt")), Some(b"secret".to_vec()));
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
    rescanned(&a).await;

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
