//! The steers this window sent, so one can be taken back exactly. The node drops all of a
//! session's steers or none: the others go again behind it, each with its own pictures. Only a
//! steer this window sent can be taken, because the queue also holds queued prompts.

use super::{
    AppController, AppEvent, Inner, MACHINE_READ_LIMIT, ORDER_WAIT, order_with_steer_fallback,
};
use crate::state::{ImageAttachment, SendPromptRequest};
use anyhow::{Context, Result, anyhow};
use beep_mesh::machine::{open_agent, order, sessions};
use beep_proto::{SessionId, node::agent::Request};
use iroh::EndpointId;
use std::{
    collections::HashMap,
    sync::{Arc, MutexGuard, PoisonError},
};
use tokio::time::timeout;

/// How many sent steers are remembered.
const KEPT: usize = 64;

/// Machine and session.
type Key = (String, String);

/// A steer as the node lists it, with what was sent.
#[derive(Clone)]
struct Steer {
    form: String,
    words: String,
    images: Vec<ImageAttachment>,
}

/// A `DropSteers` under way, until the others are sent again.
struct Dropping {
    before: Vec<String>,
    /// The steers that stay, which go again.
    kept: Vec<Steer>,
    /// The entries of the list this window did not send. The node holds on to them.
    others: Vec<String>,
    /// The steers that go back in the field.
    edits: Vec<Steer>,
    resending: bool,
}

impl Dropping {
    fn expected(&self) -> Vec<String> {
        self.kept
            .iter()
            .map(|steer| steer.form.clone())
            .chain(self.others.iter().cloned())
            .collect()
    }
}

#[derive(Default)]
pub(super) struct Steers {
    sent: Vec<(Key, Steer)>,
    dropping: HashMap<Key, Dropping>,
}

impl Steers {
    fn record(&mut self, key: Key, steer: Steer) {
        self.sent.push((key, steer));
        if self.sent.len() > KEPT {
            self.sent.remove(0);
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

impl Inner {
    fn steers(&self) -> MutexGuard<'_, Steers> {
        self.steers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn record_steer(&self, request: &SendPromptRequest) {
        let words = request.text.trim().to_owned();
        let steer = Steer {
            form: listed(&words, &request.images),
            words,
            images: request.images.clone(),
        };
        let key = (request.machine_id.clone(), request.session_id.clone());
        self.steers().record(key, steer);
    }

    /// Forgets a steer the machine refused.
    pub(super) fn forget_steer(&self, request: &SendPromptRequest) {
        let key = (request.machine_id.clone(), request.session_id.clone());
        let form = listed(request.text.trim(), &request.images);
        let mut steers = self.steers();
        if let Some(at) = steers
            .sent
            .iter()
            .rposition(|(of, steer)| *of == key && steer.form == form)
        {
            steers.sent.remove(at);
        }
    }

    /// The queue to show while the others go again: the node's list is short until they arrive.
    pub(super) fn shown_queue(&self, key: &Key, pushed: Vec<String>) -> Vec<String> {
        match self.steers().dropping.get(key) {
            Some(dropping) if dropping.resending => dropping.expected(),
            _ => pushed,
        }
    }

    fn queue_of(&self, key: &Key) -> Vec<String> {
        let snap = self.read_snapshot();
        snap.open_session
            .as_ref()
            .filter(|open| open.row.machine_id == key.0 && open.row.id == key.1)
            .map(|open| open.queued_messages.clone())
            .or_else(|| snap.queued_messages.get(key).cloned())
            .unwrap_or_default()
    }

    fn set_queue(&self, key: &Key, queue: Vec<String>) {
        {
            let mut snap = self.write_snapshot();
            if queue.is_empty() {
                snap.queued_messages_mut().remove(key);
            } else {
                snap.queued_messages_mut()
                    .insert(key.clone(), queue.clone());
            }
            snap.update_open_session_if(
                |open| open.row.machine_id == key.0 && open.row.id == key.1,
                |open| open.queued_messages = queue,
            );
        }

        self.sink.emit(AppEvent::SessionsChanged);
        self.sink.emit(AppEvent::TranscriptUpdated {
            machine_id: key.0.clone(),
            session_id: key.1.clone(),
        });
    }

    fn give_back(&self, key: &Key, edits: Vec<Steer>) {
        for steer in edits {
            self.sink.emit(AppEvent::SteerTaken(SendPromptRequest {
                machine_id: key.0.clone(),
                session_id: key.1.clone(),
                text: steer.words,
                images: steer.images,
            }));
        }
    }
}

impl AppController {
    /// Takes the queued message at `index` out; with `edit`, it comes back as
    /// [`AppEvent::SteerTaken`] once the node let go of it. False when this window did not
    /// send it, so it cannot be taken.
    pub fn take_queued_steer(
        &self,
        machine_id: &str,
        session_id: &str,
        index: usize,
        edit: bool,
    ) -> bool {
        let inner = &self.inner;
        let key = (machine_id.to_owned(), session_id.to_owned());
        let held = inner.queue_of(&key);
        let (waiting, queue) = {
            let mut steers = inner.steers();

            // A drop already under way takes this one along.
            if let Some(dropping) = steers.dropping.get_mut(&key) {
                if dropping.resending || index >= dropping.kept.len() {
                    return false;
                }
                let taken = dropping.kept.remove(index);
                if edit {
                    dropping.edits.push(taken);
                }
                let queue = dropping.expected();
                drop(steers);
                inner.set_queue(&key, queue);
                return true;
            }

            let mut own = steers.own(&key, &held);
            let Some(taken) = own.get_mut(index).and_then(Option::take) else {
                return false;
            };
            let others = held
                .iter()
                .enumerate()
                .filter(|&(at, _)| at != index && own[at].is_none())
                .map(|(_, form)| form.clone())
                .collect();
            let kept: Vec<Steer> = own.into_iter().flatten().collect();
            let waiting: Vec<String> = [&taken]
                .into_iter()
                .chain(&kept)
                .map(|steer| steer.form.clone())
                .collect();
            let dropping = Dropping {
                before: held,
                kept,
                others,
                edits: if edit { vec![taken] } else { Vec::new() },
                resending: false,
            };
            let queue = dropping.expected();
            steers.dropping.insert(key.clone(), dropping);
            (waiting, queue)
        };
        inner.set_queue(&key, queue);

        // The sample data has no node to ask.
        if inner.offline_preview {
            let dropping = inner.steers().dropping.remove(&key);
            if let Some(dropping) = dropping {
                inner.give_back(&key, dropping.edits);
            }
            return true;
        }

        let inner = Arc::clone(inner);
        let handle = self
            .inner
            .runtime
            .spawn(async move { take_live(inner, key, waiting).await });
        self.inner.track_task(handle.abort_handle());

        true
    }

    /// Takes the newest queued message this window sent back into the field.
    pub fn take_newest_steer(&self, machine_id: &str, session_id: &str) -> bool {
        let key = (machine_id.to_owned(), session_id.to_owned());
        let held = self.inner.queue_of(&key);
        let newest = {
            let steers = self.inner.steers();
            match steers.dropping.get(&key) {
                Some(dropping) => dropping.kept.len().checked_sub(1),
                None => steers.own(&key, &held).iter().rposition(Option::is_some),
            }
        };

        newest.is_some_and(|index| self.take_queued_steer(machine_id, session_id, index, true))
    }
}

async fn open_session(inner: &Inner, key: &Key) -> Result<beep_mesh::machine::Opened> {
    let core = inner.live_core().context("Mesh is not open yet.")?;
    let machine: EndpointId = key
        .0
        .parse()
        .with_context(|| format!("invalid machine id {}", key.0))?;
    let client = core.machines.client(machine).await?;
    let session = SessionId::from(key.1.as_str());
    let listed = timeout(MACHINE_READ_LIMIT, sessions::list_all(&client))
        .await
        .context("timed out listing sessions")??;
    let agent = listed
        .into_iter()
        .find(|info| info.id == session)
        .map(|info| info.agent)
        .ok_or_else(|| anyhow!("Session {} was not found on machine.", key.1))?;

    open_agent(&client, &agent, Request::Attach { session })
        .await
        .map_err(|error| anyhow!("{error:#}"))
}

async fn take_live(inner: Arc<Inner>, key: Key, waiting: Vec<String>) {
    let dropped: Result<_> = async {
        let mut opened = open_session(&inner, &key).await?;
        order(&mut opened, Request::DropSteers { waiting }, ORDER_WAIT)
            .await
            .map_err(|error| anyhow!("{error:#}"))?;
        Ok(opened)
    }
    .await;

    let mut opened = match dropped {
        Ok(opened) => opened,
        Err(error) => {
            let dropping = inner.steers().dropping.remove(&key);
            // A list the node sent since is newer than the one from before the click.
            if let Some(dropping) = dropping
                && inner.queue_of(&key) == dropping.expected()
            {
                inner.set_queue(&key, dropping.before);
            }
            let said = format!("{error:#}");
            inner.refused(if said.contains("unknown request") {
                "beep-node on that machine is too old to take a message back. Update it.".to_owned()
            } else {
                said
            });
            return;
        }
    };

    let (again, edits, queue) = {
        let mut steers = inner.steers();
        steers.sent.retain(|(of, _)| *of != key);
        let Some(dropping) = steers.dropping.get_mut(&key) else {
            return;
        };
        dropping.resending = true;
        (
            dropping.kept.clone(),
            std::mem::take(&mut dropping.edits),
            dropping.expected(),
        )
    };
    inner.set_queue(&key, queue);
    inner.give_back(&key, edits);

    for steer in again {
        let request = Request::Steer {
            text: steer.words.clone(),
            images: steer.images.iter().cloned().map(Into::into).collect(),
        };
        match order_with_steer_fallback(&mut opened, request).await {
            Ok(()) => inner.steers().record(key.clone(), steer),
            Err(error) => {
                inner.refused(format!("Could not send prompt: {error:#}"));
                inner.sink.emit(AppEvent::PromptRefused(SendPromptRequest {
                    machine_id: key.0.clone(),
                    session_id: key.1.clone(),
                    text: steer.words,
                    images: steer.images,
                }));
            }
        }
    }

    inner.steers().dropping.remove(&key);
    inner.ordered();
    inner.follow_if_ended(&key.0, &key.1);
}
