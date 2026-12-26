use super::*;

fn asking(question: Option<u32>) -> beep_proto::Notice {
    let key = AgentNoticeKey {
        machine_id: "m1".into(),
        agent: "claude".into(),
        session: "s1".into(),
        question,
        machine_name: "build-box".into(),
    };

    beep_proto::Notice {
        title: "Claude Code on build-box asks".into(),
        body: "Run the **tests**?".into(),
        session_id: key.to_string(),
        cwd: "/srv/widget".into(),
    }
}

#[test]
fn only_a_question_that_allow_and_deny_answer_has_buttons() {
    let shown = Notice::agent(&asking(Some(3)), true, false);
    assert_eq!(shown.body, "Run the tests?");
    assert!(matches!(shown.target, Some(CenterTarget::Agent(_))));
    assert!(matches!(shown.buttons, Some(Buttons::Answer(_))));

    assert!(
        Notice::agent(&asking(Some(3)), false, false)
            .buttons
            .is_none()
    );
    assert!(Notice::agent(&asking(None), true, false).buttons.is_none());
}
