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
