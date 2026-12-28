//! The one owner of the pages: which page a connection belongs to, when a page is gone, and
//! which pages a login session holds.

use super::{
    frame::FromPage,
    link::{Backend, Conn, Hub, Msg, Why},
    page::Page,
};
use crate::login::{Login, SESSION_LIFE, SessionId};
use beep_app::store::on_screen::{OnScreen, flush_held};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio::{
    sync::mpsc,
    time::{Instant, sleep_until},
};

/// How long a page without a connection keeps its view.
const KEPT: Duration = Duration::from_secs(60);
const PAGES_PER_SESSION: usize = 32;
/// The least time between two notes that a session is in use.
const NOTE_GAP: Duration = Duration::from_secs(60 * 60);

/// Starts the task that owns the pages.
pub(crate) fn start(backend: Backend, login: Login) -> Hub {
    let (sender, messages) = mpsc::unbounded_channel();
    let hub = Hub {
        messages: sender,
        stopping: Arc::default(),
    };
    let pages = Pages {
        backend,
        login,
        hub: hub.clone(),
        pages: HashMap::new(),
        ended: HashSet::new(),
    };
    tokio::spawn(pages.run(messages));

    hub
}

struct Pages {
    backend: Backend,
    login: Login,
    hub: Hub,
    pages: HashMap<Arc<str>, Page>,
    /// Sessions that ended: a connection allowed just before is refused here. Ids are never
    /// used again.
    ended: HashSet<SessionId>,
}

/// When `page` ends unless something happens first.
fn deadline(page: &Page) -> Instant {
    match page.gone {
        Some(gone) => gone + KEPT,
        None => page.used + SESSION_LIFE,
    }
}

impl Pages {
    async fn run(mut self, mut messages: mpsc::UnboundedReceiver<Msg>) {
        loop {
            let next = self.pages.values().map(deadline).min();
            let due = async {
                match next {
                    Some(at) => sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };

            tokio::select! {
                message = messages.recv() => match message {
                    Some(message) => self.handle(message),
                    None => return,
                },
                () = due => self.expire(),
            }
        }
    }

    fn handle(&mut self, message: Msg) {
        match message {
            Msg::Join {
                session,
                label,
                received,
                conn,
                joined,
            } => {
                if let Some(label) = self.join(session, label, received, conn) {
                    let _ = joined.send(label);
                }
            }
            Msg::Frame { label, conn, frame } => self.frame(&label, conn, frame),
            Msg::Left { label, conn } => {
                if let Some(page) = self.pages.get_mut(&label)
                    && page.conn.as_ref().is_some_and(|own| own.id == conn)
                {
                    page.detach();
                    self.left(&label);
                    self.note_use(&label);
                    self.publish_looking();
                }
            }
            Msg::Push { label, out } => {
                if let Some(page) = self.pages.get_mut(&label)
                    && !page.push(out)
                {
                    log::warn!("a page fell too far behind; it starts over");
                    self.remove(&label, None);
                }
            }
            Msg::SessionOf { label, answer } => {
                let page = self.pages.get(label.as_str());
                // A caller that gave up hears nothing.
                let _ = answer.send(page.map(|page| page.session));
            }
            Msg::End(sessions) => {
                for session in sessions {
                    self.ended.insert(session);
                    let labels = self.labels_of(session);
                    for label in labels {
                        self.remove(&label, Some(Why::Ended));
                    }
                }
            }
        }
    }

    fn labels_of(&self, session: SessionId) -> Vec<Arc<str>> {
        self.pages
            .iter()
            .filter(|(_, page)| page.session == session)
            .map(|(label, _)| label.clone())
            .collect()
    }

    /// Gives `conn` the page `label` names, when it is one of `session`'s, and a new page
    /// otherwise.
    fn join(
        &mut self,
        session: SessionId,
        label: Option<String>,
        received: u64,
        conn: Conn,
    ) -> Option<Arc<str>> {
        if self.ended.contains(&session) {
            let _ = conn.close.send(Why::Ended);
            return None;
        }

        let resumed = label.and_then(|label| {
            let (label, page) = self.pages.get_key_value(label.as_str())?;
            (page.session == session).then(|| label.clone())
        });
        let (label, was_there, received) = match resumed {
            Some(label) => (label, true, received),
            None => match self.open(session) {
                Some(label) => (label, false, 0),
                None => {
                    let _ = conn.close.send(Why::Full);
                    return None;
                }
            },
        };
        // A new connection can come before the server saw the old one go.
        let taken = self.pages.get(&label)?;
        if taken.conn.is_some() {
            taken.connected.store(false, Ordering::Release);
            self.left(&label);
        }
        let page = self.pages.get_mut(&label)?;
        page.attach(conn, &label, was_there, received);
        self.note_use(&label);
        self.publish_looking();

        Some(label)
    }

    fn open(&mut self, session: SessionId) -> Option<Arc<str>> {
        let labels = self.labels_of(session);
        if labels.len() >= PAGES_PER_SESSION {
            // The page longest without a connection makes room.
            let oldest = labels
                .into_iter()
                .filter_map(|label| Some((self.pages.get(&label)?.gone?, label)))
                .min_by_key(|(gone, _)| *gone)?;
            self.remove(&oldest.1, None);
        }

        let label: Arc<str> = format!("web-{}", hex::encode(rand::random::<[u8; 16]>())).into();
        let page = Page::open(&self.backend, &self.hub, &label, session);
        self.pages.insert(label.clone(), page);

        Some(label)
    }

    fn frame(&mut self, label: &Arc<str>, conn: u64, frame: FromPage) {
        let Some(page) = self.pages.get_mut(label) else {
            return;
        };
        if page.conn.as_ref().is_none_or(|own| own.id != conn) {
            return;
        }

        match frame {
            FromPage::Call { id, name, args } => {
                page.call(id, name, args);
                if page.used.elapsed() >= NOTE_GAP {
                    self.note_use(label);
                }
            }
            FromPage::Ack(seq) => page.received(seq),
            FromPage::Shown(shown) => {
                page.shown.store(shown, Ordering::Release);
                if let Some(on_screen) = self.backend.app.try_state::<OnScreen>() {
                    on_screen.record(label, shown);
                }
                if shown {
                    flush_held(&self.backend.app, label);
                }
                self.publish_looking();
            }
            FromPage::Leave => {
                page.connected.store(false, Ordering::Release);
                self.left(label);
            }
            FromPage::Hello { .. } | FromPage::Ping => {}
        }
    }

    fn left(&self, label: &str) {
        (self.backend.left)(&self.backend.app, label);
    }

    /// Notes that the page's session is in use, and ends it if it turns out to be over.
    fn note_use(&mut self, label: &str) {
        let Some(page) = self.pages.get_mut(label) else {
            return;
        };
        page.used = Instant::now();
        let (login, hub, session) = (self.login.clone(), self.hub.clone(), page.session);
        tokio::spawn(async move {
            match login.with(move |store| store.touch(session)).await {
                Ok(Ok(true)) => {}
                Ok(Ok(false)) => hub.end(vec![session]),
                Ok(Err(e)) | Err(e) => log::warn!("noting a session's use: {e:#}"),
            }
        });
    }

    fn expire(&mut self) {
        let now = Instant::now();
        let due: Vec<(Arc<str>, bool)> = self
            .pages
            .iter()
            .filter(|(_, page)| deadline(page) <= now)
            .map(|(label, page)| (label.clone(), page.gone.is_some()))
            .collect();

        for (label, gone) in due {
            if gone {
                self.remove(&label, None);
            } else {
                // Open for a whole session's life with no call: the store says if it is over.
                self.note_use(&label);
            }
        }
    }

    /// Ends the page: its connection closes, telling it `why`, and the backend drops what it
    /// held.
    fn remove(&mut self, label: &str, why: Option<Why>) {
        let Some(mut page) = self.pages.remove(label) else {
            return;
        };
        if let (Some(conn), Some(why)) = (page.conn.take(), why) {
            let _ = conn.close.send(why);
        }
        drop(page);
        (self.backend.closed)(&self.backend.app, label);
        self.publish_looking();
    }

    /// Tells the backend which pages a person looks at.
    fn publish_looking(&self) {
        let mut looking: Vec<String> = self
            .pages
            .iter()
            .filter(|(_, page)| page.conn.is_some() && page.shown.load(Ordering::Acquire))
            .map(|(label, _)| label.to_string())
            .collect();
        looking.sort();
        self.backend.looking.send_if_modified(|told| {
            let changed = *told != looking;
            *told = looking;
            changed
        });
    }
}
