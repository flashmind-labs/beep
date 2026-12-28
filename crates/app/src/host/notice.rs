//! What the backend hands its host to show: a notification, and a row of what waits.

use crate::{
    markdown::plain_text,
    targets::{AgentTarget, CenterTarget},
};
use beep_proto::AgentNoticeKey;
use serde::{Deserialize, Serialize};
use std::hash::{DefaultHasher, Hash, Hasher};

/// A notification for the host to show. One that cannot be clicked there shows
/// its title and body only.
#[derive(Debug, Clone)]
pub struct Notice {
    pub title: String,
    pub body: String,
    /// What a click opens.
    pub target: Option<CenterTarget>,
    pub buttons: Option<Buttons>,
}

/// What a notification's two buttons do.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Buttons {
    /// Allow and Deny answer the agent question this key names.
    Answer(String),
    /// Update updates the machines behind on beep-node; Later does nothing.
    UpdateNodes,
}

impl Buttons {
    /// The action button's title and the other one's.
    pub fn titles(&self) -> (&'static str, &'static str) {
        match self {
            Self::Answer(_) => ("Allow", "Deny"),
            Self::UpdateNodes => ("Update", "Later"),
        }
    }
}

impl Notice {
    /// What names this notification, so that a host told it twice shows it once: the key of
    /// the question it asks, else a hash of what it says and is about.
    pub fn id(&self) -> String {
        if let Some(Buttons::Answer(key)) = &self.buttons {
            return key.clone();
        }
        let said = (&self.title, &self.body, &self.target, &self.buttons);
        let mut hasher = DefaultHasher::new();
        // Plain data with text keys always serializes.
        serde_json::to_string(&said)
            .unwrap_or_default()
            .hash(&mut hasher);

        format!("notice:{:016x}", hasher.finish())
    }

    /// A notification with nothing to answer or open.
    pub fn text(title: &str, body: &str) -> Self {
        Self {
            title: title.to_owned(),
            body: body.to_owned(),
            target: None,
            buttons: None,
        }
    }

    /// A notification with nothing to answer that opens `target` when clicked.
    pub(crate) fn opening(title: &str, body: &str, target: CenterTarget) -> Self {
        Self {
            target: Some(target),
            ..Self::text(title, body)
        }
    }

    /// A notification that a beep-node release is out: Update updates the
    /// machines behind, and a click opens Machines.
    pub(crate) fn update_nodes(title: &str, body: &str) -> Self {
        Self {
            target: Some(CenterTarget::Machines),
            buttons: Some(Buttons::UpdateNodes),
            ..Self::text(title, body)
        }
    }

    /// `notice`, which opens its session when clicked and, when it asks a
    /// question `allow_deny` says Allow or Deny answers, answers it from them.
    /// A reviewer's opens beside the diff it reviewed.
    pub fn agent(notice: &beep_proto::Notice, allow_deny: bool, reviewer: bool) -> Self {
        let target = match click_target(notice) {
            CenterTarget::Agent(target) if reviewer => CenterTarget::Agent(target.reviewing()),
            target => target,
        };
        let buttons = ask(notice)
            .filter(|_| allow_deny)
            .map(|key| Buttons::Answer(key.to_string()));

        Self {
            title: notice.title.clone(),
            body: plain_text(&notice.body),
            target: Some(target),
            buttons,
        }
    }
}

/// What a click on `notice` opens.
fn click_target(notice: &beep_proto::Notice) -> CenterTarget {
    match notice.session_id.parse::<AgentNoticeKey>() {
        Ok(key) => CenterTarget::Agent(AgentTarget::notified(&key).in_folder(&notice.cwd)),
        Err(_) => CenterTarget::Home,
    }
}

/// The coding-agent question `notice` asks, if it asks one.
fn ask(notice: &beep_proto::Notice) -> Option<AgentNoticeKey> {
    let key = notice.session_id.parse::<AgentNoticeKey>().ok()?;
    key.question.is_some().then_some(key)
}

/// One thing that waits on the user.
#[derive(Debug, Clone, PartialEq)]
pub struct WaitingRow {
    /// Its menu id: `notices::ITEM` and then what names the question.
    pub id: String,
    pub label: String,
    /// What a click opens: its agent session.
    pub target: CenterTarget,
}
