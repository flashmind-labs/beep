use super::*;

#[test]
fn agent_targets_read_as_the_pane_takes_them() {
    let agent = CenterTarget::Agent(AgentTarget::asking(
        "m1",
        "Studio",
        "claude",
        &SessionId::from("s1"),
        None,
    ));
    let json = serde_json::to_value(&agent).expect("serializes");
    assert_eq!(json["agent"]["kind"], "agent");
    assert_eq!(json["agent"]["id"], "s1");
    assert_eq!(json["agent"]["status"], "asking");
    let back: CenterTarget = serde_json::from_value(json).expect("reads back");
    assert_eq!(back, agent);
}
