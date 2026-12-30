use super::*;
use agent_client_protocol::v1::schema::SessionUpdate;
use serde_json::Value;
use serde_json::json;

fn update(value: Value) -> SessionUpdate {
    serde_json::from_value(value).expect("a valid update")
}

#[tokio::test]
async fn a_running_cost_is_counted_per_turn() {
    let usage = Arc::new(UsageHub::default());
    let turns = usage.turns.follow(iroh::SecretKey::generate().public());
    let mut live = Live::new(
        SessionInfo {
            id: "a3f9c1".into(),
            agent: "opencode".into(),
            cwd: "/srv/project".into(),
            ..SessionInfo::default()
        },
        Arc::default(),
        usage.clone(),
    );
    let cost = |amount: f64| {
        update(
            json!({"sessionUpdate": "usage_update", "used": 9, "size": 10,
            "cost": {"amount": amount, "currency": "USD"}}),
        )
    };
    live.apply(&cost(0.5));
    live.apply(&cost(1.25));
    assert_eq!(live.info.cost_usd, Some(1.25));
    live.spent(TurnTokens {
        total: 900,
        models: Vec::new(),
    });
    let first = next_turn(&turns).await;
    assert_eq!(first.cost_usd, Some(1.25));
    assert_eq!((first.tokens, first.agent.as_ref()), (900, "opencode"));
    live.apply(&cost(1.5));
    live.spent(TurnTokens::default());
    assert_eq!(next_turn(&turns).await.cost_usd, Some(0.25));
    // A turn that spent nothing is not counted.
    live.spent(TurnTokens::default());
    live.spent(TurnTokens {
        total: 5,
        models: Vec::new(),
    });
    let last = next_turn(&turns).await;
    assert_eq!((last.tokens, last.cost_usd), (5, None));
    assert_eq!((live.info.tokens, live.info.cost_usd), (905, Some(1.5)));
}

/// The card of a flsh `delegate` call is taken over by the subagent's own
/// call, but the file keeps the `delegate` call, so the card keeps its hash.
#[test]
fn a_flsh_subagent_card_keeps_the_hash_of_its_delegate_call() {
    let mut live = Live::default();
    live.apply(&update(
        json!({"sessionUpdate": "tool_call", "toolCallId": "call_1",
        "title": "delegate", "name": "delegate", "status": "in_progress",
        "rawInput": {"task": "Look around"}}),
    ));
    let subagent = json!({"sessionUpdate": "tool_call", "toolCallId": "flsh-agent:a1",
        "title": "Look around", "name": "flsh_agent", "status": "in_progress",
        "rawInput": {"flshAgent": true, "name": "a1"}});

    // Announced again, it still has it.
    for _ in 0..2 {
        live.apply(&update(subagent.clone()));
        let (entries, _) = live.transcript_before(usize::MAX, None);
        let calls: Vec<u32> = entries
            .iter()
            .filter_map(|entry| Some(entry.tool.as_ref()?.call))
            .collect();
        assert_eq!(calls, [crate::logs::tool_details::call_hash("call_1")]);
    }
}

/// The next finished turn, taken as a stream does: read, then sent.
async fn next_turn(
    turns: &crate::agents::alerts::Follow<'_, beep_proto::node::usage::TurnUsage>,
) -> beep_proto::node::usage::TurnUsage {
    let turn = turns.next().await;
    turns.sent();
    turn
}

/// A resumed session replays the launch of a background subagent that ended
/// with the earlier process, which may never have marked it finished.
#[test]
fn a_replayed_background_subagent_does_not_count_as_running() {
    let mut live = Live::default();
    live.info.agent = "claude".into();
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "agent1", "title": "Task",
        "kind": "think", "status": "pending",
        "rawInput": {"subagent_type": "Explore", "prompt": "Look around", "run_in_background": true}
    })));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "agent1", "status": "completed",
        "_meta": {"claudeCode": {"toolResponse": {"status": "async_launched", "isAsync": true}}}
    })));
    assert_eq!(live.info.state.subagents, 1);

    live.finish_replay();
    assert_eq!(live.info.state.subagents, 0);
}
