use crate::{
    error::Result,
    notices::{Notice, WaitingRow},
    targets::CenterTarget,
};
use std::{path::PathBuf, sync::mpsc};
use url::Url;

/// Where the host says how it went. A caller that shows no failure passes none, and
/// the host logs it.
pub type Answer = Option<mpsc::SyncSender<Result<()>>>;

/// What the backend asks of its host, which only the host can do. The host answers every
/// event that carries a sender, one it cannot do with why, and answers away from the
/// runtime, so a caller may block on the answer.
#[non_exhaustive]
pub enum HostEvent {
    /// Opens a file or an address with what the user's computer uses for it.
    Open {
        view: Option<String>,
        target: OpenTarget,
        answer: Answer,
    },
    /// Shows a file in the file manager.
    Reveal {
        view: Option<String>,
        path: PathBuf,
        answer: Answer,
    },
    /// Shows a notification.
    Notify(Notice),
    /// Brings up what a clicked notification is about.
    OpenCenter(CenterTarget),
    /// What waits on the user, whenever it changes, for a tray or a badge.
    Waiting(Vec<WaitingRow>),
}

/// What `HostEvent::Open` opens.
pub enum OpenTarget {
    File(PathBuf),
    Url(Url),
}
