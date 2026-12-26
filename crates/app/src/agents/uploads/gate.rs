//! The gate of the blobs this app serves for uploads: a connection is let in
//! only from a node with an open grant, and a request only for the blob the
//! grant names. Everything else, pushes and many-blob requests included, is
//! refused.

use beep_node::files::grants::{Answer, Grants, count};
use iroh_blobs::provider::events::{
    AbortReason, ConnectMode, EventMask, EventSender, ObserveMode, ProviderMessage, RequestMode,
    ThrottleMode,
};
use std::sync::Arc;

/// How many provider events wait for the handler.
const EVENT_QUEUE: usize = 32;

/// The events the blobs protocol sends, answered from `grants` by a task that
/// ends with the last sender.
pub(super) fn events(grants: Arc<Grants>) -> EventSender {
    let mask = EventMask {
        connected: ConnectMode::Intercept,
        get: RequestMode::InterceptLog,
        get_many: RequestMode::Disabled,
        push: RequestMode::Disabled,
        observe: ObserveMode::Intercept,
        throttle: ThrottleMode::None,
    };
    let (sender, mut events) = EventSender::channel(EVENT_QUEUE, mask);
    tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            // A failed answer means the request is gone already.
            match event {
                ProviderMessage::ClientConnected(msg) => {
                    let answer = grants.connect(msg.connection_id, msg.endpoint_id, false);
                    msg.tx.send(answer).await.ok();
                }
                ProviderMessage::ConnectionClosed(msg) => grants.closed(msg.connection_id),
                ProviderMessage::GetRequestReceived(msg) => {
                    let (answer, sent) = match grants.get(msg.connection_id, &msg.request) {
                        Answer::Granted(sent) => (Ok(()), Some(sent)),
                        Answer::NoGrant(_) | Answer::Refused => {
                            (Err(AbortReason::Permission), None)
                        }
                    };
                    msg.tx.send(answer).await.ok();
                    // The fetch waits on its updates being read, so they are
                    // read to the end even when nobody counts them.
                    tokio::spawn(count(msg.rx, sent));
                }
                ProviderMessage::ObserveRequestReceived(msg) => {
                    msg.tx.send(Err(AbortReason::Permission)).await.ok();
                }
                ProviderMessage::GetManyRequestReceived(msg) => {
                    msg.tx.send(Err(AbortReason::Permission)).await.ok();
                }
                ProviderMessage::PushRequestReceived(msg) => {
                    msg.tx.send(Err(AbortReason::Permission)).await.ok();
                }
                // Notifications of the modes left at none never come.
                _ => {}
            }
        }
    });
    sender
}
