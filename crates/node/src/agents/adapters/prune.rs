//! Removing the adapter folders nothing needs: every version but the newest
//! of each agent, and the flat install older nodes made once a version
//! folder exists. It runs once as the node starts, before any session does:
//! no agent of an earlier run is still using one.

use super::layout;
use crate::known::{Adapter, KNOWN};
use std::{fs, path::Path};

/// Removes them under the adapters' folder `root`. One that cannot be
/// removed (a file in use on Windows) stays for the next start.
pub(in crate::agents) fn prune(root: &Path) {
    for known in KNOWN {
        if !matches!(known.adapter, Adapter::Npm { .. }) {
            continue;
        }

        let versions = layout::versions(root, known);
        let agent = layout::agent_dir(root, known.name);
        let mut old: Vec<_> = versions
            .iter()
            .skip(1)
            .map(|(_, path)| path.clone())
            .collect();

        // The flat install is a fallback while no version folder exists.
        if !versions.is_empty() {
            old.push(agent.join("node_modules"));
        }

        for folder in old {
            remove(&folder, fs::remove_dir_all(&folder));
        }

        if !versions.is_empty() {
            for file in ["package.json", "package-lock.json"] {
                let file = agent.join(file);
                remove(&file, fs::remove_file(&file));
            }
        }
    }
}

/// Logs that `path` went, or why it stays; a path that was not there is fine.
fn remove(path: &Path, removed: std::io::Result<()>) {
    match removed {
        Ok(()) => log::info!("removed the old adapter {}", path.display()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => log::info!("kept {} for now: {e}", path.display()),
    }
}

#[cfg(test)]
#[path = "../../tests/agents_adapters_prune.rs"]
mod tests;
