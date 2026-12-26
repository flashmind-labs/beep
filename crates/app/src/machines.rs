//! What the Machines rows show of a machine's report, as the desktop app before this one did.

use beep_proto::node::EnvReport;
use serde::{Deserialize, Serialize};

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
