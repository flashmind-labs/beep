use super::*;

fn machine(byte: u8) -> EndpointId {
    iroh::SecretKey::from_bytes(&[byte; 32]).public()
}

#[tokio::test(start_paused = true)]
async fn a_machine_is_news_once_it_was_away_long_enough() {
    let mut away = Away::default();
    let (stays, leaves) = (machine(1), machine(2));
    let seen = |online: bool| HashMap::from([(stays, false), (leaves, online)]);

    // One that is offline from the start is no news.
    let start = Instant::now();
    assert_eq!(away.step(&seen(true), start), [(leaves, Moved::Back)]);
    assert_eq!(away.wake(), None);

    assert_eq!(away.step(&seen(false), start), []);
    assert_eq!(away.wake(), Some(start + AWAY));
    assert_eq!(away.step(&seen(false), start + AWAY / 2), []);
    assert_eq!(
        away.step(&seen(false), start + AWAY),
        [(leaves, Moved::Gone(start))]
    );
    assert_eq!(away.wake(), None);
    assert_eq!(
        away.step(&seen(true), start + AWAY * 2),
        [(leaves, Moved::Back)]
    );

    // A short drop says nothing.
    away.step(&seen(false), start + AWAY * 3);
    assert_eq!(away.step(&seen(true), start + AWAY * 3), []);
}
