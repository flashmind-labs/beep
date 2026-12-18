use super::*;
use beep_proto::{FoundAgent, FoundPlace};
use std::time::{Duration, UNIX_EPOCH};
use uuid::Uuid;

#[test]
fn matches_the_most_specific_group_across_machines() {
    let groups = [
        ProjectGroup {
            id: Uuid::from_u128(1),
            name: "Work".into(),
            paths: vec!["work".into()],
        },
        ProjectGroup {
            id: Uuid::from_u128(2),
            name: "Mobile".into(),
            paths: vec!["work/mobile".into()],
        },
        ProjectGroup {
            id: Uuid::from_u128(3),
            name: "Tools".into(),
            paths: vec!["/srv/tools".into()],
        },
    ];
    let folders = [
        "/home/user/work/widget".into(),
        "/Users/user/Projects/work/mobile/ios".into(),
    ];
    assert_eq!(matching_group("example/widget", &folders, &groups), Some(1));
    assert_eq!(
        matching_group("example/build", &["/srv/tools/build".into()], &groups),
        Some(2)
    );
    assert_eq!(
        matching_group("example/other", &["/srv/toolset".into()], &groups),
        None
    );

    let summary = group_summary(&groups[1]);
    assert_eq!(summary.id, groups[1].id.to_string());
    assert_eq!(summary.name, "Mobile");
    assert_eq!(summary.folder_hint.as_deref(), Some("work/mobile"));
}

#[test]
fn maps_discovered_checkouts_agent_counts_and_activity() {
    let summary = found_summary(FoundProject {
        project: "example/widget".into(),
        remote: "https://example.com/example/widget.git".into(),
        places: vec![FoundPlace {
            machine_id: "build".into(),
            machine_name: "build-box".into(),
            folder: "/srv/widget".into(),
        }],
        agents: vec![FoundAgent {
            agent: "codex".into(),
            sessions: 3,
        }],
        last_activity: UNIX_EPOCH + Duration::from_secs(123),
    });
    assert_eq!(summary.name, "example/widget");
    assert_eq!(
        summary.places,
        [FoundFolderPlace {
            machine_id: "build".into(),
            machine_name: "build-box".into(),
            folder: "/srv/widget".into(),
        }]
    );
    assert_eq!(
        summary.agents,
        [FoundFolderAgent {
            agent: "codex".into(),
            sessions: 3
        }]
    );
    assert_eq!(summary.last_activity_ms, 123_000);
}
