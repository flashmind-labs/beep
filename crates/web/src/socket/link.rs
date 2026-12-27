//! What the pages and their owner share: the way to the owner, a page's connection and what
//! the pages reach. Below both, so neither imports the other's users.

use super::frame::{FromPage, Out};
use crate::login::SessionId;
use beep_app::{App, Call, Ran};
use bytes::Bytes;
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot, watch};

/// What the pages reach.
#[derive(Clone)]
pub struct Backend {
    pub app: App,
    /// Runs a command, known or not.
    pub run: fn(&str, Call) -> Ran,
    /// Ends all a gone page held.
    pub closed: fn(&App, &str),
    /// The labels of the pages a person looks at.
    pub looking: watch::Sender<Vec<String>>,
}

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

pub(super) enum Msg {
    Join {
        session: SessionId,
        label: Option<String>,
        received: u64,
        conn: Conn,
        joined: oneshot::Sender<Arc<str>>,
    },
    Frame {
        label: Arc<str>,
        conn: u64,
        frame: FromPage,
    },
    Left {
        label: Arc<str>,
        conn: u64,
    },
    Push {
        label: Arc<str>,
        out: Out,
    },
    End(Vec<SessionId>),
}

/// The task that owns the pages, cheap to clone. Sending never waits.
#[derive(Clone)]
pub struct Hub(pub(super) mpsc::UnboundedSender<Msg>);

impl Hub {
    pub(super) fn send(&self, message: Msg) -> bool {
        self.0.send(message).is_ok()
    }

    pub(super) fn push(&self, label: &Arc<str>, out: Out) -> bool {
        let label = label.clone();
        self.send(Msg::Push { label, out })
    }

    /// Closes the connections of `sessions` at once and ends their pages.
    pub(crate) fn end(&self, sessions: Vec<SessionId>) {
        self.send(Msg::End(sessions));
    }
}
