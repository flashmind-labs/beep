//! One open window, as the host lets the backend reach it.

use crate::disk::lock;
use beep_proto::watched;
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::watch;

type Emit = Box<dyn Fn(&'static str, &Arc<Value>) -> bool + Send + Sync>;
type Visible = Box<dyn Fn() -> bool + Send + Sync>;

/// How a host's window takes events and says whether it shows.
pub struct Sink {
    /// False when the window did not take the event.
    pub emit: Emit,
    /// The window's own answer.
    pub visible: Visible,
}

/// One open window, cheap to clone.
#[derive(Clone)]
pub struct View {
    label: Arc<str>,
    sink: Arc<Sink>,
    closed: Closed,
    connected: Arc<AtomicBool>,
}

/// Set once the window closed. A view opened again under its label shares it.
#[derive(Clone, Default)]
pub(super) struct Closed(Arc<watch::Sender<bool>>);

impl View {
    pub(super) fn new(label: &str, sink: Sink, closed: Closed) -> Self {
        Self {
            label: label.into(),
            sink: Arc::new(sink),
            closed,
            connected: Arc::new(AtomicBool::new(true)),
        }
    }

    pub(super) fn closer(&self) -> Closed {
        self.closed.clone()
    }

    pub(super) fn close(&self) {
        self.closed.0.send_replace(true);
    }

    /// Resolves once the window closed, at once when it has already.
    pub async fn closed(&self) {
        // The view holds the sender, so the wait cannot fail.
        let _ = watched::wait_for(&mut self.closed.0.subscribe(), |closed| *closed).await;
    }

    /// Whether someone is on the other end, to hear a paid stream or hold a microphone.
    #[cfg(desktop)]
    pub(crate) fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Acquire)
    }

    pub(crate) fn disconnect(&self) {
        self.connected.store(false, Ordering::Release);
    }

    /// The window has its connection again, after `left`.
    pub fn reconnect(&self) {
        self.connected.store(true, Ordering::Release);
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn is_visible(&self) -> bool {
        (self.sink.visible)()
    }

    /// Sends `event` to this window only: the app tells its listeners itself.
    pub(crate) fn send(&self, event: &'static str, payload: &Arc<Value>) -> bool {
        (self.sink.emit)(event, payload)
    }
}

type Listener = Arc<dyn Fn(&Value) + Send + Sync>;

/// What the backend hears of its own events.
#[derive(Default)]
pub(super) struct Listeners(Mutex<HashMap<&'static str, Vec<Listener>>>);

impl Listeners {
    pub(super) fn add(&self, event: &'static str, heard: Listener) {
        lock(&self.0).entry(event).or_default().push(heard);
    }

    pub(super) fn hear(&self, event: &str, payload: &Value) {
        // Called without the lock: a listener may listen or send in turn.
        let heard = lock(&self.0).get(event).cloned().unwrap_or_default();

        for listener in heard {
            listener(payload);
        }
    }
}
