use super::*;
use crate::link::peers::Peers;
use iroh::SecretKey;

/// A node in no mesh whose log holds `log`, and the `Node` it hands to
/// `tools::start` after `Peers::new` took its own copy, as `serve` does.
async fn node(log: &str) -> (Peers, Node, tempfile::TempDir) {
    use crate::machine::service::logs::Logs;
    use iroh::{Endpoint, endpoint::presets};
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("beep.log");
    std::fs::write(&path, log).expect("the temp folder is writable");
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .bind()
        .await
        .expect("the endpoint binds");
    let bound = crate::link::Offers {
        log: Logs::from(path),
        ..Default::default()
    }
    .bound(&endpoint, dir.path(), "build-box");
    let peers = Peers::new(bound.clone()).await;
    (peers, Node::of(&bound), dir)
}

fn request(tool: Tool, args: &str) -> Request {
    Request {
        session: "a3f9c1".into(),
        tool,
        args: args.into(),
        approved: Default::default(),
    }
}

fn text(reply: Reply) -> (String, bool) {
    match reply {
        Reply::Done { text, failed } => (text, failed),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn the_tools_read_this_node_with_secrets_removed() {
    let (_peers, node, _dir) = node("started\nGET /x?token=abc123secret\nlast\n").await;
    let (log, failed) = text(call(&node, &request(Tool::BeepLogs, r#"{"lines":2}"#)).await);
    assert!(!failed, "{log}");
    assert!(log.starts_with("build-box's Beep log, 2 lines of"), "{log}");
    assert!(
        log.contains("[redacted]") && !log.contains("abc123secret"),
        "{log}"
    );
    assert!(!log.contains("started"), "{log}");
    let (status, failed) = text(call(&node, &request(Tool::BeepStatus, "{}")).await);
    assert!(!failed, "{status}");
    assert!(status.starts_with("## build-box (node, "), "{status}");
    assert!(status.contains("): answered\n"), "{status}");
    let (other, failed) =
        text(call(&node, &request(Tool::BeepLogs, r#"{"machine":"gpu-box"}"#)).await);
    assert!(failed);
    assert_eq!(other, "There is no machine gpu-box.");
}
