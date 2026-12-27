use super::*;
use crate::{Device, DeviceKind};
use beep_proto::node::mesh_state::PiField;
use iroh::SecretKey;
use tempfile::TempDir;

struct Mesh {
    keys: Vec<SecretKey>,
    devices: Devices,
}

/// Keys 0..desktops are desktops, the rest are nodes.
fn mesh(desktops: usize, nodes: usize) -> Mesh {
    let keys: Vec<SecretKey> = (0..desktops + nodes)
        .map(|_| SecretKey::generate())
        .collect();
    let mut devices = Devices::genesis(&keys[0], "d0", DeviceKind::Desktop);

    for (i, key) in keys.iter().enumerate().skip(1) {
        let kind = if i < desktops {
            DeviceKind::Desktop
        } else {
            DeviceKind::Node
        };
        let device = Device {
            id: key.public(),
            name: format!("d{i}"),
            kind,
            added_at_ms: 1,
        };
        devices.add(&keys[0], device).expect("member desktop adds");
    }
    Mesh { keys, devices }
}

fn open(mesh: &Mesh, who: usize) -> (TempDir, State) {
    let dir = TempDir::new().expect("tempdir");
    let state = State::open(dir.path(), &mesh.keys[who], mesh.devices.mesh()).expect("open");
    (dir, state)
}

fn reopen(mesh: &Mesh, who: usize, dir: &TempDir) -> State {
    State::open(dir.path(), &mesh.keys[who], mesh.devices.mesh()).expect("reopen")
}

fn entry(m: &Mesh, who: usize, key: Key, value: &str, at_ms: u64, seq: u64) -> Entry {
    Entry::sign(&m.keys[who], m.devices.mesh(), key, val(value), at_ms, seq).expect("signs")
}

fn project(name: &str) -> Key {
    Key::Project(name.to_owned())
}

fn val(s: &str) -> Option<Vec<u8>> {
    Some(s.as_bytes().to_vec())
}

fn log_path(dir: &TempDir) -> std::path::PathBuf {
    dir.path().join("mesh2").join("state.log")
}

fn orders<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
    if items.len() <= 1 {
        return vec![items.to_vec()];
    }

    let mut all = Vec::new();

    for i in 0..items.len() {
        let mut rest = items.to_vec();
        let first = rest.remove(i);

        for mut tail in orders(&rest) {
            tail.insert(0, first.clone());
            all.push(tail);
        }
    }

    all
}

#[test]
fn keys_keep_their_released_wire_names() {
    let keys = [
        ("project/a b", project("a b")),
        ("sync/x", Key::Sync("x".into())),
        ("group/7", Key::Group("7".into())),
        ("pin/p", Key::Pin("p".into())),
        ("credential/c", Key::Credential("c".into())),
        ("harness/claude", Key::Harness("claude".into())),
        ("flsh", Key::Flsh),
        ("skills/sync", Key::SkillSync),
        ("settings/project-sync", Key::ProjectSync),
        ("settings/assistant", Key::Assistant),
        ("settings/editor", Key::Editor),
        ("settings/docker", Key::Docker),
        ("settings/tool-updates", Key::ToolUpdates),
        ("settings/dictation", Key::Dictation),
        ("settings/voice", Key::Voice),
        ("settings/pi/default_model", Key::Pi(PiField::DefaultModel)),
        ("settings/pi/packages", Key::Pi(PiField::Packages)),
        (
            "instructions/1793000000000.a",
            Key::InstructionVersion("1793000000000.a".into()),
        ),
        ("terminal/t1", Key::Terminal("t1".into())),
        ("session-move/0b1c2d3e", Key::SessionMove("0b1c2d3e".into())),
        ("unmoved/credential/7", Key::Unmoved("credential/7".into())),
        ("temporary/abc", Key::Temporary("abc".into())),
        ("observer/abc", Key::Observer("abc".into())),
        ("notice-read/abc", Key::NoticeRead("abc".into())),
        ("credential-skip/ab12", Key::CredentialSkip("ab12".into())),
        (
            "skill-library/firecrawl",
            Key::SkillLibrary("firecrawl".into()),
        ),
        (
            "project-skills/acme/widget",
            Key::ProjectSkills("acme/widget".into()),
        ),
        (
            "skill-library-check/example",
            Key::SkillLibraryCheck("example".into()),
        ),
        (
            "skill-library-checker/abc",
            Key::SkillLibraryChecker("abc".into()),
        ),
        ("machine-name/abc", Key::MachineName("abc".into())),
        (
            "team/github.com/org/repo",
            Key::Team("github.com/org/repo".parse().expect("repo")),
        ),
        (
            "team/git.example.com:2222/org/repo",
            Key::Team("git.example.com:2222/org/repo".parse().expect("repo")),
        ),
        (
            "contact/ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c",
            Key::Contact(fixed_id()),
        ),
        ("future-kind/x y", Key::Other("future-kind/x y".into())),
    ];

    for (name, key) in keys {
        let bytes = rmp_serde::to_vec(name).expect("encodes the wire name");
        assert_eq!(rmp_serde::to_vec(&key).expect("encodes the key"), bytes);
        assert_eq!(
            beep_proto::lenient::from_slice::<Key>(&bytes).expect("reads the wire name"),
            key
        );
    }
}

fn fixed_id() -> iroh::EndpointId {
    iroh::SecretKey::from_bytes(&[7; 32]).public()
}

#[test]
fn two_writes_at_one_millisecond_end_on_the_same_value_everywhere() {
    let m = mesh(3, 0);
    let entries: Vec<Entry> = (0..3)
        .map(|i| entry(&m, i, project("p"), &format!("v{i}"), 500, 1))
        .collect();
    let winner = (0..3)
        .max_by_key(|i| m.keys[*i].public())
        .expect("three keys");
    let want = val(&format!("v{winner}"));

    for order in orders(&entries) {
        let (_dir, mut s) = open(&m, 0);

        for e in order {
            s.apply(vec![e], &m.devices).expect("apply");
        }

        assert_eq!(s.get(&project("p")), want.as_deref());
    }

    for order in orders(&entries) {
        let (_dir, mut s) = open(&m, 1);
        let applied = s.apply(order, &m.devices).expect("apply");
        assert!(applied.refused.is_empty());
        assert_eq!(s.get(&project("p")), want.as_deref());
    }
}

#[test]
fn an_entry_from_a_node_is_refused() {
    let m = mesh(1, 1);
    let (_da, mut a) = open(&m, 0);
    let from_node = entry(&m, 1, Key::Credential("c".into()), "stolen", u64::MAX, 1);
    let stranger = SecretKey::generate();
    let from_stranger = Entry::sign(
        &stranger,
        m.devices.mesh(),
        Key::Credential("c".into()),
        val("x"),
        1,
        1,
    )
    .expect("signs");
    let applied = a
        .apply(vec![from_node, from_stranger], &m.devices)
        .expect("apply");
    assert_eq!(applied.refused.len(), 2);
    assert!(
        applied
            .refused
            .iter()
            .all(|e| matches!(e, MeshError::NotDesktop(_)))
    );
    assert!(applied.changed.is_empty());
    assert_eq!(a.get(&Key::Credential("c".into())), None);
    assert!(a.heads().is_empty());
}

#[test]
fn a_key_of_an_unknown_kind_passes_through_an_older_member() {
    let m = mesh(2, 1);
    let (_da, a) = open(&m, 0);
    let (_db, mut b) = open(&m, 1);
    let (_dn, mut node) = open(&m, 2);
    let key = Key::Other("from-the-future/x y".into());
    let sent = entry(&m, 0, key.clone(), "kept", 5, 1);
    // Over the wire, as text: the signature covers it byte for byte.
    let wire = rmp_serde::to_vec(&sent).expect("encodes");
    let received: Entry = rmp_serde::from_slice(&wire).expect("an unknown kind decodes");
    assert_eq!(received, sent);
    // A member that knows no such kind holds it and hands it on.
    let applied = node.apply(vec![received], &m.devices).expect("apply");
    assert!(applied.refused.is_empty(), "{:?}", applied.refused);
    assert_eq!(node.get(&key), val("kept").as_deref());
    let passed = node.since(&b.heads());
    assert_eq!(passed, vec![sent.clone()]);
    let again = b.apply(passed, &m.devices).expect("apply");
    assert!(again.refused.is_empty());
    assert_eq!(b.get(&key), val("kept").as_deref());
    assert!(a.get(&key).is_none());
}

#[test]
fn a_bad_key_in_a_batch_does_not_strand_the_origins_later_entries() {
    let m = mesh(1, 0);
    let (_da, mut a) = open(&m, 0);
    let first = entry(&m, 0, project("p1"), "one", 5, 1);
    let bad = entry(&m, 0, Key::Other("not a key".into()), "x", 5, 2);
    let later = entry(&m, 0, project("p3"), "three", 5, 3);
    // On the wire the bad key still decodes.
    let wire = rmp_serde::to_vec(&bad).expect("encodes");
    let received: Entry = rmp_serde::from_slice(&wire).expect("a bad key decodes");
    let applied = a
        .apply(vec![first, received, later], &m.devices)
        .expect("apply");
    assert_eq!(applied.refused.len(), 1);
    assert!(matches!(applied.refused[0], MeshError::BadKey(_)));
    assert_eq!(a.get(&project("p1")), val("one").as_deref());
    assert_eq!(a.get(&project("p3")), val("three").as_deref());
    assert_eq!(a.heads().get(&m.keys[0].public()), Some(&3));
}

#[test]
fn an_entry_forged_by_a_relaying_node_is_refused() {
    let m = mesh(2, 1);
    let (_da, mut a) = open(&m, 0);
    let (_db, mut b) = open(&m, 1);
    // The node rewrites a real entry of desktop 0 and relays it to b.
    let mut forged = entry(&m, 0, Key::Credential("c".into()), "real", 10, 1);
    forged.value = val("forged");
    let applied = b.apply(vec![forged], &m.devices).expect("apply");
    assert!(matches!(applied.refused[..], [MeshError::BadSignature]));
    assert_eq!(b.get(&Key::Credential("c".into())), None);
    assert!(b.heads().is_empty());
    // The real entry with that seq still lands.
    let real = a
        .set(Key::Credential("c".into()), val("real"))
        .expect("set");
    let applied = b.apply(vec![real], &m.devices).expect("apply");
    assert_eq!(applied.changed, vec![Key::Credential("c".into())]);
    assert_eq!(b.get(&Key::Credential("c".into())), val("real").as_deref());
}

#[test]
fn state_reads_back_after_reopening() {
    let m = mesh(2, 0);
    let dir = TempDir::new().expect("tempdir");
    let me = m.keys[0].public();
    {
        let mut s = reopen(&m, 0, &dir);
        s.set(project("a"), val("1")).expect("set");
        s.set(project("b"), val("2")).expect("set");
        s.set(project("a"), None).expect("set");
        let theirs = entry(&m, 1, Key::Pin("x".into()), "y", 9, 1);
        s.apply(vec![theirs], &m.devices).expect("apply");
    }
    let mut s = reopen(&m, 0, &dir);
    assert_eq!(s.get(&project("a")), None);
    assert_eq!(s.get(&project("b")), val("2").as_deref());
    assert_eq!(s.get(&Key::Pin("x".into())), val("y").as_deref());
    let head = s.heads()[&me];
    let next = s.set(project("c"), val("3")).expect("set");
    assert!(next.seq > head);
}

#[test]
fn a_removed_desktop_keeps_its_old_writes_and_loses_new_ones() {
    let mut m = mesh(2, 0);
    let gone = m.keys[1].public();
    let before = entry(&m, 1, project("old"), "kept", 5, 1);
    let removal = m.devices.remove(&m.keys[0], gone).expect("remove");
    assert_eq!(
        m.devices.write_limit(&gone),
        WriteLimit::Until(removal_ms(&m, gone))
    );
    let after = entry(&m, 1, project("new"), "late", now_ms() + 5_000, 2);
    let (_d, mut fresh) = open(&m, 0);
    let applied = fresh.apply(vec![before, after], &m.devices).expect("apply");
    assert_eq!(applied.changed, vec![project("old")]);
    assert!(matches!(applied.refused[..], [MeshError::Removed(_)]));
    assert_eq!(fresh.get(&project("new")), None);
    drop(removal);
}

fn removal_ms(m: &Mesh, id: EndpointId) -> u64 {
    match m.devices.write_limit(&id) {
        WriteLimit::Until(t) => t,
        other => panic!("not removed: {other:?}"),
    }
}

#[cfg(unix)]
#[test]
fn the_file_is_only_readable_by_its_owner() {
    use std::os::unix::fs::PermissionsExt;
    let m = mesh(1, 0);
    let (dir, mut s) = open(&m, 0);
    s.set(Key::Flsh, val("x")).expect("set");
    let file = log_path(&dir);
    let mode = |p: &Path| std::fs::metadata(p).expect("meta").permissions().mode() & 0o777;
    assert_eq!(mode(&file), 0o600);
    assert_eq!(mode(&dir.path().join("mesh2")) & 0o077, 0);
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    drop(s);
    reopen(&m, 0, &dir);
    assert_eq!(mode(&file), 0o600);
}

#[test]
fn a_damaged_tail_is_cut_and_the_earlier_entries_survive() {
    use std::io::Write;
    let m = mesh(1, 0);
    for tail in [
        vec![0u8; 300],
        b"garbage that is no record".to_vec(),
        vec![9, 0],
    ] {
        let dir = TempDir::new().expect("tempdir");
        {
            let mut s = reopen(&m, 0, &dir);
            s.set(project("a"), val("1")).expect("set");
            s.set(project("b"), val("2")).expect("set");
        }
        OpenOptions::new()
            .append(true)
            .open(log_path(&dir))
            .expect("open")
            .write_all(&tail)
            .expect("write");
        let mut s = reopen(&m, 0, &dir);
        assert_eq!(s.get(&project("a")), val("1").as_deref());
        assert_eq!(s.get(&project("b")), val("2").as_deref());
        // New writes land after the cut and survive another open.
        s.set(project("c"), val("3")).expect("set");
        drop(s);
        let s = reopen(&m, 0, &dir);
        assert_eq!(s.get(&project("c")), val("3").as_deref());
        assert_eq!(s.get(&project("a")), val("1").as_deref());
    }
}
