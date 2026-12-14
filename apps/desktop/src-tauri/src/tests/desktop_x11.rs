use super::Desktop;

#[test]
fn tracks_a_named_desktop_when_reordered_and_falls_back_after_deletion() {
    let desktop = Desktop {
        index: 2,
        name: Some("Work".into()),
    };
    assert_eq!(desktop.destination(2, &["Main".into(), "Work".into()]), 1);
    assert_eq!(
        desktop.destination(3, &["Main".into(), "Two".into(), "Three".into()]),
        0
    );
    assert_eq!(desktop.destination(2, &[]), 0);
}

#[test]
fn detects_whether_the_resolved_destination_is_the_active_desktop() {
    let names = vec!["Main".into(), "Work".into()];
    let work = Desktop {
        index: 1,
        name: Some("Work".into()),
    };
    assert!(work.is_destination_active(1, 2, &names));
    assert!(!work.is_destination_active(0, 2, &names));

    let deleted = Desktop {
        index: 3,
        name: Some("Gone".into()),
    };
    assert!(deleted.is_destination_active(0, 2, &names));
    assert!(!deleted.is_destination_active(1, 2, &names));

    let sticky = Desktop {
        index: u32::MAX,
        name: None,
    };
    assert!(sticky.is_destination_active(1, 2, &names));
}
