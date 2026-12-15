use super::*;
use crate::agents::{AgentKind, Agents, Begin, Parts};
use crate::tools::catalog;
use beep_proto::node::tools::{Reply, Request, Tool};
use beep_proto::{ModelId, SessionId, watched};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc, time::Duration};

const ADAPTER: &str = r#"
id() { printf '%s\n' "$line" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p'; }
reply() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$(id)" "$1"; }
while read -r line; do
  case "$line" in
    *'"initialize"'*) reply '{"protocolVersion":1,"agentCapabilities":{}}' ;;
    *'"session/new"'*) reply '{"sessionId":"s-'$$'"}' ;;
    *'"session/prompt"'*) reply '{"stopReason":"end_turn"}' ;;
    *'"id"'*) reply '{}' ;;
  esac
done
"#;

fn kind(name: &str) -> AgentKind {
    AgentKind {
        name: name.to_owned(),
        program: "/bin/sh".into(),
        args: vec!["-c".into(), ADAPTER.into(), "fake-adapter".into()],
        env: BTreeMap::new(),
        compact: None,
        compact_models: Vec::new(),
        default_model: None,
        bridge: None,
    }
}

async fn invoke(node: &Node, session: &SessionId, args: Value) -> (bool, String) {
    catalog::validate("routine", &args).expect("schema accepts arguments");
    let request = Request {
        tool: Tool::Routine,
        session: session.clone(),
        args: args.to_string(),
        approved: Default::default(),
    };
    let Reply::Done { text, failed } = call(node, &request).await else {
        panic!("expected a synchronous reply");
    };
    (failed, text)
}

#[cfg(unix)]
#[tokio::test]
async fn routine_tool_validates_and_persists_harness_and_model() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let mut node = Node::test(dir.path()).await;
    node.agents = Arc::new(Agents::new(Parts {
        kinds: vec![kind("top"), kind("kid")],
        mesh: node.mesh.clone(),
        ..Parts::default()
    }));
    let cwd = dir.path().to_string_lossy().into_owned();
    let parent = node
        .agents
        .starter
        .start(
            &node.agents.catalog.kinds()[0],
            Some(&cwd),
            Begin {
                prompt: Some("hello".to_owned()),
                ..Begin::default()
            },
        )
        .await
        .expect("parent starts");
    let mut live = parent.live.clone();
    tokio::time::timeout(
        Duration::from_secs(20),
        watched::wait_for(&mut live, |live| {
            live.agent_session.is_some() && live.info.turns == 1
        }),
    )
    .await
    .expect("parent settles")
    .expect("parent kept");

    // Passing model or harness with subagent: false is rejected.
    let (failed, msg) = invoke(
        &node,
        &parent.id,
        json!({
            "action": "create",
            "prompt": "check CI",
            "every": "1h",
            "subagent": false,
            "model": "fast",
        }),
    )
    .await;
    assert!(failed, "{msg}");
    assert!(msg.contains("subagent"), "{msg}");

    let (failed, msg) = invoke(
        &node,
        &parent.id,
        json!({
            "action": "create",
            "prompt": "check CI",
            "every": "1h",
            "subagent": false,
            "harness": "kid",
        }),
    )
    .await;
    assert!(failed, "{msg}");

    // Unknown harness is rejected.
    let (failed, msg) = invoke(
        &node,
        &parent.id,
        json!({
            "action": "create",
            "prompt": "check CI",
            "every": "1h",
            "harness": "missing",
        }),
    )
    .await;
    assert!(failed, "{msg}");

    // Invalid model name is rejected.
    let (failed, msg) = invoke(
        &node,
        &parent.id,
        json!({
            "action": "create",
            "prompt": "check CI",
            "every": "1h",
            "model": "bad\nmodel",
        }),
    )
    .await;
    assert!(failed, "{msg}");
    assert!(msg.contains("not a model name"), "{msg}");

    // Same harness as caller normalizes harness to omitted, while keeping model.
    let (failed, body) = invoke(
        &node,
        &parent.id,
        json!({
            "action": "create",
            "prompt": "check logs",
            "every": "1h",
            "harness": "top",
            "model": "fast",
        }),
    )
    .await;
    assert!(!failed, "{body}");
    let listed: Value = serde_json::from_str(&body).expect("JSON");
    assert_eq!(listed["routines"].as_array().unwrap().len(), 1);
    assert_eq!(listed["routines"][0]["model"], "fast");
    assert!(listed["routines"][0].get("harness").is_none());

    // Different harness and model are both stored and returned.
    let (failed, body) = invoke(
        &node,
        &parent.id,
        json!({
            "action": "create",
            "prompt": "daily summary",
            "every": "2h",
            "harness": "kid",
            "model": "deep",
        }),
    )
    .await;
    assert!(!failed, "{body}");
    let listed: Value = serde_json::from_str(&body).expect("JSON");
    assert_eq!(listed["routines"].as_array().unwrap().len(), 2);
    assert_eq!(listed["routines"][1]["harness"], "kid");
    assert_eq!(listed["routines"][1]["model"], "deep");

    let stored = node.agents.routines.of(&parent.link_name());
    assert_eq!(stored[0].harness, None);
    assert_eq!(stored[0].model, Some(ModelId::new("fast")));
    assert_eq!(stored[1].harness.as_deref(), Some("kid"));
    assert_eq!(stored[1].model, Some(ModelId::new("deep")));

    node.agents.shutdown().await;
}
