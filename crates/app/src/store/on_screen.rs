//! Whether each window is on screen, and the events held back for windows that
//! are hidden, minimized, covered or on another Space until they show again.

use super::lock;
use crate::{
    error::{DesktopError, Result},
    host::{App, View},
};
use beep_proto::watched;
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
};
use tokio::sync::watch;

const MAX_KEYED_PER_WINDOW: usize = 512;
const MAX_QUEUED_PER_WINDOW: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Slot {
    Latest(&'static str),
    Keyed(&'static str, String),
}

#[derive(Clone, Debug)]
struct Entry {
    seq: u64,
    event: &'static str,
    payload: Value,
}

#[derive(Default)]
struct HeldWindow {
    next_seq: u64,
    coalesced: HashMap<Slot, Entry>,
    queued: VecDeque<Entry>,
}

impl HeldWindow {
    fn stamp(&mut self) -> u64 {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        seq
    }

    fn put_latest(&mut self, event: &'static str, payload: Value) {
        let seq = self.stamp();
        self.coalesced.insert(
            Slot::Latest(event),
            Entry {
                seq,
                event,
                payload,
            },
        );
    }

    fn put_keyed(&mut self, event: &'static str, key: String, payload: Value) {
        let slot = Slot::Keyed(event, key);

        if !self.coalesced.contains_key(&slot) && self.keyed_len() >= MAX_KEYED_PER_WINDOW {
            if let Some(oldest) = self
                .coalesced
                .iter()
                .filter(|(k, _)| matches!(k, Slot::Keyed(..)))
                .min_by_key(|(_, v)| v.seq)
                .map(|(k, _)| k.clone())
            {
                self.coalesced.remove(&oldest);
            }

            self.put_latest("reconnected", Value::Null);
        }

        let seq = self.stamp();
        self.coalesced.insert(
            slot,
            Entry {
                seq,
                event,
                payload,
            },
        );
    }

    fn push_queued(&mut self, event: &'static str, payload: Value) {
        if self.queued.len() >= MAX_QUEUED_PER_WINDOW {
            self.queued.pop_front();
            self.put_latest("reconnected", Value::Null);
        }

        let seq = self.stamp();
        self.queued.push_back(Entry {
            seq,
            event,
            payload,
        });
    }

    fn keyed_len(&self) -> usize {
        self.coalesced
            .keys()
            .filter(|k| matches!(k, Slot::Keyed(..)))
            .count()
    }

    fn drain(self) -> Vec<(&'static str, Value)> {
        let mut all: Vec<Entry> = self.coalesced.into_values().chain(self.queued).collect();
        all.sort_by_key(|entry| entry.seq);
        all.into_iter()
            .map(|entry| (entry.event, entry.payload))
            .collect()
    }
}

/// Whether each page was last told its window shows, `None` before it was told
/// anything, plus coalesced events waiting for hidden windows to show again.
#[derive(Default)]
pub struct OnScreen {
    told: Mutex<HashMap<String, watch::Sender<Option<bool>>>>,
    held: Mutex<HashMap<String, HeldWindow>>,
}

impl OnScreen {
    /// Records that `label` shows or not, true if that changed.
    pub fn record(&self, label: &str, shown: bool) -> bool {
        let mut told = lock(&self.told);
        let sender = told
            .entry(label.to_owned())
            .or_insert_with(|| watch::Sender::new(None));
        sender.send_replace(Some(shown)) != Some(shown)
    }

    /// Whether window `label` was last told it is hidden; one never told is
    /// taken as shown.
    pub fn is_hidden(&self, label: &str) -> bool {
        lock(&self.told)
            .get(label)
            .is_some_and(|shown| watched::read_sent(shown, |shown| *shown == Some(false)))
    }

    /// Whether window `label` shows, as it changes. The receiver closes with
    /// the window.
    pub fn watch(&self, label: &str) -> watch::Receiver<Option<bool>> {
        lock(&self.told)
            .entry(label.to_owned())
            .or_insert_with(|| watch::Sender::new(None))
            .subscribe()
    }

    /// The window closed for good.
    pub fn clear(&self, label: &str) {
        lock(&self.told).remove(label);
        lock(&self.held).remove(label);
    }

    pub fn hold_latest(&self, label: &str, event: &'static str, payload: Value) {
        lock(&self.held)
            .entry(label.to_owned())
            .or_default()
            .put_latest(event, payload);
    }

    pub fn hold_keyed(&self, label: &str, event: &'static str, key: String, payload: Value) {
        lock(&self.held)
            .entry(label.to_owned())
            .or_default()
            .put_keyed(event, key, payload);
    }

    pub fn hold_queued(&self, label: &str, event: &'static str, payload: Value) {
        lock(&self.held)
            .entry(label.to_owned())
            .or_default()
            .push_queued(event, payload);
    }

    pub fn take_held(&self, label: &str) -> Vec<(&'static str, Value)> {
        lock(&self.held)
            .remove(label)
            .map_or_else(Vec::new, HeldWindow::drain)
    }
}

/// Whether a window `OnScreen::watch` follows is hidden. One never told is
/// taken as shown.
pub fn hidden(shown: &watch::Receiver<Option<bool>>) -> bool {
    watched::read(shown, |shown| *shown == Some(false))
}

fn window_shown(app: &App, view: &View) -> bool {
    let hidden_state = app
        .try_state::<OnScreen>()
        .is_some_and(|told| told.is_hidden(view.label()));
    !hidden_state && view.is_visible()
}

/// Sends `event` to `view`, an error when it did not take it. The caller tells the
/// app's listeners, once for all views.
fn send(view: &View, event: &'static str, payload: &Arc<Value>) -> Result<()> {
    if view.send(event, payload) {
        return Ok(());
    }

    Err(DesktopError::Other(anyhow::anyhow!(
        "sending {event} to {} failed",
        view.label()
    )))
}

fn to_payload(payload: impl Serialize) -> Result<Arc<Value>> {
    Ok(Arc::new(
        serde_json::to_value(payload).map_err(anyhow::Error::from)?,
    ))
}

/// Delivers any events held for `label` while it was hidden.
pub fn flush_held(app: &App, label: &str) {
    let (Some(told), Some(view)) = (app.try_state::<OnScreen>(), app.view(label)) else {
        return;
    };

    for (event, payload) in told.take_held(label) {
        if let Err(e) = send(&view, event, &Arc::new(payload)) {
            log::warn!("flushing held events: {e}");
        }
    }
}

/// Sends `event` only to windows currently on screen; hidden windows drop it.
pub fn emit_only_shown(app: &App, event: &'static str, payload: impl Serialize) -> Result<()> {
    let views = app.views();
    if views.is_empty() {
        return Ok(());
    }

    let value = to_payload(payload)?;
    app.hear(event, &value);
    for view in views {
        if window_shown(app, &view) {
            send(&view, event, &value)?;
        }
    }

    Ok(())
}

/// Sends `event` to shown windows now, and keeps only the newest payload for
/// each hidden window until it shows again.
pub fn emit_latest(app: &App, event: &'static str, payload: impl Serialize) -> Result<()> {
    let views = app.views();
    if views.is_empty() {
        return Ok(());
    }

    let value = to_payload(payload)?;
    app.hear(event, &value);
    let told = app.try_state::<OnScreen>();
    for view in views {
        if window_shown(app, &view) {
            send(&view, event, &value)?;
        } else if let Some(told) = &told {
            told.hold_latest(view.label(), event, Value::clone(&value));
        }
    }

    Ok(())
}

/// Sends `event` to shown windows now, and coalesces by `key` for each hidden
/// window until it shows again.
pub fn emit_keyed(
    app: &App,
    event: &'static str,
    key: impl Into<String>,
    payload: impl Serialize,
) -> Result<()> {
    let views = app.views();
    if views.is_empty() {
        return Ok(());
    }

    let key = key.into();
    let value = to_payload(payload)?;
    app.hear(event, &value);
    let told = app.try_state::<OnScreen>();
    for view in views {
        if window_shown(app, &view) {
            send(&view, event, &value)?;
        } else if let Some(told) = &told {
            told.hold_keyed(view.label(), event, key.clone(), Value::clone(&value));
        }
    }

    Ok(())
}

/// Sends `event` to shown windows now, and queues each transition in order for
/// hidden windows until they show again.
pub fn emit_queued(app: &App, event: &'static str, payload: impl Serialize) -> Result<()> {
    let views = app.views();
    if views.is_empty() {
        return Ok(());
    }

    let value = to_payload(payload)?;
    app.hear(event, &value);
    let told = app.try_state::<OnScreen>();
    for view in views {
        if window_shown(app, &view) {
            send(&view, event, &value)?;
        } else if let Some(told) = &told {
            told.hold_queued(view.label(), event, Value::clone(&value));
        }
    }

    Ok(())
}

/// Sends `event` only to the windows in `holders`: immediately to shown ones,
/// and coalesced by `key` for hidden ones.
pub fn emit_to_holders<'a>(
    app: &App,
    holders: impl IntoIterator<Item = &'a str>,
    event: &'static str,
    key: impl Into<String>,
    payload: impl Serialize,
) -> Result<()> {
    let holders: Vec<&str> = holders.into_iter().collect();
    if holders.is_empty() {
        return Ok(());
    }

    let key = key.into();
    let value = to_payload(payload)?;
    app.hear(event, &value);
    let told = app.try_state::<OnScreen>();
    for holder in holders {
        let Some(view) = app.view(holder) else {
            continue;
        };

        if window_shown(app, &view) {
            send(&view, event, &value)?;
        } else if let Some(told) = &told {
            told.hold_keyed(holder, event, key.clone(), Value::clone(&value));
        }
    }

    Ok(())
}

#[cfg(test)]
#[path = "../tests/store_on_screen.rs"]
mod tests;
