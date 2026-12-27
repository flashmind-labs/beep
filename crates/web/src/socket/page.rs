//! One page: the frames it has not yet received, its connection and its channels, and the
//! task that runs its calls in the order they came.

use super::{
    Backend, Hub,
    frame::{self, Out},
};
use crate::login::SessionId;
use beep_app::{Body, Call, Channel, ChannelMaker, Ran, Reply, Sink, View};
use bytes::Bytes;
use futures::FutureExt;
use serde_json::{Map, Value};
use std::{
    collections::{HashMap, VecDeque},
    panic::AssertUnwindSafe,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
use tokio::{
    sync::{mpsc, oneshot},
    time::Instant,
};

/// The most bytes of frames a page may leave unreceived, besides the largest one: a single
/// reply larger than this still arrives, whatever waits around it.
pub(super) const UNSENT: usize = 16 * 1024 * 1024;

/// Why the server closes a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Why {
    /// The login session ended: the page goes to the login page.
    Ended,
}

/// A page's connection as the page holds it: dropping it closes the socket.
pub(super) struct Conn {
    pub(super) id: u64,
    pub(super) frames: mpsc::UnboundedSender<Bytes>,
    pub(super) close: oneshot::Sender<Why>,
}

struct Accepted {
    id: u64,
    name: String,
    args: String,
}

pub(super) struct Page {
    pub(super) session: SessionId,
    pub(super) conn: Option<Conn>,
    /// Since when there is no connection.
    pub(super) gone: Option<Instant>,
    /// When the session was last noted as used.
    pub(super) used: Instant,
    pub(super) shown: Arc<AtomicBool>,
    outbox: VecDeque<(u64, Bytes)>,
    unsent: usize,
    seq: u64,
    /// The highest call received.
    last_id: u64,
    /// Messages sent on each channel still open.
    channels: HashMap<u64, u64>,
    calls: mpsc::UnboundedSender<Accepted>,
    alive: Arc<AtomicBool>,
}

impl Drop for Page {
    fn drop(&mut self) {
        // Calls not yet run are not run.
        self.alive.store(false, Ordering::Release);
    }
}

impl Page {
    /// A page of `session`, with its view opened under `label`.
    pub(super) fn open(backend: &Backend, hub: &Hub, label: &Arc<str>, session: SessionId) -> Self {
        let shown = Arc::new(AtomicBool::new(true));
        let view = backend
            .app
            .open_view(label, sink(hub.clone(), label.clone(), shown.clone()));
        let (calls, queued) = mpsc::unbounded_channel();
        let alive = Arc::new(AtomicBool::new(true));
        tokio::spawn(run_calls(Caller {
            backend: backend.clone(),
            hub: hub.clone(),
            label: label.clone(),
            view,
            alive: alive.clone(),
            queued,
        }));

        Self {
            session,
            conn: None,
            gone: Some(Instant::now()),
            used: Instant::now(),
            shown,
            outbox: VecDeque::new(),
            unsent: 0,
            seq: 0,
            last_id: 0,
            channels: HashMap::new(),
            calls,
            alive,
        }
    }

    /// Takes `conn` over from any older one, greets it, and sends again what the page has not
    /// received.
    pub(super) fn attach(&mut self, conn: Conn, label: &str, resumed: bool, received: u64) {
        self.received(received);
        let welcome = frame::welcome(label, resumed, self.last_id);
        let _ = conn.frames.send(welcome.into());
        for (_, frame) in &self.outbox {
            let _ = conn.frames.send(frame.clone());
        }
        self.conn = Some(conn);
        self.gone = None;
    }

    pub(super) fn detach(&mut self) {
        self.conn = None;
        self.gone = Some(Instant::now());
    }

    /// Drops what the page has received.
    pub(super) fn received(&mut self, seq: u64) {
        while self.outbox.front().is_some_and(|(sent, _)| *sent <= seq) {
            if let Some((_, frame)) = self.outbox.pop_front() {
                self.unsent -= frame.len();
            }
        }
    }

    pub(super) fn call(&mut self, id: u64, name: String, args: String) {
        // A call sent again after a lost connection was run already.
        if id <= self.last_id {
            return;
        }

        self.last_id = id;
        let _ = self.calls.send(Accepted { id, name, args });
    }

    /// Gives `out` its place in the sequence and sends it. False when the page is too far
    /// behind to go on.
    #[must_use]
    pub(super) fn push(&mut self, out: Out) -> bool {
        let seq = self.seq + 1;
        let frame = match out {
            Out::Result { id, reply } => frame::result(seq, id, reply),
            Out::Message { channel, id, body } => {
                let sent = self.channels.entry(channel).or_default();
                let index = *sent;
                *sent += 1;
                frame::message(seq, id, index, &body)
            }
            Out::End { channel, id } => {
                let count = self.channels.remove(&channel).unwrap_or(0);
                frame::end(seq, id, count)
            }
            Out::Event { event, payload } => frame::event(seq, event, &payload),
        };
        let frame = Bytes::from(frame);

        self.seq = seq;
        self.unsent += frame.len();
        if let Some(conn) = &self.conn {
            let _ = conn.frames.send(frame.clone());
        }
        self.outbox.push_back((seq, frame));

        self.unsent <= UNSENT || self.unsent - self.largest() <= UNSENT
    }

    fn largest(&self) -> usize {
        self.outbox
            .iter()
            .map(|(_, frame)| frame.len())
            .max()
            .unwrap_or(0)
    }
}

fn sink(hub: Hub, label: Arc<str>, shown: Arc<AtomicBool>) -> Sink {
    Sink {
        emit: Box::new(move |event, payload| {
            let payload = payload.to_string();
            hub.push(&label, Out::Event { event, payload })
        }),
        visible: Box::new(move || shown.load(Ordering::Acquire)),
    }
}

/// Ends the page's channel when the backend drops the last clone of it.
struct Open {
    hub: Hub,
    label: Arc<str>,
    channel: u64,
    id: u64,
}

impl Drop for Open {
    fn drop(&mut self) {
        let (channel, id) = (self.channel, self.id);
        self.hub.push(&self.label, Out::End { channel, id });
    }
}

/// The channels a page names in its arguments, as `__CHANNEL__:7`.
fn channels(hub: Hub, label: Arc<str>) -> ChannelMaker {
    static NEXT: AtomicU64 = AtomicU64::new(0);

    Arc::new(move |name| {
        let open = Open {
            id: name.strip_prefix("__CHANNEL__:")?.parse().ok()?,
            channel: NEXT.fetch_add(1, Ordering::Relaxed),
            hub: hub.clone(),
            label: label.clone(),
        };

        Some(Channel::<Body>::new(move |body| {
            let (channel, id) = (open.channel, open.id);
            if open
                .hub
                .push(&open.label, Out::Message { channel, id, body })
            {
                return Ok(());
            }

            Err(anyhow::anyhow!("the server is stopping").into())
        }))
    })
}

struct Caller {
    backend: Backend,
    hub: Hub,
    label: Arc<str>,
    view: View,
    alive: Arc<AtomicBool>,
    queued: mpsc::UnboundedReceiver<Accepted>,
}

fn failed(name: &str) -> Result<Reply, Value> {
    Err(Value::String(format!("command `{name}` failed")))
}

/// Runs a page's calls in the order they came, as the desktop does: a command that is not
/// async ends before the next starts, and async ones run at the same time. Off the async
/// workers, since a command may wait for the host.
async fn run_calls(mut caller: Caller) {
    while let Some(Accepted { id, name, args }) = caller.queued.recv().await {
        if !caller.alive.load(Ordering::Acquire) {
            return;
        }

        let call = Call {
            app: caller.backend.app.clone(),
            view: caller.view.clone(),
            args: Map::new(),
            channels: channels(caller.hub.clone(), caller.label.clone()),
        };
        let run = caller.backend.run;
        let command = name.clone();
        let ran = tokio::task::spawn_blocking(move || {
            let args = serde_json::from_str(&args).unwrap_or_default();
            run(&command, Call { args, ..call })
        })
        .await;

        let (hub, label) = (caller.hub.clone(), caller.label.clone());
        match ran {
            Ok(Ran::Now(reply)) => {
                hub.push(&label, Out::Result { id, reply });
            }
            Ok(Ran::Later(running)) => {
                tokio::spawn(async move {
                    let reply = AssertUnwindSafe(running)
                        .catch_unwind()
                        .await
                        .unwrap_or_else(|_| failed(&name));
                    hub.push(&label, Out::Result { id, reply });
                });
            }
            Err(e) => {
                log::warn!("command {name}: {e}");
                let reply = failed(&name);
                hub.push(&label, Out::Result { id, reply });
            }
        }
    }
}
