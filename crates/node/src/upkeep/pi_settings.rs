//! Keeps pi's `settings.json` in step with the shared `settings/pi` record: the mesh's changes are
//! merged into the file, and edits made in the file are offered to a desktop, which saves them for
//! every machine. Woken by the mesh and by the file, never by a timer.

use crate::{
    agents::pi_settings::{LOCK, entries, reconcile},
    events::paths::Paths,
    logs::found::pi,
    peer_stream::{forward_until_done, online_desktops},
    tools::ProjectTools,
};
use beep_mesh::{Key, Mesh};
use beep_proto::{
    SessionId,
    node::tools::{ImportPiSettingsArgs, Reply, Request, Tool},
};
use iroh::EndpointId;
use std::sync::Arc;
use tokio::{sync::Notify, task::spawn_blocking};

/// Reconciles now, and on every change of the mesh or of pi's file, until the mesh stops.
/// `project_tools` is set on a desktop's own node, which asks its desktop directly; any other node
/// asks the first desktop online.
pub(crate) async fn follow(mesh: Mesh, project_tools: Option<Arc<dyn ProjectTools>>) {
    let Some(dir) = pi::agent_dir() else {
        return;
    };
    let changed = Arc::new(Notify::new());
    let _watch = match Paths::new("pi-settings", {
        let changed = changed.clone();
        move |_| changed.notify_one()
    }) {
        Ok(watch) => match watch
            .replace(vec![dir.join("settings.json"), dir.join(LOCK)])
            .await
        {
            Ok(()) => Some(watch),
            Err(e) => {
                log::debug!("pi's settings are not watched: {e:#}");
                None
            }
        },
        Err(e) => {
            log::debug!("pi's settings are not watched: {e:#}");
            None
        }
    };
    let mut updates = mesh.updates();
    // The offer a desktop took, so a wake before the mesh shows it does not send it again.
    let mut taken: Option<ImportPiSettingsArgs> = None;
    // How the mesh stood when an offer failed: it is tried again when that changes.
    let mut failed: Option<Standing> = None;

    loop {
        let standing = standing(&mesh);
        let record = entries(&mesh);
        let folder = dir.clone();
        let offer = match spawn_blocking(move || reconcile(&folder, &record)).await {
            Ok(Ok(offer)) => offer,
            Ok(Err(e)) => {
                log::warn!("pi's shared settings were not merged: {e:#}");
                None
            }
            Err(_) => None,
        };

        match offer {
            None => {
                taken = None;
                failed = None;
            }
            Some(offer) if taken.as_ref() == Some(&offer) => {}
            Some(offer) if failed.as_ref() != Some(&standing) => {
                failed = match send(&mesh, project_tools.as_ref(), &offer).await {
                    Sent::Taken => {
                        taken = Some(offer);
                        None
                    }
                    Sent::Failed => Some(standing),
                };
            }
            Some(_) => {}
        }

        tokio::select! {
            changed = updates.changed() => if changed.is_err() {
                return;
            },
            () = changed.notified() => {}
        }
    }
}

/// What an offer depends on in the mesh: the desktops online and the fields it is based on.
#[derive(PartialEq, Eq)]
struct Standing {
    desktops: Vec<EndpointId>,
    record: Vec<(Key, Vec<u8>)>,
}

fn standing(mesh: &Mesh) -> Standing {
    Standing {
        desktops: online_desktops(mesh).into_iter().map(|d| d.id).collect(),
        record: mesh.scan("settings/pi/"),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Sent {
    Taken,
    /// No desktop saved it, or the record had changed.
    Failed,
}

async fn send(
    mesh: &Mesh,
    project_tools: Option<&Arc<dyn ProjectTools>>,
    offer: &ImportPiSettingsArgs,
) -> Sent {
    let Ok(args) = serde_json::to_string(offer) else {
        return Sent::Failed;
    };
    let reply = match project_tools {
        Some(projects) => projects.import_pi_settings(args).await,
        None => {
            let request = Request {
                session: SessionId::default(),
                tool: Tool::ImportPiSettings,
                args,
                approved: Default::default(),
            };
            forward_until_done(mesh, &request).await
        }
    };

    sent(reply)
}

fn sent(reply: Reply) -> Sent {
    match reply {
        Reply::Done {
            text,
            failed: false,
        } => {
            log::info!("offered pi's settings: {text}");

            Sent::Taken
        }
        Reply::Done { text, .. } => {
            log::info!("pi's settings wait for a desktop: {text}");

            Sent::Failed
        }
        _ => Sent::Failed,
    }
}

#[cfg(test)]
#[path = "../tests/upkeep_pi_settings.rs"]
mod tests;
