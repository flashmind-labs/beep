//! The steers this app sent, so one can be taken back exactly. The node drops all of a
//! session's steers or none: the others go again behind it, each with its own pictures. That
//! loses a steer another app sent, so none is taken while the queue holds one.

use crate::state::{ImageAttachment, SendPromptRequest};
use std::{collections::HashMap, sync::Arc};
use tokio::sync::Notify;

/// How many sent steers are remembered.
const KEPT: usize = 64;

/// Machine and session.
pub(super) type Key = (String, String);

/// A steer as the node lists it, with what was sent.
#[derive(Clone)]
pub(super) struct Steer {
    form: String,
    pub(super) words: String,
    pub(super) images: Vec<ImageAttachment>,
}

/// A `DropSteers` under way, until the others are sent again.
struct Dropping {
    before: Vec<String>,
    /// The newest list the node sent meanwhile.
    pushed: Option<Vec<String>>,
    /// The steers that stay, which go again.
    kept: Vec<Steer>,
    /// The steers that go back in the field.
    edits: Vec<Steer>,
    /// What the node was asked to drop.
    dropped: Vec<String>,
    /// What was sent since, which waits for the take to end.
    later: Vec<String>,
    resending: bool,
}

impl Dropping {
    fn expected(&self) -> Vec<String> {
        self.kept
            .iter()
            .map(|steer| steer.form.clone())
            .chain(self.later.iter().cloned())
            .collect()
    }
}

/// What a take does.
pub(super) struct Take {
    /// The queue to show from now on.
    pub(super) queue: Vec<String>,
    /// What to drop on the node; `None` when a drop under way takes this one along.
    pub(super) waiting: Option<Vec<String>>,
}

#[derive(Default)]
pub(super) struct Steers {
    sent: Vec<(Key, Steer)>,
    dropping: HashMap<Key, Dropping>,
    ended: Arc<Notify>,
}

impl Steers {
    pub(super) fn record(&mut self, request: &SendPromptRequest) {
        let words = request.text.trim().to_owned();
        let steer = Steer {
            form: listed(&words, &request.images),
            words,
            images: request.images.clone(),
        };
        let key = key_of(request);
        if let Some(dropping) = self.dropping.get_mut(&key) {
            dropping.later.push(steer.form.clone());
        }
        self.keep(key, steer);
    }

    /// Whether a take of `key` is under way. What is sent meanwhile waits for `ended`, or the
    /// node would drop it along.
    pub(super) fn taking(&self, key: &Key) -> bool {
        self.dropping.contains_key(key)
    }

    pub(super) fn ended(&self) -> Arc<Notify> {
        self.ended.clone()
    }

    /// Whether the queue holds an entry another app sent beside this app's at `index`.
    pub(super) fn shares_queue(&self, key: &Key, held: &[String], index: usize) -> bool {
        let own = self.own(key, held);

        !self.taking(key)
            && own.get(index).is_some_and(Option::is_some)
            && own.iter().any(Option::is_none)
    }

    fn end(&mut self, key: &Key) -> Option<Dropping> {
        let dropping = self.dropping.remove(key);
        self.ended.notify_waiters();
        dropping
    }

    pub(super) fn keep(&mut self, key: Key, steer: Steer) {
        self.sent.push((key, steer));
        if self.sent.len() > KEPT {
            self.sent.remove(0);
        }
    }

    /// Forgets a steer the machine refused.
    pub(super) fn forget(&mut self, request: &SendPromptRequest) {
        let key = key_of(request);
        let form = listed(request.text.trim(), &request.images);
        if let Some(at) = self
            .sent
            .iter()
            .rposition(|(of, steer)| *of == key && steer.form == form)
        {
            self.sent.remove(at);
        }
    }

    /// Which entry of the queue `held` each sent steer is. Records beyond what the list holds
    /// were delivered, oldest first.
    fn own(&self, key: &Key, held: &[String]) -> Vec<Option<Steer>> {
        let mut own: Vec<Option<Steer>> = held.iter().map(|_| None).collect();
        for (_, steer) in self.sent.iter().rev().filter(|(of, _)| of == key) {
            if let Some(at) = (0..held.len())
                .rev()
                .find(|&at| own[at].is_none() && held[at] == steer.form)
            {
                own[at] = Some(steer.clone());
            }
        }

        own
    }

    /// The newest entry of `held` that can be taken.
    pub(super) fn newest(&self, key: &Key, held: &[String]) -> Option<usize> {
        match self.dropping.get(key) {
            Some(dropping) => dropping.kept.len().checked_sub(1),
            None => self.own(key, held).iter().rposition(Option::is_some),
        }
    }

    /// Takes the entry at `index` of the queue `held` out; `None` when this app did not send
    /// all of the queue.
    pub(super) fn take(
        &mut self,
        key: &Key,
        held: Vec<String>,
        index: usize,
        edit: bool,
    ) -> Option<Take> {
        if let Some(dropping) = self.dropping.get_mut(key) {
            if dropping.resending || index >= dropping.kept.len() {
                return None;
            }
            let taken = dropping.kept.remove(index);
            if edit {
                dropping.edits.push(taken);
            }
            return Some(Take {
                queue: dropping.expected(),
                waiting: None,
            });
        }

        let mut kept: Vec<Steer> = self.own(key, &held).into_iter().collect::<Option<_>>()?;
        if index >= kept.len() {
            return None;
        }
        let taken = kept.remove(index);
        let waiting: Vec<String> = [&taken]
            .into_iter()
            .chain(&kept)
            .map(|steer| steer.form.clone())
            .collect();
        let dropping = Dropping {
            before: held,
            pushed: None,
            kept,
            edits: if edit { vec![taken] } else { Vec::new() },
            dropped: waiting.clone(),
            later: Vec::new(),
            resending: false,
        };
        let queue = dropping.expected();
        self.dropping.insert(key.clone(), dropping);

        Some(Take {
            queue,
            waiting: Some(waiting),
        })
    }

    /// The queue to show for a list the node pushed. While a take is under way the node's list
    /// is behind: it still has the taken one, or not yet those sent again.
    pub(super) fn shown(&mut self, key: &Key, pushed: Vec<String>) -> Vec<String> {
        match self.dropping.get_mut(key) {
            Some(dropping) => {
                dropping.pushed = Some(pushed);
                dropping.expected()
            }
            None => pushed,
        }
    }

    /// Ends a refused take; the queue to show again.
    pub(super) fn refused(&mut self, key: &Key) -> Option<Vec<String>> {
        let dropping = self.end(key)?;
        let mut queue = dropping.pushed.unwrap_or(dropping.before);
        queue.extend(dropping.later);

        Some(queue)
    }

    /// Nobody knows whether the node dropped them: every steer goes back to the user.
    pub(super) fn lost(&mut self, key: &Key) -> Vec<Steer> {
        self.forget_dropped(key);
        self.end(key)
            .map(|dropping| dropping.edits.into_iter().chain(dropping.kept).collect())
            .unwrap_or_default()
    }

    fn forget_dropped(&mut self, key: &Key) {
        let dropped = self
            .dropping
            .get(key)
            .map(|dropping| dropping.dropped.clone())
            .unwrap_or_default();
        for form in dropped {
            if let Some(at) = self
                .sent
                .iter()
                .position(|(of, steer)| of == key && steer.form == form)
            {
                self.sent.remove(at);
            }
        }
    }

    /// The node dropped them: the steers to send again and those for the field. The take stays
    /// under way until [`Steers::finish`].
    pub(super) fn dropped(&mut self, key: &Key) -> Option<(Vec<Steer>, Vec<Steer>)> {
        self.forget_dropped(key);
        let dropping = self.dropping.get_mut(key)?;
        dropping.resending = true;

        Some((dropping.kept.clone(), std::mem::take(&mut dropping.edits)))
    }

    /// Ends the take; the steers for the field that [`Steers::dropped`] has not given out.
    pub(super) fn finish(&mut self, key: &Key) -> Vec<Steer> {
        self.end(key)
            .map(|dropping| dropping.edits)
            .unwrap_or_default()
    }
}

pub(super) fn key_of(request: &SendPromptRequest) -> Key {
    (request.machine_id.clone(), request.session_id.clone())
}

/// What the node lists for a message: its words, then a line per picture.
pub(super) fn listed(text: &str, images: &[ImageAttachment]) -> String {
    Some(text.to_owned())
        .into_iter()
        .chain(
            images
                .iter()
                .map(|image| format!("[Image: {}]", image.name)),
        )
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
#[path = "../tests/controller_steers.rs"]
mod tests;
