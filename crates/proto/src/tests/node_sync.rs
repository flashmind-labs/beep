use super::*;

type Change = fn(&mut ProjectStatus);

/// The source after a rescan, and a machine that has all of it.
fn pair() -> (ProjectStatus, ProjectStatus) {
    let mine = ListPosition {
        replica: 7,
        seq: 40,
    };
    let source = ProjectStatus {
        name: "widget".into(),
        state: State::Idle,
        versions: Some(Box::new(Versions {
            own: mine,
            applied: Vec::new(),
        })),
        ..ProjectStatus::default()
    };
    let other = ProjectStatus {
        versions: Some(Box::new(Versions {
            own: ListPosition { replica: 9, seq: 3 },
            applied: vec![mine],
        })),
        ..source.clone()
    };

    (source, other)
}

#[test]
fn only_a_settled_machine_past_the_sources_last_change_has_all_of_it() {
    let (source, other) = pair();
    assert!(other.has_all_of(&source));

    let doubts: [(&str, Change); 12] = [
        ("another project", |s| s.name = "gadget".into()),
        ("git on one side only", |s| s.git_only = true),
        ("scanning", |s| s.state = State::Scanning),
        ("syncing", |s| s.state = State::Syncing),
        ("failed", |s| s.state = State::Failed),
        ("a state this build does not know", |s| {
            s.state = State::Other
        }),
        ("paused", |s| s.paused = true),
        ("pending", |s| s.pending = 1),
        ("waiting", |s| s.waiting = vec!["a".into()]),
        ("an error", |s| s.error = Some("no room".into())),
        ("behind", |s| {
            s.versions.as_mut().unwrap().applied[0].seq = 39
        }),
        ("a released node", |s| s.versions = None),
    ];

    for (doubt, change) in doubts {
        let mut other = other.clone();
        change(&mut other);
        assert!(!other.has_all_of(&source), "{doubt}");
    }
}

#[test]
fn a_list_started_again_is_another_list() {
    let (mut source, other) = pair();
    source.versions.as_mut().unwrap().own.replica = 8;

    assert!(!other.has_all_of(&source));
}

#[test]
fn a_source_that_cannot_say_is_covered_by_no_one() {
    let (source, other) = pair();
    let doubts: [(&str, Change); 4] = [
        ("a released node", |s| s.versions = None),
        ("syncing", |s| s.state = State::Syncing),
        ("paused", |s| s.paused = true),
        ("an error", |s| s.error = Some("no room".into())),
    ];

    for (doubt, change) in doubts {
        let mut source = source.clone();
        change(&mut source);
        assert!(!other.has_all_of(&source), "{doubt}");
    }
}

#[test]
fn a_status_reads_with_and_without_its_versions() {
    let (source, _) = pair();
    let mut released = source.clone();
    released.versions = None;
    let bytes = rmp_serde::to_vec(&source).unwrap();
    let read: ProjectStatus = crate::lenient::from_slice(&bytes).unwrap();
    assert_eq!(read, source);

    // What a released node sends ends one field sooner.
    let mut short = rmp_serde::to_vec(&released).unwrap();
    assert_eq!(short.pop(), Some(0xc0));
    assert_eq!(short[0], 0x9f, "an array of 15 fields");
    short[0] -= 1;
    let read: ProjectStatus = crate::lenient::from_slice(&short).unwrap();
    assert_eq!(read, released);
}
