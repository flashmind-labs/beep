use super::*;

#[test]
fn converts_agent_and_wire_questions_with_trimmed_detail_and_options() {
    let agent_q = AgentQuestion {
        id: 7,
        text: "Run cargo test".to_owned(),
        detail: Some("  cargo test -p beep-controller  ".to_owned()),
        options: vec![
            AgentOption {
                id: "allow_once".to_owned(),
                name: "Allow once".to_owned(),
                allow: true,
            },
            AgentOption {
                id: "reject".to_owned(),
                name: "Decline".to_owned(),
                allow: false,
            },
        ],
    };

    let mapped = PendingQuestion::from(&agent_q);
    assert_eq!(mapped.id, "7");
    assert_eq!(mapped.text, "Run cargo test");
    assert_eq!(
        mapped.detail.as_deref(),
        Some("cargo test -p beep-controller")
    );
    assert!(mapped.allow_free_text);
    assert_eq!(mapped.options.len(), 2);
    assert_eq!(mapped.options[0].id, "allow_once");
    assert_eq!(mapped.options[0].label, "Allow once");

    let wire_q = WireQuestion {
        id: 12,
        text: "Write src/lib.rs".to_owned(),
        detail: Some("   ".to_owned()),
        options: vec![AnswerOption {
            id: "always".to_owned(),
            name: "Always allow".to_owned(),
            kind: OptionKind::AllowAlways,
        }],
    };

    let wire_mapped = PendingQuestion::from(&wire_q);
    assert_eq!(wire_mapped.id, "12");
    assert_eq!(wire_mapped.detail, None);
    assert_eq!(wire_mapped.options.len(), 1);
    assert_eq!(
        wire_mapped.options[0].description.as_deref(),
        Some("Always allow in this session")
    );
}
