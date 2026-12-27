//! What keeps a page's connection, and what ends it.

mod common;

use beep_web::config::Limits;
use common::*;
use rusqlite::Connection;
use serde_json::json;
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};

fn quick() -> Limits {
    Limits {
        ping_every: Duration::from_millis(100),
        silent_for: Duration::from_millis(600),
        ..Limits::default()
    }
}

fn closed(test: &Test, label: &str) -> bool {
    test.noted
        .closed
        .lock()
        .expect("noted")
        .iter()
        .any(|gone| gone == label)
}

/// Reads the whole answer to a `flood` of `count` values, acknowledging each frame.
async fn drink(page: &mut Page, count: usize) {
    let mut values = 0;
    loop {
        let frame = page.next().await;
        send(&mut page.socket, &(2, page.received)).await;
        match frame[0].number() {
            2 => values += 1,
            0 => break,
            _ => {}
        }
    }
    assert_eq!(values, count);
}

#[tokio::test]
async fn a_ping_is_answered() {
    let test = server().await;
    let mut page = test.page(&test.session().await).await;

    send(&mut page.socket, &(4,)).await;

    assert_eq!(next(&mut page.socket).await, Some(vec![Item::Number(6)]));
}

#[tokio::test]
async fn a_page_that_acknowledges_is_kept_over_16_mb() {
    let test = server().await;
    let mut page = test.page(&test.session().await).await;
    let args = json!({ "onEvent": "__CHANNEL__:1", "count": 40 });

    page.call(1, "flood", args).await;

    drink(&mut page, 40).await;
    assert!(!closed(&test, &page.label));
}

#[tokio::test]
async fn a_page_over_16_mb_that_acknowledges_nothing_for_10_s_is_dropped() {
    let test = server().await;
    let mut page = test.page(&test.session().await).await;
    let args = json!({ "onEvent": "__CHANNEL__:1", "count": 20 });
    page.call(1, "flood", args).await;
    page.call(2, "count_run", json!({})).await;
    until(|| test.noted.runs.load(std::sync::atomic::Ordering::SeqCst) == 1).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!closed(&test, &page.label), "not before the 10 s");

    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(11)).await;
    tokio::time::resume();
    page.call(3, "echo", json!({})).await;

    until(|| closed(&test, &page.label)).await;
}

#[tokio::test]
async fn a_stalled_socket_is_given_up() {
    let test = server_limited(None, false, quick()).await;
    let mut page = test.page(&test.session().await).await;
    let args = json!({ "onEvent": "__CHANNEL__:1", "count": 14 });

    // Never read: the send to it cannot finish.
    page.call(1, "flood", args).await;

    let looking = test.looking.clone();
    until(|| !looked_at(&looking).is_empty()).await;
    until(|| looked_at(&looking).is_empty()).await;
}

/// A masked frame of a browser, its mask all zeros.
fn masked(payload: &[u8]) -> Vec<u8> {
    let mut frame = vec![0x82];
    match payload.len() {
        short @ 0..126 => frame.push(0x80 | short as u8),
        long => {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&u16::try_from(long).expect("a frame").to_be_bytes());
        }
    }
    frame.extend_from_slice(&[0; 4]);
    frame.extend_from_slice(payload);
    frame
}

async fn read_until(stream: &mut TcpStream, wanted: &[u8]) -> bool {
    let mut heard = Vec::new();
    let found = async {
        let mut some = [0; 4096];
        while !heard.windows(wanted.len()).any(|part| part == wanted) {
            match stream.read(&mut some).await {
                Ok(0) | Err(_) => return false,
                Ok(count) => heard.extend_from_slice(&some[..count]),
            }
        }
        true
    };

    timeout(Duration::from_secs(10), found)
        .await
        .unwrap_or(false)
}

#[tokio::test]
async fn a_slow_upload_is_a_sign_of_life() {
    let test = server_limited(None, false, quick()).await;
    let session = test.session().await;
    let at = test.local();
    let mut stream = TcpStream::connect(test.address).await.expect("connected");
    let upgrade = format!(
        "GET /socket HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\nCookie: {session}\r\n\
         Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
        at.host, at.origin
    );
    stream.write_all(upgrade.as_bytes()).await.expect("asked");
    assert!(read_until(&mut stream, b"\r\n\r\n").await);
    let hello = rmp_serde::to_vec(&(3, None::<&str>, 0)).expect("a frame");
    stream.write_all(&masked(&hello)).await.expect("greeted");

    let args = json!({ "uploaded": "x".repeat(2_000) }).to_string();
    let call = rmp_serde::to_vec(&(0, 1, "echo", args)).expect("a frame");
    // Twice as long as a silent connection lasts, a piece at a time.
    let frame = masked(&call);
    for piece in frame.chunks(frame.len() / 12 + 1) {
        stream.write_all(piece).await.expect("the socket holds");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    assert!(read_until(&mut stream, b"uploaded").await);
}

fn remove_sessions(test: &Test) {
    let database =
        Connection::open(test.dir.path().join("data/login.sqlite")).expect("the database");
    // As `reset-login` does when it cannot reach the server.
    database
        .execute("DELETE FROM session", [])
        .expect("removed");
}

#[tokio::test]
async fn a_session_removed_from_the_store_is_refused_at_the_greeting() {
    let test = server().await;
    let session = test.session().await;
    let mut socket = test
        .connect(&test.local(), &session)
        .await
        .expect("connected");

    remove_sessions(&test);
    send(&mut socket, &(3, None::<&str>, 0)).await;

    assert_eq!(close_code(&mut socket).await, Some(4001));
}

/// The store is read at the greeting and at each ping, not for each key press.
#[tokio::test]
async fn a_frame_does_not_read_the_store() {
    let test = server().await;
    let mut page = test.page(&test.session().await).await;

    remove_sessions(&test);
    page.call(1, "count_run", json!({})).await;

    assert!(page.answer(1).await.0);
}

#[tokio::test]
async fn a_quiet_socket_learns_of_a_removed_session_at_a_ping() {
    let test = server_limited(None, false, quick()).await;
    let mut page = test.page(&test.session().await).await;
    remove_sessions(&test);

    assert_eq!(close_code(&mut page.socket).await, Some(4001));
}

#[tokio::test]
async fn a_large_reply_on_a_slow_link_arrives() {
    let test = server_limited(None, false, quick()).await;
    let mut page = test.page(&test.session().await).await;
    page.call(1, "big", json!({})).await;
    let (mut whole, mut pieces) = (Vec::new(), 0);

    // Read slowly: all of it takes far longer than a silent socket lasts.
    let answer = loop {
        let (frame, last) = page.piece(&mut whole).await;
        send(&mut page.socket, &(2, page.received)).await;
        if last {
            break frame;
        }
        pieces += 1;
        tokio::time::sleep(Duration::from_millis(30)).await;
    };

    assert!(pieces >= 79, "{pieces}");
    let Item::Bytes(value) = &answer[3] else {
        panic!("not bytes");
    };
    assert_eq!(value.len(), 20 * 1024 * 1024);
    assert!(!closed(&test, &page.label));
}
