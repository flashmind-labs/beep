use super::*;
use agent_client_protocol::v1::schema::{IntegerPropertySchema, StringPropertySchema};

fn asked(schema: ElicitationPropertySchema) -> Field {
    field("answer", &schema, None, None, false).unwrap()
}

#[test]
fn a_typed_number_or_no_answers_a_field_instead_of_skipping_the_form() {
    let count = asked(ElicitationPropertySchema::Integer(
        IntegerPropertySchema::new(),
    ));
    let words = asked(ElicitationPropertySchema::String(
        StringPropertySchema::new(),
    ));

    assert!(!count.is_skipped_by("1"));
    assert!(count.is_skipped_by("no"), "no number, so no answer");
    for reply in ["1", "no", "n", "deny"] {
        assert!(!words.is_skipped_by(reply), "{reply}");
        assert!(words.no().is_none());
    }
    assert!(words.is_skipped_by(" Skip "));
}

#[test]
fn a_choice_is_skipped_by_the_number_of_skip_and_no_means_no() {
    let sure = asked(ElicitationPropertySchema::Boolean(Default::default()));

    assert!(sure.is_skipped_by("3"));
    assert!(!sure.is_skipped_by("n"));
    assert_eq!(sure.no().unwrap().id, "false");
}
