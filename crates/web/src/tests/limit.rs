use super::*;

#[test]
fn five_are_free_then_the_wait_doubles_to_a_minute() {
    let now = Instant::now();
    let mut limit = Limit::default();

    for _ in 0..4 {
        limit.failed(now);
        assert_eq!(limit.wait(now), None);
    }

    let waits: Vec<u64> = (0..9)
        .map(|_| {
            limit.failed(now);
            limit.wait(now).map_or(0, |wait| wait.as_secs())
        })
        .collect();
    assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60, 60]);
    assert_eq!(limit.wait(now + LONGEST), None);
}

#[test]
fn a_wait_is_noted_once() {
    let now = Instant::now();
    let mut limit = Limit::default();
    for _ in 0..5 {
        limit.failed(now);
    }

    let refusals: Vec<bool> = (0..3).map(|_| limit.note_refusal()).collect();
    limit.failed(now + LONGEST);

    assert_eq!(refusals, [true, false, false]);
    assert!(limit.note_refusal(), "the next wait is noted again");
}
