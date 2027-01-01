//! The children a session started on other machines, as its own node keeps
//! them: noted before the order goes, stopped with the parent (and again
//! until the machine says so), and kept over a restart.

use super::links::{Links, RemoteKid};
use super::views::mark_ended;
use crate::agents::Session;
use crate::agents::session::parent_gone;
use beep_proto::SessionId;
use iroh::EndpointId;
use std::sync::Mutex;
use tokio_util::task::AbortOnDropHandle;

impl Links {
    /// Notes a child that runs on another machine, and has it stopped with
    /// its parent.
    pub(crate) fn adopt_remote(&self, parent: &Session, kid: RemoteKid) {
        {
            let mut remote = crate::lock(&self.remote);

            let known = |own: &RemoteKid| {
                own.parent == kid.parent && own.machine == kid.machine && own.id == kid.id
            };

            if !kid.pending() && remote.iter().any(known) {
                return;
            }

            remote.push(kid.clone());
        }
        crate::lock(&self.views.parents).insert(kid.parent.clone(), parent.id.clone());
        crate::events::open_changed();

        if kid.counts() {
            self.follow_kids(kid.machine);
        }

        self.watch_kids(parent, kid.parent);
    }

    /// The child of the start `start` has started as `id`.
    pub(crate) fn settle_remote(
        &self,
        parent: &SessionId,
        machine: EndpointId,
        start: u64,
        id: &SessionId,
    ) {
        {
            let mut remote = crate::lock(&self.remote);
            let known = remote
                .iter()
                .any(|kid| kid.parent == *parent && kid.machine == machine && kid.id == *id);
            let waiting = remote
                .iter()
                .position(|kid| kid.parent == *parent && kid.start == start && kid.pending());
            // An id already kept is no news.
            if let Some(at) = waiting.filter(|_| !known) {
                remote[at].id = id.to_owned();
            }
        }
        crate::events::open_changed();
    }

    /// The child kept as `from` is known on its machine as `to`.
    pub(crate) fn rename_remote(
        &self,
        parent: &SessionId,
        machine: EndpointId,
        from: &SessionId,
        to: &SessionId,
    ) {
        for kid in crate::lock(&self.remote).iter_mut() {
            if kid.parent == *parent && kid.machine == machine && kid.id == *from {
                kid.id = to.clone();
                kid.adopting = false;
            }
        }
        crate::events::open_changed();
    }

    /// The machine turned an adoption down: it keeps no child `id` of `parent`.
    pub(crate) fn drop_remote(&self, parent: &SessionId, machine: EndpointId, id: &SessionId) {
        crate::lock(&self.remote)
            .retain(|kid| !(kid.parent == *parent && kid.machine == machine && kid.id == *id));
        crate::events::open_changed();
    }

    /// The machine turned a start down: nothing runs there for it.
    pub(crate) fn forget_expected(&self, parent: &SessionId, start: u64) {
        {
            let mut remote = crate::lock(&self.remote);

            if let Some(at) = remote
                .iter()
                .position(|kid| kid.parent == *parent && kid.start == start && kid.pending())
            {
                remote.remove(at);
            }
        }
        crate::events::open_changed();
    }

    /// The children of `parent` that run on other machines.
    pub(crate) fn remote_kids(&self, parent: &SessionId) -> Vec<RemoteKid> {
        crate::lock(&self.remote)
            .iter()
            .filter(|kid| kid.parent == *parent)
            .cloned()
            .collect()
    }

    /// Notes that a child ended or was stopped: it stays in the parent's
    /// list to read, but frees its place.
    pub(crate) fn end_remote(&self, kid: &RemoteKid) {
        mark_ended(&self.remote, &self.following, kid);
    }

    /// A message opened the ended child `kid` again: it takes its place and
    /// is followed.
    pub(crate) fn revive_remote(&self, kid: &RemoteKid) {
        for known in crate::lock(&self.remote).iter_mut() {
            if known.parent == kid.parent && known.machine == kid.machine && known.id == kid.id {
                known.ended = false;
            }
        }

        self.follow_kids(kid.machine);
        crate::events::open_changed();
    }

    /// Watches `parent`, which started children on other machines under the
    /// id `name`: when it ends for good they are stopped, again and again
    /// for a while if their machine does not answer.
    fn watch_kids(&self, parent: &Session, name: SessionId) {
        let mut live = parent.live.clone();
        let remote = self.remote.clone();
        let following = self.following.clone();
        let membership = self.membership.clone();
        let parent = name.clone();
        let task = tokio::spawn(async move {
            if !parent_gone(&mut live).await {
                return;
            }

            let Some(mesh) = membership.get() else {
                return;
            };
            let kids = stopped(&remote, &parent);
            let (mesh, parent, remote, following) = (&mesh, &parent, &remote, &following);
            let stops = kids.iter().map(|kid| async move {
                // A session not yet said to be taken in is the user's own, and may
                // not be below this parent: it is given back, never stopped.
                if kid.adopting {
                    match super::peer::undo_adopt(mesh, parent, kid).await {
                        Ok(()) => crate::lock(remote).retain(|own| own != kid),
                        Err(e) => {
                            log::warn!("session {} on {} was not given back: {e}", kid.id, kid.name)
                        }
                    }

                    return;
                }

                match super::peer::stop_remote_retrying(mesh, parent, kid).await {
                    Ok(()) => mark_ended(remote, following, kid),
                    Err(e) => log::warn!(
                        "child {} on {} was not stopped: {e}; it closes itself once it finds \
                         its parent gone",
                        kid.id,
                        kid.name
                    ),
                }
            });
            futures::future::join_all(stops).await;
        });
        crate::lock(&self.watchers).insert(name, AbortOnDropHandle::new(task));
    }
}

/// The remote children of `parent` its end stops: not the independent ones.
pub(super) fn stopped(remote: &Mutex<Vec<RemoteKid>>, parent: &SessionId) -> Vec<RemoteKid> {
    crate::lock(remote)
        .iter()
        .filter(|kid| kid.parent == *parent && !kid.independent && !kid.ended && !kid.pending())
        .cloned()
        .collect()
}
