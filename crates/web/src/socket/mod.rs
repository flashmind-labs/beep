//! `/socket`: the calls, replies, channels and events of one page over a WebSocket. A lost
//! connection keeps its page for a minute, and no frame is lost or comes twice.

mod frame;
mod hub;
mod link;
mod page;

pub(crate) use hub::start;
pub use link::{Backend, Hub};

use crate::{
    config::Limits,
    login::{Login, SessionId},
    serve::Peer,
};
use axum::extract::ws::{CloseFrame, Message, WebSocket};
use bytes::Bytes;
use futures::{
    SinkExt, StreamExt,
    stream::{SplitSink, SplitStream},
};
use link::{Conn, Msg, Why};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot},
    time::{Instant, MissedTickBehavior, interval_at, sleep_until, timeout},
};

/// The most bytes of one frame from a page.
pub(crate) const FRAME_LIMIT: usize = 64 * 1024 * 1024;
/// The close codes of a connection whose login session ended, and of one with no room.
const ENDED: u16 = 4001;
const FULL: u16 = 4002;
/// A connection says who it is within this.
const HELLO_WITHIN: Duration = Duration::from_secs(10);

/// What a socket is served with.
pub(crate) struct Socket {
    pub(crate) session: SessionId,
    pub(crate) peer: Peer,
    pub(crate) hub: Hub,
    pub(crate) login: Login,
    pub(crate) limits: Limits,
}

type Sending = SplitSink<WebSocket, Message>;

async fn close(sink: &mut Sending, why: Result<Why, oneshot::error::RecvError>) {
    let (code, reason) = match why {
        Ok(Why::Ended) => (ENDED, "logged out"),
        Ok(Why::Full) => (FULL, "too many pages"),
        // Taken over or dropped: it ends with no word.
        Err(_) => return,
    };
    let frame = CloseFrame {
        code,
        reason: reason.into(),
    };
    let _ = timeout(
        Duration::from_secs(1),
        sink.send(Message::Close(Some(frame))),
    )
    .await;
}

/// Whether the session still stands. A `reset-login` that did not reach this server removes
/// it from the store only.
async fn stands(socket: &Socket) -> bool {
    let session = socket.session;
    match socket.login.with(move |store| store.holds(session)).await {
        Ok(Ok(true)) => true,
        Ok(Ok(false)) => {
            socket.hub.end(vec![session]);
            false
        }
        Ok(Err(e)) | Err(e) => {
            log::warn!("reading a session: {e:#}");
            true
        }
    }
}

/// Resolves once no byte came from `peer` for `silent_for`. Part of a frame counts: a slow
/// upload is alive.
async fn silent(peer: &Peer, silent_for: Duration) {
    loop {
        let due = peer.last_read() + silent_for;
        if due <= Instant::now() {
            return;
        }
        sleep_until(due).await;
    }
}

/// Takes the page's frames to its owner, and answers its pings.
async fn read(
    mut stream: SplitStream<WebSocket>,
    socket: &Socket,
    label: &std::sync::Arc<str>,
    conn: u64,
    pongs: mpsc::UnboundedSender<()>,
) {
    while let Some(Ok(message)) = stream.next().await {
        let bytes = match message {
            Message::Binary(bytes) => bytes,
            Message::Ping(_) | Message::Pong(_) => continue,
            _ => return,
        };
        match frame::read(&bytes) {
            Ok(frame::FromPage::Ping) => {
                let _ = pongs.send(());
            }
            Ok(frame) => {
                let label = label.clone();
                socket.hub.send(Msg::Frame { label, conn, frame });
            }
            Err(_) => return,
        }
    }
}

/// Sends what the page's owner queues, and keeps the connection alive. Answers with why the
/// server closes it, `None` when the connection ended by itself.
async fn write(
    sink: &mut Sending,
    socket: &Socket,
    mut queued: mpsc::UnboundedReceiver<Bytes>,
    mut pongs: mpsc::UnboundedReceiver<()>,
    closing: &mut oneshot::Receiver<Why>,
) -> Option<Result<Why, oneshot::error::RecvError>> {
    let silent_for = socket.limits.silent_for;
    let mut ping = interval_at(
        Instant::now() + socket.limits.ping_every,
        socket.limits.ping_every,
    );
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);

    loop {
        let message = tokio::select! {
            biased;
            why = &mut *closing => return Some(why),
            Some(()) = pongs.recv() => Message::Binary(frame::pong().into()),
            _ = ping.tick() => {
                if !stands(socket).await {
                    return Some(closing.await);
                }
                Message::Ping(Bytes::new())
            }
            frame = queued.recv() => match frame {
                Some(frame) => Message::Binary(frame),
                None => return Some(closing.await),
            },
            () = silent(&socket.peer, silent_for) => return None,
        };
        // A slow page holds the send up: the end of its session or its silence still cuts it.
        tokio::select! {
            biased;
            why = &mut *closing => return Some(why),
            sent = sink.send(message) => if sent.is_err() { return None },
            () = silent(&socket.peer, silent_for) => return None,
        }
    }
}

/// Carries frames between `websocket` and its page until either ends it.
pub(crate) async fn serve(mut websocket: WebSocket, socket: Socket) {
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let Ok(Some(Ok(Message::Binary(first)))) = timeout(HELLO_WITHIN, websocket.recv()).await else {
        return;
    };
    let Ok(frame::FromPage::Hello { label, received }) = frame::read(&first) else {
        return;
    };

    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (frames, queued) = mpsc::unbounded_channel::<Bytes>();
    let (close_with, mut closing) = oneshot::channel();
    let (joined, label_of) = oneshot::channel();
    socket.hub.send(Msg::Join {
        session: socket.session,
        label,
        received,
        conn: Conn {
            id,
            frames,
            close: close_with,
        },
        joined,
    });
    let (mut sink, stream) = websocket.split();
    let Ok(label) = label_of.await else {
        let why = closing.await;
        return close(&mut sink, why).await;
    };

    // Both at once: input is read while a long send goes out.
    let (pongs, ponged) = mpsc::unbounded_channel();
    let why = tokio::select! {
        why = write(&mut sink, &socket, queued, ponged, &mut closing) => why,
        () = read(stream, &socket, &label, id, pongs) => None,
    };

    socket.hub.send(Msg::Left { label, conn: id });
    if let Some(why) = why {
        close(&mut sink, why).await;
    }
}
