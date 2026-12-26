use super::*;
use tokio::time::Instant;

#[cfg(not(mobile))]
#[tokio::test(start_paused = true)]
async fn forge_polls_slowly_while_hidden_and_wakes_immediately_when_shown() {
    let (tx, mut rx) = watch::channel(false);
    let mut immediate = true;
    let mut previous = Some(serde_json::json!(1));

    let start = Instant::now();
    assert!(wait_next_read(&mut rx, &mut immediate, &mut previous).await);
    assert_eq!(start.elapsed(), Duration::ZERO);

    let start = Instant::now();
    assert!(wait_next_read(&mut rx, &mut immediate, &mut previous).await);
    assert_eq!(start.elapsed(), HIDDEN_EVERY);

    let mut rx_wake = rx.clone();
    let waiting = tokio::spawn(async move {
        let mut imm = false;
        let mut prev = Some(serde_json::json!(1));
        let begun = Instant::now();
        let ok = wait_next_read(&mut rx_wake, &mut imm, &mut prev).await;
        (ok, begun.elapsed(), prev)
    });
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert!(!waiting.is_finished());

    tx.send_replace(true);
    let (ok, elapsed, prev) = waiting.await.unwrap();
    assert!(ok);
    assert_eq!(elapsed, Duration::from_secs(10));
    assert!(prev.is_none());

    // Mark the current true state seen, then verify the active interval is 60 s.
    watched::read_and_update(&mut rx, |active| *active);
    let start = Instant::now();
    assert!(wait_next_read(&mut rx, &mut immediate, &mut previous).await);
    assert_eq!(start.elapsed(), ACTIVE_EVERY);

    // Hiding while waiting switches to the hidden 15 min interval without firing early.
    let mut rx_hide = rx.clone();
    let hiding = tokio::spawn(async move {
        let mut imm = false;
        let mut prev = None;
        let begun = Instant::now();
        let ok = wait_next_read(&mut rx_hide, &mut imm, &mut prev).await;
        (ok, begun.elapsed())
    });
    tokio::time::sleep(Duration::from_secs(5)).await;
    tx.send_replace(false);
    tokio::time::sleep(ACTIVE_EVERY).await;
    assert!(!hiding.is_finished());

    let (ok, elapsed) = hiding.await.unwrap();
    assert!(ok);
    assert_eq!(elapsed, Duration::from_secs(5) + HIDDEN_EVERY);
}
