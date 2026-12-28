//! The open connections: how many there are, how long a silent one is kept, and what each
//! gave last. The accept loop alone holds the list; each connection keeps its own time.

use crate::config::Limits;
use axum::{Extension, Router};
use beep_proto::watched;
use hyper::{
    server::conn::http1,
    service::{Service, service_fn},
};
use hyper_util::{rt::TokioIo, service::TowerToHyperService};
use std::{
    io,
    pin::Pin,
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
    sync::watch,
    task::AbortHandle,
    time::{Instant, sleep, sleep_until},
};

/// How long a failed accept waits, so a full descriptor table does not spin.
const ACCEPT_AGAIN: Duration = Duration::from_millis(100);

/// What a connection is doing, and since when.
#[derive(Clone, Copy)]
enum Phase {
    /// Between requests.
    Idle(Instant),
    /// A request has begun: its headers are due. A new connection is here at once.
    Asking(Instant),
    /// The server has the request.
    Answering,
}

/// What a request knows of the connection it came on.
#[derive(Clone)]
pub(crate) struct Peer {
    logged_in: Arc<AtomicBool>,
    /// The assistant's calls running on it.
    calls: Arc<AtomicUsize>,
    /// When a byte came last, in milliseconds after `opened`.
    read: Arc<AtomicU64>,
    /// When a byte went last, the same way.
    written: Arc<AtomicU64>,
    opened: Instant,
    phase: Arc<watch::Sender<Phase>>,
}

impl Peer {
    fn new() -> Self {
        Self {
            logged_in: Arc::default(),
            calls: Arc::default(),
            read: Arc::default(),
            written: Arc::default(),
            opened: Instant::now(),
            phase: Arc::new(watch::Sender::new(Phase::Asking(Instant::now()))),
        }
    }

    /// A request on it showed a session: it is not dropped to make room.
    pub(crate) fn logged_in(&self) {
        self.logged_in.store(true, Ordering::Release);
    }

    /// An assistant's call runs on it: it is not dropped to make room while this is held.
    pub(crate) fn calling(&self) -> Calling {
        self.calls.fetch_add(1, Ordering::AcqRel);

        Calling(self.calls.clone())
    }

    fn kept(&self) -> bool {
        self.logged_in.load(Ordering::Acquire) || self.calls.load(Ordering::Acquire) > 0
    }

    /// When a byte of this connection came last, part of a frame included.
    pub(crate) fn last_read(&self) -> Instant {
        self.at(&self.read)
    }

    fn at(&self, mark: &AtomicU64) -> Instant {
        self.opened + Duration::from_millis(mark.load(Ordering::Acquire))
    }

    fn mark(&self, mark: &AtomicU64) {
        let at = self.opened.elapsed().as_millis();
        mark.store(u64::try_from(at).unwrap_or(u64::MAX), Ordering::Release);
    }

    fn enter(&self, phase: Phase) {
        self.phase.send_replace(phase);
    }

    /// When a connection in `phase` has been kept too long.
    fn due(&self, phase: Phase, headers: Duration, idle: Duration) -> Option<Instant> {
        match phase {
            Phase::Asking(since) => Some(since + headers),
            // An answer still going out is not idleness.
            Phase::Idle(since) => Some(since.max(self.at(&self.written)) + idle),
            Phase::Answering => None,
        }
    }

    /// Resolves once a request is slow to say what it asks, or none came for `idle`.
    async fn overdue(&self, headers: Duration, idle: Duration) {
        let mut phase = self.phase.subscribe();
        loop {
            let due = self.due(
                watched::read_and_update(&mut phase, |phase| *phase),
                headers,
                idle,
            );
            let wait = async {
                match due {
                    Some(due) => sleep_until(due).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = wait => {
                    // The request may have come, or a write gone, as the time ended.
                    let due = self.due(watched::read(&phase, |phase| *phase), headers, idle);
                    if due.is_some_and(|due| due <= Instant::now()) {
                        return;
                    }
                }
                changed = phase.changed() => if changed.is_err() {
                    return;
                },
            }
        }
    }
}

/// One running call of a connection.
pub(crate) struct Calling(Arc<AtomicUsize>);

impl Drop for Calling {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

struct Counted {
    stream: TcpStream,
    peer: Peer,
    /// Gone with the connection, wherever it went: an upgrade takes it along.
    _open: Arc<()>,
}

impl AsyncRead for Counted {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let read = Pin::new(&mut self.stream).poll_read(cx, buf);
        if buf.filled().len() > before {
            self.peer.mark(&self.peer.read);
            if watched::read_sent(&self.peer.phase, |phase| matches!(phase, Phase::Idle(_))) {
                self.peer.enter(Phase::Asking(Instant::now()));
            }
        }

        read
    }
}

impl AsyncWrite for Counted {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write(cx, data);
        if written.is_ready() {
            self.peer.mark(&self.peer.written);
        }

        written
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write_vectored(cx, data);
        if written.is_ready() {
            self.peer.mark(&self.peer.written);
        }

        written
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

struct Held {
    peer: Peer,
    open: Weak<()>,
    task: AbortHandle,
}

/// Answers the connections `listener` takes. When all of `limits.connections` are open, the
/// oldest with no login makes room for the next.
pub(crate) async fn serve(listener: TcpListener, router: Router, limits: &Limits) {
    let mut held: Vec<Held> = Vec::new();

    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(e) => {
                log::warn!("taking a connection: {e}");
                sleep(ACCEPT_AGAIN).await;
                continue;
            }
        };

        held.retain(|connection| connection.open.strong_count() > 0);
        if held.len() >= limits.connections {
            let stranger = held.iter().position(|connection| !connection.peer.kept());
            let Some(stranger) = stranger else {
                log::warn!("every connection is logged in: a new one is refused");
                continue;
            };
            held.remove(stranger).task.abort();
        }

        let peer = Peer::new();
        let open = Arc::new(());
        let weak = Arc::downgrade(&open);
        let app = TowerToHyperService::new(router.clone().layer(Extension(peer.clone())));
        let asking = peer.clone();
        let service = service_fn(move |request| {
            asking.enter(Phase::Answering);
            let (answer, asking) = (app.call(request), asking.clone());
            async move {
                let answer = answer.await;
                asking.enter(Phase::Idle(Instant::now()));
                answer
            }
        });
        let io = TokioIo::new(Counted {
            stream,
            peer: peer.clone(),
            _open: open,
        });
        let mut http = http1::Builder::new();
        // Its timer runs between requests too: the times are kept here.
        http.header_read_timeout(None);
        let connection = http.serve_connection(io, service).with_upgrades();
        let (held_peer, headers, idle) = (peer.clone(), limits.header_timeout, limits.idle_timeout);
        let task = tokio::spawn(async move {
            tokio::select! {
                ended = connection => if let Err(e) = ended {
                    log::debug!("a connection ended: {e}");
                },
                () = held_peer.overdue(headers, idle) => {}
            }
        });
        held.push(Held {
            peer,
            open: weak,
            task: task.abort_handle(),
        });
    }
}
