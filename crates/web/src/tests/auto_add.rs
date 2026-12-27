use super::{ASKED_AT_MOST, Kept, Pacing, QUIET};
use std::time::Duration;
use tokio::time::{Instant, advance};

const MOMENT: Duration = Duration::from_secs(1);

/// How long from now the next pass is due.
fn due_in(pacing: &Pacing) -> Option<Duration> {
    pacing.due.map(|due| due - Instant::now())
}

#[tokio::test(start_paused = true)]
async fn a_change_to_the_records_starts_the_wait_again() {
    let mut pacing = Pacing::new();
    pacing.woke(Some(1));
    advance(QUIET - MOMENT).await;

    pacing.woke(Some(2));

    assert_eq!(due_in(&pacing), Some(QUIET));
}

#[tokio::test(start_paused = true)]
async fn a_change_of_who_is_online_does_not() {
    let mut pacing = Pacing::new();
    pacing.woke(Some(1));
    advance(QUIET - MOMENT).await;

    pacing.woke(Some(1));

    assert_eq!(due_in(&pacing), Some(MOMENT));
    advance(MOMENT).await;
    assert!(pacing.fire(Some(1)));
    assert_eq!(due_in(&pacing), None);
    // One after a pass asks for another, after the same wait.
    pacing.woke(Some(1));
    assert_eq!(due_in(&pacing), Some(QUIET));
}

#[tokio::test(start_paused = true)]
async fn a_change_seen_when_the_wait_ran_out_puts_the_pass_off() {
    let mut pacing = Pacing::new();
    pacing.woke(Some(1));
    advance(QUIET).await;

    assert!(!pacing.fire(Some(2)));

    assert_eq!(due_in(&pacing), Some(QUIET));
    advance(QUIET).await;
    assert!(pacing.fire(Some(2)));
}

/// Devices that come and go change what a pass sees, not what a person asked for.
#[tokio::test(start_paused = true)]
async fn a_persons_ask_waits_for_quiet_records_at_most_so_long() {
    let mut pacing = Pacing::new();
    pacing.records_woke(Some(1));
    let asked = Instant::now();
    assert_eq!(pacing.ask_due(asked) - asked, QUIET);

    // The records keep changing: it does not wait for ever.
    for at in 2..40 {
        advance(MOMENT).await;
        pacing.records_woke(Some(at));
    }

    assert_eq!(pacing.ask_due(asked) - asked, ASKED_AT_MOST);
}

#[test]
fn what_was_had_is_of_one_mesh() {
    let mut kept = Kept::default();
    assert!(kept.belongs_to("first"));
    kept.had.insert("acme/widget".to_owned());
    assert!(!kept.belongs_to("first"));
    assert!(kept.had.contains("acme/widget"));

    assert!(kept.belongs_to("second"));

    assert!(kept.had.is_empty());
    assert_eq!(kept.mesh.as_deref(), Some("second"));
}

#[test]
fn a_name_is_forgotten_only_by_the_add_that_put_it_in_and_never_while_here() {
    let name = "acme/widget";
    let here = std::collections::BTreeSet::from([name.to_owned()]);
    let none = std::collections::BTreeSet::new();
    let mut kept = Kept::default();
    kept.had.insert(name.to_owned());

    assert!(!kept.forget(name, false, &none));
    assert!(!kept.forget(name, true, &here));
    assert!(kept.had.contains(name));
    assert!(kept.forget(name, true, &none));
    assert!(kept.had.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_person_is_answered_once_the_records_were_quiet() {
    let mut pacing = Pacing::new();
    pacing.records_woke(Some(1));
    let asked = Instant::now();
    assert!(pacing.ask_due(asked) > Instant::now());

    advance(QUIET).await;

    assert!(pacing.ask_due(Instant::now()) <= Instant::now());
    // A change starts the quiet again.
    pacing.records_woke(Some(2));
    assert_eq!(pacing.ask_due(Instant::now()), Instant::now() + QUIET);
}
