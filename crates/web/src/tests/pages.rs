use super::*;
use std::time::Duration;

const MINUTE: Duration = Duration::from_secs(60);

#[test]
fn a_kind_of_refusal_is_logged_once_a_minute_with_the_number_left_out() {
    let refusals = Refusals::default();
    let start = Instant::now();
    let asked = |what, refusal: &Refusal, after| refusals.line(what, refusal, start + after);

    for refusal in [Refusal::AlreadySetUp, Refusal::Wrong] {
        assert!(asked("setup", &refusal, Duration::ZERO).is_some());
        for seconds in 1..=3 {
            assert_eq!(asked("setup", &refusal, Duration::from_secs(seconds)), None);
        }
    }
    // A login refused alike is another kind.
    assert!(asked("login", &Refusal::Wrong, Duration::from_secs(4)).is_some());

    assert_eq!(
        asked("setup", &Refusal::Wrong, MINUTE).expect("logged again"),
        "setup refused: wrong password or code (3 more left out)"
    );
    assert_eq!(
        asked("setup", &Refusal::Wrong, MINUTE * 2).expect("logged again"),
        "setup refused: wrong password or code"
    );
}
