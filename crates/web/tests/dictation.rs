//! A page of `beep-web`, run as its own program, dictates against a provider that stands in
//! for Mistral on a local listener.
#![cfg(unix)]

mod common;
#[path = "common/program.rs"]
mod program;
#[path = "../../app/src/tests/scratch_home.rs"]
mod scratch_home;

use futures::{SinkExt, StreamExt};
use hyper::{body::Incoming, server::conn::http1, service::service_fn};
use hyper_util::rt::TokioIo;
use program::{Folders, LIMIT, Web};
use serde_json::{Value, json};
use std::{convert::Infallible, time::Duration};
use tokio::{net::TcpListener, sync::mpsc, time::timeout};
use yawc::{Frame, HttpWebSocket, OpCode, WebSocket};

/// Test only. It must reach the provider and never the page.
const KEY: &str = "test-mistral-key";

/// What the provider saw of one connection.
#[derive(Debug, PartialEq)]
enum Seen {
    Audio,
    Closed,
}

/// Mistral's side of a transcription: a word for the first audio, then it listens until the
/// connection goes.
async fn transcribe(mut socket: HttpWebSocket, seen: mpsc::UnboundedSender<Seen>) {
    let created = r#"{"type":"session.created","session":{"request_id":"r","model":"m"}}"#;
    socket.send(Frame::text(created)).await.expect("sent");
    let mut heard = false;

    while let Some(frame) = socket.next().await {
        let audio = frame.opcode() == OpCode::Text
            && std::str::from_utf8(frame.payload())
                .is_ok_and(|text| text.contains("input_audio.append"));
        if audio && !heard {
            heard = true;
            let delta = r#"{"type":"transcription.text.delta","text":"Hello beep."}"#;
            let _ = socket.send(Frame::text(delta)).await;
            let _ = seen.send(Seen::Audio);
        }
    }
    let _ = seen.send(Seen::Closed);
}

/// The provider's address, and what it sees.
async fn provider() -> (String, mpsc::UnboundedReceiver<Seen>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bound");
    let url = format!("http://{}/", listener.local_addr().expect("an address"));
    let (seen, seeing) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let seen = seen.clone();
            let service = service_fn(move |mut request: hyper::Request<Incoming>| {
                let (response, upgrade) = WebSocket::upgrade(&mut request).expect("an upgrade");
                let seen = seen.clone();
                tokio::spawn(async move {
                    transcribe(upgrade.await.expect("upgraded"), seen).await;
                });
                async move { Ok::<_, Infallible>(response) }
            });
            tokio::spawn(
                http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), service)
                    .with_upgrades(),
            );
        }
    });

    (url, seeing)
}

#[tokio::test]
async fn a_page_dictates_and_the_stream_ends_with_its_socket() {
    let (url, mut seen) = provider().await;
    let mut folders = Folders::new();
    folders.env.push(("BEEP_TEST_MISTRAL_URL", url));
    let mut web = Web::start_in(folders).await;
    let credential = json!({ "credential": {
        "id": "", "label": "Mistral", "provider": "mistral", "secret": KEY,
        "kind": "api_key", "default_git": false,
    }});
    web.call("save_credential", credential)
        .await
        .expect("saved");

    // Ids past those `Web::call` counts, on a channel of its own.
    let start = json!({ "model": "mistral:test", "onEvent": "__CHANNEL__:7" });
    web.page.call(100, "dictation_start", start).await;
    let mut id = Value::Null;
    let mut words = false;
    timeout(LIMIT, async {
        while id.is_null() || !words {
            let frame = web.page.next().await;
            assert!(!format!("{frame:?}").contains(KEY), "{frame:?}");
            match frame[0].number() {
                0 if frame[2].number() == 100 => {
                    id = frame[3].json();
                    let audio = json!({ "id": id, "pcmBase64": "AQACAA==" });
                    web.page.call(101, "dictation_audio", audio).await;
                }
                1 => panic!("refused: {frame:?}"),
                2 if frame[2].number() == 7 => {
                    let event = frame[4].json();
                    assert_ne!(event["kind"], "error", "{event}");
                    words |= event["committed"] == "Hello beep.";
                }
                _ => {}
            }
        }
    })
    .await
    .expect("the words arrive");
    assert_eq!(seen.recv().await, Some(Seen::Audio));

    web.page.socket.close().await.expect("closed");

    // Far less than the minute the page's view is kept.
    let closed = timeout(Duration::from_secs(2), seen.recv()).await;
    assert_eq!(closed.expect("the provider hears it"), Some(Seen::Closed));
}
