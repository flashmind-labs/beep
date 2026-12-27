//! A stream with no end, such as a terminal's, waits for the page that falls behind.

mod common;

use common::*;
use serde_json::json;
use std::{sync::atomic::Ordering, time::Duration};

/// The most a stream may be ahead of its page: a megabyte and the piece that crossed it.
const AHEAD: usize = 1024 * 1024 + PIECE;

fn stream(count: usize) -> serde_json::Value {
    json!({ "onEvent": "__CHANNEL__:1", "count": count })
}

#[tokio::test]
async fn a_page_that_reads_nothing_holds_the_stream() {
    let test = server().await;
    let mut page = test.page(&test.session().await).await;

    page.call(1, "gated", stream(100)).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    let sent = test.noted.sent.load(Ordering::SeqCst);
    assert!((1..=AHEAD / PIECE).contains(&sent), "{sent}");
}

#[tokio::test]
async fn a_slow_page_takes_200_mb_without_starting_over() {
    let test = server().await;
    let session = test.session().await;
    let mut page = test.page(&session).await;
    let count = 200 * 1024 * 1024 / PIECE;
    page.call(1, "gated", stream(count)).await;
    let (mut got, mut answered) = (0, false);

    loop {
        let frame = page.next().await;
        match frame[0].number() {
            2 => got += 1,
            3 => break,
            0 => answered |= frame[2].number() == 2,
            _ => {}
        }
        let sent = test.noted.sent.load(Ordering::SeqCst);
        assert!(
            (sent - got.min(sent)) * PIECE <= AHEAD,
            "{sent} sent, {got} got"
        );
        if got == 100 {
            // What a person types arrives while the output runs.
            page.call(2, "count_run", json!({})).await;
        }
        if got % 100 == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        send(&mut page.socket, &(2, page.received)).await;
    }

    assert_eq!(got, count);
    assert!(answered);
    assert!(test.noted.closed.lock().expect("noted").is_empty());
}

#[tokio::test]
async fn a_stream_held_back_ends_with_its_page() {
    let test = server().await;
    let session = test.session().await;
    let mut page = test.page(&session).await;
    page.call(1, "gated", stream(100)).await;
    page.answer(1).await;

    test.post("/api/logout", &session, json!({})).await;

    until(|| test.noted.stopped.load(Ordering::SeqCst)).await;
}
