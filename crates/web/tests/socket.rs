mod common;

use common::*;
use serde_json::json;
use std::{sync::atomic::Ordering, time::Duration};

#[tokio::test]
async fn a_dropped_connection_resumes_without_loss_or_repeats() {
    let test = server().await;
    let session = test.session().await;
    let mut page = test.page(&session).await;
    let args = json!({ "onEvent": "__CHANNEL__:1", "to": 1000 });
    page.call(1, "count_to", args).await;
    let mut got = Vec::new();
    let mut cuts = [300, 700].into_iter().peekable();

    loop {
        let frame = page.next().await;
        match frame[0].number() {
            2 => got.push(frame[4].json().as_u64().expect("a number")),
            3 => {
                assert_eq!(frame[3], Item::Number(1000));
                break;
            }
            _ => {}
        }

        if cuts.next_if(|&cut| got.len() == cut).is_some() {
            // Frames lie unread in the socket, and more are made while it is down.
            tokio::time::sleep(Duration::from_millis(30)).await;
            let (label, received) = (page.label.clone(), page.received);
            drop(page);
            tokio::time::sleep(Duration::from_millis(30)).await;
            page = test.return_to(&session, Some(&label), received).await;
            assert!(page.resumed);
            assert_eq!(page.label, label);
            assert_eq!(page.last_id, 1);
        }
    }

    assert_eq!(got, (1..=1000).collect::<Vec<u64>>());
}

#[tokio::test]
async fn a_call_lost_with_the_socket_runs_once() {
    let test = server().await;
    let session = test.session().await;

    // Lost before the server reads it: the page sends it again.
    let page = test.page(&session).await;
    let label = page.label.clone();
    drop(page);
    let mut page = test.return_to(&session, Some(&label), 0).await;
    assert_eq!(page.last_id, 0);
    page.call(1, "count_run", json!({})).await;
    until(|| test.noted.runs.load(Ordering::SeqCst) == 1).await;

    // Lost after: the server says it has it, and ignores it if it comes again.
    drop(page);
    let mut page = test.return_to(&session, Some(&label), 0).await;
    assert_eq!(page.last_id, 1);
    page.call(1, "count_run", json!({})).await;
    let (_, first) = page.answer(1).await;
    page.call(2, "count_run", json!({})).await;
    let (_, second) = page.answer(2).await;

    assert_eq!(first.json(), 1);
    assert_eq!(second.json(), 2);

    // The backend heard of both lost connections. It hears too of a page that says it
    // unloads, and of one whose new connection comes before the old one is seen to go.
    let left = || test.noted.left.lock().expect("noted").len();
    until(|| left() == 2).await;
    send(&mut page.socket, &(5,)).await;
    until(|| left() == 3).await;
    let _next = test.return_to(&session, Some(&label), 0).await;
    until(|| left() == 4).await;
}

#[tokio::test]
async fn another_sessions_label_starts_a_new_page() {
    let test = server().await;
    let owner = test.session().await;
    let other = test.log_in("", PASSWORD).await.cookie("beep_session");
    let mut page = test.page(&owner).await;
    page.call(1, "echo", json!({})).await;
    page.answer(1).await;

    let stolen = test.return_to(&other, Some(&page.label), 0).await;
    let unknown = test.return_to(&other, Some("web-nothing"), 9).await;

    assert!(!stolen.resumed && stolen.last_id == 0);
    assert_ne!(stolen.label, page.label);
    assert!(!unknown.resumed);
    // The owner's page is untouched.
    page.call(2, "echo", json!({})).await;
    assert!(page.answer(2).await.0);
}

/// Keys typed in a burst, such as those resent after a lost connection, keep their order.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn async_calls_start_in_the_order_they_came() {
    let test = server().await;
    let mut page = test.page(&test.session().await).await;

    for value in 1..=500 {
        page.call(value, "queue", json!({ "value": value })).await;
    }
    for _ in 1..=500 {
        page.next().await;
    }

    assert_eq!(
        *test.noted.queue.lock().await,
        (1..=500).collect::<Vec<u64>>()
    );
}
