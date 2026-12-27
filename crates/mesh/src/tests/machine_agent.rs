use super::*;
use crate::client::SessionFn;
use beep_proto::node::{Open, Opened as NodeOpened};
use std::sync::Arc;
use tokio::sync::mpsc;

fn start() -> Request {
    Request::Start {
        cwd: None,
        prompt: "go".to_owned(),
        model: None,
        effort: None,
        fast: None,
        checkout: None,
        images: Vec::new(),
        assistant: false,
        continues: None,
    }
}

#[tokio::test]
async fn a_staged_start_leaves_only_once_the_node_opened_the_stream() {
    // The node ends the stream without opening it, and says what came after `Open`.
    let (came, mut after_open) = mpsc::unbounded_channel();
    let closing: SessionFn = Arc::new(move |tx, mut rx| {
        let came = came.clone();
        Box::pin(async move {
            rx.recv::<Open>().await.unwrap().unwrap();
            drop(tx);
            let request = rx.recv::<Request>().await.ok().flatten();
            came.send(request.is_some()).unwrap();
        })
    });
    let failed = open_agent_staged(&PeerClient::local(closing), "codex", start()).await;
    assert!(matches!(failed, Err(OpenFailed::Unsent(_))));
    assert_eq!(after_open.recv().await, Some(false));

    // The node opens it, takes the start and ends the stream.
    let dropping: SessionFn = Arc::new(|mut tx, mut rx| {
        Box::pin(async move {
            rx.recv::<Open>().await.unwrap().unwrap();
            tx.send(&NodeOpened::Ready {}).await.unwrap();
            rx.recv::<Request>().await.unwrap().unwrap();
        })
    });
    let failed = open_agent_staged(&PeerClient::local(dropping), "codex", start()).await;
    assert!(matches!(failed, Err(OpenFailed::Sent(_))));
}
