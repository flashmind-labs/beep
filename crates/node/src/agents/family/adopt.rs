//! Giving a running session to a manager: the manager's node makes it a
//! child, the node of the session takes it in as a start would, and the
//! manager is told once.

use super::links::{ChildNote, MAX_DEPTH, NoteState, RemoteKid, Root};
use super::notes::{Since, deliver};
use super::peer::{self, Answer, PeerAdopt, UNKNOWN_TOOL, parse_view};
use super::{Family, too_deep};
use crate::agents::child_reach::ChildId;
use crate::agents::child_view::ChildView;
use crate::agents::machine_list::{Machine, machine_name};
use crate::agents::{Session, live::Live, session::Command};
use crate::text::cut;
use beep_proto::SessionId;
use beep_proto::node::agent::{ParentLink, Status};
use beep_proto::watched;
use iroh::EndpointId;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

/// How often, and after how long a pause that grows, an adoption is sent when
/// the machine does not answer. All of it ends well before an expected child
/// stops counting.
const ADOPT_TRIES: u32 = 3;
const ADOPT_PAUSE: Duration = Duration::from_secs(5);
/// The most of a question the note of a given session says.
const ASKED_MAX: usize = 200;

impl Family {
    /// Makes `session`, which runs on `machine` (here when `None`), a child
    /// of the live session `manager` here, and tells the manager. Refused
    /// when the limits do, and by the node of the session when it has a
    /// parent, is a reviewer or has ended.
    pub(crate) async fn adopt(
        &self,
        manager: &SessionId,
        session: &SessionId,
        machine: Option<EndpointId>,
    ) -> Result<(), String> {
        let manager = self
            .sessions
            .get(manager)
            .ok_or_else(|| format!("There is no session {manager} here."))?;

        if manager.reviewer || watched::read(&manager.live, is_ended) {
            return Err("The manager is not running.".to_owned());
        }

        let who = self.who_of(&manager);
        let link = self.link_for(&manager, &who)?;
        let mesh = self.links.mesh();
        let here = machine.is_none_or(|machine| Some(machine) == self.links.me());
        let (view, taken) = if here {
            let child = self
                .sessions
                .get(session)
                .ok_or_else(|| format!("There is no session {session} here."))?;
            let new = self.take_in(&child, link).await?;
            let view = ChildView::of(&child.info(), &child.link_name())
                .named(&machine_name(mesh.as_ref()));

            (view, new.then_some(child))
        } else {
            let (Some(mesh), Some(machine)) = (&mesh, machine) else {
                return Err("This machine is in no mesh.".to_owned());
            };
            let target = mesh
                .code_hosts()
                .into_iter()
                .find(|status| status.device.id == machine && status.online)
                .map(Machine::from)
                .ok_or("That machine is not online.")?;
            let view = self
                .adopt_there(&manager, &who.session, &target, session, link)
                .await?;

            (view, None)
        };
        // One that was the manager's child already is no news.
        if here && taken.is_none() {
            return Ok(());
        }

        let name = view.title.clone().unwrap_or_else(|| view.harness.clone());
        let mut text = match &view.branch {
            Some(branch) => format!("{name} on branch {branch}"),
            None => name.clone(),
        };

        // Its own note of a question may come first: it is said here too.
        if let Some(question) = &view.question {
            text = format!("{text}. It waits on the user: {}", cut(question, ASKED_MAX));
        }

        let note = ChildNote {
            id: ChildId::from(view.id.as_str()).session,
            key: view.key.clone(),
            text,
            name,
            state: NoteState::Adopted,
        };
        let told = deliver(&manager, &self.links.waits, &view.id, &note, None).await;

        // The session tells of itself only after it was told of: it may already ask.
        if let Some(child) = taken {
            self.watch_parent(&child, Since::Now);
        }

        told
    }

    /// Has `machine`, which the manager `name` is on this node, take its
    /// session `session` in. The child is kept under the session's own id
    /// before the order goes, so its first note or question finds it.
    async fn adopt_there(
        &self,
        manager: &Arc<Session>,
        name: &SessionId,
        machine: &Machine,
        session: &SessionId,
        link: ParentLink,
    ) -> Result<ChildView, String> {
        let Some(mesh) = self.links.mesh() else {
            return Err("This machine is in no mesh.".to_owned());
        };
        let kid = RemoteKid {
            id: session.clone(),
            adopting: true,
            ..RemoteKid::expected(name, machine.id, &machine.name)
        };
        self.links.adopt_remote(manager, kid);
        let order = PeerAdopt {
            id: session.clone(),
            parent: link,
            undo: false,
        };

        // An answer that does not come leaves it unknown whether the session was
        // taken in. It is asked again (taking in twice is the same as once).
        let answer = Mutex::new(Answer::Silent("not tried".to_owned()));
        let _ = peer::retrying(ADOPT_TRIES, ADOPT_PAUSE, || async {
            let heard = peer::adopt_on(&mesh, name, machine, &order).await;
            let silent = match &heard {
                Answer::Silent(why) => Err(why.clone()),
                _ => Ok(()),
            };
            *crate::lock(&answer) = heard;

            silent
        })
        .await;

        match answer
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            Answer::Text(text) => {
                let view = parse_view(&machine.name, &text)?.named(&machine.name);
                let own = ChildId::from(view.id.as_str()).session;
                self.links.rename_remote(name, machine.id, session, &own);

                // The manager ended while the session was taken in: it goes on alone.
                if watched::read(&manager.live, is_ended) {
                    let kid = RemoteKid {
                        id: own,
                        ..RemoteKid::expected(name, machine.id, &machine.name)
                    };
                    self.links.drop_remote(name, machine.id, &kid.id);
                    let _ = peer::undo_adopt(&mesh, name, &kid).await;

                    return Err("The manager ended.".to_owned());
                }

                Ok(view)
            }
            Answer::Refused(why) => {
                self.links.drop_remote(name, machine.id, session);

                Err(if why.contains(UNKNOWN_TOOL) {
                    format!(
                        "{} runs a node too old to take over a session. Update it.",
                        machine.name
                    )
                } else {
                    why
                })
            }
            // The child stays kept: if it was taken in, it asks its parent and is found.
            Answer::Silent(why) => Err(format!("{why} It may have been given anyway.")),
        }
    }

    /// Takes the parent `link` away from the session `child`, if it is still
    /// the one it has: its manager ended before it was told.
    pub(crate) async fn release(&self, child: &Session, link: &ParentLink) -> Result<(), String> {
        let named = child
            .info()
            .parent
            .is_some_and(|own| own.machine == link.machine && own.session == link.session);

        if named {
            child.order(Command::SetParent(None)).await?;
        }

        Ok(())
    }

    /// Makes the session `child` of this node, which has no parent, a child
    /// as `link` says. True when it was not already that child. The caller has
    /// it tell its parent (`watch_parent`) once it has said so.
    pub(crate) async fn take_in(
        &self,
        child: &Arc<Session>,
        link: ParentLink,
    ) -> Result<bool, String> {
        let info = child.info();

        // Asked again after an answer was lost: it is done.
        if info
            .parent
            .as_ref()
            .is_some_and(|own| own.machine == link.machine && own.session == link.session)
        {
            return Ok(false);
        }

        if child.reviewer || info.state.status == Status::Ended {
            return Err("Only a running session can be given to a manager.".to_owned());
        }

        if info.parent.is_some() {
            return Err("It already has a parent.".to_owned());
        }

        // A session cannot be below itself: the root is the only parentless
        // session a link can name.
        let named = |name: &SessionId| *name == child.id || *name == child.link_name();

        if link.root_machine == self.links.me() && named(&link.root) {
            return Err("A manager cannot be given the session it runs under.".to_owned());
        }

        if self.children_count(&self.who_of(child)) > 0 {
            return Err("It runs its own agents; give it once they finish.".to_owned());
        }

        if link.depth == 0 || link.depth > MAX_DEPTH {
            return Err(too_deep());
        }

        let root: Root = (link.root_machine, link.root.clone());
        let elsewhere = self.live_elsewhere(&root).await;
        // Held until the child is below its parent, as a start's is.
        let place = self.take_place(&root, elsewhere)?;
        child.order(Command::SetParent(Some(link.clone()))).await?;
        drop(place);
        let parent = self.parent_live_of(&link);

        // A manager that ended meanwhile takes nothing: the session goes on alone.
        if parent
            .as_ref()
            .is_some_and(|live| watched::read(live, is_ended))
        {
            child.order(Command::SetParent(None)).await?;

            return Err("The manager ended.".to_owned());
        }

        // Its turn, if one runs, is the manager's to hear the end of.
        child.set_user_turn(false).await;

        if let Some(live) = parent {
            child.follow(live);
        }

        Ok(true)
    }
}

fn is_ended(live: &Live) -> bool {
    live.status() == Status::Ended
}
