use crate::agents::Parts;
use crate::agents::{AgentKind, Agents, session::Begin};
use std::collections::BTreeMap;

/// An adapter that never answers: its sessions stay starting.
fn silent() -> AgentKind {
    AgentKind {
        name: "claude".into(),
        program: "sh".into(),
        args: vec!["-c".into(), "cat > /dev/null".into()],
        env: BTreeMap::new(),
        compact: None,
        compact_models: Vec::new(),
        default_model: None,
        bridge: None,
    }
}

#[tokio::test]
async fn recovery_blocks_new_sessions_and_open_sessions_block_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let kind = silent();
    let agents = Agents::new(Parts {
        kinds: vec![kind.clone()],
        ..Parts::default()
    });
    let holds = agents.occupancy.holds();
    let hold = holds.hold(root).await.unwrap();
    let blocked = agents
        .starter
        .start(&kind, root.to_str(), Begin::default())
        .await;
    assert!(
        blocked
            .err()
            .unwrap()
            .to_string()
            .contains("preserving local edits")
    );

    #[cfg(unix)]
    let alias = dir.path().join("alias");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root, &alias).unwrap();
        let blocked = agents
            .starter
            .start(&kind, alias.to_str(), Begin::default())
            .await;
        assert!(
            blocked
                .err()
                .unwrap()
                .to_string()
                .contains("preserving local edits")
        );
    }
    #[cfg(not(unix))]
    let alias = root.to_owned();

    drop(hold);
    let session = agents
        .starter
        .start(&kind, alias.to_str(), Begin::default())
        .await
        .unwrap();
    let blocked = agents.occupancy.reserve(root).await;
    assert!(
        blocked
            .err()
            .unwrap()
            .to_string()
            .contains("close running sessions")
    );

    session.close().await;
    // No yield between the end and the check: the folder is free at once.
    assert!(!holds.running_under(root));
    agents.occupancy.reserve(root).await.unwrap();
}
