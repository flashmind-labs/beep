use super::*;

#[test]
fn a_failure_says_which_when_the_node_said_why() {
    let missing = format!("{FOLDER_MISSING}: /srv/project");
    assert_eq!(shown(SyncStatus::Failed {}, Some(&missing)), "missing");
    let unmounted = format!("{PARENT_MISSING}: /mnt/disk/project");
    assert_eq!(
        shown(SyncStatus::Failed {}, Some(&unmounted)),
        "parent_missing"
    );
    let held = "Already synced by Syncthing (share)";
    assert_eq!(shown(SyncStatus::Failed {}, Some(held)), "syncthing");
    assert_eq!(shown(SyncStatus::Failed {}, Some("no room")), "failed");
    assert_eq!(shown(SyncStatus::InSync {}, None), "in_sync");
}
