//! The views the window can be asked to open, as the bar, the tray, a notice or another window
//! name them. Plain data: the command center carries them out.

use beep_proto::{AgentNoticeKey, SessionId, node::agent::WorkPlace};
use serde::{Deserialize, Serialize};

/// A view of the window that the bar, the tray or another window can hand
/// over to.
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum CenterTarget {
    Home,
    Settings,
    Instructions,
    /// A coding agent's session, as a Running now row names it.
    Agent(Box<AgentTarget>),
    Providers,
    /// The Projects page on `project`, or every project with `None`, as a
    /// project window hands over another project. With `run`, on its Actions
    /// tile with that run open, as a build's notification asks.
    Projects {
        project: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tile: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        run: Option<RunAt>,
    },
    Terminals,
    Timeline,
    /// Machines in Settings, as a beep-node update's notification asks.
    Machines,
    /// Usage in Settings, as a project window's usage button asks.
    Usage,
    /// The Report a problem sheet, over the page on screen.
    Report,
    /// A pull request or issue on its git host, in the browser.
    Link(String),
}

/// A CI run of a project: its id on `host`, as the Actions tile keys runs.
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
pub struct RunAt {
    pub id: u64,
    pub host: String,
}

/// A coding agent's session to open, shaped as the window's Running now
/// row (`RunningAgent`) so it opens like one.
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
pub struct AgentTarget {
    kind: String,
    pub machine_id: String,
    machine_name: String,
    pub id: SessionId,
    agent: String,
    title: Option<String>,
    pub cwd: String,
    status: String,
    doing: Option<String>,
    started_at: u64,
    last_activity: u64,
    external: bool,
    /// A temporary reviewer: it opens beside the diff it reviewed.
    #[serde(default)]
    reviewer: bool,
    /// Where it works now, so a project window recognizes a linked worktree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<WorkPlace>,
}

impl AgentTarget {
    /// Agent `agent`'s session `session` on machine `machine_id`, which
    /// waits on a question, boxed as `CenterTarget::Agent` holds it.
    pub fn asking(
        machine_id: &str,
        machine_name: &str,
        agent: &str,
        session: &SessionId,
        title: Option<&str>,
    ) -> Box<Self> {
        Box::new(Self {
            kind: "agent".into(),
            machine_id: machine_id.to_owned(),
            machine_name: machine_name.to_owned(),
            id: session.clone(),
            agent: agent.to_owned(),
            title: title.map(str::to_owned),
            cwd: String::new(),
            status: "asking".into(),
            doing: None,
            started_at: 0,
            last_activity: 0,
            external: false,
            reviewer: false,
            place: None,
        })
    }

    /// The same session, working in `cwd`.
    pub fn in_folder(mut self: Box<Self>, cwd: &str) -> Box<Self> {
        cwd.clone_into(&mut self.cwd);
        self
    }

    /// The same session, a temporary reviewer.
    pub fn reviewing(mut self: Box<Self>) -> Box<Self> {
        self.reviewer = true;
        self
    }

    /// The session a coding-agent notice is about: asking while its
    /// question waits, idle once a turn ended.
    pub fn notified(key: &AgentNoticeKey) -> Box<Self> {
        let mut target = Self::asking(
            &key.machine_id,
            &key.machine_name,
            &key.agent,
            &key.session,
            None,
        );
        if key.question.is_none() {
            target.status = "idle".into();
        }
        target
    }
}
