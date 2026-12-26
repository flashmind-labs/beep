use super::*;

#[test]
fn names_the_day_of_a_run_that_is_not_today() {
    let now = Local
        .with_ymd_and_hms(2026, 3, 2, 8, 0, 0)
        .single()
        .expect("time");
    let at = |day, hour| {
        Local
            .with_ymd_and_hms(2026, 3, day, hour, 0, 0)
            .single()
            .and_then(|at| u64::try_from(at.timestamp()).ok())
            .expect("time")
    };

    assert_eq!(next_label(at(2, 14), now), "14:00");
    assert_eq!(next_label(at(3, 9), now), "Tue 09:00");
}
