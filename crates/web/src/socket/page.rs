//! One page: the frames it has not yet received, its connection and its channels, and the
//! task that runs its calls in the order they came.

use super::{
    frame::{self, Out, Unreceived},
    link::{Backend, Conn, Hub},
};
use crate::login::SessionId;
use beep_app::{Body, Call, Channel, ChannelMaker, Ran, Reply, Sink, View};
use beep_proto::watched;
use bytes::Bytes;
use futures::FutureExt;
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, HashMap, VecDeque, btree_map::Entry},
    panic::AssertUnwindSafe,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    task::Poll,
    time::Duration,
};
use tokio::{
    sync::{mpsc, watch},
    time::Instant,
};

/// The bytes of frames a page may leave unreceived, besides the largest one, so that a single
/// reply of any size still arrives. Over `SLOW` it must have received something lately.
const SLOW: usize = 16 * 1024 * 1024;
const MOST: usize = 64 * 1024 * 1024;
const PROGRESS_WITHIN: Duration = Duration::from_secs(10);
/// A frame longer than this goes in pieces of this length.
const PIECE: usize = 256 * 1024;
/// A channel with more than this not received takes no more from a stream that asks first.
const AHEAD: usize = 1024 * 1024;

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
    /// What the view's sink answers: set while a connection serves the page.
    pub(super) connected: Arc<AtomicBool>,
    outbox: VecDeque<Sent>,
    unsent: usize,
    /// How many frames of each length wait.
    sizes: BTreeMap<usize, usize>,
    /// When the page last received something, or had nothing to receive.
    progress: Instant,
    seq: u64,
    /// The highest call received.
    last_id: u64,
    /// Messages sent on each channel still open.
    channels: HashMap<u64, u64>,
    calls: mpsc::UnboundedSender<Accepted>,
    alive: Arc<AtomicBool>,
    /// Set when the page is gone, which ends the waits of its channels.
    gone_for_good: watch::Sender<bool>,
}

/// A frame, or a piece of one, that waits to be received.
struct Sent {
    seq: u64,
    frame: Bytes,
    /// The channel it counts against, and by how much.
    counted: Option<(Unreceived, usize)>,
    /// The length of the frame it completes.
    whole: Option<usize>,
}

impl Drop for Page {
    fn drop(&mut self) {
        self.connected.store(false, Ordering::Release);
        // Calls not yet run are not run.
        self.alive.store(false, Ordering::Release);
        self.gone_for_good.send_replace(true);
    }
}

impl Page {
    /// A page of `session`, with its view opened under `label`.
    pub(super) fn open(backend: &Backend, hub: &Hub, label: &Arc<str>, session: SessionId) -> Self {
        let shown = Arc::new(AtomicBool::new(true));
        let connected = Arc::new(AtomicBool::new(false));
        let sink = sink(hub.clone(), label.clone(), shown.clone(), connected.clone());
        let view = backend.app.open_view(label, sink);
        let (calls, queued) = mpsc::unbounded_channel();
        let alive = Arc::new(AtomicBool::new(true));
        let (gone_for_good, ended) = watch::channel(false);
        tokio::spawn(run_calls(Caller {
            backend: backend.clone(),
            hub: hub.clone(),
            label: label.clone(),
            view,
            alive: alive.clone(),
            ended,
            queued,
        }));

        Self {
            session,
            conn: None,
            gone: Some(Instant::now()),
            used: Instant::now(),
            shown,
            connected,
            outbox: VecDeque::new(),
            unsent: 0,
            sizes: BTreeMap::new(),
            progress: Instant::now(),
            seq: 0,
            last_id: 0,
            channels: HashMap::new(),
            calls,
            alive,
            gone_for_good,
        }
    }

    /// Takes `conn` over from any older one, greets it, and sends again what the page has not
    /// received.
    pub(super) fn attach(&mut self, conn: Conn, label: &str, resumed: bool, received: u64) {
        self.received(received);
        let welcome = frame::welcome(label, resumed, self.last_id);
        let _ = conn.frames.send(welcome.into());
        for sent in &self.outbox {
            let _ = conn.frames.send(sent.frame.clone());
        }
        self.conn = Some(conn);
        self.connected.store(true, Ordering::Release);
        self.gone = None;
        self.progress = Instant::now();
    }

    pub(super) fn detach(&mut self) {
        self.conn = None;
        self.connected.store(false, Ordering::Release);
        self.gone = Some(Instant::now());
    }

    /// Drops what the page has received.
    pub(super) fn received(&mut self, seq: u64) {
        while self.outbox.front().is_some_and(|sent| sent.seq <= seq) {
            if let Some(sent) = self.outbox.pop_front() {
                if let Some((unreceived, length)) = sent.counted {
                    unreceived.send_modify(|bytes| *bytes = bytes.saturating_sub(length));
                }
                self.unsent -= sent.frame.len();
                self.progress = Instant::now();
                if let Some(whole) = sent.whole
                    && let Entry::Occupied(mut count) = self.sizes.entry(whole)
                {
                    *count.get_mut() -= 1;
                    if *count.get() == 0 {
                        count.remove();
                    }
                }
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
        let mut counted = None;
        let frame = match out {
            Out::Result { id, reply } => frame::result(seq, id, reply),
            Out::Message {
                channel,
                id,
                body,
                unreceived,
            } => {
                counted = Some((unreceived, length(&body)));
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
        if self.outbox.is_empty() {
            self.progress = Instant::now();
        }
        let length = frame.len();
        *self.sizes.entry(length).or_default() += 1;
        if length <= PIECE {
            self.queue(seq, frame, counted, Some(length));
        } else {
            let count = length.div_ceil(PIECE);
            for (at, part) in frame.chunks(PIECE).enumerate() {
                let last = at + 1 == count;
                let seq = self.seq + 1;
                let piece = frame::piece(seq, last, part);
                let counted = counted.take_if(|_| last);
                self.queue(seq, piece, counted, last.then_some(length));
            }
        }

        // The largest frame waits without counting: a single reply of any size arrives.
        let largest = self.sizes.keys().next_back().copied().unwrap_or(0);
        let waiting = self.unsent.saturating_sub(largest);
        waiting <= SLOW || (waiting <= MOST && self.progress.elapsed() < PROGRESS_WITHIN)
    }

    fn queue(
        &mut self,
        seq: u64,
        frame: Vec<u8>,
        counted: Option<(Unreceived, usize)>,
        whole: Option<usize>,
    ) {
        let frame = Bytes::from(frame);
        self.seq = seq;
        self.unsent += frame.len();
        if let Some(conn) = &self.conn {
            let _ = conn.frames.send(frame.clone());
        }
        self.outbox.push_back(Sent {
            seq,
            frame,
            counted,
            whole,
        });
    }
}

fn length(body: &Body) -> usize {
    match body {
        Body::Json(json) => json.get().len(),
        Body::Raw(raw) => raw.len(),
    }
}

fn sink(hub: Hub, label: Arc<str>, shown: Arc<AtomicBool>, connected: Arc<AtomicBool>) -> Sink {
    Sink {
        emit: Box::new(move |event, payload| {
            let payload = payload.to_string();
            hub.push(&label, Out::Event { event, payload })
        }),
        visible: Box::new(move || shown.load(Ordering::Acquire)),
        connected: Box::new(move || connected.load(Ordering::Acquire)),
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
fn channels(
    hub: Hub,
    label: Arc<str>,
    alive: Arc<AtomicBool>,
    ended: watch::Receiver<bool>,
) -> ChannelMaker {
    static NEXT: AtomicU64 = AtomicU64::new(0);

    Arc::new(move |name| {
        let open = Open {
            id: name.strip_prefix("__CHANNEL__:")?.parse().ok()?,
            channel: NEXT.fetch_add(1, Ordering::Relaxed),
            hub: hub.clone(),
            label: label.clone(),
        };

        let alive = alive.clone();
        let unreceived: Unreceived = Arc::new(watch::Sender::new(0));
        let held = unreceived.clone();
        let channel = Channel::<Body>::new(move |body| {
            // A stream stops once its page is gone.
            if !alive.load(Ordering::Acquire) {
                return Err(anyhow::anyhow!("the page is gone").into());
            }

            let (channel, id) = (open.channel, open.id);
            // Counted now, so a wait right after this send sees it.
            count(&held, &body);
            let message = Out::Message {
                channel,
                id,
                body,
                unreceived: held.clone(),
            };
            if open.hub.push(&open.label, message) {
                return Ok(());
            }

            Err(anyhow::anyhow!("the server is stopping").into())
        });
        let ended = ended.clone();

        Some(channel.ready_when(move || {
            let (mut unreceived, mut ended) = (unreceived.subscribe(), ended.clone());
            Box::pin(async move {
                // A page that is gone holds nothing back: the next send says it is gone.
                tokio::select! {
                    _ = watched::wait_for(&mut unreceived, |bytes| *bytes <= AHEAD) => {}
                    _ = watched::wait_for(&mut ended, |ended| *ended) => {}
                }
            })
        }))
    })
}

/// Adds `body` to what its page has not received.
fn count(unreceived: &Unreceived, body: &Body) {
    let length = length(body);
    unreceived.send_modify(|bytes| *bytes += length);
}

struct Caller {
    backend: Backend,
    hub: Hub,
    label: Arc<str>,
    view: View,
    alive: Arc<AtomicBool>,
    ended: watch::Receiver<bool>,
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
        // Not answered: the page keeps the call, and brings its words back once the server runs.
        if caller.hub.stopping.load(Ordering::Acquire) {
            continue;
        }

        let call = Call {
            app: caller.backend.app.clone(),
            view: caller.view.clone(),
            args: Map::new(),
            channels: channels(
                caller.hub.clone(),
                caller.label.clone(),
                caller.alive.clone(),
                caller.ended.clone(),
            ),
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
                let mut running = AssertUnwindSafe(running).catch_unwind();
                // Polled once here, so calls reach their first wait in the order they came:
                // keys sent in a burst are queued for the terminal in that order.
                let first = futures::poll!(&mut running);
                tokio::spawn(async move {
                    let done = match first {
                        Poll::Ready(done) => done,
                        Poll::Pending => running.await,
                    };
                    let reply = done.unwrap_or_else(|_| failed(&name));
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
