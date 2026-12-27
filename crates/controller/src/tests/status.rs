use super::{RowStatus, RowStatusFacts};

#[test]
fn status_precedence_picks_single_highest_state() {
    assert_eq!(
        RowStatus::from_facts(RowStatusFacts::default()),
        RowStatus::Idle
    );
    assert_eq!(
        RowStatus::from_facts(RowStatusFacts {
            unread: true,
            ..Default::default()
        }),
        RowStatus::Unread
    );
    assert_eq!(
        RowStatus::from_facts(RowStatusFacts {
            failed: true,
            unread: true,
            ..Default::default()
        }),
        RowStatus::Failed
    );
    assert_eq!(
        RowStatus::from_facts(RowStatusFacts {
            working: true,
            failed: true,
            unread: true,
            ..Default::default()
        }),
        RowStatus::Working
    );
    assert_eq!(
        RowStatus::from_facts(RowStatusFacts {
            needs_you: true,
            working: true,
            failed: true,
            unread: true,
        }),
        RowStatus::NeedsYou
    );
}
