use super::*;
use beep_proto::AgentQuestion;

#[test]
fn a_waiting_row_names_its_question_and_opens_its_session() {
    let need = NeedsYou::Agent {
        machine_id: "m1".into(),
        machine_name: "build-box".into(),
        agent: "claude".into(),
        session: "s1".into(),
        title: Some("Fix tests".into()),
        question: AgentQuestion {
            id: 1,
            text: "Run\ncargo test".into(),
            detail: None,
            options: Vec::new(),
        },
    };

    let rows = entries(vec![need]);

    assert_eq!(rows[0].id, "wait:agent:m1:s1:1");
    assert_eq!(rows[0].label, "Run cargo test");
    assert!(matches!(rows[0].target, CenterTarget::Agent(_)));
}
