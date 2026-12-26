//! One open window, as the host lets the backend reach it.

use crate::disk::lock;
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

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
    listeners: Arc<Listeners>,
}

impl View {
    pub(super) fn new(label: &str, sink: Sink, listeners: Arc<Listeners>) -> Self {
        Self {
            label: label.into(),
            sink: Arc::new(sink),
            listeners,
        }
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    /// Sends `event` to this window, and to the app's listeners. False when the
    /// window did not take it.
    pub fn emit(&self, event: &'static str, payload: &Arc<Value>) -> bool {
        let sent = self.send(event, payload);
        self.listeners.hear(event, payload);
        sent
    }

    pub fn is_visible(&self) -> bool {
        (self.sink.visible)()
    }

    pub(super) fn send(&self, event: &'static str, payload: &Arc<Value>) -> bool {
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
