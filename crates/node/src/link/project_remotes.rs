//! Apply saved repository renames and remote changes locally, including after an offline machine returns.

use anyhow::{Context, Result, ensure};
use beep_projects::imports::repo::{renamed_remote, same_remote_target, valid_remote_name};
use beep_proto::node::mesh_state::{Place, ProjectRecord, RemoteChange, RemoteRename};
use std::{collections::BTreeMap, path::Path};
use tokio::{
    process::Command,
    time::{Duration, timeout},
};

pub(super) async fn apply(placed: impl Iterator<Item = (String, ProjectRecord, Place)>) {
    for (_, record, place) in placed {
        if record.remote_renames.is_empty() && record.remote_changes.is_empty() {
            continue;
        }

        let folder = Path::new(&place.folder);
        match timeout(Duration::from_secs(15), async {
            if !record.remote_renames.is_empty() {
                update(folder, &record.remote_renames).await?;
            }
            if !record.remote_changes.is_empty() {
                apply_changes(folder, &record.remote_changes).await?;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        {
            Ok(Ok(())) => {}
            Ok(Err(error)) => log::warn!("repository remote update is pending: {error:#}"),
            Err(_) => log::warn!("repository remote update timed out; it will be retried"),
        }
    }
}

fn git(folder: &Path) -> Command {
    let mut command = crate::process::command("git");
    for variable in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_CONFIG",
        "GIT_CONFIG_COUNT",
    ] {
        command.env_remove(variable);
    }
    command.arg("-C").arg(folder).kill_on_drop(true);
    command
}

async fn update(folder: &Path, renames: &[RemoteRename]) -> Result<()> {
    // Refuse Git's parent-directory discovery when the imported folder is not a checkout yet.
    if !folder.join(".git").exists() {
        return Ok(());
    }
    let output = git(folder)
        .args([
            "config",
            "--local",
            "--null",
            "--get-regexp",
            r"^remote\..*\.(url|pushurl)$",
        ])
        .output()
        .await?;
    ensure!(
        output.status.success() || output.status.code() == Some(1),
        "Git could not read remote URLs"
    );
    let text = std::str::from_utf8(&output.stdout).context("Git remote URLs are not UTF-8")?;

    for entry in text.split('\0').filter(|entry| !entry.is_empty()) {
        let Some((key, old)) = entry.split_once('\n') else {
            continue;
        };
        let mut new = old.to_owned();
        for rename in renames {
            if let Some(renamed) = renamed_remote(&new, rename) {
                new = renamed;
            }
        }
        if new == old {
            continue;
        }
        let output = git(folder)
            .args([
                "config",
                "--local",
                "--fixed-value",
                "--replace-all",
                key,
                &new,
                old,
            ])
            .output()
            .await?;
        ensure!(output.status.success(), "Git could not update a remote URL");
    }

    Ok(())
}

async fn apply_changes(folder: &Path, changes: &[RemoteChange]) -> Result<()> {
    if !folder.join(".git").exists() {
        return Ok(());
    }
    let output = git(folder)
        .args([
            "config",
            "--local",
            "--null",
            "--get-regexp",
            r"^remote\..*\.url$",
        ])
        .output()
        .await?;
    ensure!(
        output.status.success() || output.status.code() == Some(1),
        "Git could not read remote URLs"
    );
    let text = std::str::from_utf8(&output.stdout).context("Git remote URLs are not UTF-8")?;
    let mut current: BTreeMap<String, String> = BTreeMap::new();

    for entry in text.split('\0').filter(|entry| !entry.is_empty()) {
        let Some((key, url)) = entry.split_once('\n') else {
            continue;
        };
        let Some(name) = key
            .strip_prefix("remote.")
            .and_then(|key| key.strip_suffix(".url"))
        else {
            continue;
        };
        current.insert(name.to_owned(), url.trim().to_owned());
    }

    let mut target = current.clone();
    for change in changes {
        if !valid_remote_name(&change.name) {
            continue;
        }
        match (&change.from, &change.to) {
            (None, Some(to)) => {
                if !target.contains_key(&change.name) {
                    target.insert(change.name.clone(), to.clone());
                }
            }
            (Some(from), Some(to)) => {
                if target
                    .get(&change.name)
                    .is_some_and(|existing| same_remote_target(existing, from))
                {
                    target.insert(change.name.clone(), to.clone());
                }
            }
            (Some(from), None) => {
                if target
                    .get(&change.name)
                    .is_some_and(|existing| same_remote_target(existing, from))
                {
                    target.remove(&change.name);
                }
            }
            (None, None) => {}
        }
    }

    if target == current {
        return Ok(());
    }

    for name in current.keys() {
        if !target.contains_key(name) {
            let output = git(folder)
                .args(["remote", "remove", name])
                .output()
                .await?;
            ensure!(
                output.status.success(),
                "Git could not remove remote {name}"
            );
        }
    }

    for (name, url) in &target {
        match current.get(name) {
            None => {
                let output = git(folder)
                    .args(["remote", "add", "--", name, url])
                    .output()
                    .await?;
                ensure!(output.status.success(), "Git could not add remote {name}");
            }
            Some(existing) if existing != url => {
                let output = git(folder)
                    .args(["remote", "set-url", "--", name, url])
                    .output()
                    .await?;
                ensure!(
                    output.status.success(),
                    "Git could not update remote {name}"
                );
            }
            Some(_) => {}
        }
    }

    Ok(())
}

#[cfg(test)]
#[path = "../tests/link_project_remotes.rs"]
mod tests;
