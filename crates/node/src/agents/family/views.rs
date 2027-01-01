//! What transcripts show of children on other machines. Each machine that
//! runs a child of this node's sessions has its `agents` list followed, and a
//! row that changed becomes the child's view at once, so the card in the
//! parent's transcript moves with the child. A machine from before it served
//! its list to a node is read when a transcript is, as `Views::of` does.

use super::links::{Following, Links, NO_AGENT, PENDING_FOR, RemoteKid, Views};
use super::peer::fetch_view;
use crate::agents::{child_view::ChildView, session::NODE_STOPPED};
use crate::logs::unix_now;
use crate::machine::elect::online;
use crate::membership::Membership;
use crate::peer_stream::{PeerWatch, REDIAL, Refused};
use anyhow::Result;
use beep_mesh::Mesh;
use beep_proto::SessionId;
use beep_proto::node::{
    agent::{SessionInfo, SessionsReply, Status, reply_line},
    events::{Topic, Value},
};
use beep_proto::watched;
use iroh::EndpointId;
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    select,
    time::{Instant, sleep},
};
use tokio_util::task::AbortOnDropHandle;

/// How long a child's state read from a machine that is not followed is
/// shown before it is read again.
const VIEW_FRESH: Duration = Duration::from_secs(5);

impl Views {
    /// The last state seen of `kid`, `parent`'s child; none before the first
    /// word of it comes back. A machine that is followed pushes its
    /// children's states; one that is not, or a child it has not shown yet,
    /// is read in the background.
    pub(crate) fn of(&self, mesh: &Mesh, parent: &SessionId, kid: &RemoteKid) -> Option<ChildView> {
        let key = (kid.machine, kid.id.clone());
        let live = self.is_live(kid.machine);
        let mut seen = crate::lock(&self.seen);
        let entry = seen.entry(key.clone()).or_default();
        let stale = entry.at.is_none_or(|at| at.elapsed() >= VIEW_FRESH);
        let due = if live { entry.view.is_none() } else { stale };
        let reading = entry
            .reading
            .as_ref()
            .is_some_and(|task| !task.is_finished());

        if due && !reading {
            let (views, mesh) = (self.clone(), mesh.clone());
            let (parent, kid) = (parent.to_owned(), kid.clone());
            entry.reading = Some(AbortOnDropHandle::new(tokio::spawn(async move {
                let view = fetch_view(&mesh, &parent, &kid).await;
                let live = views.is_live(kid.machine);
                let changed = {
                    let mut seen = crate::lock(&views.seen);
                    let Some(entry) = seen.get_mut(&key) else {
                        return;
                    };
                    entry.at = Some(Instant::now());

                    match view {
                        Ok(view) => {
                            let view = view.named(&kid.name);

                            // A view the machine pushed meanwhile is newer.
                            let newer = live && entry.view.is_some();

                            if newer || entry.view.as_ref() == Some(&view) {
                                false
                            } else {
                                entry.view = Some(view);
                                true
                            }
                        }
                        Err(e) => {
                            log::debug!("child {} on {}: {e}", kid.id, kid.name);
                            false
                        }
                    }
                };

                if changed {
                    views.announce(&parent);
                }
            })));
        }

        entry.view.clone()
    }

    fn is_live(&self, machine: EndpointId) -> bool {
        crate::lock(&self.live).contains(&machine)
    }

    /// Tells the followers of the transcript of `parent`, named as its
    /// children's links name it, that a child's card changed.
    pub(super) fn announce(&self, parent: &SessionId) {
        let session = crate::lock(&self.parents).get(parent).cloned();
        let keys: BTreeSet<SessionId> = [Some(parent.clone()), session]
            .into_iter()
            .flatten()
            .filter(|key| !key.as_ref().is_empty())
            .collect();

        for key in keys {
            self.events.changed(Topic::keyed("agent-children", &key));
        }
    }
}

/// Marks a machine's list as followed until it drops.
struct Watching {
    views: Views,
    machine: EndpointId,
}

impl Watching {
    fn begin(views: &Views, machine: EndpointId) -> Self {
        crate::lock(&views.live).insert(machine);

        Self {
            views: views.clone(),
            machine,
        }
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        crate::lock(&self.views.live).remove(&self.machine);
    }
}

/// What a pushed list says of a child.
#[derive(Debug)]
pub(super) struct Heard {
    pub(super) kid: RemoteKid,
    /// Its card is not as it was.
    pub(super) changed: bool,
    /// Its turn is done, it waits on the user or its session ended: what a
    /// row leaves out (spend, files, the error of an end) is read.
    pub(super) settled: bool,
    /// Its row says its session ended.
    pub(super) ended: bool,
}

/// Takes the rows of a pushed list as the views of `kids`, the children
/// that run on its machine: by the id the child had when it started, else by
/// the one its machine listed it under when it was last read. A row leaves
/// out what changes with every token, so a view keeps the spend, files and
/// error it had until they are read. A child with no row is no news. Says
/// which children's views changed or settled.
pub(super) fn hear(sessions: &[SessionInfo], kids: &[RemoteKid], views: &Views) -> Vec<Heard> {
    let mut seen = crate::lock(&views.seen);
    let mut heard = Vec::new();

    for kid in kids {
        let entry = seen.entry((kid.machine, kid.id.clone())).or_default();
        let listed = entry.view.as_ref().map(|view| view.key.clone());
        let row = sessions
            .iter()
            .find(|row| row.id == kid.id)
            .or_else(|| sessions.iter().find(|row| Some(&row.id) == listed.as_ref()));
        let Some(row) = row else {
            // One its machine lists no more, such as a child that stayed
            // closed over a restart: only reading it says how it stands.
            // One being adopted is not its machine's child yet.
            if !kid.adopting {
                heard.push(Heard {
                    kid: kid.clone(),
                    changed: false,
                    settled: true,
                    ended: true,
                });
            }
            continue;
        };
        let mut view = ChildView::of(row, &kid.id).named(&kid.name);

        if let Some(old) = &entry.view {
            view.files_changed = old.files_changed;
            view.tokens = old.tokens;
            view.cost_usd = old.cost_usd;
            view.error.clone_from(&old.error);
            view.issue = old.issue;

            // A row holds the first line of the reply: the full text read
            // before stays while it is that line.
            if reply_line(&old.last_message).unwrap_or_default() == row.last_message {
                view.last_message.clone_from(&old.last_message);
            }
        }

        let ended = row.state.status == Status::Ended;
        let settled = view.state != "working";
        let changed = entry.view.as_ref() != Some(&view);

        if changed {
            entry.view = Some(view);
            entry.at = Some(Instant::now());
        }

        if changed || ended {
            heard.push(Heard {
                kid: kid.clone(),
                changed,
                settled,
                ended,
            });
        }
    }

    heard
}

/// What a pushed list says of the sessions given to a parent that their machine
/// has not said it took in: one whose row names the parent is a child like any
/// other; one whose row names none, once the order has had its time, was never
/// taken in and is no child.
pub(super) fn settle_adopting(
    remote: &Mutex<Vec<RemoteKid>>,
    machine: EndpointId,
    sessions: &[SessionInfo],
) {
    let mut changed = false;
    crate::lock(remote).retain_mut(|kid| {
        let row = sessions.iter().find(|row| row.id == kid.id);

        let Some(row) = row.filter(|_| kid.adopting && kid.machine == machine) else {
            return true;
        };

        if row
            .parent
            .as_ref()
            .is_some_and(|link| link.session == kid.parent)
        {
            kid.adopting = false;
            changed = true;
        } else if unix_now().saturating_sub(kid.since) >= PENDING_FOR.as_secs() {
            changed = true;

            return false;
        }

        true
    });

    if changed {
        crate::events::open_changed();
    }
}

/// Reads `kid` from its machine once its turn is done or its session ended,
/// for what a row leaves out. True when its session ended for good: an end
/// with the node resumes with it, and one that cannot be read is not.
async fn read_again(mesh: &Mesh, views: &Views, kid: &RemoteKid) -> bool {
    let view = match fetch_view(mesh, &kid.parent, kid).await {
        Ok(view) => view.named(&kid.name),
        Err(e) if e.starts_with(NO_AGENT) => return true,
        Err(e) => {
            // The machine may be going down: its next push or its return
            // says how the child stands.
            log::debug!("child {} on {}: {e}", kid.id, kid.name);

            return false;
        }
    };
    let gone = view.state == "ended" && view.error.as_deref() != Some(NODE_STOPPED);
    let changed = {
        let mut seen = crate::lock(&views.seen);
        let entry = seen.entry((kid.machine, kid.id.clone())).or_default();
        let changed = entry.view.as_ref() != Some(&view);

        if changed {
            entry.view = Some(view);
            entry.at = Some(Instant::now());
        }

        changed
    };

    if changed {
        views.announce(&kid.parent);
    }

    gone
}

/// What the follow of a machine works on.
#[derive(Clone)]
struct Feed {
    membership: Membership,
    remote: Arc<Mutex<Vec<RemoteKid>>>,
    following: Following,
    views: Views,
}

impl Links {
    /// Follows the `agents` list of `machine` for the cards of the children
    /// that run there, until none of them counts.
    pub(super) fn follow_kids(&self, machine: EndpointId) {
        let mut held = crate::lock(&self.following);

        if held.contains_key(&machine) {
            return;
        }

        let feed = Feed {
            membership: self.membership.clone(),
            remote: self.remote.clone(),
            following: self.following.clone(),
            views: self.views.clone(),
        };
        held.insert(
            machine,
            AbortOnDropHandle::new(tokio::spawn(follow_machine(feed, machine))),
        );
    }
}

/// Stops following `machine` when none of its children counts. True when it
/// is not followed.
fn release(remote: &Mutex<Vec<RemoteKid>>, following: &Following, machine: EndpointId) -> bool {
    let mut held = crate::lock(following);
    let busy = crate::lock(remote)
        .iter()
        .any(|kid| kid.machine == machine && kid.counts());

    if !busy {
        held.remove(&machine);
    }

    !busy
}

/// `kid` ended: it frees its place, and its machine is not followed once it
/// has no other child that counts.
pub(super) fn mark_ended(remote: &Mutex<Vec<RemoteKid>>, following: &Following, kid: &RemoteKid) {
    for known in crate::lock(remote).iter_mut() {
        if known.parent == kid.parent && known.machine == kid.machine && known.id == kid.id {
            known.ended = true;
        }
    }

    release(remote, following, kid.machine);
    crate::events::open_changed();
}

/// Follows `machine`'s list while it is online, dialing it again when the
/// stream drops. Ends when no child there counts.
async fn follow_machine(feed: Feed, machine: EndpointId) {
    let mut meshes = feed.membership.subscribe();

    loop {
        if release(&feed.remote, &feed.following, machine) {
            return;
        }

        let Some(mesh) = watched::read(&meshes, Clone::clone) else {
            if meshes.changed().await.is_err() {
                return;
            }

            continue;
        };

        if mesh.me() == machine {
            return;
        }

        let mut updates = mesh.updates();

        // Presence moves the follow: dial while the machine is online, wait
        // for the mesh to say it is back while it is not.
        if !online(&mesh).contains(&machine) {
            select! {
                changed = updates.changed() => if changed.is_err() { return },
                changed = meshes.changed() => if changed.is_err() { return },
            }

            continue;
        }

        match follow(&feed, &mesh, machine).await {
            Err(e) if e.downcast_ref::<Refused>().is_some() => {
                // A machine from before it served its list to a node: its
                // children are read when a transcript is.
                log::debug!("the agents of {machine} are not followed: {e:#}");
                crate::lock(&feed.following).remove(&machine);

                return;
            }
            Err(e) => log::debug!("the agents of {machine} are not followed: {e:#}"),
            Ok(()) => return,
        }

        // Retry while the machine stays online; a drop it shows is waited on above.
        sleep(REDIAL).await;
    }
}

/// Takes each list `machine` pushes as the views of its children here, until
/// the stream ends. `Ok` once no child there counts.
async fn follow(feed: &Feed, mesh: &Mesh, machine: EndpointId) -> Result<()> {
    let mut watch = PeerWatch::open(mesh, machine, Topic::new("agents")).await?;
    let _live = Watching::begin(&feed.views, machine);

    loop {
        let value = watch.next().await?;
        let Value::Sessions(reply) = value else {
            continue;
        };
        let SessionsReply::Sessions { sessions } = *reply else {
            continue;
        };
        settle_adopting(&feed.remote, machine, &sessions);
        let kids: Vec<RemoteKid> = crate::lock(&feed.remote)
            .iter()
            .filter(|kid| kid.machine == machine && kid.counts() && !kid.pending())
            .cloned()
            .collect();

        for heard in hear(&sessions, &kids, &feed.views) {
            if heard.changed {
                feed.views.announce(&heard.kid.parent);
            }

            if heard.settled {
                let gone = read_again(mesh, &feed.views, &heard.kid).await;

                if heard.ended && gone {
                    mark_ended(&feed.remote, &feed.following, &heard.kid);
                }
            }
        }

        if release(&feed.remote, &feed.following, machine) {
            return Ok(());
        }
    }
}
