use super::*;
use crate::fleet::asked::{BEFORE_SET_DEVICE, BEFORE_STOP_ALL, newer_than};

fn pasted(data: &[u8]) -> PastedImage {
    PastedImage {
        name: "shot.png".into(),
        mime: "image/png".into(),
        data: STANDARD.encode(data),
    }
}

#[test]
fn images_go_as_prompt_images_within_the_limits() {
    let png = b"\x89PNG\r\n\x1a\n".to_vec();
    let steer = Steer::Prompt {
        text: "look".into(),
        images: vec![pasted(&png)],
    };
    let AgentSteer::PromptImages { images, .. } = AgentSteer::try_from(steer).unwrap() else {
        panic!("an image goes as PromptImages");
    };
    assert_eq!(images[0].data, png);
    let six = Steer::Prompt {
        text: "look".into(),
        images: (0..6).map(|_| pasted(&png)).collect(),
    };
    assert!(AgentSteer::try_from(six).is_ok());

    let mut big = png;
    big.resize(beep_proto::MAX_AGENT_IMAGE + 1, 0);
    let oversized = Steer::Prompt {
        text: "look".into(),
        images: vec![pasted(&big)],
    };
    assert!(AgentSteer::try_from(oversized).is_err());
}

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

#[test]
fn taking_steers_back_names_those_the_app_shows_waiting() {
    let steer: Steer =
        serde_json::from_str(r#"{"drop_steers":{"waiting":["make it blue"]}}"#).unwrap();
    let request = beep_mesh::machine::node_request(steer.try_into().unwrap()).unwrap();

    assert!(
        matches!(request, beep_proto::node::agent::Request::DropSteers { waiting } if waiting == ["make it blue"])
    );
}
