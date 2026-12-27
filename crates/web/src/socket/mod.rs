//! `/socket`: the calls, replies, channels and events of one page over a WebSocket. A lost
//! connection keeps its page for a minute, and no frame is lost or comes twice.

mod frame;
mod hub;
mod page;

pub use hub::Hub;

use crate::login::SessionId;
use axum::extract::ws::{CloseFrame, Message, WebSocket};
use beep_app::{App, Call, Ran};
use bytes::Bytes;
use hub::Msg;
use page::{Conn, Why};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::{Instant, MissedTickBehavior, interval_at, timeout},
};

/// The most bytes of one frame from a page.
pub(crate) const FRAME_LIMIT: usize = 64 * 1024 * 1024;
/// The close code of a connection whose login session ended.
const ENDED: u16 = 4001;
/// A connection says who it is within this.
const HELLO_WITHIN: Duration = Duration::from_secs(10);
/// A quiet connection is asked for a sign of life this often, so a proxy keeps it and a dead
/// one is found.
const PING_EVERY: Duration = Duration::from_secs(30);
const SILENT_FOR: Duration = Duration::from_secs(90);

/// What the pages reach.
#[derive(Clone)]
pub struct Backend {
    pub app: App,
    /// Runs a command, known or not.
    pub run: fn(&str, Call) -> Ran,
    /// Ends all a gone page held.
    pub closed: fn(&App, &str),
    /// The labels of the pages a person looks at.
    pub looking: watch::Sender<Vec<String>>,
}

async fn close(mut socket: WebSocket, why: Result<Why, oneshot::error::RecvError>) {
    if let Ok(Why::Ended) = why {
        let frame = CloseFrame {
            code: ENDED,
            reason: "logged out".into(),
        };
        let _ = timeout(
            Duration::from_secs(1),
            socket.send(Message::Close(Some(frame))),
        )
        .await;
    }
}

/// Carries frames between `socket` and its page until either ends it.
pub(crate) async fn serve(mut socket: WebSocket, session: SessionId, hub: Hub) {
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let Ok(Some(Ok(Message::Binary(first)))) = timeout(HELLO_WITHIN, socket.recv()).await else {
        return;
    };
    let Ok(frame::FromPage::Hello { label, received }) = frame::read(&first) else {
        return;
    };

    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (frames, mut queued) = mpsc::unbounded_channel::<Bytes>();
    let (close_with, mut closing) = oneshot::channel();
    let (joined, label_of) = oneshot::channel();
    hub.send(Msg::Join {
        session,
        label,
        received,
        conn: Conn {
            id,
            frames,
            close: close_with,
        },
        joined,
    });
    let Ok(label) = label_of.await else {
        let why = closing.await;
        return close(socket, why).await;
    };

    let mut heard = Instant::now();
    let mut ping = interval_at(heard + PING_EVERY, PING_EVERY);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    // Each side is taken in turn, so a stream of output never holds input back.
    let why = loop {
        tokio::select! {
            why = &mut closing => break Some(why),
            frame = queued.recv() => {
                let Some(frame) = frame else { break Some((&mut closing).await) };
                let began = Instant::now();
                // A slow page holds the send up; an ended session still cuts it.
                tokio::select! {
                    biased;
                    why = &mut closing => break Some(why),
                    sent = socket.send(Message::Binary(frame)) => if sent.is_err() { break None },
                }
                // Nothing was read during a long send: its end is the sign of life.
                if began.elapsed() >= PING_EVERY {
                    heard = Instant::now();
                }
            }
            message = socket.recv() => {
                heard = Instant::now();
                match message {
                    Some(Ok(Message::Binary(bytes))) => {
                        let Ok(frame) = frame::read(&bytes) else { break None };
                        let label = label.clone();
                        hub.send(Msg::Frame { label, conn: id, frame });
                    }
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                    _ => break None,
                }
            }
            _ = ping.tick() => {
                if heard.elapsed() >= SILENT_FOR {
                    break None;
                }
                let sent = timeout(PING_EVERY, socket.send(Message::Ping(Bytes::new()))).await;
                if !matches!(sent, Ok(Ok(()))) {
                    break None;
                }
            }
        }
    };

    hub.send(Msg::Left { label, conn: id });
    if let Some(why) = why {
        close(socket, why).await;
    }
}
