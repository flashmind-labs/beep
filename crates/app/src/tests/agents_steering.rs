use super::*;
use crate::fleet::asked::{BEFORE_SET_DEVICE, BEFORE_STOP_ALL, newer_than};

#[test]
fn a_steer_that_may_have_gone_is_told_from_one_that_did_not() {
    let kind = |e: DesktopError| SteerError::from(e);
    assert!(matches!(
        kind(DesktopError::Offline("box".into())),
        SteerError::Lost { .. }
    ));
    assert!(matches!(
        kind(DesktopError::Lost("box".into())),
        SteerError::Lost { .. }
    ));
    assert!(matches!(
        kind(DesktopError::Unsure("box".into())),
        SteerError::Unsure { .. }
    ));
    assert!(matches!(
        kind(DesktopError::BadRequest("no".into())),
        SteerError::Failed { .. }
    ));
}

#[test]
fn new_requests_go_only_to_nodes_that_read_them() {
    let stops_all = |version| newer_than(version, &BEFORE_STOP_ALL);
    assert!(!stops_all(None));
    assert!(!stops_all(Some("")));
    assert!(!stops_all(Some("0.4.7")));
    assert!(!stops_all(Some("0.5.0")));
    assert!(stops_all(Some("0.5.1")));
    assert!(stops_all(Some("0.6.0")));
    assert!(!newer_than(Some("0.6.28"), &BEFORE_SET_DEVICE));
    assert!(newer_than(Some("0.6.29"), &BEFORE_SET_DEVICE));
}
