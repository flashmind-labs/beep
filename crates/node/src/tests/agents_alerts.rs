use super::*;
use beep_proto::SessionId;
use beep_proto::node::agent::AlertKind;
use iroh::SecretKey;
use std::time::Duration;
use tokio::time::timeout;

fn alert(session: &str) -> Alert {
    Alert {
        session: session.into(),
        agent: "claude".into(),
        title: None,
        cwd: String::new(),
        kind: AlertKind::Failed {
            reason: String::new(),
        },
    }
}

fn follower() -> EndpointId {
    SecretKey::generate().public()
}

/// The next alert, taken as a stream does: read, then sent.
async fn take(follow: &Follow<'_, Alert>) -> SessionId {
    let alert = timeout(Duration::from_secs(10), follow.next())
        .await
        .expect("an alert is there");
    follow.sent();
    alert.session
}

async fn nothing(follow: &Follow<'_, Alert>) -> bool {
    futures::poll!(std::pin::pin!(follow.next())).is_pending()
}

#[tokio::test]
async fn a_reconnecting_follower_gets_nothing_twice() {
    let hub = AlertHub::<Alert>::default();
    let id = follower();
    hub.record(alert("a"));
    hub.record(alert("b"));
    let first = hub.follow(id);
    assert_eq!(take(&first).await, "a");
    // A new stream of the same follower carries on, and an alert read
    // but never sent comes again.
    let again = hub.follow(id);
    let unsent = again.next().await;
    assert_eq!(unsent.session, "b");
    let again = hub.follow(id);
    assert_eq!(take(&again).await, "b");
    assert!(nothing(&again).await);
    hub.record(alert("c"));
    assert_eq!(take(&again).await, "c");
}
