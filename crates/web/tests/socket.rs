mod common;

use beep_app::store::on_screen::OnScreen;
use common::*;
use serde_json::json;
use std::{sync::atomic::Ordering, time::Duration};

#[tokio::test]
async fn a_call_answers_with_its_id() {
    let test = server().await;
    let mut page = test.page(&test.session().await).await;
    assert!(!page.resumed && page.label.len() == 36);

    page.call(7, "echo", json!({ "value": 1 })).await;
    let (ok, value) = page.answer(7).await;

    assert!(ok);
    assert_eq!(value.json(), json!({ "value": 1 }));
    page.call(8, "quit", json!({})).await;
    let (ok, error) = page.answer(8).await;
    assert!(!ok);
    assert_eq!(error.json(), beep_web::UNAVAILABLE);
}

#[tokio::test]
async fn bytes_stay_bytes() {
    let test = server().await;
    let mut page = test.page(&test.session().await).await;

    page.call(1, "bytes", json!({})).await;
    assert_eq!(page.answer(1).await.1, Item::Bytes(vec![0, 159, 146, 150]));

    page.call(2, "bytes_channel", json!({ "onEvent": "__CHANNEL__:4" }))
        .await;
    let message = page.next().await;
    assert_eq!(
        message[2..],
        [
            Item::Number(4),
            Item::Number(0),
            Item::Bytes(vec![0, 255, 1])
        ]
    );
    // The command dropped the channel: its end, with the count.
    let end = page.next().await;
    assert_eq!(end[0], Item::Number(3));
    assert_eq!(end[2..], [Item::Number(4), Item::Number(1)]);
}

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
}

#[tokio::test]
async fn a_page_gone_for_61_seconds_starts_over() {
    let test = server().await;
    let session = test.session().await;
    let page = test.page(&session).await;
    let label = page.label.clone();
    let view = test.app.view(&label).expect("its view");
    let looking = test.looking.clone();
    assert_eq!(looked_at(&looking), std::slice::from_ref(&label));
    drop(page);
    until(|| looked_at(&looking).is_empty()).await;

    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(59)).await;
    tokio::task::yield_now().await;
    assert!(test.noted.closed.lock().expect("noted").is_empty());
    tokio::time::advance(Duration::from_secs(2)).await;
    tokio::task::yield_now().await;
    tokio::time::resume();

    until(|| *test.noted.closed.lock().expect("noted") == [label.clone()]).await;
    view.closed().await;
    let again = test.return_to(&session, Some(&label), 0).await;
    assert!(!again.resumed);
    assert_ne!(again.label, label);
}

#[tokio::test]
async fn a_hidden_page_gets_the_latest_value_when_shown() {
    let test = server().await;
    let mut page = test.page(&test.session().await).await;
    send(&mut page.socket, &(1, false)).await;
    let label = page.label.clone();
    let on_screen = test.app.state::<OnScreen>();
    until(|| on_screen.is_hidden(&label)).await;
    assert!(looked_at(&test.looking).is_empty());

    for value in 1..=3 {
        page.call(value, "latest", json!({ "value": value })).await;
        assert!(page.answer(value).await.0);
    }
    send(&mut page.socket, &(1, true)).await;

    let event = page.next().await;
    assert_eq!(event[0], Item::Number(4));
    assert_eq!((event[2].text(), event[3].json()), ("latest", json!(3)));
    page.call(4, "echo", json!({})).await;
    assert_eq!(page.next().await[0], Item::Number(0));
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

#[tokio::test]
async fn a_newer_connection_takes_the_page_over() {
    let test = server().await;
    let session = test.session().await;
    let mut old = test.page(&session).await;

    let mut new = test.return_to(&session, Some(&old.label), 0).await;

    assert!(new.resumed);
    assert_eq!(close_code(&mut old.socket).await, None);
    new.call(1, "echo", json!({})).await;
    assert!(new.answer(1).await.0);
}

#[tokio::test]
async fn commands_run_in_the_order_their_calls_came() {
    let test = server().await;
    let mut page = test.page(&test.session().await).await;

    for value in 1..=3 {
        page.call(value, "note", json!({ "value": value })).await;
    }
    page.answer(3).await;

    assert_eq!(*test.noted.order.lock().expect("noted"), [1, 2, 3]);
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

#[tokio::test]
async fn a_command_that_panics_still_answers() {
    let test = server().await;
    let mut page = test.page(&test.session().await).await;

    page.call(1, "panics", json!({})).await;
    assert!(!page.answer(1).await.0);
    page.call(2, "panics_later", json!({})).await;
    assert!(!page.answer(2).await.0);
    page.call(3, "echo", json!({})).await;
    assert!(page.answer(3).await.0);
}

#[tokio::test]
async fn a_page_too_far_behind_starts_over() {
    let test = server().await;
    let session = test.session().await;
    let mut page = test.page(&session).await;
    let label = page.label.clone();
    let args = json!({ "onEvent": "__CHANNEL__:1", "count": 70 });

    page.call(1, "flood", args).await;

    until(|| test.noted.closed.lock().expect("noted").contains(&label)).await;
    let again = test.return_to(&session, Some(&label), 0).await;
    assert!(!again.resumed);
}

#[tokio::test]
async fn one_large_reply_arrives_behind_others_not_received() {
    let test = server().await;
    let mut page = test.page(&test.session().await).await;

    // Never acknowledged: a small one, one over the cap, and more after it.
    for (id, name) in [(1, "echo"), (2, "big"), (3, "echo")] {
        page.call(id, name, json!({})).await;
    }

    assert!(page.answer(1).await.0);
    let Item::Bytes(bytes) = page.answer(2).await.1 else {
        panic!("not bytes");
    };
    assert_eq!(bytes.len(), 20 * 1024 * 1024);
    assert!(page.answer(3).await.0);
}

#[tokio::test]
async fn a_stream_stops_when_its_page_ends() {
    let test = server().await;
    let session = test.session().await;
    let mut page = test.page(&session).await;
    page.call(1, "stream", json!({ "onEvent": "__CHANNEL__:1" }))
        .await;
    page.answer(1).await;

    test.post("/api/logout", &session, json!({})).await;

    until(|| test.noted.stopped.load(Ordering::SeqCst)).await;
}

#[tokio::test]
async fn a_session_holds_a_bounded_number_of_pages() {
    let test = server().await;
    let session = test.session().await;
    let mut pages = Vec::new();
    for _ in 0..32 {
        pages.push(test.page(&session).await);
    }

    // All connected: no room.
    let mut refused = test
        .connect(&test.local(), &session)
        .await
        .expect("upgraded");
    send(&mut refused, &(3, None::<&str>, 0)).await;
    assert_eq!(close_code(&mut refused).await, Some(4002));

    // The page longest gone makes room.
    let gone = pages.remove(0).label;
    let looking = test.looking.clone();
    until(|| !looked_at(&looking).contains(&gone)).await;
    test.page(&session).await;
    assert!(test.app.view(&gone).is_none());
}

#[tokio::test]
async fn what_the_web_cannot_open_answers_why() {
    let test = server().await;
    let mut page = test.page(&test.session().await).await;

    page.call(1, "open_url", json!({ "url": "https://example.com" }))
        .await;
    let (ok, _) = page.answer(1).await;

    // The stand-in app has no host thread: an ask fails rather than hangs.
    assert!(!ok);
    page.call(2, "open_it", json!({})).await;
    assert!(!page.answer(2).await.0);
}
