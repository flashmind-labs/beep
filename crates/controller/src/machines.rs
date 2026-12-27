//! What the Machines rows show of a machine's report, as the desktop app before this one did.

use beep_proto::node::EnvReport;
#[cfg(feature = "desktop")]
use beep_proto::node::harness::is_newer;
use serde::{Deserialize, Serialize};
#[cfg(feature = "desktop")]
use std::{collections::HashSet, hash::Hash};

/// The coding agents Beep can drive, in the order they show.
const CODERS: [&str; 9] = [
    "claude",
    "codex",
    "opencode",
    "agy",
    "pi",
    "flsh",
    "cursor-agent",
    "amp",
    "aider",
];

/// A coding agent installed on a machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledAgent {
    pub name: String,
    /// The bare version, empty when the agent did not say one.
    pub version: String,
    /// `None` when the machine reports no sign-in for it.
    pub signed_in: Option<bool>,
}

impl InstalledAgent {
    /// "claude 2.1.0, signed in", the hover text of its chip.
    pub fn title(&self) -> String {
        let login = match self.signed_in {
            Some(true) => ", signed in",
            Some(false) => ", not signed in",
            None => "",
        };

        format!("{} {}{login}", self.name, self.version)
    }
}

/// What a machine's row says of its beep-node.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BeepNode {
    /// Empty until the node says it.
    pub version: String,
    /// The newest beep-node, when this one is older.
    pub behind: Option<String>,
    /// It is on and takes an update from here.
    pub updatable: bool,
    /// Where an update asked from here stands.
    pub update: Option<NodeUpdate>,
}

impl BeepNode {
    /// "beep-node 1.2", or the text as reported when it does not start with a digit.
    pub fn label(&self) -> String {
        if numbered(&self.version) {
            format!("beep-node {}", self.version)
        } else {
            self.version.clone()
        }
    }
}

/// Where Update on a machine stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodeUpdate {
    Updating,
    /// Waiting for the node to come back on `to`; `note` says why it waits first.
    Restarting {
        to: String,
        note: String,
    },
    Failed(String),
    /// Ended without a restart, with what to know.
    Note(String),
}

#[cfg(feature = "desktop")]
impl NodeUpdate {
    /// Where an update that installed `to` over `from` stands.
    pub(crate) fn installed(from: &str, to: &str, restarting: bool, note: &str) -> Self {
        if restarting {
            Self::Restarting {
                to: to.to_owned(),
                note: note.to_owned(),
            }
        } else if from == to {
            Self::Note(format!("beep-node {to} is the newest release."))
        } else {
            Self::Note(format!("Installed beep-node {to}. {note}"))
        }
    }

    /// Whether an update is under way, so another is not asked.
    pub(crate) fn running(&self) -> bool {
        matches!(self, Self::Updating | Self::Restarting { .. })
    }
}

fn numbered(version: &str) -> bool {
    version.starts_with(|c: char| c.is_ascii_digit())
}

#[cfg(feature = "desktop")]
/// Whether beep-node `version` is older than `newest`.
pub(crate) fn node_behind(version: &str, newest: Option<&str>) -> bool {
    newest.is_some_and(|newest| numbered(version) && is_newer(newest, version))
}

#[cfg(feature = "desktop")]
/// The beep-node machines are offered: the newest release when it could be read, or the newest
/// among the machines that update, whichever is newer.
pub(crate) fn offered_node<'a>(
    released: Option<&'a str>,
    fleet: impl Iterator<Item = &'a str>,
) -> Option<&'a str> {
    released
        .into_iter()
        .chain(fleet)
        .filter(|version| numbered(version))
        .reduce(|best, version| {
            if is_newer(version, best) {
                version
            } else {
                best
            }
        })
}

#[cfg(feature = "desktop")]
/// What the automatic update asked of each machine.
pub(crate) struct Asked<K> {
    /// Machines with a request in flight: one at a time for each.
    busy: HashSet<K>,
    /// Machines that took the request for a release, so they are not asked again.
    done: HashSet<(K, String)>,
    /// Machines whose request failed for a release: asked again once seen offline.
    failed: HashSet<(K, String)>,
}

#[cfg(feature = "desktop")]
impl<K> Default for Asked<K> {
    fn default() -> Self {
        Self {
            busy: HashSet::new(),
            done: HashSet::new(),
            failed: HashSet::new(),
        }
    }
}

#[cfg(feature = "desktop")]
impl<K: Eq + Hash + Copy> Asked<K> {
    /// Marks `machine` as being updated to `latest`; false when it already is or was.
    pub(crate) fn claim(&mut self, machine: K, latest: &str) -> bool {
        let key = (machine, latest.to_owned());

        !self.done.contains(&key) && !self.failed.contains(&key) && self.busy.insert(machine)
    }

    /// The request for `machine` ended: `taken` when the node has the update under way.
    pub(crate) fn finish(&mut self, machine: K, latest: &str, taken: bool) {
        self.busy.remove(&machine);
        let key = (machine, latest.to_owned());

        if taken {
            self.done.insert(key);
        } else {
            self.failed.insert(key);
        }
    }

    /// `behind` are the machines online and behind now: a failed one that is not among them
    /// went offline, and is asked again when it returns.
    pub(crate) fn seen(&mut self, behind: &HashSet<K>) {
        self.failed.retain(|(machine, _)| behind.contains(machine));
    }
}

/// The coding agents `env` reports.
pub(crate) fn installed_agents(env: &EnvReport) -> Vec<InstalledAgent> {
    CODERS
        .iter()
        .filter_map(|&coder| {
            let tool = env.tools.iter().find(|tool| tool.name == coder)?;

            Some(InstalledAgent {
                name: tool.name.clone(),
                version: bare_version(&tool.name, tool.version.as_deref()),
                signed_in: env
                    .logins
                    .iter()
                    .find(|login| login.tool == tool.name)
                    .map(|login| login.signed_in),
            })
        })
        .collect()
}

/// The bare version in what tool `name` printed: `0.162.1` for `codex-cli 0.162.1`, `2.2.5`
/// for `opencode v2.2.5`. The whole line when no word reads as a version.
pub(crate) fn bare_version(name: &str, raw: Option<&str>) -> String {
    let line = raw.unwrap_or_default().trim();

    for word in line.split_whitespace() {
        let mut word = word
            .trim_start_matches(['(', '"', '\'', ',', ';'])
            .trim_end_matches([')', '"', '\'', ',', ';', ':']);
        if let Some(rest) = word.strip_prefix(name)
            && rest.starts_with(|c: char| c.is_ascii_digit())
        {
            word = rest;
        }
        if let Some(rest) = word.strip_prefix(['v', 'V'])
            && rest.starts_with(|c: char| c.is_ascii_digit())
        {
            word = rest;
        }

        let version = word.starts_with(|c: char| c.is_ascii_digit())
            && word
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_.+-".contains(c))
            && word.contains('.');
        if version {
            return word.to_owned();
        }
    }

    line.to_owned()
}

#[cfg(test)]
#[path = "tests/machines.rs"]
mod tests;
