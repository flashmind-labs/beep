//! Deleting the folder a project leaves on a machine it was taken off, when the user asks: only
//! once the node there has stopped syncing it, so the delete never reaches the other machines,
//! and never a folder that holds more than that project.

use crate::{
    desk::Desk,
    error::{FleetError, Result},
    last_copy::{Safe, prefix},
    records::{find_project, placed, projects, read},
};
use beep_mesh::Key;
use beep_projects::{ShellOutput, imports::ImportError, model::plain_path, quote};
use beep_proto::FolderCheck;
use beep_proto::node::{
    events::{Read, Value},
    mesh_state::SyncSpec,
    sync::{PROTOCOL, Reply, Request},
};
use iroh::EndpointId;
use std::time::Duration;
use tokio::time::timeout;

/// How long the node there has to stop syncing the project.
const STOP_WAIT: Duration = Duration::from_secs(20);
/// How long the node has to say what it syncs when asked outright.
const ASK_WAIT: Duration = Duration::from_secs(10);
/// How long the delete may take.
const DELETE_LIMIT: Duration = Duration::from_secs(120);
/// What the script prints before what it did.
const MARK: &str = "BEEP_RM:";

impl Desk {
    /// What deleting `project`'s folder on `machine` would do, asked before it is done:
    /// writes nothing.
    pub async fn delete_check(&self, project: &str, machine: &str) -> Result<FolderCheck> {
        let stored = find_project(&self.mesh, project).ok_or(FleetError::NotFound)?;
        let id: EndpointId = machine.parse().map_err(|_| ImportError::NoSuchMachine)?;
        let Some(place) = stored.places.get(&id) else {
            return Err(FleetError::refused(format!(
                "{} is not on {}.",
                stored.name,
                self.mesh.name_of(id)
            )));
        };
        let checked = match self.folder_refused(&stored.name, id, &place.folder).await {
            Some(why) => Err(why),
            None => {
                self.check_last_copy(&stored.name, id, &place.folder, None)
                    .await
            }
        };

        Ok(match checked {
            Ok(safe) => FolderCheck {
                stays: None,
                only_here: safe.lines(),
                confirm: safe.confirm(),
            },
            Err(why) => FolderCheck {
                stays: Some(self.kept(id, &place.folder, &why)),
                ..FolderCheck::default()
            },
        })
    }

    /// The sentence for a folder that stays, and why.
    pub(crate) fn kept(&self, machine: EndpointId, folder: &str, why: &str) -> String {
        let name = self.mesh.name_of(machine);

        format!("The folder {} on {name} stays: {why}", plain_path(folder))
    }

    /// Why `folder` is never deleted, whoever else has its files.
    pub(crate) async fn folder_refused(
        &self,
        project: &str,
        machine: EndpointId,
        folder: &str,
    ) -> Option<String> {
        let Some(seen) = self.seen_one(machine).await else {
            return Some("the machine is not in the mesh.".to_owned());
        };
        let others: Vec<String> = projects(&self.mesh)
            .into_iter()
            .filter(|other| other.name != project)
            .filter_map(|other| other.places.get(&machine).map(|p| p.folder.clone()))
            .collect();
        // Without them, the home folder and the shared ones cannot be told apart.
        let Some(env) = seen.env.as_ref() else {
            return Some("the machine did not say which folders it shares.".to_owned());
        };
        let roots: Vec<&str> = std::iter::once(env.home.as_str())
            .chain(env.syncthing.iter().map(|f| f.path.as_str()))
            .collect();

        why_kept(&plain_path(folder), &roots, &others)
    }

    /// Deletes `folder`, which `project` had on `machine`, after `safe` saw that it holds no
    /// last copy, and says what became of it.
    pub(crate) async fn delete_left_folder(
        &self,
        project: &str,
        machine: EndpointId,
        folder: &str,
        safe: Safe,
    ) -> String {
        let shown = plain_path(folder).into_owned();
        let name = self.mesh.name_of(machine);
        let kept = |why: &str| self.kept(machine, folder, why);

        if let Some(why) = self.folder_refused(project, machine, folder).await {
            return kept(&why);
        }

        let Some(seen) = self.seen_one(machine).await else {
            return kept("the machine is not in the mesh.");
        };
        let Ok(shell) = seen.machine.shell() else {
            return kept("the machine is offline.");
        };
        // The records are written, so the node may drop the project at once. A node that
        // does not take the word keeps the project listed, and the folder stays.
        self.tell_delete_is_safe(machine, project).await;

        if !self.stopped_syncing(machine, project).await {
            return kept("its node did not say it stopped syncing it.");
        }
        // Waiting took a while, and a write made before the removal can have arrived.
        if self.on_machine_again(project, machine) {
            return kept("the project was put on the machine again.");
        }

        if let Err(why) = self.check_still(project, machine, folder, &safe).await {
            return kept(&why);
        }

        let Some(id) = safe.mark.as_deref() else {
            return kept("it was not looked at before.");
        };
        let script = delete_script(&shown, id);
        let said = |ran: &ShellOutput, what: &str| ran.output.contains(&format!("{MARK} {what}"));
        let part = |why: &str| format!("Only part of {shown} on {name} was deleted: {why}");

        match shell.run(&script, DELETE_LIMIT).await {
            Ok(ran) if said(&ran, "deleted") => format!("Deleted {shown} on {name}."),
            Ok(ran) if said(&ran, "missing") => format!("{shown} was not on {name}."),
            Ok(ran) if said(&ran, "changed") => {
                kept("something in it changed while it was being removed.")
            }
            Ok(ran) if said(&ran, "removing") && ran.timed_out => {
                part("it did not finish in time.")
            }
            Ok(ran) if said(&ran, "removing") => part(&reason(&ran)),
            Ok(ran) => kept(&reason(&ran)),
            // Nothing tells how far it came.
            Err(e) => format!("{shown} on {name} may be partly deleted: {e:#}"),
        }
    }

    async fn tell_delete_is_safe(&self, machine: EndpointId, project: &str) {
        let Ok(client) = self.machines.client(machine).await else {
            return;
        };
        let request = Request::DeleteIsSafe {
            project: project.to_owned(),
        };
        let told = timeout(ASK_WAIT, client.call::<_, Reply>(PROTOCOL, &request)).await;

        if !matches!(told, Ok(Ok(Reply::DeleteNoted {}))) {
            log::debug!("the node did not take that {project} may be deleted");
        }
    }

    /// Whether the records name `machine` for `project` again: in its sync, or with a
    /// checkout.
    fn on_machine_again(&self, project: &str, machine: EndpointId) -> bool {
        let sync = Key::Sync(project.to_owned());
        let named = self.mesh.get(&sync).is_some()
            && read::<SyncSpec>(&self.mesh, &sync)
                .is_none_or(|spec| spec.folders.contains_key(&machine));

        named || placed(&self.mesh, project).contains_key(&machine)
    }

    /// Whether the node on `machine` no longer syncs `project`: waits for the sync status the
    /// node pushes to drop it, then asks once, for a node released before its list rang.
    async fn stopped_syncing(&self, machine: EndpointId, project: &str) -> bool {
        let Ok(client) = self.machines.client(machine).await else {
            return false;
        };
        let dropped = client.snapshot_until(Read::SyncList, |value| match value {
            Value::Sync(reply) => match reply.as_ref() {
                Reply::Status { projects } => projects
                    .iter()
                    .all(|status| status.name != project)
                    .then_some(()),
                _ => None,
            },
            _ => None,
        });

        if matches!(timeout(STOP_WAIT, dropped).await, Ok(Ok(()))) {
            return true;
        }

        let asked = client.call(PROTOCOL, &Request::Status {});

        matches!(
            timeout(ASK_WAIT, asked).await,
            Ok(Ok(Reply::Status { projects })) if projects.iter().all(|status| status.name != project)
        )
    }
}

/// Looks and deletes by one script, so nothing comes in between: anything in `folder` with a
/// newer ctime than the mark of run `id` keeps it. Git may rewrite its index whenever it is
/// asked, which changes no content. A folder gone before it is entered is told apart from one
/// that cannot be.
fn delete_script(folder: &str, id: &str) -> String {
    format!(
        "d={word}\n\
             if command -v cygpath >/dev/null 2>&1; then d=$(cygpath -u -- \"$d\"); fi\n\
             if [ ! -e \"$d\" ]; then echo '{MARK} missing'; exit 0; fi\n\
             cd -- \"$d\" || exit 1\n\
             {prefix}\
             [ -f \"${{p}}mark.tmp\" ] || {{ echo 'the mark made before the look is gone'; exit 1; }}\n\
             n=$(find . -cnewer \"${{p}}mark.tmp\" ! -path . ! -path ./.git ! -path ./.git/index ! -name 'beep-{id}-*' ! -name '.beep-{id}-*') || exit 1\n\
             rm -f -- \"${{p}}mark.tmp\"\n\
             if [ -n \"$n\" ]; then echo '{MARK} changed'; exit 0; fi\n\
             cd / || exit 1\n\
             echo '{MARK} removing'\n\
             rm -rf -- \"$d\" 2>&1 && echo '{MARK} deleted'\n",
        word = quote(folder),
        prefix = prefix(id),
    )
}

/// Why a script failed: what it said, else how it ended.
fn reason(ran: &ShellOutput) -> String {
    let said: Vec<&str> = ran
        .output
        .lines()
        .filter(|line| !line.starts_with(MARK))
        .collect();
    let said = said.join("\n").trim().to_owned();

    match ran.exit_code {
        _ if ran.timed_out => "it did not finish in time.".to_owned(),
        _ if !said.is_empty() => said,
        Some(code) => format!("the command failed with code {code}."),
        None => "the command was cut off.".to_owned(),
    }
}

/// Why `folder` is not deleted, or `None` when it may be: a disk's root, the home folder or a
/// Syncthing share (`roots`), or a folder that holds or lies in another project's (`others`).
fn why_kept(folder: &str, roots: &[&str], others: &[String]) -> Option<String> {
    let folder = normal(folder);

    if folder.matches('/').count() < 2 {
        return Some("it is too near the root of the disk.".to_owned());
    }

    if roots.iter().any(|root| normal(root) == folder) {
        return Some("it is the home folder or a shared folder.".to_owned());
    }

    if let Some(other) = others.iter().find(|other| {
        let other = normal(other);
        within(&other, &folder) || within(&folder, &other)
    }) {
        return Some(format!("another project lives in {}.", plain_path(other)));
    }
    None
}

/// `path` without the Windows prefix, with `/` between parts and no trailing one, lower case on
/// Windows, where case does not tell folders apart.
pub(crate) fn normal(path: &str) -> String {
    let plain = plain_path(path);
    let windows = plain.contains('\\') || plain.as_bytes().get(1) == Some(&b':');
    let slashed = plain.replace('\\', "/");
    let trimmed = slashed.trim_end_matches('/');
    if windows {
        trimmed.to_lowercase()
    } else {
        trimmed.to_owned()
    }
}

/// Whether `path` is `folder` or lies in it.
pub(crate) fn within(path: &str, folder: &str) -> bool {
    path == folder
        || path
            .strip_prefix(folder)
            .is_some_and(|rest| rest.starts_with('/'))
}

#[cfg(test)]
#[path = "tests/left_folder.rs"]
mod tests;
