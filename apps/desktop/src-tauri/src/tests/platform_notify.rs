use super::*;
use beep_proto::Notice;

fn agent_notice(question: Option<u32>) -> (Notice, AgentNoticeKey) {
    let key = AgentNoticeKey {
        machine_id: "m1".into(),
        agent: "claude".into(),
        session: "s1".into(),
        question,
        machine_name: "build-box".into(),
    };
    let notice = Notice {
        title: "Claude Code on build-box asks".into(),
        body: "Run the tests?".into(),
        session_id: key.to_string(),
        cwd: "/srv/widget".into(),
    };
    (notice, key)
}

fn route(notice: &Notice) -> Route {
    let shown = beep_app::Notice::agent(notice, true, false);
    Route {
        target: shown.target,
        buttons: shown.buttons,
    }
}

#[test]
fn plain_and_finished_notifications_cannot_answer_a_question() {
    let (notice, _) = agent_notice(None);
    for interaction in [Interaction::Action, Interaction::Other] {
        assert_eq!(response(route(&notice), interaction), Response::Nothing);
        assert_eq!(
            response(
                Route {
                    target: None,
                    buttons: Some(Buttons::Answer("invalid".into()))
                },
                interaction
            ),
            Response::Nothing
        );
        let (_, finished) = agent_notice(None);
        assert_eq!(
            response(
                Route {
                    target: None,
                    buttons: Some(Buttons::Answer(finished.to_string()))
                },
                interaction
            ),
            Response::Nothing
        );
    }
    assert_eq!(
        response(
            Route {
                target: None,
                buttons: None
            },
            Interaction::Open
        ),
        Response::Nothing
    );
}
