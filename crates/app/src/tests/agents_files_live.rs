use super::*;
use crate::fleet::view_signal::{changed_paths, ignored_paths};

fn key(root: &str) -> (EndpointId, Topic) {
    let machine = iroh::SecretKey::from_bytes(&[7; 32]).public();
    (machine, Topic::keyed("files", root))
}

fn update(revision: u64) -> Update {
    Update {
        machine_id: "machine".to_owned(),
        revision,
        topic: Topic::keyed("files", "/srv/project"),
        query: None,
        initial: false,
        data: Some(json!({ "changed": revision })),
        seq: 0,
    }
}

#[test]
fn an_update_that_comes_while_reading_is_read_once_more_and_only_the_last() {
    let mut held = Held::default();
    let at = key("/srv/project");

    assert!(held.begin(at.clone(), update(1)));
    assert!(!held.begin(at.clone(), update(2)));
    assert!(!held.begin(at.clone(), update(3)));

    // The last update is kept whole: it goes out as it came when the read finds nothing.
    let next = held.next(&at).expect("the last update waits");
    assert_eq!(next.revision, 3);
    assert_eq!(next.data, Some(json!({ "changed": 3 })));
    assert!(held.next(&at).is_none());
    // The reading is over: the next update starts one.
    assert!(held.begin(at, update(4)));
}

#[test]
fn the_reads_of_a_closed_window_go_and_a_read_two_windows_asked_stays_until_both_go() {
    let (machine, _) = key("/srv/one");
    let at = (machine, "/srv/one".to_owned());
    let mut held = Held::default();
    let read = |path: &str| TreeRead {
        path: path.into(),
        ignored: false,
        deep: false,
    };
    let folder = held.folders.entry(at.clone()).or_default();
    keep(&mut folder.trees, ("one".into(), read("src")), KEPT);
    keep(&mut folder.trees, ("two".into(), read("src")), KEPT);
    keep(&mut folder.trees, ("two".into(), read("docs")), KEPT);
    keep(
        held.places.entry(machine).or_default(),
        ("two".into(), Vec::new()),
        PLACES_KEPT,
    );

    // Window two closes: the read it shared with window one stays, its own goes.
    held.forget_windows(&HashSet::from(["one".to_owned()]));
    assert_eq!(distinct(&held.folders[&at].trees), [read("src")]);
    assert!(held.places.is_empty());

    held.forget_windows(&HashSet::new());
    assert!(held.folders.is_empty());
}

#[test]
fn the_update_that_waits_names_the_paths_of_those_it_replaced() {
    let listing = |revision, paths: &[&str]| Update {
        data: Some(json!({ "Sessions": { "Tree": { "tree": {}, "changed": paths } } })),
        ..update(revision)
    };
    let mut held = Held::default();
    let at = key("/srv/project");

    assert!(held.begin(at.clone(), listing(1, &["a.txt"])));
    assert!(!held.begin(at.clone(), listing(2, &["b.txt"])));
    assert!(!held.begin(at.clone(), listing(3, &["a.txt", "c.txt"])));
    assert_eq!(
        changed_paths(&held.next(&at).expect("the last update waits")),
        ["a.txt", "b.txt", "c.txt"]
    );

    // An update that does not say what changed leaves the whole unsaid.
    assert!(held.next(&at).is_none());
    assert!(held.begin(at.clone(), listing(4, &["a.txt"])));
    assert!(!held.begin(at.clone(), listing(5, &[])));
    assert!(!held.begin(at.clone(), listing(6, &["b.txt"])));
    assert!(changed_paths(&held.next(&at).expect("the last update waits")).is_empty());
}

#[test]
fn the_update_that_waits_keeps_the_ignored_paths_of_those_it_replaced() {
    let listing = |revision, path: &str| Update {
        data: Some(
            json!({ "Sessions": { "Tree": { "tree": {}, "changed": [path], "ignored": [path] } } }),
        ),
        ..update(revision)
    };
    let mut held = Held::default();
    let at = key("/srv/project");

    assert!(held.begin(at.clone(), listing(1, "a.log")));
    assert!(!held.begin(at.clone(), listing(2, "b.log")));
    assert!(!held.begin(at.clone(), listing(3, "c.log")));
    assert_eq!(
        ignored_paths(&held.next(&at).expect("the last update waits")),
        ["b.log", "c.log"]
    );

    // A path a later update changed and Git did not ignore is read again.
    let seen = Update {
        data: Some(
            json!({ "Sessions": { "Tree": { "tree": {}, "changed": ["d.log"], "ignored": [] } } }),
        ),
        ..update(6)
    };
    assert!(held.next(&at).is_none());
    assert!(held.begin(at.clone(), listing(4, "a.log")));
    assert!(!held.begin(at.clone(), listing(5, "d.log")));
    assert!(!held.begin(at.clone(), seen));
    assert!(ignored_paths(&held.next(&at).expect("the last update waits")).is_empty());

    // With the changed paths unsaid, none is named ignored.
    let unsaid = Update {
        data: Some(json!({ "Sessions": { "Tree": { "tree": {}, "changed": [], "ignored": [] } } })),
        ..update(9)
    };
    assert!(held.next(&at).is_none());
    assert!(held.begin(at.clone(), listing(7, "a.log")));
    assert!(!held.begin(at.clone(), listing(8, "b.log")));
    assert!(!held.begin(at.clone(), unsaid));
    assert!(ignored_paths(&held.next(&at).expect("the last update waits")).is_empty());
}

#[test]
fn a_change_reads_again_only_the_places_of_sessions_working_in_its_folder() {
    let (machine, _) = key("/srv/one");
    let ask = |session: &str| -> PlaceAsk {
        serde_json::from_value(json!({ "agent": "codex", "session": session, "external": true }))
            .expect("a place ask")
    };
    let here = vec![ask("here")];
    let elsewhere = vec![ask("elsewhere")];
    let unknown = vec![ask("unknown")];
    let mut held = Held::default();
    held.places.insert(
        machine,
        vec![
            ("main".into(), here.clone()),
            ("main".into(), elsewhere.clone()),
            ("main".into(), unknown),
        ],
    );
    held.placed
        .insert((machine, "here".into()), "/srv/one/.worktrees/fix".into());
    held.placed
        .insert((machine, "elsewhere".into()), "/srv/two".into());

    assert_eq!(
        held.places_in(machine, "/srv/one"),
        std::slice::from_ref(&here)
    );
    assert_eq!(
        held.places_in(machine, "/srv/one/.worktrees/fix/src"),
        [here]
    );
    assert_eq!(held.places_in(machine, "/srv/two"), [elsewhere]);
    assert!(held.places_in(machine, "/srv/three").is_empty());

    // A session no set holds any longer forgets its checkout.
    held.places
        .get_mut(&machine)
        .expect("the machine's sets")
        .remove(0);
    held.forget_placed();
    assert!(!held.placed.contains_key(&(machine, "here".into())));
}

#[test]
fn working_tree_edits_skip_worktrees_and_places_until_git_metadata_changes() {
    let (machine, topic) = key("/srv/one");
    let live = FilesLive::default();
    let ask: PlaceAsk =
        serde_json::from_value(json!({ "agent": "codex", "session": "here", "external": true }))
            .expect("a place ask");
    let asks = vec![ask];

    live.follow_tree("main", machine, "/srv/one", "", false, false);
    live.follow_worktrees("main", machine, "/srv/one", None);
    live.follow_places("main", machine, &asks);
    live.placed(
        machine,
        &asks,
        &Places::Found {
            places: vec![Some(beep_proto::node::agent::WorkPlace {
                linked: false,
                folder: "/srv/one".into(),
                main: "/srv/one".into(),
                branch: Some("main".into()),
                origin: String::new(),
            })],
        },
    );

    let (_, work_only, places) = live.followed(machine, &topic, &["src/main.rs".to_owned()]);
    assert_eq!(work_only.trees.len(), 1);
    assert!(work_only.worktrees.is_empty());
    assert!(places.is_empty());

    for git_change in [
        Vec::new(),
        vec![".git".to_owned()],
        vec![".git/HEAD".to_owned()],
        vec!["sub/.git/index".to_owned()],
    ] {
        let (_, both, places) = live.followed(machine, &topic, &git_change);
        assert_eq!(both.trees.len(), 1);
        assert_eq!(both.worktrees.len(), 1);
        assert_eq!(places.len(), 1);
    }
}
