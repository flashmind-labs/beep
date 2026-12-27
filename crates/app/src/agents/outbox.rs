//! Messages for a session whose machine cannot be reached, kept on this
//! device until it can. Every message to a mesh session goes through here,
//! so one session's messages leave in the order typed: one waits behind an
//! unsent one even while the link is up. The message the user just sent is
//! answered by its first try, or at once when older ones wait for the
//! machine; one that waits is shown in the session's queue in every window.
//! Each session with waiting messages has one flusher, which sends them once
//! the fleet sees the machine online. The outbox is a folder in the app data
//! folder: the messages in one file, each image in its own, written by the
//! outbox's own thread.

use crate::host::{App, State, View};
use crate::store::lock;
use crate::{
    agents::{
        kept_folder::{KeptFolder, KeptImage, PastedImage, Write, forget_images, image_writes},
        kept_transcripts::SessionKey,
        steering::{Steer, SteerError, dispatch, sent},
        uploads::{MAX_FILE_BYTES, Target, Uploads},
    },
    error::{DesktopError, Result},
    fleet::{
        Fleet, agents as direct, alerts,
        asked::{BEFORE_STOP_ALL, ORDER_LIMIT, READ_LIMIT, newer_than},
        events::Events,
        session_lists::SessionRow,
        session_mirror::{SessionMirror, closed},
    },
};
use base64::{Engine, engine::general_purpose::STANDARD};
use beep_mesh::RETRY;
use beep_proto::SessionId;
use beep_proto::{
    AgentEntry, AgentEntryKind, AgentNoticeKey, AgentSteer, ApiError, GetAgentSession, ModelId,
    ResumeAgentSession,
    node::agent::{Effort, Request as AgentRequest, SessionDevice},
    node::events::{CallReply, Operation},
};
use iroh::EndpointId;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::runtime::Handle;
use tokio::{
    sync::oneshot,
    time::{sleep, timeout},
};
use uuid::Uuid;

/// The event every window hears when a session's outbox changes.
const CHANGED: &str = "outbox-changed";
/// How many entries a check after a dropped send reads.
const CHECK_LAST: u32 = 60;
/// How long a session order waits for a healthy local/fast node before handing
/// off to the session's background actor so a degraded link never stalls the UI.
const ANSWER_WAIT: Duration = Duration::from_millis(250);
/// How long transient interrupt orders (`Cancel`, `StopAll`, `StopTask`) stay queued if
/// a machine remains unreachable.
const ORDER_TTL: Duration = Duration::from_secs(60);
/// The bytes of a file one upload call carries, about: its base64 text is cut at
/// a multiple of four characters.
const UPLOAD_PART: usize = 2 * 1024 * 1024;
const PART_CHARS: usize = UPLOAD_PART / 3 * 4;

/// How a message goes to the session: a prompt for its next turn, or a
/// message for the running turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    Prompt,
    Steer,
}

/// Where a kept message is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Stage {
    /// Not sent yet: behind another message, or its machine could not be reached.
    Waiting,
    /// Its words are kept, and its files are still being read by the window that sent
    /// it: nothing behind it goes before they arrive.
    Reading,
    Sending,
    /// The machine refused it; it stays until the user edits or removes it.
    Failed {
        reason: String,
    },
}

/// What the window saw of the session when it sent a message, so a check
/// after a dropped send counts only what came after.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    /// Entries in the session's log: those before the page and on it.
    pub(crate) entries: u64,
    /// The messages the session held for its turn.
    pub(crate) queued: Vec<String>,
}

/// Files a message uploads to its session's machine before it goes, as the
/// window hands them over, and the paths it mentions without uploading. The
/// message's text then holds only what was typed: the mentions are added once
/// the files are there and have their paths.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Attach {
    /// The session's folder.
    pub root: String,
    pub files: Vec<PastedImage>,
    #[serde(default)]
    pub mentions: Vec<String>,
    /// Set when the window is still reading the files: the message is kept with its words
    /// now, and `outbox_attach` with this token completes it.
    #[serde(default)]
    pub reading: Option<String>,
}

/// Why a message fails whose files were still being read when Beep quit.
const READING_LOST: &str = "Beep quit while its files were read. Edit it to get its words back, \
     then add the pictures again.";

/// Why a message fails whose window closed or reloaded while it read the files.
const READING_CLOSED: &str = "The page closed while its files were read. Edit it to get its words back, then add the \
     pictures again.";

/// Why a message fails that was resuming its session when Beep quit.
const RESUME_DOUBT: &str =
    "The session may have resumed before Beep quit. Check the session list, then send again.";

/// A session's model and thinking picks, applied once it runs again.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pick {
    #[serde(default)]
    pub(crate) model: Option<ModelId>,
    #[serde(default)]
    pub(crate) effort: Option<Effort>,
    #[serde(default)]
    pub(crate) fast: Option<bool>,
}

/// A message to a session that ended: it resumes first, once however many
/// messages wait for it, and the messages go on in the session that resumes.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Resume {
    /// The model a Codex session resumes on.
    #[serde(default)]
    pub(crate) model: Option<ModelId>,
    /// What to apply to the resumed session before the message.
    #[serde(default)]
    pub(crate) pick: Option<Pick>,
    /// The session is running again; what is left is its pick.
    #[serde(default)]
    pub(crate) resumed: bool,
}

/// What a window read for a message it handed over with its files still unread.
#[derive(Debug, Deserialize)]
pub struct Read {
    text: String,
    #[serde(default)]
    images: Vec<PastedImage>,
    #[serde(default)]
    files: Vec<PastedImage>,
    #[serde(default)]
    mentions: Vec<String>,
    #[serde(default)]
    root: String,
}

/// A message as a window hands it to the outbox.
pub(crate) struct Draft {
    pub(crate) how: Kind,
    pub(crate) text: String,
    pub(crate) images: Vec<PastedImage>,
    /// Files to upload first, already kept: a whole file is copied before the lock, not under it.
    pub(crate) files: Vec<KeptImage>,
    pub(crate) root: String,
    pub(crate) mentions: Vec<String>,
    pub(crate) resume: Option<Resume>,
    pub(crate) seen: Option<Seen>,
    pub(crate) reading: Option<String>,
    /// The window that sends it, which is the one that reads its files.
    pub(crate) window: String,
}

/// One message kept for a session.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Message {
    pub(crate) id: u64,
    pub(crate) machine_id: String,
    pub(crate) agent: String,
    pub(crate) session: SessionId,
    pub(crate) how: Kind,
    pub(crate) text: String,
    pub(crate) images: Vec<KeptImage>,
    /// Files still to upload, kept like the images; none once they are there.
    #[serde(default)]
    pub(crate) files: Vec<KeptImage>,
    /// The session's folder, where the files go.
    #[serde(default)]
    pub(crate) root: String,
    /// Paths to mention after the uploaded files' own.
    #[serde(default)]
    pub(crate) mentions: Vec<String>,
    /// Its session ended: it resumes before the message goes.
    #[serde(default)]
    pub(crate) resume: Option<Resume>,
    /// The session this one went on from, when its session was resumed for a message: kept
    /// so that after a restart an order or a read for the ended session still finds this one.
    #[serde(default)]
    pub(crate) resumed_from: Option<SessionId>,
    pub(crate) state: Stage,
    /// A send of it may have reached the machine before the link dropped,
    /// so the session is read before it is sent again.
    pub(crate) unsure: bool,
    #[serde(default)]
    pub(crate) seen: Option<Seen>,
    /// The token its window completes it with while its files are read.
    #[serde(default)]
    pub(crate) reading: Option<String>,
    /// The window that reads them: tokens are its own. Not kept, as a message still being
    /// read at the next start fails.
    #[serde(skip)]
    pub(crate) window: String,
    /// Copies of this message already present in the session (from `start` on) or queued
    /// ahead of it when it was finalized, so it still settles if entry indices shift downward.
    #[serde(skip)]
    pub(crate) prior_copies: Option<(u64, usize)>,
    /// A push of the session already listed this message while its send RPC was in flight,
    /// so `hand_over` leaves no `sent` row behind.
    #[serde(skip)]
    pub(crate) settled: bool,
}

impl Message {
    fn key(&self) -> SessionKey {
        SessionKey {
            machine_id: self.machine_id.clone(),
            agent: self.agent.clone(),
            session: self.session.clone(),
        }
    }

    fn steer(&self) -> Steer {
        let text = self.text.clone();
        let images = self.images.iter().cloned().map(Into::into).collect();
        match self.how {
            Kind::Prompt => Steer::Prompt { text, images },
            Kind::Steer => Steer::InTurn { text, images },
        }
    }

    fn row(&self) -> Row {
        let (state, reason) = match &self.state {
            Stage::Waiting => ("waiting", None),
            Stage::Reading => ("reading", None),
            Stage::Sending if self.resume.as_ref().is_some_and(|r| !r.resumed) => {
                ("resuming", None)
            }
            Stage::Sending if !self.files.is_empty() => ("uploading", None),
            Stage::Sending => ("sending", None),
            Stage::Failed { reason } => ("failed", Some(reason.clone())),
        };
        Row {
            id: self.id,
            how: self.how,
            text: self.text.clone(),
            images: self
                .images
                .iter()
                .chain(&self.files)
                .map(|image| image.name.clone())
                .collect(),
            state,
            reason,
            keys: Vec::new(),
        }
    }

    /// Nothing to send but the resume of its session: a menu action, since no message of the
    /// field is ever empty.
    fn bare(&self) -> bool {
        self.text.is_empty()
            && self.images.is_empty()
            && self.files.is_empty()
            && self.mentions.is_empty()
    }

    /// Nothing of it has gone: its session is still to resume and its files to upload.
    fn untouched(&self) -> bool {
        self.files.is_empty() && self.resume.is_none()
    }

    fn taken(self) -> Taken {
        Taken {
            text: self.text,
            images: self.images.into_iter().map(Into::into).collect(),
            files: self.files.into_iter().map(Into::into).collect(),
            mentions: self.mentions,
        }
    }
}

/// A kept message as the windows show it, without its image data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Row {
    pub(crate) id: u64,
    pub(crate) how: Kind,
    pub(crate) text: String,
    pub(crate) images: Vec<String>,
    /// "waiting", "reading", "resuming", "uploading", "sending", "sent" or "failed". A sent row stays
    /// until the session's own push lists the message.
    pub(crate) state: &'static str,
    pub(crate) reason: Option<String>,
    /// For a row in `Changed.sent`: the keys the machine gave its images.
    pub(crate) keys: Vec<String>,
}

/// The most sessions whose last push is kept.
const MAX_HEARD: usize = 64;

/// How many newest entries `Heard` retains per session, matching the node's follow window.
const MAX_HEARD_WINDOW: u64 = 1000;

/// The most `sent` rows kept for sessions no window follows.
const MAX_DELIVERED: usize = 16;

/// What the last push of a followed session showed: its entry count, queued steers,
/// and the user/question entries seen from `start` on.
#[derive(Clone, Debug, Default)]
struct Heard {
    seen: Seen,
    initialized: bool,
    start: u64,
    entries: Vec<(u64, AgentEntry)>,
}

impl Heard {
    fn update(&mut self, retained_start: u64, log: &Log, shrank: bool) {
        let log_end = log
            .earlier
            .saturating_add(u64::try_from(log.entries.len()).unwrap_or(u64::MAX));

        if shrank || !self.initialized {
            self.initialized = true;
            self.start = retained_start.min(log.earlier);
            self.entries.clear();
        } else {
            self.start = self.start.min(retained_start).min(log.earlier);
            self.entries.retain(|(pos, _)| *pos < log.earlier);
        }

        for (offset, entry) in log.entries.iter().enumerate() {
            if matches!(
                entry.kind,
                AgentEntryKind::User {} | AgentEntryKind::Question {}
            ) && let Some(pos) = u64::try_from(offset)
                .ok()
                .and_then(|o| log.earlier.checked_add(o))
            {
                self.entries.push((
                    pos,
                    AgentEntry {
                        kind: entry.kind,
                        text: entry.text.clone(),
                        tool: None,
                        sent_at: None,
                    },
                ));
            }
        }

        let floor = log_end.saturating_sub(MAX_HEARD_WINDOW);
        if self.start < floor {
            self.start = floor;
            self.entries.retain(|(pos, _)| *pos >= floor);
        }

        self.seen = Seen {
            entries: log_end,
            queued: log.queued.to_vec(),
        };
    }

    fn matches(&self, message: &Message) -> usize {
        let form = queued_form(message);
        let in_queued = self.seen.queued.iter().filter(|m| **m == form).count();
        let in_entries = self
            .entries
            .iter()
            .filter(|(_, entry)| lists(entry, message))
            .count();
        in_queued + in_entries
    }
}

/// What a session's outbox holds now, and the kept messages that went to
/// the machine since it last changed.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Changed {
    /// Taken under the outbox lock: the window draws the rows of the highest it has seen.
    pub(crate) revision: u64,
    pub(crate) machine_id: String,
    pub(crate) agent: String,
    pub(crate) session: SessionId,
    pub(crate) rows: Vec<Row>,
    pub(crate) sent: Vec<Row>,
    /// The session that goes on from this one, which ended and was resumed:
    /// the windows showing this one open it.
    pub(crate) resumed: Option<SessionRow>,
    /// The pick the message that resumed it asked for, which the session runs on.
    pub(crate) pick: Option<Pick>,
    /// The files that just reached the machine, and where.
    pub(crate) uploaded: Vec<Uploaded>,
}

/// What `outbox_list` answers: the rows, and the revision they are as of.
#[derive(Debug, Serialize)]
pub struct Listed {
    pub(crate) revision: u64,
    /// The session the rows are of: the one asked for, or the one it was resumed as.
    pub(crate) session: SessionId,
    pub(crate) rows: Vec<Row>,
}

/// A file of a message, on the machine at `path`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Uploaded {
    pub(crate) name: String,
    pub(crate) path: String,
}

/// A non-message session control action or question answer handled by the session actor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OrderKind {
    Configure {
        model: Option<ModelId>,
        effort: Option<Effort>,
        fast: Option<bool>,
    },
    Mode {
        mode: String,
    },
    Device {
        device: Option<SessionDevice>,
    },
    Cancel,
    StopAll,
    Close,
    StopTask {
        task: String,
    },
    Answer {
        question: u32,
        reply: String,
    },
}

impl OrderKind {
    /// Whether it goes out while a message of its session resumes or uploads.
    fn urgent(&self) -> bool {
        matches!(
            self,
            Self::Cancel
                | Self::StopAll
                | Self::StopTask { .. }
                | Self::Close
                | Self::Answer { .. }
        )
    }

    fn ttl(&self) -> Option<Duration> {
        match self {
            Self::Cancel | Self::StopAll | Self::StopTask { .. } => Some(ORDER_TTL),
            Self::Configure { .. }
            | Self::Mode { .. }
            | Self::Device { .. }
            | Self::Close
            | Self::Answer { .. } => None,
        }
    }
}

/// One transient control order queued for a session in memory.
#[derive(Clone, Debug)]
pub(crate) struct Order {
    pub(crate) id: u64,
    pub(crate) key: SessionKey,
    pub(crate) kind: OrderKind,
    pub(crate) sending: bool,
    pub(crate) deadline: Option<Instant>,
}

/// Outcome of submitting an [`Order`] to the session actor.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum OrderAnswer {
    Sent,
    Queued,
    Refused(String),
}

/// Next unit of work for a session's actor, in causal `id` order.
#[derive(Clone, Debug)]
pub(crate) enum Step {
    Order(Order),
    Message(Box<Message>),
}

/// The kept messages, transient session orders, and what is being done with them.
#[derive(Default)]
pub(crate) struct Held {
    messages: Vec<Message>,
    orders: Vec<Order>,
    next: u64,
    /// Sessions whose flusher runs.
    flushing: HashSet<SessionKey>,
    /// Sessions whose urgent lane runs: it sends their urgent orders while their
    /// flusher is held up by a resume or an upload.
    urgent: HashSet<SessionKey>,
    /// Where a session that was resumed went on: a window that has not
    /// opened that yet still sends to the old one, and is sent on.
    redirects: HashMap<SessionKey, SessionKey>,
    /// Callers waiting briefly on an order's first try.
    order_replies: HashMap<u64, oneshot::Sender<OrderAnswer>>,
    /// Folder changes not yet handed to the writer, and whether the
    /// messages' file changed.
    writes: Vec<Write>,
    dirty: bool,
    /// The last revision a `Changed` took.
    revision: u64,
    /// Messages the machine took, shown as `sent` rows until a push of their session
    /// lists them. Kept in memory only: a restart has nothing left to show.
    delivered: Vec<Message>,
    /// What the last push of each followed session showed: the `seen` of a message whose
    /// window passed none, and the user/question entries already present before a push.
    heard: HashMap<SessionKey, Heard>,
}

impl Held {
    fn from_messages(mut messages: Vec<Message>) -> Self {
        // What was being read is lost: with no words either, there is nothing to give back.
        // Its resume has not started, so the next one waiting for its session takes it.
        let unread: Vec<(SessionKey, Option<Resume>)> = messages
            .iter()
            .filter(|m| m.state == Stage::Reading)
            .map(|m| (m.key(), m.resume.clone()))
            .collect();
        messages.retain(|m| m.state != Stage::Reading || !m.bare());

        let next = messages.iter().map(|m| m.id).max().map_or(0, |id| id + 1);
        let redirects = messages
            .iter()
            .filter_map(|m| {
                let from = SessionKey {
                    session: m.resumed_from.clone()?,
                    ..m.key()
                };
                Some((from, m.key()))
            })
            .collect();
        let mut held = Self {
            messages,
            next,
            redirects,
            ..Self::default()
        };
        for message in &mut held.messages {
            if message.state == Stage::Reading {
                message.state = Stage::Failed {
                    reason: READING_LOST.into(),
                };
            }
        }
        for (key, resume) in unread {
            held.hand_on_resume(&key, resume);
        }

        let mut doubtful: Vec<SessionKey> = Vec::new();
        for message in &mut held.messages {
            if message.state == Stage::Sending
                && message.resume.as_ref().is_some_and(|r| !r.resumed)
            {
                message.state = Stage::Failed {
                    reason: RESUME_DOUBT.into(),
                };
                doubtful.push(message.key());
            }
        }
        for message in &mut held.messages {
            if message.state == Stage::Waiting && doubtful.contains(&message.key()) {
                message.state = Stage::Failed {
                    reason: RESUME_DOUBT.into(),
                };
            } else if matches!(message.state, Stage::Waiting | Stage::Sending) {
                message.state = Stage::Waiting;
                message.unsure = message.untouched();
            }
        }

        held
    }

    /// Keeps a message for `key`; true when its session needs a flusher
    /// started. A message behind others waiting for the machine is answered
    /// at once: it waits too.
    pub(crate) fn push(&mut self, key: &SessionKey, draft: Draft) -> (u64, bool) {
        let resolved = self.resolve(key);
        let bare = draft.text.is_empty()
            && draft.images.is_empty()
            && draft.files.is_empty()
            && draft.mentions.is_empty()
            && draft.reading.is_none();

        if bare {
            if let Some(existing) = self.messages.iter().find(|m| {
                m.key() == resolved
                    && !matches!(m.state, Stage::Failed { .. })
                    && m.resume.is_some()
            }) {
                return (existing.id, self.flushing.insert(resolved));
            }
            if resolved != *key {
                let fallback = self
                    .messages
                    .iter()
                    .rev()
                    .find(|m| m.key() == resolved)
                    .map_or(self.next, |m| m.id);
                return (fallback, false);
            }
        }

        let stale_bare: Vec<u64> = self
            .messages
            .iter()
            .filter(|m| m.key() == resolved && m.bare() && matches!(m.state, Stage::Failed { .. }))
            .map(|m| m.id)
            .collect();
        for id in stale_bare {
            self.remove(id);
        }

        // One resume however many messages wait: a message behind another
        // that resumes, or to a session already resumed, never does.
        let resume = draft
            .resume
            .filter(|_| resolved == *key && !self.resuming(key));
        let key = &resolved;
        let seen = draft
            .seen
            .or_else(|| self.heard.get(key).map(|heard| heard.seen.clone()));
        let id = self.next;
        self.next += 1;
        let images: Vec<KeptImage> = draft.images.into_iter().map(Into::into).collect();

        self.writes.extend(image_writes(id, &images));
        let files = draft.files;
        self.writes.extend(image_writes(files_id(id), &files));

        let mut message = Message {
            id,
            machine_id: key.machine_id.clone(),
            agent: key.agent.clone(),
            session: key.session.clone(),
            how: draft.how,
            text: draft.text,
            images,
            files,
            root: draft.root,
            mentions: draft.mentions,
            resume,
            resumed_from: None,
            state: if draft.reading.is_some() {
                Stage::Reading
            } else {
                Stage::Waiting
            },
            unsure: false,
            seen,
            reading: draft.reading,
            window: draft.window,
            prior_copies: None,
            settled: false,
        };
        if message.state == Stage::Waiting && message.files.is_empty() {
            message.prior_copies = self.prior_copies_for(key, &message);
        }
        self.messages.push(message);
        self.dirty = true;

        (id, self.flushing.insert(key.clone()))
    }

    /// How many copies of `message` already exist in the session's heard window or
    /// are waiting/delivered ahead of it.
    fn prior_copies_for(&self, key: &SessionKey, message: &Message) -> Option<(u64, usize)> {
        let heard = self.heard.get(key)?;
        if !heard.initialized {
            return None;
        }
        let in_log = heard.matches(message);
        let in_flight = self
            .messages
            .iter()
            .chain(&self.delivered)
            .filter(|m| {
                m.key() == *key
                    && m.id < message.id
                    && !matches!(m.state, Stage::Failed { .. })
                    && same_message_text(m, message)
            })
            .count();
        Some((heard.start, in_log + in_flight))
    }

    /// Adjusts `prior_copies` on later messages of `key` when an unsent message leaves
    /// or fails so it is no longer counted as ahead of them.
    fn uncount_prior(&mut self, key: &SessionKey, removed_id: u64, text: &str) {
        let trimmed = text.trim();
        for message in self
            .messages
            .iter_mut()
            .chain(&mut self.delivered)
            .filter(|m| m.key() == *key && m.id > removed_id && m.text.trim() == trimmed)
        {
            if let Some((_, count)) = &mut message.prior_copies {
                *count = count.saturating_sub(1);
            }
        }
    }

    /// The session `key` went on in, if it was resumed.
    pub(crate) fn resolve(&self, key: &SessionKey) -> SessionKey {
        let mut key = key;

        // A chain ends where a session was not resumed; bounded in case of a loop.
        for _ in 0..self.redirects.len() {
            match self.redirects.get(key) {
                Some(next) => key = next,
                None => break,
            }
        }

        key.clone()
    }

    /// The resume of a message that left the queue without resuming goes to the
    /// next one waiting for the same session, unless another still carries one.
    fn hand_on_resume(&mut self, key: &SessionKey, resume: Option<Resume>) {
        let Some(resume) = resume.filter(|r| !r.resumed) else {
            return;
        };

        if self.resuming(key) {
            return;
        }

        if let Some(next) = self
            .messages
            .iter_mut()
            .find(|m| m.key() == *key && m.state == Stage::Waiting && m.resume.is_none())
        {
            next.resume = Some(resume);
            self.dirty = true;
        }
    }

    /// The outcome of message `id`'s resume is not known: it and every message
    /// waiting for its session fail with `reason`, so none goes to a session that
    /// ended or resumes it a second time.
    pub(crate) fn uncertain(&mut self, id: u64, reason: String) -> Option<Changed> {
        let key = self.messages.iter().find(|m| m.id == id)?.key();
        let ids: Vec<u64> = self
            .messages
            .iter()
            .filter(|m| m.key() == key && (m.id == id || m.state == Stage::Waiting))
            .map(|m| m.id)
            .collect();

        for id in ids {
            let uncount = self
                .messages
                .iter_mut()
                .find(|m| m.id == id)
                .and_then(|message| {
                    let was_active = !matches!(message.state, Stage::Failed { .. });
                    message.state = Stage::Failed {
                        reason: reason.clone(),
                    };
                    message.settled = false;
                    was_active.then(|| message.text.clone())
                });
            if let Some(text) = uncount {
                self.uncount_prior(&key, id, &text);
            }
        }

        self.dirty = true;
        Some(self.changed(&key))
    }

    /// Whether a message of `key` still to be sent resumes its session.
    fn resuming(&self, key: &SessionKey) -> bool {
        self.messages.iter().any(|m| {
            m.key() == *key
                && !matches!(m.state, Stage::Failed { .. })
                && m.resume.as_ref().is_some_and(|r| !r.resumed)
        })
    }

    /// Enqueues or coalesces a control `Order` for `key`, ordered with any queued messages.
    pub(crate) fn push_order(
        &mut self,
        key: &SessionKey,
        kind: OrderKind,
        now: Instant,
        reply: Option<oneshot::Sender<OrderAnswer>>,
    ) -> (u64, Option<Changed>, bool) {
        let outbox_changed = None;
        let after_message = self
            .messages
            .iter()
            .filter(|m| m.key() == *key && m.state == Stage::Waiting)
            .map(|m| m.id)
            .max();

        let coalesced = match &kind {
            OrderKind::Configure {
                model,
                effort,
                fast,
            } => self
                .orders
                .iter_mut()
                .find(|o| {
                    o.key == *key
                        && !o.sending
                        && after_message.is_none_or(|mid| o.id > mid)
                        && matches!(o.kind, OrderKind::Configure { .. })
                })
                .map(|existing| {
                    if let OrderKind::Configure {
                        model: prev_model,
                        effort: prev_effort,
                        fast: prev_fast,
                    } = &mut existing.kind
                    {
                        if model.is_some() {
                            *prev_model = model.clone();
                        }
                        if effort.is_some() {
                            *prev_effort = *effort;
                        }
                        if fast.is_some() {
                            *prev_fast = *fast;
                        }
                    }
                    existing.id
                }),
            OrderKind::Mode { .. } | OrderKind::Device { .. } => self
                .orders
                .iter_mut()
                .find(|o| {
                    o.key == *key
                        && !o.sending
                        && after_message.is_none_or(|mid| o.id > mid)
                        && std::mem::discriminant(&o.kind) == std::mem::discriminant(&kind)
                })
                .map(|existing| {
                    existing.kind = kind.clone();
                    existing.id
                }),
            OrderKind::Answer { question, .. } => self
                .orders
                .iter_mut()
                .find(|o| {
                    o.key == *key
                        && !o.sending
                        && matches!(o.kind, OrderKind::Answer { question: q, .. } if q == *question)
                })
                .map(|existing| {
                    existing.kind = kind.clone();
                    existing.id
                }),
            OrderKind::StopAll | OrderKind::Close => {
                let close = matches!(kind, OrderKind::Close);
                let drop_ids: Vec<u64> = self
                    .orders
                    .iter()
                    .filter(|o| {
                        o.key == *key
                            && !o.sending
                            && (close || matches!(o.kind, OrderKind::Cancel | OrderKind::StopAll))
                    })
                    .map(|o| o.id)
                    .collect();
                for drop_id in drop_ids {
                    self.remove_order(drop_id, OrderAnswer::Queued);
                }
                None
            }
            OrderKind::Cancel | OrderKind::StopTask { .. } => None,
        };
        if let Some(id) = coalesced {
            self.replace_order_reply(id, reply, false);
            return (id, None, self.flushing.insert(key.clone()));
        }

        let stuck = self.is_stuck(key);
        let id = self.next;
        self.next += 1;
        let deadline = kind.ttl().map(|ttl| now + ttl);
        self.orders.push(Order {
            id,
            key: key.clone(),
            kind,
            sending: false,
            deadline,
        });
        self.replace_order_reply(id, reply, stuck);

        (id, outbox_changed, self.flushing.insert(key.clone()))
    }

    /// Whether a message or an order of `key` waits for its machine, so a new order waits too.
    fn is_stuck(&self, key: &SessionKey) -> bool {
        self.messages
            .iter()
            .any(|m| m.key() == *key && m.state == Stage::Waiting)
            || self
                .orders
                .iter()
                .any(|o| o.key == *key && !o.sending && !self.order_replies.contains_key(&o.id))
    }

    fn replace_order_reply(
        &mut self,
        id: u64,
        reply: Option<oneshot::Sender<OrderAnswer>>,
        stuck: bool,
    ) {
        if let Some(prev) = self.order_replies.remove(&id) {
            let _ = prev.send(OrderAnswer::Queued);
        }

        if let Some(reply) = reply {
            if stuck {
                let _ = reply.send(OrderAnswer::Queued);
            } else {
                self.order_replies.insert(id, reply);
            }
        }
    }

    fn remove_order(&mut self, id: u64, answer: OrderAnswer) {
        if let Some(at) = self.orders.iter().position(|o| o.id == id) {
            self.orders.remove(at);
        }

        if let Some(waiter) = self.order_replies.remove(&id) {
            let _ = waiter.send(answer);
        }
    }

    /// Next order or message for `key` in `id` order; `None` ends its flusher.
    pub(crate) fn begin_step(&mut self, key: &SessionKey, now: Instant) -> Option<Step> {
        self.expire(key, now);

        if let Some(close_id) = self
            .orders
            .iter()
            .find(|o| o.key == *key && !o.sending && matches!(o.kind, OrderKind::Close))
            .map(|o| o.id)
        {
            return self.begin_order(close_id).map(Step::Order);
        }

        let order_id = self
            .orders
            .iter()
            .find(|o| o.key == *key && !o.sending)
            .map(|o| o.id);
        let msg_id = self.next_to_send(key);

        match (order_id, msg_id) {
            (Some(oid), Some(mid)) if oid < mid => self.begin_order(oid).map(Step::Order),
            (Some(oid), None) => self.begin_order(oid).map(Step::Order),
            (_, Some(_)) => self
                .begin(key)
                .map(|message| Step::Message(Box::new(message))),
            (None, None) => {
                self.flushing.remove(key);
                None
            }
        }
    }

    /// The oldest message of `key` to send. One whose files are still read holds back those
    /// behind it, so they go in the order typed.
    fn next_to_send(&self, key: &SessionKey) -> Option<u64> {
        self.messages
            .iter()
            .filter(|m| m.key() == *key)
            .find(|m| matches!(m.state, Stage::Waiting | Stage::Reading))
            .filter(|m| m.state == Stage::Waiting)
            .map(|m| m.id)
    }

    /// Drops the orders of `key` that waited out their time: a Stop pressed long ago
    /// must not stop a turn started since.
    fn expire(&mut self, key: &SessionKey, now: Instant) {
        let expired: Vec<u64> = self
            .orders
            .iter()
            .filter(|o| o.key == *key && !o.sending && o.deadline.is_some_and(|d| now >= d))
            .map(|o| o.id)
            .collect();

        for id in expired {
            self.remove_order(id, OrderAnswer::Queued);
        }
    }

    /// Whether a message of `key` is uploading its files, or applying its picks, in the
    /// session it has: one still resuming has no final session yet, so the orders wait
    /// for `resumed` to move them.
    fn slow(&self, key: &SessionKey) -> bool {
        self.messages.iter().any(|m| {
            m.key() == *key
                && m.state == Stage::Sending
                && m.resume.as_ref().is_none_or(|r| r.resumed)
                && (m.resume.is_some() || !m.files.is_empty())
        })
    }

    /// Whether `key` needs an urgent lane started: an urgent order waits and
    /// its flusher is held up.
    pub(crate) fn start_urgent(&mut self, key: &SessionKey) -> bool {
        self.slow(key)
            && self
                .orders
                .iter()
                .any(|o| o.key == *key && !o.sending && o.kind.urgent())
            && self.urgent.insert(key.clone())
    }

    /// The oldest urgent order of `key`, while its flusher is held up; `None`
    /// ends the urgent lane, and the flusher takes what is left.
    pub(crate) fn begin_urgent(&mut self, key: &SessionKey, now: Instant) -> Option<Order> {
        let key = self.resolve(key);
        self.expire(&key, now);
        let id = self
            .orders
            .iter()
            .find(|o| o.key == key && !o.sending && o.kind.urgent())
            .map(|o| o.id)
            .filter(|_| self.slow(&key));

        match id {
            Some(id) => self.begin_order(id),
            None => {
                self.urgent.remove(&key);
                None
            }
        }
    }

    fn begin_order(&mut self, id: u64) -> Option<Order> {
        let order = self.orders.iter_mut().find(|o| o.id == id && !o.sending)?;
        order.sending = true;
        Some(order.clone())
    }

    pub(crate) fn order_sent(&mut self, id: u64) -> Option<Changed> {
        let sent = self
            .orders
            .iter()
            .find(|o| o.id == id)
            .map(|o| (o.key.clone(), o.kind.clone()));
        self.remove_order(id, OrderAnswer::Sent);
        let (key, kind) = sent?;
        let resuming = self.messages.iter().any(|m| {
            m.key() == key && m.resume.is_some() && !matches!(m.state, Stage::Failed { .. })
        });
        let dropped = match kind {
            // A closed session takes its undelivered messages with it, whatever they do now.
            OrderKind::Close => {
                let sent = self.forget_delivered(&key);
                self.drop_undelivered(&key, true) || sent
            }
            // A Stop while the session resumes is for what was just sent: it goes unsent.
            // Stop all also drops the steers the machine holds.
            // A plain Stop keeps the steers the node holds but clears its queued prompts, so no
            // later push lists a sent prompt: its row goes now.
            OrderKind::Cancel | OrderKind::StopAll => {
                let sent = if matches!(kind, OrderKind::StopAll) {
                    self.forget_delivered(&key)
                } else {
                    self.forget_delivered_prompts(&key)
                };
                (resuming && self.drop_undelivered(&key, false)) || sent
            }
            _ => false,
        };

        dropped.then(|| self.changed(&key))
    }

    /// Removes the messages of `key` that were not delivered, those being sent included:
    /// the flusher finds its message gone after its next await and stops. `failed` takes
    /// the ones kept with a reason too.
    fn drop_undelivered(&mut self, key: &SessionKey, failed: bool) -> bool {
        let ids: Vec<u64> = self
            .messages
            .iter()
            .filter(|m| m.key() == *key && (failed || !matches!(m.state, Stage::Failed { .. })))
            .map(|m| m.id)
            .collect();

        for id in &ids {
            if let Some(removed) = self.remove(*id)
                && !matches!(removed.state, Stage::Failed { .. })
            {
                self.uncount_prior(key, removed.id, &removed.text);
            }
        }

        !ids.is_empty()
    }

    /// Whether message `id` is still kept.
    pub(crate) fn holds(&self, id: u64) -> bool {
        self.messages.iter().any(|m| m.id == id)
    }

    pub(crate) fn order_wait(&mut self, id: u64, now: Instant) {
        let Some(key) = self
            .orders
            .iter()
            .find(|o| o.id == id)
            .map(|o| o.key.clone())
        else {
            return;
        };

        if let Some(order) = self.orders.iter_mut().find(|o| o.id == id) {
            if order.deadline.is_some_and(|d| now >= d) {
                self.remove_order(id, OrderAnswer::Queued);
            } else {
                order.sending = false;
            }
        }

        let order_ids: Vec<u64> = self
            .orders
            .iter()
            .filter(|o| o.key == key)
            .map(|o| o.id)
            .collect();

        for oid in order_ids {
            if let Some(waiter) = self.order_replies.remove(&oid) {
                let _ = waiter.send(OrderAnswer::Queued);
            }
        }
    }

    /// Removes a refused order; returns `true` if no foreground caller was still waiting.
    pub(crate) fn order_refused(&mut self, id: u64, reason: String) -> bool {
        if let Some(at) = self.orders.iter().position(|o| o.id == id) {
            self.orders.remove(at);
        }

        if let Some(waiter) = self.order_replies.remove(&id) {
            let _ = waiter.send(OrderAnswer::Refused(reason));
            false
        } else {
            true
        }
    }

    pub(crate) fn detach_order(&mut self, id: u64) {
        self.order_replies.remove(&id);
    }

    /// The oldest message of `key` to send, marked as sending; `None` ends
    /// its flusher.
    pub(crate) fn begin(&mut self, key: &SessionKey) -> Option<Message> {
        let Some(message) = self
            .next_to_send(key)
            .and_then(|id| self.messages.iter_mut().find(|m| m.id == id))
        else {
            self.flushing.remove(key);
            return None;
        };
        message.state = Stage::Sending;
        self.dirty = true;
        Some(message.clone())
    }

    /// The machine took message `id`: it goes.
    pub(crate) fn sent(&mut self, id: u64, keys: Vec<String>) -> Option<Changed> {
        self.hand_over(id, keys, true)
    }

    /// A read of the session shows the machine already had message `id`: it goes with no
    /// sent row, as no push is left to list it.
    pub(crate) fn found(&mut self, id: u64) -> Option<Changed> {
        self.hand_over(id, Vec::new(), false)
    }

    fn hand_over(&mut self, id: u64, keys: Vec<String>, keep: bool) -> Option<Changed> {
        let message = self.remove(id)?;
        let key = message.key();
        let row = Row {
            keys,
            ..message.row()
        };
        // A resume with no words, or one a session push already listed while the send RPC
        // was in flight, needs no `sent` row behind it.
        if keep && !message.bare() && !message.settled {
            self.delivered.push(message);
        }

        if self.delivered.len() > MAX_DELIVERED {
            self.delivered.remove(0);
        }

        let mut changed = self.changed(&key);
        changed.sent.push(row);
        Some(changed)
    }

    /// The files of the message waiting under `token` are read: it gets them and its final
    /// words, and goes in its turn. `None` when it is gone, taken back meanwhile. Also whether
    /// its session needs a flusher started.
    pub(crate) fn attach(
        &mut self,
        window: &str,
        token: &str,
        read: Read,
    ) -> Option<(Changed, SessionKey, bool)> {
        let id = self.read_by(window, token)?;
        let message = self.messages.iter_mut().find(|m| m.id == id)?;
        let images: Vec<KeptImage> = read.images.into_iter().map(Into::into).collect();
        let files: Vec<KeptImage> = read.files.into_iter().map(Into::into).collect();

        message.text = read.text;
        message.mentions = read.mentions;
        message.root = read.root;
        message.images = images.clone();
        message.files = files.clone();
        message.state = Stage::Waiting;
        message.reading = None;
        let key = message.key();
        let snapshot = message.files.is_empty().then(|| message.clone());

        if let Some(snapshot) = snapshot {
            let prior = self.prior_copies_for(&key, &snapshot);
            if let Some(message) = self.messages.iter_mut().find(|m| m.id == id) {
                message.prior_copies = prior;
            }
        }

        self.writes.extend(image_writes(id, &images));
        self.writes.extend(image_writes(files_id(id), &files));
        self.dirty = true;
        let flusher = self.flushing.insert(key.clone());

        Some((self.changed(&key), key, flusher))
    }

    /// The window gave up reading the files of the message under `token`: it goes.
    pub(crate) fn cancel(&mut self, window: &str, token: &str) -> Option<Changed> {
        let id = self.read_by(window, token)?;
        let message = self.remove(id)?;
        let key = message.key();
        self.uncount_prior(&key, message.id, &message.text);

        Some(self.changed(&key))
    }

    /// The message whose files `window` reads under `token`.
    fn read_by(&self, window: &str, token: &str) -> Option<u64> {
        self.messages
            .iter()
            .find(|m| {
                m.state == Stage::Reading
                    && m.window == window
                    && m.reading.as_deref() == Some(token)
            })
            .map(|m| m.id)
    }

    /// The page in `window` is gone, and with it the files it was reading: their messages
    /// fail with their words kept, or go when they have none, and those behind them go. What changed in each session,
    /// and whether it needs a flusher started.
    pub(crate) fn closed(&mut self, window: &str) -> Vec<(SessionKey, Changed, bool)> {
        let lost: Vec<(u64, SessionKey, bool)> = self
            .messages
            .iter()
            .filter(|m| m.state == Stage::Reading && m.window == window)
            .map(|m| (m.id, m.key(), m.bare()))
            .collect();

        lost.into_iter()
            .filter_map(|(id, key, bare)| {
                let changed = if bare {
                    self.take(id).ok()?.1
                } else {
                    self.refused(id, READING_CLOSED.into())?
                };
                let flusher =
                    self.next_to_send(&key).is_some() && self.flushing.insert(key.clone());
                Some((key, changed, flusher))
            })
            .collect()
    }

    /// A push of `key`'s session holds `log`: the sent messages it lists leave their rows, the
    /// session's own queue and log show them from here.
    #[cfg(test)]
    pub(crate) fn settled(&mut self, key: &SessionKey, log: &Log) -> Option<Changed> {
        self.settled_with(key, log.earlier, log, false)
    }

    /// As [`Self::settled`], with the follow reader's retained window start and whether
    /// this reader observed the node's entry numbering shrink.
    pub(crate) fn settled_with(
        &mut self,
        key: &SessionKey,
        retained_start: u64,
        log: &Log,
        shrank: bool,
    ) -> Option<Changed> {
        let log_end = log
            .earlier
            .saturating_add(u64::try_from(log.entries.len()).unwrap_or(u64::MAX));

        if self.heard.len() >= MAX_HEARD && !self.heard.contains_key(key) {
            self.heard.clear();
        }

        let heard = self.heard.entry(key.clone()).or_default();
        let lagging = !shrank && heard.initialized && log_end < heard.seen.entries;
        if !lagging {
            heard.update(retained_start, log, shrank);
        }

        // If the session's entry numbering shrank (compaction, history realignment, or
        // truncation), any higher `seen.entries` threshold can never be reached again.
        if shrank {
            for message in self
                .messages
                .iter_mut()
                .chain(&mut self.delivered)
                .filter(|m| m.key() == *key)
            {
                if message
                    .seen
                    .as_ref()
                    .is_some_and(|seen| seen.entries > log_end)
                {
                    message.seen = None;
                }
            }
        } else if !lagging {
            for message in self.delivered.iter_mut().filter(|m| m.key() == *key) {
                if message
                    .seen
                    .as_ref()
                    .is_some_and(|seen| seen.entries > log_end)
                {
                    message.seen = None;
                }
            }
        }

        let unseen = self
            .delivered
            .iter()
            .chain(self.messages.iter().filter(|m| m.state == Stage::Sending))
            .filter(|message| message.key() == *key)
            .count()
            .max(1);

        // If a push already lists a message whose send RPC is still returning, mark it
        // settled so `hand_over` does not leave a stale `sent` row behind.
        for message in self
            .messages
            .iter_mut()
            .filter(|m| m.key() == *key && m.state == Stage::Sending && !m.settled)
        {
            if holds_among(log, message, unseen) {
                message.settled = true;
            }
        }

        let before = self.delivered.len();
        self.delivered
            .retain(|message| message.key() != *key || !holds_among(log, message, unseen));

        (self.delivered.len() != before).then(|| self.changed(key))
    }

    /// Forgets the sent rows of `key`: the machine dropped what it held, or the session closed.
    pub(crate) fn dropped(&mut self, key: &SessionKey) -> Option<Changed> {
        self.forget_delivered(key).then(|| self.changed(key))
    }

    fn forget_delivered_prompts(&mut self, key: &SessionKey) -> bool {
        let before = self.delivered.len();
        self.delivered
            .retain(|message| message.key() != *key || message.how != Kind::Prompt);
        self.delivered.len() != before
    }

    fn forget_delivered(&mut self, key: &SessionKey) -> bool {
        let before = self.delivered.len();
        self.delivered.retain(|message| message.key() != *key);
        self.delivered.len() != before
    }

    /// The files of message `id` are on the machine, at `paths`: they and the
    /// paths it mentions go into its text, and it is sent as it now is.
    pub(crate) fn uploaded(&mut self, id: u64, paths: Vec<String>) -> Option<(Message, Changed)> {
        let message = self.messages.iter_mut().find(|m| m.id == id)?;
        let files = std::mem::take(&mut message.files);
        let images = message.images.len();
        let names: Vec<String> = files.iter().map(|f| f.name.clone()).collect();
        let mut mentions = std::mem::take(&mut message.mentions);
        let only_pictures =
            mentions.is_empty() && files.iter().all(|f| f.mime.starts_with("image/"));
        let uploaded = names
            .into_iter()
            .zip(&paths)
            .map(|(name, path)| Uploaded {
                name,
                path: path.clone(),
            })
            .collect();
        mentions.extend(paths);
        message.text = with_mentions(&message.text, &mentions, images, only_pictures);
        let (mut message, key) = (message.clone(), message.key());
        let prior = self.prior_copies_for(&key, &message);
        if let Some(stored) = self.messages.iter_mut().find(|m| m.id == id) {
            stored.prior_copies = prior;
        }
        message.prior_copies = prior;

        self.writes.extend(forget_images(files_id(id), files.len()));
        self.dirty = true;
        let mut changed = self.changed(&key);
        changed.uploaded = uploaded;
        Some((message, changed))
    }

    /// Message `id`'s session was resumed, as `session`: it and every message
    /// and order kept for the old session go on there, and later sends to the
    /// old one are sent on. The old session's flusher goes on as the new one's.
    /// The changes of the old session and of the new one.
    pub(crate) fn resumed(
        &mut self,
        id: u64,
        session: SessionId,
    ) -> Option<(Message, Changed, Changed)> {
        let from = self.messages.iter().find(|m| m.id == id)?.key();
        let to = SessionKey {
            session,
            ..from.clone()
        };

        // A resumed session rebuilds its live log, which after compaction or
        // `session/resume` can have fewer entries than the ended transcript.
        self.heard.remove(&from);
        self.heard.remove(&to);

        for message in self.messages.iter_mut().filter(|m| m.key() == from) {
            message.seen = None;
            message.prior_copies = None;
            message.settled = false;
            if from != to {
                message.resumed_from = Some(from.session.clone());
                message.session = to.session.clone();
                message.resume = (message.id == id)
                    .then(|| message.resume.take().map(|r| Resume { resumed: true, ..r }))
                    .flatten();
            } else if message.id == id
                && let Some(resume) = message.resume.as_mut()
            {
                resume.resumed = true;
            }
        }

        if from != to {
            let now = Instant::now();
            for order in self.orders.iter_mut().filter(|o| o.key == from) {
                order.key = to.clone();
                order.deadline = order.kind.ttl().map(|ttl| now + ttl);
            }
            self.flushing.remove(&from);
            self.flushing.insert(to.clone());
            if self.urgent.remove(&from) {
                self.urgent.insert(to.clone());
            }
            const MAX_REDIRECTS: usize = 256;
            if self.redirects.len() >= MAX_REDIRECTS {
                self.redirects.clear();
            }
            self.redirects.insert(from.clone(), to.clone());
        }

        self.dirty = true;
        let message = self.messages.iter().find(|m| m.id == id)?.clone();
        Some((message, self.changed(&from), self.changed(&to)))
    }

    /// The pick of message `id`'s resumed session is applied: nothing is left to do first.
    /// False when it is gone.
    pub(crate) fn resume_done(&mut self, id: u64) -> bool {
        let Some(message) = self.messages.iter_mut().find(|m| m.id == id) else {
            return false;
        };
        message.resume = None;
        self.dirty = true;
        true
    }

    /// Message `id` could not reach its machine: it and those after it wait,
    /// and the windows that sent them are told so.
    pub(crate) fn wait(&mut self, id: u64, unsure: bool) -> Option<Changed> {
        let message = self.messages.iter_mut().find(|m| m.id == id)?;
        message.state = Stage::Waiting;
        message.unsure = unsure;
        message.settled = false;
        self.dirty = true;
        let key = message.key();
        Some(self.changed(&key))
    }

    /// The machine refused message `id`: it stays with the reason.
    pub(crate) fn refused(&mut self, id: u64, reason: String) -> Option<Changed> {
        let message = self.messages.iter_mut().find(|m| m.id == id)?;
        let was_active = !matches!(message.state, Stage::Failed { .. });
        message.state = Stage::Failed { reason };
        message.settled = false;
        self.dirty = true;
        let (key, resume, text) = (message.key(), message.resume.clone(), message.text.clone());
        if was_active {
            self.uncount_prior(&key, id, &text);
        }
        self.hand_on_resume(&key, resume);
        Some(self.changed(&key))
    }

    /// Takes message `id` out, unless it is being sent.
    pub(crate) fn take(&mut self, id: u64) -> Result<(Message, Changed)> {
        let message =
            self.messages.iter().find(|m| m.id == id).ok_or_else(|| {
                DesktopError::BadRequest("That message is no longer waiting.".into())
            })?;

        if message.state == Stage::Sending {
            return Err(DesktopError::BadRequest(
                "That message is being sent.".into(),
            ));
        }

        let message = self
            .remove(id)
            .ok_or_else(|| DesktopError::BadRequest("That message is no longer waiting.".into()))?;
        let key = message.key();
        if !matches!(message.state, Stage::Failed { .. }) {
            self.uncount_prior(&key, message.id, &message.text);
        }
        self.hand_on_resume(&key, message.resume.clone());
        let changed = self.changed(&key);
        Ok((message, changed))
    }

    /// Takes out every message of `key` not being sent, oldest first, in
    /// one step: the flusher cannot start one of them meanwhile.
    pub(crate) fn drain(&mut self, key: &SessionKey) -> (Vec<Message>, Changed) {
        let ids: Vec<u64> = self
            .messages
            .iter()
            .filter(|m| m.key() == *key && m.state != Stage::Sending)
            .map(|m| m.id)
            .collect();
        let mut taken: Vec<Message> = ids.into_iter().filter_map(|id| self.remove(id)).collect();
        // What the machine took but no push listed yet: Stop all drops it there too.
        taken.extend(self.delivered.iter().filter(|m| m.key() == *key).cloned());
        self.forget_delivered(key);
        taken.sort_by_key(|m| m.id);
        (taken, self.changed(key))
    }

    /// Removes message `id` and forgets its images.
    fn remove(&mut self, id: u64) -> Option<Message> {
        let at = self.messages.iter().position(|m| m.id == id)?;
        let message = self.messages.remove(at);
        self.dirty = true;

        self.writes.extend(forget_images(id, message.images.len()));
        self.writes
            .extend(forget_images(files_id(id), message.files.len()));

        Some(message)
    }

    /// The rows the windows show for `key`, in the order typed.
    pub(crate) fn rows(&self, key: &SessionKey) -> Vec<Row> {
        self.messages
            .iter()
            .filter(|m| m.key() == *key)
            .map(Message::row)
            .chain(
                self.delivered
                    .iter()
                    .filter(|m| m.key() == *key)
                    .map(|m| Row {
                        state: "sent",
                        ..m.row()
                    }),
            )
            .collect()
    }

    /// The sessions with messages to send, each once.
    pub(crate) fn waiting(&self) -> Vec<SessionKey> {
        let mut keys: Vec<SessionKey> = Vec::new();

        for message in &self.messages {
            let key = message.key();

            if message.state == Stage::Waiting && !keys.contains(&key) {
                keys.push(key);
            }
        }

        keys
    }

    /// What `outbox_list` answers for `key`, or the session it went on in.
    pub(crate) fn listed(&self, key: &SessionKey) -> Listed {
        let key = self.resolve(key);
        Listed {
            revision: self.revision,
            rows: self.rows(&key),
            session: key.session,
        }
    }

    fn changed(&mut self, key: &SessionKey) -> Changed {
        self.revision += 1;
        Changed {
            revision: self.revision,
            machine_id: key.machine_id.clone(),
            agent: key.agent.clone(),
            session: key.session.clone(),
            rows: self.rows(key),
            sent: Vec::new(),
            resumed: None,
            pick: None,
            uploaded: Vec::new(),
        }
    }
}

/// The kept messages and the thread that writes them.
pub struct Outbox {
    held: Mutex<Held>,
    folder: KeptFolder,
    /// Where the flushers run: setup starts them from outside a runtime.
    runtime: Handle,
}

impl Outbox {
    /// The outbox kept in `dir`, or an empty one.
    pub fn load(dir: PathBuf, cache: PathBuf, runtime: Handle) -> Self {
        let folder = KeptFolder::open(dir, cache, MESSAGES, "outbox");
        let messages = read_messages(&folder);
        Self {
            held: Mutex::new(Held::from_messages(messages)),
            folder,
            runtime,
        }
    }

    /// Changes the held messages with `change`, then has what changed
    /// written: the messages' file, which leaves out image bytes, serialized
    /// and queued under the lock so no waiting image is copied and the
    /// files land in the order of the changes.
    pub(crate) fn with<T>(&self, change: impl FnOnce(&mut Held) -> T) -> T {
        let mut held = lock(&self.held);
        let out = change(&mut held);
        // Queued before the lock goes, so a later change cannot be queued first.
        let held = &mut *held;
        self.folder.commit(&mut held.writes, &mut held.dirty, || {
            self.folder.records(&held.messages)
        });

        out
    }

    fn read<T>(&self, read: impl FnOnce(&Held) -> T) -> T {
        read(&lock(&self.held))
    }

    /// Returns once what changed so far is on disk.
    pub fn sync(&self) {
        self.folder.sync();
    }
}

const MESSAGES: &str = "messages.json";

/// The bytes a base64 text holds.
fn base64_size(data: &str) -> u64 {
    let padding = data.bytes().rev().take_while(|b| *b == b'=').count().min(2);
    let len = u64::try_from(data.len()).unwrap_or(u64::MAX);

    (len / 4).saturating_mul(3).saturating_sub(padding as u64)
}

/// Why the first of `files` larger than `limit` bytes is refused, if any is.
fn too_big(files: &[KeptImage], limit: u64) -> Option<String> {
    files
        .iter()
        .find(|f| base64_size(&f.data) > limit)
        .map(|f| {
            format!(
                "{} is larger than {} MiB, the most a message uploads.",
                f.name,
                limit / (1024 * 1024)
            )
        })
}

/// What names the cached files of message `id`, apart from its images.
fn files_id(id: u64) -> String {
    format!("{id}f")
}

/// The text a message sends once its files have their paths: what was typed,
/// else a request for a message of pictures only, then the mentions.
fn with_mentions(text: &str, mentions: &[String], images: usize, only_pictures: bool) -> String {
    let count = images.max(mentions.len());
    let request = match text.trim() {
        "" if count > 0 && only_pictures && count == 1 => "Check this image.",
        "" if count > 0 && only_pictures => "Check these images.",
        typed => typed,
    };
    let mentioned = mentions
        .iter()
        .map(|path| {
            if path.contains(char::is_whitespace) {
                format!("@\"{path}\"")
            } else {
                format!("@{path}")
            }
        })
        .collect::<Vec<_>>()
        .join(" ");

    [request, mentioned.as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The messages kept in `folder`, each with its images read back. One whose
/// image is gone stays, refused, for the user to see.
fn read_messages(folder: &KeptFolder) -> Vec<Message> {
    let mut messages: Vec<Message> = folder.read();

    for message in &mut messages {
        if !folder.read_images(message.id, &mut message.images) {
            message.state = Stage::Failed {
                reason: "An image of this message could not be read.".into(),
            };
        } else if !folder.read_images(files_id(message.id), &mut message.files) {
            message.state = Stage::Failed {
                reason: "A file of this message could not be read.".into(),
            };
        }
    }

    messages
}

/// What a flusher needs of the machine and the windows.
pub(crate) trait Link {
    /// Sends `message`.
    async fn send(&mut self, message: &Message) -> Result<Vec<String>>;
    /// Resumes the ended session of `message`, on `message.resume`'s model.
    async fn resume(&mut self, message: &Message) -> Result<Resumed>;
    /// Applies `pick` to the session of `message`, which runs again.
    async fn configure(&mut self, message: &Message, pick: &Pick) -> Result<()>;
    /// Writes the files of `message` into its session's cache on the machine;
    /// where each went.
    async fn upload(&mut self, message: &Message) -> Result<Vec<String>>;
    /// Sends `order`.
    async fn order(&mut self, _order: &Order) -> Result<()> {
        Ok(())
    }
    /// Whether the session, read again, shows the machine has `message`.
    async fn took(&mut self, message: &Message) -> Result<bool>;
    /// Returns when the machine may answer again.
    async fn reachable(&mut self);
    /// Runs `flush_urgent` for `key` beside the flusher, which a resume or an upload holds up.
    fn urgent(&mut self, _key: &SessionKey) {}
    /// Tells the windows what the session's outbox holds now.
    fn changed(&mut self, changed: Changed);
    /// Runs after an order finished or was refused in the background.
    fn order_settled(&mut self, _order: &Order, _refused: Option<&str>) {}
}

/// The session that goes on from one that was resumed.
pub(crate) struct Resumed {
    pub(crate) session: SessionId,
    /// As the windows list it; none in tests.
    pub(crate) row: Option<SessionRow>,
}

/// What became of one try at the oldest waiting message.
enum Tried {
    Sent(Vec<String>),
    /// The session already showed the machine had it.
    Found,
    /// A resume that may have gone: its message and those behind it fail.
    Uncertain(String),
    Lost {
        unsure: bool,
    },
    Refused(String),
}

enum TriedOrder {
    Sent,
    Lost,
    Refused(String),
}

/// Sends `key`'s waiting orders and messages oldest first, until none is left.
/// One that could not reach the machine waits for it to be reachable, and
/// those after it wait behind it. One the machine refused keeps its reason
/// and the next goes.
pub(crate) async fn flush(outbox: &Outbox, key: &SessionKey, link: &mut impl Link) {
    // A message that resumes its session moves this flusher to the session it went on in.
    let mut key = key.clone();

    while let Some(step) = outbox.with(|held| held.begin_step(&key, Instant::now())) {
        match step {
            Step::Message(message) => {
                let id = message.id;

                // An urgent order kept behind this message goes beside it.
                if outbox.with(|held| held.start_urgent(&key)) {
                    link.urgent(&key);
                }

                let tried = try_message(outbox, link, &mut key, *message).await;
                let lost = matches!(tried, Tried::Lost { .. });
                let change = outbox.with(|held| match tried {
                    Tried::Sent(keys) => held.sent(id, keys),
                    Tried::Found => held.found(id),
                    Tried::Lost { unsure } => held.wait(id, unsure),
                    Tried::Refused(reason) => held.refused(id, reason),
                    Tried::Uncertain(reason) => held.uncertain(id, reason),
                });

                if let Some(change) = change {
                    link.changed(change);
                }

                if lost {
                    link.reachable().await;
                }
            }
            Step::Order(order) => run_order(outbox, link, order).await,
        }
    }
}

/// Sends `key`'s urgent orders while a resume or an upload holds up its flusher,
/// so a Stop or an answer does not wait behind it. Ends once there is none, or
/// the flusher is free again.
pub(crate) async fn flush_urgent(outbox: &Outbox, key: &SessionKey, link: &mut impl Link) {
    while let Some(order) = outbox.with(|held| held.begin_urgent(key, Instant::now())) {
        run_order(outbox, link, order).await;
    }
}

/// One try at `order`, and what the outbox and the windows make of it.
async fn run_order(outbox: &Outbox, link: &mut impl Link, order: Order) {
    let id = order.id;
    let tried = try_order(link, &order).await;
    let lost = matches!(tried, TriedOrder::Lost);
    let mut refused_bg = None;
    let change = outbox.with(|held| match tried {
        TriedOrder::Sent => held.order_sent(id),
        TriedOrder::Lost => {
            held.order_wait(id, Instant::now());
            None
        }
        TriedOrder::Refused(reason) => {
            if held.order_refused(id, reason.clone()) {
                refused_bg = Some(reason);
            }
            None
        }
    });

    if let Some(change) = change {
        link.changed(change);
    }

    if lost {
        link.reachable().await;
    } else {
        link.order_settled(&order, refused_bg.as_deref());
    }
}

async fn try_order(link: &mut impl Link, order: &Order) -> TriedOrder {
    let at_most_once = matches!(order.kind, OrderKind::Cancel | OrderKind::StopAll);

    match link.order(order).await {
        Ok(()) => TriedOrder::Sent,
        Err(DesktopError::Api(ApiError::Conflict { .. } | ApiError::NotFound {}))
            if matches!(order.kind, OrderKind::Answer { .. } | OrderKind::Close) =>
        {
            TriedOrder::Sent
        }
        // `Cancel` and `StopAll` carry no turn identity, so never replay them after a
        // dropped acknowledgement or across a reconnect where a newer turn may have started.
        Err(DesktopError::Unsure(_) | DesktopError::TimedOut(_)) if at_most_once => {
            TriedOrder::Sent
        }
        Err(e) if at_most_once => TriedOrder::Refused(e.to_string()),
        Err(e)
            if e.is_transport()
                || matches!(e, DesktopError::Unsure(_) | DesktopError::TimedOut(_)) =>
        {
            TriedOrder::Lost
        }
        Err(e) => TriedOrder::Refused(e.to_string()),
    }
}

/// What a step before the send, that did not finish, makes of the try: a
/// machine not reached, or an answer that did not come, waits and goes again;
/// what the machine refused is kept with its reason.
fn stopped(e: DesktopError) -> Tried {
    if e.is_transport() || matches!(e, DesktopError::Unsure(_) | DesktopError::TimedOut(_)) {
        Tried::Lost { unsure: false }
    } else {
        Tried::Refused(e.to_string())
    }
}

/// One try at `message`: its session resumes first if it ended, then its
/// files go, each try from the start; those already there are never uploaded
/// again, nor a session resumed twice.
async fn try_message(
    outbox: &Outbox,
    link: &mut impl Link,
    key: &mut SessionKey,
    mut message: Message,
) -> Tried {
    if let Some(resume) = message.resume.clone() {
        if !resume.resumed {
            link.changed(outbox.with(|held| held.changed(key)));

            let resumed = match link.resume(&message).await {
                Ok(resumed) => resumed,
                // Resuming again could branch a second session: not knowing fails them.
                Err(e @ (DesktopError::Unsure(_) | DesktopError::TimedOut(_))) => {
                    return Tried::Uncertain(format!(
                        "The session may have resumed ({e}). Check the session list, then send again."
                    ));
                }
                Err(e) => return stopped(e),
            };
            let Some((now, mut from, to)) =
                outbox.with(|held| held.resumed(message.id, resumed.session))
            else {
                return Tried::Refused("The message was taken back.".into());
            };
            from.resumed = resumed.row;
            from.pick = resume.pick.clone();
            link.changed(from);
            link.changed(to);
            *key = now.key();
            message = now;

            // Orders that waited for the new session may go beside what is left to do.
            if outbox.with(|held| held.start_urgent(key)) {
                link.urgent(key);
            }
        }

        if let Some(pick) = &resume.pick
            && let Err(e) = link.configure(&message, pick).await
        {
            return stopped(e);
        }

        // A Close or a Stop may have taken the message back while the session resumed.
        if !outbox.with(|held| held.resume_done(message.id)) {
            return Tried::Refused("The message was taken back.".into());
        }
    }

    // A resume of its own has nothing to send once the session runs again.
    if message.bare() {
        return Tried::Sent(Vec::new());
    }

    if message.files.is_empty() {
        return try_once(link, &message).await;
    }

    if let Some(reason) = too_big(&message.files, MAX_FILE_BYTES) {
        return Tried::Refused(reason);
    }

    link.changed(outbox.with(|held| held.changed(key)));

    let paths = match link.upload(&message).await {
        Ok(paths) => paths,
        Err(e) => return stopped(e),
    };
    let Some((message, changed)) = outbox.with(|held| held.uploaded(message.id, paths)) else {
        return Tried::Refused("The message was taken back.".into());
    };
    link.changed(changed);

    try_once(link, &message).await
}

/// One try at `message`. One whose last send may have gone is sent again
/// only once a read of the session shows the machine does not have it.
async fn try_once(link: &mut impl Link, message: &Message) -> Tried {
    if message.unsure {
        match link.took(message).await {
            Ok(true) => return Tried::Found,
            Ok(false) => {}
            Err(e) if e.is_transport() => return Tried::Lost { unsure: true },
            Err(DesktopError::Api(ApiError::NotFound {})) => {
                return Tried::Refused("This session is no longer on the machine.".into());
            }
            Err(e) => return Tried::Refused(e.to_string()),
        }
    }

    match link.send(message).await.map_err(SteerError::from) {
        Ok(keys) => Tried::Sent(keys),
        Err(SteerError::Lost { .. }) => Tried::Lost { unsure: false },
        Err(SteerError::Unsure { .. }) => Tried::Lost { unsure: true },
        Err(SteerError::Failed { message } | SteerError::Waiting { message }) => {
            Tried::Refused(message)
        }
    }
}

/// A session's machine, as the flusher reaches it.
struct MeshLink {
    app: App,
    /// The window that started the flusher, whose event stream may carry the call.
    window: String,
    machine: EndpointId,
}

impl Link for MeshLink {
    async fn send(&mut self, message: &Message) -> Result<Vec<String>> {
        let app = self.app.clone();
        let sending = sent(
            app.clone(),
            &self.window,
            app.state(),
            message.machine_id.clone(),
            message.agent.clone(),
            message.session.clone(),
            message.steer(),
        );

        logged("send", message, sending, |_| "ok").await
    }

    async fn resume(&mut self, message: &Message) -> Result<Resumed> {
        let resuming = async {
            let fleet = self.app.state::<Arc<Fleet>>();
            let request = ResumeAgentSession {
                machine_id: message.machine_id.clone(),
                agent: message.agent.clone(),
                session: message.session.clone(),
                prompt: None,
                model: message.resume.as_ref().and_then(|r| r.model.clone()),
            };
            let started = fleet
                .asked(
                    self.machine,
                    &message.session,
                    "resuming the session",
                    ORDER_LIMIT,
                    direct::resume(&fleet, self.machine, request),
                )
                .await?;
            let row: SessionRow = started.session.into();
            Ok(Resumed {
                session: row.id().clone(),
                row: Some(row),
            })
        };

        logged("resume", message, resuming, |_| "ok").await
    }

    async fn configure(&mut self, message: &Message, pick: &Pick) -> Result<()> {
        let order = Order {
            id: 0,
            key: message.key(),
            kind: OrderKind::Configure {
                model: pick.model.clone(),
                effort: pick.effort,
                fast: pick.fast,
            },
            sending: true,
            deadline: None,
        };
        let configuring = send_node_order(&self.app, self.machine, &order);

        logged("configure", message, configuring, |_| "ok").await
    }

    async fn upload(&mut self, message: &Message) -> Result<Vec<String>> {
        logged("upload", message, self.uploading(message), |_| "ok").await
    }

    async fn took(&mut self, message: &Message) -> Result<bool> {
        let checking = async {
            let fleet = self.app.state::<Arc<Fleet>>();
            let request = GetAgentSession {
                machine_id: message.machine_id.clone(),
                agent: message.agent.clone(),
                session: message.session.clone(),
                last: CHECK_LAST,
                before: None,
            };
            let read = direct::session(&fleet, self.machine, &request);
            let view = fleet
                .asked(
                    self.machine,
                    &message.session,
                    "checking a dropped send",
                    READ_LIMIT,
                    read,
                )
                .await?;
            let log = Log {
                queued: &view.queued_messages,
                earlier: u64::from(view.earlier),
                entries: &view.entries,
            };
            Ok(holds_among(&log, message, 1))
        };

        logged("took", message, checking, |held| {
            if *held { "held" } else { "missing" }
        })
        .await
    }

    async fn order(&mut self, order: &Order) -> Result<()> {
        send_node_order(&self.app, self.machine, order).await
    }

    async fn reachable(&mut self) {
        let fleet = self.app.state::<Arc<Fleet>>().inner().clone();
        crate::fleet::alerts::until_online(&fleet, self.machine).await;
        sleep(RETRY).await;
    }

    fn changed(&mut self, changed: Changed) {
        emit(&self.app, changed);
    }

    fn urgent(&mut self, key: &SessionKey) {
        spawn_urgent(&self.app, key.clone(), self.window.clone());
    }

    fn order_settled(&mut self, order: &Order, refused: Option<&str>) {
        if let Some(reason) = refused {
            log::warn!(
                "background session order refused machine={} session={}: {reason}",
                order.key.machine_id,
                order.key.session
            );
            // The open session re-reads itself: no push carries a refused order, which leaves
            // the machine's session as it was.
            let session = order.key.session.as_ref();
            let _ = crate::store::on_screen::emit_keyed(
                &self.app,
                "sessions-changed",
                session,
                session,
            );
            crate::fleet::view_signal::poke_home(&self.app);
            return;
        }

        if matches!(order.kind, OrderKind::Close) {
            closed(&self.app, &order.key.machine_id, &order.key.session);
        }
    }
}

/// Runs one step of a try at `message` and logs it in one line: the step, the
/// session, how it ended and how long it took. Never the message's text, its
/// files' names or paths, nor the error's words, which can carry them.
async fn logged<T>(
    step: &str,
    message: &Message,
    run: impl Future<Output = Result<T>>,
    outcome: impl FnOnce(&T) -> &'static str,
) -> Result<T> {
    let started = Instant::now();
    let result = run.await;
    let ended = match &result {
        Ok(value) => outcome(value),
        Err(e) => failure(e),
    };
    log::info!(
        "outbox try step={step} machine={} session={} outcome={ended} took_ms={}",
        message.machine_id,
        message.session,
        started.elapsed().as_millis()
    );

    result
}

/// How a step failed, in one word.
fn failure(e: &DesktopError) -> &'static str {
    match e {
        e if e.is_transport() => "lost",
        DesktopError::Unsure(_) => "unsure",
        DesktopError::TimedOut(_) => "timed_out",
        DesktopError::Api(ApiError::NotFound {}) => "not_found",
        _ => "refused",
    }
}

impl MeshLink {
    /// Writes the files of `message` into its session's cache on the machine.
    async fn uploading(&self, message: &Message) -> Result<Vec<String>> {
        let fleet = self.app.state::<Arc<Fleet>>();
        let uploads = self.app.state::<Uploads>();
        let mut paths = Vec::new();

        for file in &message.files {
            // A message taken back, with its session closed, uploads no further.
            if !self
                .app
                .state::<Arc<Outbox>>()
                .read(|held| held.holds(message.id))
            {
                return Err(DesktopError::BadRequest(
                    "The message was taken back.".into(),
                ));
            }

            let id = Uuid::new_v4();
            let staged = stage(&uploads, id, file).await;

            if let Err(e) = staged {
                uploads.cancel(id).await;
                return Err(e);
            }

            let to = Target {
                machine_id: message.machine_id.clone(),
                machine: self.machine,
                root: message.root.clone(),
                path: file.name.clone(),
                agent: message.agent.clone(),
                session: message.session.clone(),
            };
            paths.push(uploads.send(&self.app, &fleet, id, &to).await?);
        }

        Ok(paths)
    }
}

/// Stages the bytes of `file`, kept in base64, as upload `id`.
async fn stage(uploads: &Uploads, id: Uuid, file: &KeptImage) -> Result<()> {
    let size = base64_size(&file.data);
    let text = file.data.as_bytes();
    // The bytes are decoded a part at a time, never the whole file at once.
    let mut parts: Vec<&[u8]> = text.chunks(PART_CHARS).collect();
    parts.resize(parts.len().max(1), &[]);
    let mut offset = 0u64;

    for part in parts {
        let data = STANDARD
            .decode(part)
            .map_err(|_| DesktopError::BadRequest(format!("{} could not be read", file.name)))?;
        uploads.stage(id, offset, size, &data).await?;
        offset += u64::try_from(data.len()).map_err(anyhow::Error::from)?;
    }

    Ok(())
}

async fn send_node_order(app: &App, machine: EndpointId, order: &Order) -> Result<()> {
    let fleet = app.state::<Arc<Fleet>>();

    let steer = match &order.kind {
        OrderKind::Answer { question, reply } => {
            let operation = Operation::Agent {
                agent: order.key.agent.clone(),
                session: order.key.session.clone(),
                request: AgentRequest::Answer {
                    question: *question,
                    reply: reply.clone(),
                },
            };

            if let Some(ack) = app
                .state::<Events>()
                .call_machine(machine, operation, ORDER_LIMIT)
                .await?
            {
                let CallReply::Agent { .. } = ack else {
                    return Err(DesktopError::BadRequest(
                        "unexpected session acknowledgement".into(),
                    ));
                };
                return Ok(());
            }

            let notice = AgentNoticeKey {
                machine_id: order.key.machine_id.clone(),
                agent: order.key.agent.clone(),
                session: order.key.session.clone(),
                question: Some(*question),
                machine_name: String::new(),
            };
            return alerts::answer(&fleet, &notice, reply).await;
        }
        OrderKind::Configure {
            model,
            effort,
            fast: None,
        } => AgentSteer::Configure {
            model: model.clone(),
            effort: *effort,
        },
        OrderKind::Configure {
            model,
            effort,
            fast: Some(fast),
        } => AgentSteer::ConfigureFast {
            model: model.clone(),
            effort: *effort,
            fast: *fast,
        },
        OrderKind::Mode { mode } => AgentSteer::SetMode { mode: mode.clone() },
        OrderKind::Device { device } => AgentSteer::SetDevice {
            device: device.clone(),
        },
        OrderKind::Cancel => AgentSteer::Cancel {},
        OrderKind::StopAll => {
            if newer_than(fleet.status().version(machine).as_deref(), &BEFORE_STOP_ALL) {
                AgentSteer::StopAll {}
            } else {
                AgentSteer::Cancel {}
            }
        }
        OrderKind::Close => AgentSteer::Close {},
        OrderKind::StopTask { task } => AgentSteer::StopTask { task: task.clone() },
    };
    let close = matches!(steer, AgentSteer::Close {});
    if let Some(opened) = dispatch(
        app,
        "",
        &fleet,
        machine,
        order.key.machine_id.clone(),
        order.key.agent.clone(),
        order.key.session.clone(),
        steer,
        ORDER_LIMIT,
    )
    .await?
        && close
    {
        let fleet = fleet.inner().clone();
        let app = app.clone();
        let (machine_id, session) = (order.key.machine_id.clone(), order.key.session.clone());
        tokio::spawn(async move {
            direct::until_ended(&fleet, machine, opened).await;
            closed(&app, &machine_id, &session);
        });
    }

    Ok(())
}

/// Clears a session's answered question locally at once so Home, notifications, and the tray
/// do not stay stuck waiting on a slow node link. The one place an answer is applied: the
/// order's later settling changes nothing more.
fn answered_locally(app: &App, key: &AgentNoticeKey) {
    crate::notes::answered(app, key);

    if let Some(mirror) = app.try_state::<Arc<SessionMirror>>() {
        mirror.answered(&key.machine_id, &key.session, key.question);
    }
}

/// The part of a session read back after a dropped send, or pushed by its follow.
pub(crate) struct Log<'a> {
    queued: &'a [String],
    /// Entries before `entries`.
    earlier: u64,
    entries: &'a [AgentEntry],
}

/// The text a session holds for a message waiting for its turn: its words,
/// then a line per image.
fn queued_form(message: &Message) -> String {
    std::iter::once(message.text.clone())
        .chain(
            message
                .images
                .iter()
                .map(|i| format!("[Image: {}]", i.name)),
        )
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The longest user entry a node keeps; it cuts a longer one on a character boundary.
const MAX_ENTRY: usize = 16 * 1024;

fn same_message_text(a: &Message, b: &Message) -> bool {
    a.text.trim() == b.text.trim()
}

/// Whether a user entry is `message`: the same words, whole, and a line per image,
/// or a merged steer entry containing `message`'s words as a paragraph block.
/// An entry at the node's cut holds only the start of a longer message.
fn is_message(entry: &str, message: &Message) -> bool {
    // A cut lands within a character of the limit, so an entry this long was cut.
    if entry.len() + 3 >= MAX_ENTRY {
        return message.text.trim_start().starts_with(entry.trim());
    }

    let (images, words): (Vec<&str>, Vec<&str>) = entry.lines().partition(|line| {
        line.trim_start()
            .to_ascii_lowercase()
            .starts_with("[image:")
    });
    let body = words.join("\n");
    let body = body.trim();
    let wanted = message.text.trim();

    // The node drops the pictures for an agent that takes none: fewer lines still match.
    if body == wanted && images.len() <= message.images.len() {
        return true;
    }

    // Multiple steers queued on the node are merged with `\n\n` into one prompt.
    message.how == Kind::Steer && !wanted.is_empty() && has_merged_block(body, wanted)
}

/// Whether `body` contains `wanted` as one or more whole `\n\n`-separated blocks.
fn has_merged_block(body: &str, wanted: &str) -> bool {
    if !body.contains("\n\n") {
        return false;
    }

    let mut offset = 0;
    while let Some(found) = body[offset..].find(wanted) {
        let start = offset + found;
        let end = start + wanted.len();
        let before_ok = start == 0 || body[..start].ends_with("\n\n");
        let after_ok = end == body.len() || body[end..].starts_with("\n\n");
        if before_ok && after_ok {
            return true;
        }
        offset = start + wanted.chars().next().map_or(1, char::len_utf8);
    }

    false
}

/// Copies of `message` in `log.queued` plus matching user/question entries at `pos >= from`.
fn count_matches_from(log: &Log, from: u64, message: &Message) -> usize {
    let form = queued_form(message);
    let in_queued = log.queued.iter().filter(|m| **m == form).count();
    let in_entries = log
        .entries
        .iter()
        .enumerate()
        .filter(|(offset, entry)| {
            matches!(
                entry.kind,
                AgentEntryKind::User {} | AgentEntryKind::Question {}
            ) && u64::try_from(*offset)
                .ok()
                .and_then(|o| log.earlier.checked_add(o))
                .is_some_and(|pos| pos >= from)
                && lists(entry, message)
        })
        .count();
    in_queued + in_entries
}

/// Whether a session, read after a send that may have gone, shows the
/// machine took `message`: the session holds more copies of it for the turn
/// than the window saw, or a user entry after what the window saw is it.
/// Without what the window saw, only the newest user entry counts.
#[cfg(test)]
fn holds(log: &Log, message: &Message) -> bool {
    holds_among(log, message, 1)
}

/// As `holds`, where `unseen` messages of the session were sent with no `seen` and wait to be
/// listed: each is among the newest `unseen` user entries.
fn holds_among(log: &Log, message: &Message, unseen: usize) -> bool {
    let form = queued_form(message);
    let copies = |queued: &[String]| queued.iter().filter(|m| **m == form).count();
    let before = message.seen.as_ref().map_or(0, |seen| copies(&seen.queued));

    if copies(log.queued) > before {
        return true;
    }

    if let Some((prior_start, prior)) = message.prior_copies
        && count_matches_from(log, prior_start, message) > prior
    {
        return true;
    }

    let users = log.entries.iter().enumerate().filter(|(_, e)| {
        matches!(
            e.kind,
            AgentEntryKind::User {} | AgentEntryKind::Question {}
        )
    });

    match &message.seen {
        Some(seen) => users
            .filter(|(at, _)| {
                u64::try_from(*at)
                    .ok()
                    .and_then(|at| log.earlier.checked_add(at))
                    .is_some_and(|at| at >= seen.entries)
            })
            .any(|(_, e)| lists(e, message)),
        None => users.rev().take(unseen).any(|(_, e)| lists(e, message)),
    }
}

/// Whether a user or question entry is `message`. The node takes an imageless steer sent
/// while a form asks as its answer, and logs it as "Answered: " and the words or the option
/// they name.
fn lists(entry: &AgentEntry, message: &Message) -> bool {
    match entry.kind {
        AgentEntryKind::Question {} => {
            message.images.is_empty()
                && entry
                    .text
                    .strip_prefix("Answered: ")
                    .is_some_and(|said| said.eq_ignore_ascii_case(message.text.trim()))
        }
        _ => is_message(&entry.text, message),
    }
}

fn emit(app: &App, changed: Changed) {
    let _ = crate::store::on_screen::emit_queued(app, CHANGED, changed);
}

/// Whether `key` has sent rows or in-flight sends waiting for a session push to list them.
pub(crate) fn has_pending_settle(app: &App, key: &SessionKey) -> bool {
    app.state::<Arc<Outbox>>().read(|held| {
        held.delivered.iter().any(|message| message.key() == *key)
            || held
                .messages
                .iter()
                .any(|message| message.key() == *key && message.state == Stage::Sending)
    })
}

/// A push of `key`'s session lists these messages in its queue and its log: the sent rows it
/// holds go. Called for each update a follow receives, before it is handed to the window.
pub(crate) fn settled(
    app: &App,
    key: &SessionKey,
    queued: &[String],
    retained_start: u64,
    earlier: u64,
    entries: &[AgentEntry],
    shrank: bool,
) {
    let log = Log {
        queued,
        earlier,
        entries,
    };

    if let Some(changed) = app
        .state::<Arc<Outbox>>()
        .with(|held| held.settled_with(key, retained_start, &log, shrank))
    {
        emit(app, changed);
    }
}

/// The machine dropped the steers it held for `key`: the sent rows of the session go with them.
pub(crate) fn dropped(app: &App, key: &SessionKey) {
    if let Some(changed) = app.state::<Arc<Outbox>>().with(|held| held.dropped(key)) {
        emit(app, changed);
    }
}

fn start(app: &App, key: SessionKey, window: String) {
    spawn_lane(app, key, window, false);
}

pub fn resolved(app: &App, key: &SessionKey) -> SessionKey {
    app.state::<Arc<Outbox>>().read(|held| held.resolve(key))
}

fn spawn_urgent(app: &App, key: SessionKey, window: String) {
    spawn_lane(app, key, window, true);
}

fn spawn_lane(app: &App, key: SessionKey, window: String, urgent: bool) {
    let Some(machine) = app.state::<Arc<Fleet>>().member(&key.machine_id) else {
        app.state::<Arc<Outbox>>().with(|held| {
            if urgent {
                held.urgent.remove(&key)
            } else {
                held.flushing.remove(&key)
            }
        });
        return;
    };
    let app = app.clone();
    let runtime = app.state::<Arc<Outbox>>().runtime.clone();
    runtime.spawn(async move {
        let outbox = app.state::<Arc<Outbox>>().inner().clone();
        let mut link = MeshLink {
            app,
            window,
            machine,
        };
        if urgent {
            flush_urgent(&outbox, &key, &mut link).await;
        } else {
            flush(&outbox, &key, &mut link).await;
        }
    });
}

/// Starts a flusher for each session with messages kept from the last run.
pub fn resume(app: &App) {
    let outbox = app.state::<Arc<Outbox>>();
    let keys = outbox.with(|held| held.waiting());

    if keys.is_empty() {
        return;
    }

    // Setup runs while the mesh opens, and `start` needs its members.
    let runtime = outbox.runtime.clone();
    let app = app.clone();
    runtime.spawn(async move {
        let fleet = app.state::<Arc<Fleet>>().inner().clone();
        // A mesh that fails to open leaves no members: `start` drops the flushers.
        let _ = fleet.ready().await;

        // Marked only now, so a send while the mesh opens still starts its own flusher.
        let outbox = app.state::<Arc<Outbox>>().inner().clone();
        for key in keys {
            if outbox.with(|held| held.flushing.insert(key.clone())) {
                start(&app, key, String::new());
            }
        }
    });
}

/// Fails the messages whose files the page in `window` was reading, which closed or
/// reloaded, and sends what waited behind them.
pub(crate) fn window_closed(app: &App, window: &str) {
    let Some(outbox) = app.try_state::<Arc<Outbox>>() else {
        return;
    };

    for (key, changed, flusher) in outbox.with(|held| held.closed(window)) {
        emit(app, changed);

        if flusher {
            start(app, key, String::new());
        }
    }
}

/// Keeps a message for `key`'s session in the outbox, after the ones waiting there, and
/// tells the windows its row. Every message is the outbox's from the start: its row says what
/// is done, and the window waits on nothing. Always `Waiting` for the caller, unless the
/// steer is not a message.
pub fn send(
    app: &App,
    window: &str,
    key: SessionKey,
    steer: Steer,
    seen: Option<Seen>,
    attach: Attach,
    resume: Option<Resume>,
) -> SteerError {
    let (how, text, images) = match steer {
        Steer::Prompt { text, images } => (Kind::Prompt, text, images),
        Steer::InTurn { text, images } => (Kind::Steer, text, images),
        _ => {
            return SteerError::Failed {
                message: "only messages wait for their machine".into(),
            };
        }
    };
    let draft = Draft {
        how,
        text,
        images,
        files: attach.files.into_iter().map(Into::into).collect(),
        root: attach.root,
        mentions: attach.mentions,
        resume,
        seen,
        reading: attach.reading,
        window: window.to_string(),
    };
    let outbox = app.state::<Arc<Outbox>>();
    let (key, flusher, changed) = outbox.with(|held| {
        let (_, flusher) = held.push(&key, draft);
        let key = held.resolve(&key);
        let changed = held.changed(&key);
        (key, flusher, changed)
    });
    emit(app, changed);

    if flusher {
        start(app, key, window.to_string());
    }

    SteerError::Waiting {
        message: "Waiting for the connection".into(),
    }
}

/// Submits a session control order to `key`'s actor: returns immediately once a fast node
/// acknowledges or refuses, or hands off to the background actor after `ANSWER_WAIT` when a
/// node link is degraded.
pub(crate) async fn send_order(
    app: &App,
    window: &str,
    key: SessionKey,
    kind: OrderKind,
) -> Result<OrderAnswer> {
    let (reply, mut answer) = oneshot::channel();
    let outbox = app.state::<Arc<Outbox>>();
    let (id, changed, flusher, urgent) = outbox.with(|held| {
        let (id, changed, flusher) = held.push_order(&key, kind, Instant::now(), Some(reply));
        (id, changed, flusher, held.start_urgent(&key))
    });

    if let Some(changed) = changed {
        emit(app, changed);
    }

    if urgent {
        spawn_urgent(app, key.clone(), window.to_string());
    }

    if flusher {
        start(app, key, window.to_string());
    }

    let outcome = match timeout(ANSWER_WAIT, &mut answer).await {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(_)) => OrderAnswer::Queued,
        Err(_) => {
            outbox.with(|held| held.detach_order(id));
            answer.try_recv().unwrap_or(OrderAnswer::Queued)
        }
    };

    match outcome {
        OrderAnswer::Refused(message) => Err(DesktopError::BadRequest(message)),
        other => Ok(other),
    }
}

/// Answers a coding-agent question through the session's actor, clearing local prompt state
/// at once when accepted or queued behind a degraded link.
pub async fn answer(
    app: &App,
    fleet: &Arc<Fleet>,
    window: &str,
    key: &AgentNoticeKey,
    reply: String,
) -> Result<()> {
    let Some(question) = key.question else {
        return Ok(());
    };

    if fleet.member(&key.machine_id).is_none() {
        return Err(DesktopError::NotInMesh);
    }

    let session_key = SessionKey {
        machine_id: key.machine_id.clone(),
        agent: key.agent.clone(),
        session: key.session.clone(),
    };
    send_order(
        app,
        window,
        session_key,
        OrderKind::Answer { question, reply },
    )
    .await?;
    answered_locally(app, key);
    Ok(())
}

/// The messages waiting on this device for a session.
pub fn outbox_list(
    outbox: State<Arc<Outbox>>,
    machine_id: String,
    agent: String,
    session: SessionId,
) -> Listed {
    let key = SessionKey {
        machine_id,
        agent,
        session,
    };
    outbox.read(|held| held.listed(&key))
}

/// A waiting message as the field takes it back.
#[derive(Debug, Serialize)]
pub struct Taken {
    text: String,
    images: Vec<PastedImage>,
    files: Vec<PastedImage>,
    mentions: Vec<String>,
}

/// Takes a waiting message out of the outbox, to remove or edit it.
pub fn outbox_take(app: App, outbox: State<Arc<Outbox>>, id: u64) -> Result<Taken> {
    let (message, changed) = outbox.with(|held| held.take(id))?;
    emit(&app, changed);
    Ok(message.taken())
}

/// Completes the message handed over with its files unread: the words and files the window has
/// now. False when the message is gone, taken back meanwhile.
pub fn outbox_attach(app: App, window: View, token: String, read: Read) -> bool {
    let Some((changed, key, flusher)) = app
        .state::<Arc<Outbox>>()
        .with(|held| held.attach(window.label(), &token, read))
    else {
        return false;
    };
    emit(&app, changed);

    if flusher {
        start(&app, key, window.label().to_string());
    }

    true
}

/// The window could not read the files of the message under `token`: it is taken out, and the
/// window puts it back in the field. False when the row was already gone, taken back meanwhile.
pub fn outbox_cancel(app: App, window: View, outbox: State<Arc<Outbox>>, token: String) -> bool {
    let Some(changed) = outbox.with(|held| held.cancel(window.label(), &token)) else {
        return false;
    };
    emit(&app, changed);

    true
}

/// Takes every waiting message of a session out at once, oldest first, as
/// Stop all puts them back in the field. One being sent is left to go.
pub fn outbox_drain(
    app: App,
    outbox: State<Arc<Outbox>>,
    machine_id: String,
    agent: String,
    session: SessionId,
) -> Vec<Taken> {
    let key = SessionKey {
        machine_id,
        agent,
        session,
    };
    let (messages, changed) = outbox.with(|held| held.drain(&held.resolve(&key)));
    emit(&app, changed);
    messages.into_iter().map(Message::taken).collect()
}

#[cfg(test)]
#[path = "../tests/agents_outbox.rs"]
mod tests;
