use super::*;

#[tokio::test]
async fn an_older_node_rejects_minor_updates_without_an_unrestricted_retry() {
    use beep_proto::node::{Open, Opened};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let calls = Arc::new(AtomicUsize::new(0));
    let served = calls.clone();
    let client = PeerClient::local(Arc::new(move |mut tx, mut rx| {
        served.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            rx.recv::<Open>().await.expect("open");
            tx.send(&Opened::Ready {}).await.expect("ready");
            #[derive(serde::Deserialize)]
            enum Older {
                Update { _now: bool },
            }
            assert!(rx.recv::<Older>().await.is_err());
        })
    }));
    let error = update_node(&client, false, update::ReleaseChannel::Minor)
        .await
        .expect_err("unsupported request");
    assert!(error.to_string().contains("beep-node update"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}
