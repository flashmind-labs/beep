use super::*;

#[test]
fn turning_every_harness_on_again_allows_any() {
    let shown = listed_harnesses(None);
    let without_pi = toggle_harness(&shown, None, "pi").expect("one is off");

    assert_eq!(without_pi.len(), shown.len() - 1);
    assert!(!without_pi.contains(&"pi".to_owned()));
    assert_eq!(toggle_harness(&shown, Some(&without_pi), "pi"), None);
}

#[test]
fn a_saved_harness_of_ones_own_is_listed_and_hermes_is_not() {
    let shown = listed_harnesses(Some(&["claude", "hermes", "mine"].map(str::to_owned)));

    assert_eq!(shown.len(), HARNESSES.len() + 1);
    assert_eq!(shown.last().map(String::as_str), Some("mine"));
}
