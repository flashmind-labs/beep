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
