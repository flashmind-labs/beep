use super::*;

/// The timer of a request's headers and the request itself can be ready in one poll, and
/// which the poll takes first is up to chance: many tries.
#[tokio::test(start_paused = true)]
async fn a_request_ready_as_its_time_ends_is_not_cut() {
    let (headers, idle) = (Duration::from_secs(10), Duration::from_secs(75));

    for _ in 0..64 {
        let peer = Peer::new();
        let overdue = peer.overdue(headers, idle);
        tokio::pin!(overdue);
        assert!(futures::poll!(&mut overdue).is_pending());

        tokio::time::advance(headers + Duration::from_secs(1)).await;
        peer.enter(Phase::Answering);

        assert!(
            futures::poll!(&mut overdue).is_pending(),
            "cut in the middle of a request"
        );
    }
}

/// Headers that do not come in time still end the connection.
#[tokio::test(start_paused = true)]
async fn a_request_slow_to_say_what_it_asks_is_overdue() {
    let headers = Duration::from_secs(10);
    let started = Instant::now();

    Peer::new().overdue(headers, Duration::from_secs(75)).await;

    assert_eq!(started.elapsed().as_secs(), headers.as_secs());
}
