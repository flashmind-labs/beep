//! Agents that start agents (`start_agent`): the link from a child session
//! to its parent, the limits on how far and how wide that goes, who may
//! reach whom, and what happens to children when the parent stops.
//!
//! A child is a normal session. Its `SessionInfo::parent` says who started
//! it; the parent's node keeps only the children that run on other machines
//! (`RemoteKid`). Depth and count are checked by the node that starts the
//! child, from the link the caller passes, so a chain across machines
//! cannot get around them.

use super::{Session, delete::Delete, live::Live, session::Command};
use crate::agents::sessions;
use crate::known::known;
use beep_proto::SessionId;
use beep_proto::node::agent::{ParentLink, Status};
use beep_proto::watched;
use std::{collections::HashSet, sync::Arc, time::Duration};
use tokio::sync::watch;

mod adopt;
mod changes;
pub(crate) mod links;
pub(crate) mod notes;
mod orphans;
pub(crate) mod peer;
mod remote;
mod views;

use links::MAX_DEPTH;
pub(crate) use links::NO_AGENT;
pub(crate) use links::{ChildNote, ChildStart, RemoteKid, Review, Waiting, Who};
pub(crate) use notes::Since;

/// The family trees the node takes part in: who is whose child, here and on
/// other machines, and what they tell each other.
pub(crate) struct Family {
    pub(super) sessions: Arc<sessions::Sessions>,
    pub(super) links: Arc<links::Links>,
    pub(super) delete: Arc<Delete>,
    /// How long a child stays open after its result reached its parent.
    pub(super) close_after: Duration,
}

impl Family {
    /// The calling session `session` of this node, and who it is to its
    /// children.
    pub(crate) fn caller(&self, session: &SessionId) -> Option<(Arc<Session>, Who)> {
        let found = self.sessions.get(session)?;
        let who = self.who_of(&found);
        Some((found, who))
    }

    /// Who `session` is to its children.
    pub(super) fn who_of(&self, session: &Session) -> Who {
        Who {
            machine: self.links.me(),
            session: session.link_name(),
        }
    }

    /// The link a child of `parent` carries, or why it may not be started.
    pub(crate) fn link_for(&self, parent: &Session, who: &Who) -> Result<ParentLink, String> {
        let info = parent.info();
        let above = info.parent.as_ref();
        let depth = above.map_or(0, |rosters| rosters.depth).saturating_add(1);

        if depth > MAX_DEPTH {
            return Err(too_deep());
        }

        let (root_machine, root) = match above {
            Some(link) => (link.root_machine, link.root.clone()),
            None => (who.machine, who.session.clone()),
        };
        Ok(ParentLink {
            machine: who.machine,
            session: who.session.clone(),
            key: parent.id.clone(),
            root_machine,
            root,
            depth,
            others: 0,
            agent: info.agent.clone(),
            mode: None,
            background: false,
            independent: false,
            reopens: false,
        })
    }

    pub(super) fn children_count(&self, who: &Who) -> usize {
        children_count(&self.sessions, &self.links, who)
    }

    /// Hands `text`, from the agent `from`, to the live session `id` here,
    /// which counts it against `PEER_MESSAGES`.
    pub(crate) async fn message(
        &self,
        from: &SessionId,
        id: &SessionId,
        text: String,
    ) -> Result<(), String> {
        let session = self
            .sessions
            .peers(None)
            .into_iter()
            .find(|session| session.id == *id || session.link_name() == *id)
            .filter(|session| session.link_name() != *from)
            .ok_or_else(|| format!("No agent {id} runs there. Use list_agents to find one."))?;

        session.take_peer_message()?;
        session.order(Command::Steer(text.into())).await
    }

    /// Hands `text`, from its parent, to the child `child` here. What the
    /// child does with it is the parent's to hear the end of, whoever began
    /// the turn it joins.
    pub(crate) async fn tell_child(child: &Session, text: String) -> Result<(), String> {
        child.set_user_turn(false).await;
        child.order(Command::Steer(text.into())).await
    }

    /// Hands `text`, from a paired companion, tagged as a peer message so Beep
    /// tags are neutralized and permission prompts cannot be answered via
    /// plain steers.
    pub(crate) async fn tell_companion(
        session: &Session,
        peer: iroh::EndpointId,
        name: &str,
        text: String,
    ) -> Result<(), String> {
        let tagged = crate::tags::from_teammate(&peer.fmt_short().to_string(), name, &text);
        session.order(Command::Steer(tagged.into())).await
    }

    /// Answers an open question, option form or plan prompt in `session` on
    /// behalf of a paired companion; permission approvals are refused.
    pub(crate) async fn answer_companion(
        session: &Session,
        question: Option<u32>,
        reply: String,
    ) -> Result<(), String> {
        session
            .order(Command::CompanionAnswer { question, reply })
            .await
    }

    /// Puts `session`, which came from another machine, in its family
    /// here: it tells its parent how it stands, and its children that came
    /// before it tell it and end with it, as those started after it do.
    pub(in crate::agents) fn join_family(&self, session: &Arc<Session>) {
        self.watch_parent(session, Since::Start);

        for child in self.sessions.children_of(&self.who_of(session)) {
            self.watch_parent(&child, Since::Start);

            if !child.info().parent.is_some_and(|link| link.independent) {
                child.follow(session.live.clone());
            }
        }
    }

    /// The parent's state, when it runs here: the child ends with it.
    pub(super) fn parent_live_of(&self, link: &ParentLink) -> Option<watch::Receiver<Live>> {
        (link.machine == self.links.me())
            .then(|| self.sessions.get(&link.session))
            .flatten()
            .filter(|_| !link.independent)
            .map(|parent| parent.live.clone())
    }

    /// Stops the turn of `child` on behalf of a parent on another machine,
    /// and with `stop_all` its queued messages too; then its family.
    pub(crate) async fn stop_turn(&self, child: &Arc<Session>, stop_all: bool) {
        let command = if stop_all {
            Command::StopAll { by_user: false }
        } else {
            Command::Cancel { by_user: false }
        };
        // Refused when no turn runs.
        let _ = child.order(command).await;
        self.cancel_family(child).await;
    }

    /// Stops everything `session` started, here and on other machines, to
    /// go with the parent's own Stop all. They stop at once,
    /// side by side, so one machine that does not answer holds up none of
    /// the others; what already ended is left alone.
    pub(crate) async fn cancel_family(&self, session: &Arc<Session>) {
        let mut local: Vec<Arc<Session>> = Vec::new();
        let mut remote: Vec<(SessionId, RemoteKid)> = Vec::new();
        let mut seen = HashSet::new();
        let mut queue = vec![session.clone()];

        while let Some(next) = queue.pop() {
            if !seen.insert(next.id.clone()) {
                continue;
            }

            let who = self.who_of(&next);

            for kid in self.sessions.children_of(&who) {
                if watched::read(&kid.live, |live| live.status() != Status::Ended) {
                    queue.push(kid.clone());
                    local.push(kid);
                }
            }

            for kid in self.links.remote_kids(&who.session) {
                if kid.counts() && !kid.pending() {
                    remote.push((who.session.clone(), kid));
                }
            }
        }

        let mesh = self.links.mesh();
        let remote = remote.iter().map(|(parent, kid)| async {
            let Some(mesh) = &mesh else {
                return;
            };

            if let Err(e) = peer::stop_remote(mesh, parent, kid, true).await {
                log::warn!("child {} on {} was not stopped: {e}", kid.id, kid.name);
            }
        });
        let local = local.iter().map(|kid| async {
            // Refused when the child has ended.
            let _ = kid.order(Command::StopAll { by_user: false }).await;
        });
        futures::future::join(
            futures::future::join_all(remote),
            futures::future::join_all(local),
        )
        .await;
    }
}

/// How many children of `who` are open, here and elsewhere.
fn children_count(sessions: &sessions::Sessions, links: &links::Links, who: &Who) -> usize {
    let remote = links
        .remote_kids(&who.session)
        .iter()
        .filter(|kid| kid.counts())
        .count();

    sessions.local_children(who) + remote
}

/// The mode a reviewer child starts in: its harness's read-only mode, when
/// it has one. Any other child starts in its harness's default.
pub(super) fn review_mode(harness: &str) -> Option<String> {
    known(harness)
        .and_then(|known| known.read_only_mode)
        .map(str::to_owned)
}

pub(super) fn too_deep() -> String {
    format!(
        "Not started: agents may start agents at most {MAX_DEPTH} levels deep, and this one is \
         at the limit."
    )
}

/// How long `wait` waits at most on a child or a review.
pub(crate) const WAIT_LIMIT: Duration = Duration::from_secs(45);

#[cfg(test)]
#[path = "../tests/agents_family.rs"]
mod tests;
