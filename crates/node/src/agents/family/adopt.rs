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
        let view = if here {
            let child = self
                .sessions
                .get(session)
                .ok_or_else(|| format!("There is no session {session} here."))?;
            self.take_in(&child, link).await?;

            ChildView::of(&child.info(), &child.link_name()).named(&machine_name(mesh.as_ref()))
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

            self.adopt_there(&manager, &who.session, &target, session, link)
                .await?
        };
        let name = view.title.clone().unwrap_or_else(|| view.harness.clone());
        let note = ChildNote {
            id: ChildId::from(view.id.as_str()).session,
            key: view.key.clone(),
            text: match &view.branch {
                Some(branch) => format!("{name} on branch {branch}"),
                None => name.clone(),
            },
            name,
            state: NoteState::Adopted,
        };

        deliver(&manager, &self.links.waits, &view.id, &note, None).await
    }

    /// Has `machine`, which the manager `name` is on this node, take its
    /// session `session` in. The child is noted before the order goes, as a
    /// start's is.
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
        self.links.adopt_remote(
            manager,
            RemoteKid::expected(name, machine.id, &machine.name),
        );
        let order = PeerAdopt {
            id: session.clone(),
            parent: link,
        };

        // An answer that does not come leaves it unknown whether the session was
        // taken in. It is asked again (taking in twice is the same as once), and
        // the child stays expected meanwhile: the session, if it was taken in, asks
        // its parent and is found.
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
                self.links.settle_remote(
                    name,
                    machine.id,
                    &ChildId::from(view.id.as_str()).session,
                );

                Ok(view)
            }
            Answer::Refused(why) => {
                self.links.forget_expected(name, machine.id);

                Err(if why.contains(UNKNOWN_TOOL) {
                    format!(
                        "{} runs a node too old to take over a session. Update it.",
                        machine.name
                    )
                } else {
                    why
                })
            }
            Answer::Silent(why) => {
                self.links.forget_expected(name, machine.id);

                Err(why)
            }
        }
    }

    /// Makes the session `child` of this node, which has no parent, a child
    /// as `link` says, and has it tell its parent from now on.
    pub(crate) async fn take_in(
        &self,
        child: &Arc<Session>,
        link: ParentLink,
    ) -> Result<(), String> {
        let info = child.info();

        // Asked again after an answer was lost: it is done.
        if info
            .parent
            .as_ref()
            .is_some_and(|own| own.machine == link.machine && own.session == link.session)
        {
            return Ok(());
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

        self.watch_parent(child, Since::Now);

        Ok(())
    }
}

fn is_ended(live: &Live) -> bool {
    live.status() == Status::Ended
}
