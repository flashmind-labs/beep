//! What keeps a stranger from shutting the owner out.

mod common;

use beep_web::config::Limits;
use common::*;
use serde_json::json;
use std::time::Duration;
use tokio::{io::AsyncReadExt, net::TcpStream, time::timeout};

/// Whether the server closes `stream` within `limit`.
async fn closes(stream: &mut TcpStream, limit: Duration) -> bool {
    let mut rest = Vec::new();
    timeout(limit, stream.read_to_end(&mut rest)).await.is_ok()
}

#[tokio::test]
async fn strangers_cannot_use_up_the_connections() {
    let limits = Limits {
        connections: 8,
        ..Limits::default()
    };
    let test = server_limited(None, false, limits).await;
    let session = test.session().await;
    let mut page = test.page(&session).await;

    let mut strangers = Vec::new();
    for _ in 0..24 {
        strangers.push(TcpStream::connect(test.address).await.expect("connected"));
    }

    // The oldest with no login went, the owner's socket stayed, and a new one gets in.
    assert!(closes(&mut strangers[0], Duration::from_secs(5)).await);
    page.call(1, "echo", json!({})).await;
    assert!(page.answer(1).await.0);
    let fresh = beep_proto::https::client()
        .build()
        .expect("a client")
        .get(format!("http://{}/login", test.address))
        .send()
        .await
        .expect("an answer");
    assert_eq!(fresh.status().as_u16(), 200);
}
