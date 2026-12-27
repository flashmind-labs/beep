use super::ask;
use agent_client_protocol::v1::schema::{CreateElicitationResponse, ElicitationAction, SessionId};
use serde_json::{Value, json};

fn questions() -> Value {
    json!({"questions": [
        {"question": "Which drinks?", "multiSelect": true, "options": [{"label": "Tea"}, {"label": "Coffee"}]},
        {"question": "Which cup?", "multiSelect": false, "options": [{"label": "Mug"}, {"label": "Glass"}]},
    ]})
}

#[test]
fn a_declined_form_answers_nothing_and_a_cancelled_one_refuses() {
    let input = questions();
    let (_, asked) = ask::form(&SessionId::new("s"), "t1", &input).unwrap();

    let declined = Ok(CreateElicitationResponse::new(ElicitationAction::Decline));
    let decision = ask::answered(declined, input.clone(), &asked);
    assert_eq!(decision["updatedInput"]["answers"], json!({}));

    let cancelled = Ok(CreateElicitationResponse::new(ElicitationAction::Cancel));
    assert_eq!(ask::answered(cancelled, input, &asked)["behavior"], "deny");
}
