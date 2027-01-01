//! `start_agent` and its companions: an agent starts another agent, of any
//! harness, on any machine of the mesh, and follows it.
//!
//! The child is a normal session linked to the caller (see
//! `agents::family`). On this machine the node starts it itself; on another
//! it sends the order over `tools/1`, with the link, and the other node
//! starts it and checks the limits. An agent stops and checks only its own
//! children; it lists and messages any agent the user runs.

use super::{Node, caller::trimmed};
use crate::agents::child_reach::{ChildId, Found, Reach};
use crate::agents::child_view::{ChildView, full_id};
use crate::agents::family::Family;
use crate::agents::machine_list::Machine;
use crate::agents::reply::{fail, json_of, ok, parse};
use crate::agents::{
    Agents, SavedSession, Session,
    family::{ChildNote, ChildStart, RemoteKid, Since, WAIT_LIMIT, Waiting, Who},
    live::Live,
};
use beep_mesh::Mesh;
use beep_proto::SessionId;
use beep_proto::node::{
    agent::{CheckoutPlan, ParentLink, Status, valid_branch},
    mesh_state::SyncSpec,
    tools::{Reply, Request, Tool},
};
use beep_proto::watched;
use beep_proto::{AccountName, CustomAgent, ModelId};
use iroh::EndpointId;
use serde::{Deserialize, Serialize};

use std::future::Future;
use std::{path::Path, sync::Arc};
use tokio::{sync::watch, time::sleep};

use crate::agents::family::peer::{
    Answer, Call, CountCall, GONE, KEPT, PeerAdopt, PeerCall, REMOTE_LIMIT, UNKNOWN_TOOL,
    fetch_view, in_the_mesh, parse_view, stop_remote,
};

/// What `start_agent` sends the machine that starts the child.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct PeerStart {
    pub(crate) harness: String,
    pub(crate) prompt: String,
    pub(crate) cwd: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) parent: ParentLink,
    /// The named account the parent runs as. A node from before accounts
    /// ignores it.
    #[serde(default)]
    pub(crate) account: Option<AccountName>,
    /// The name its parent gives it. A node from before threads ignores it.
    #[serde(default)]
    pub(crate) title: Option<String>,
    /// The branch of a new worktree it starts in, sent as
    /// `Tool::StartAgentWorktree`, which a node from before refuses.
    #[serde(default)]
    pub(crate) worktree: Option<String>,
    /// Start a standalone top-level session with no parent link; accepted only
    /// from a paired companion (observer node).
    #[serde(default)]
    pub(crate) standalone: bool,
    /// Custom agent persona name resolved on this target machine.
    #[serde(default)]
    pub(crate) persona: Option<String>,
}

/// What a paired companion sends to answer an open session question or option form.
#[derive(Debug, Deserialize)]
struct PeerAnswer {
    id: SessionId,
    #[serde(default)]
    question: Option<u32>,
    reply: String,
}

/// Answers one agent tool for the session that called it.
pub(super) async fn call(node: &Node, request: &Request) -> Reply {
    let agents = &node.agents;
    let Some((session, who)) = agents.family.caller(&request.session) else {
        return fail("This session is not one this node runs.");
    };
    let calls = Calls {
        agents,
        reach: Reach {
            family: &agents.family,
            mesh: agents.links.mesh(),
            who: &who,
        },
    };

    calls.dispatch(&session, request).await.unwrap_or_else(fail)
}

/// Answers an agent tool another node's agent called on this machine. The
/// caller's own node checked its side; the limits are checked here, from the
/// link the call carries.
pub(crate) async fn answer_peer(agents: &Agents, peer: EndpointId, request: Request) -> Reply {
    serve_peer(agents, peer, &request)
        .await
        .unwrap_or_else(fail)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StartArgs {
    /// None runs on the caller's harness (or the persona's, when available).
    harness: Option<String>,
    prompt: String,
    machine: Option<String>,
    project: Option<String>,
    cwd: Option<String>,
    /// A branch name: it starts in a new worktree on it.
    worktree: Option<String>,
    model: Option<String>,
    title: Option<String>,
    /// A custom agent's name: it runs as that one, here only.
    persona: Option<String>,
    #[serde(default)]
    wait: bool,
    #[serde(default)]
    background: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdArgs {
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListArgs {
    project: Option<String>,
    #[serde(default)]
    all: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SendArgs {
    id: String,
    text: String,
}

/// The mesh the registered projects live in.
fn registered(mesh: Option<&Mesh>) -> Result<&Mesh, String> {
    mesh.ok_or_else(|| "This machine is in no mesh, so it has no registered projects.".to_owned())
}

/// The caller's reach and the node's agents the tools start children on.
struct Calls<'a> {
    agents: &'a Agents,
    reach: Reach<'a>,
}

impl Calls<'_> {
    /// `text` as the caller `sender` sends it, tagged with `id`, the id
    /// the receiver answers to, so its log tells it from the user's words.
    fn tagged(sender: &Session, id: &str, text: &str) -> String {
        let info = sender.info();
        let name = info.title.unwrap_or(info.agent);

        crate::tags::from_session(id, &name, text)
    }

    async fn dispatch(&self, session: &Arc<Session>, request: &Request) -> Result<Reply, String> {
        match request.tool {
            Tool::StartAgent => self.start(session, parse(&request.args)?).await,
            Tool::AgentStatus => self.status(&parse::<IdArgs>(&request.args)?.id).await,
            Tool::SendToAgent => {
                let SendArgs { id, text } = parse(&request.args)?;
                self.send(session, &id, text).await
            }
            Tool::StopAgent => self.stop(&parse::<IdArgs>(&request.args)?.id).await,
            Tool::ListAgents => match parse::<ListArgs>(&request.args)? {
                ListArgs {
                    project: None,
                    all: false,
                } => Ok(self.list().await),
                ListArgs { project, .. } => self.everyone(project).await,
            },
            other => Err(format!("{other} is not an agent tool.")),
        }
    }

    async fn start(&self, parent: &Arc<Session>, args: StartArgs) -> Result<Reply, String> {
        let StartArgs {
            harness,
            prompt,
            machine,
            project,
            cwd,
            worktree,
            model,
            title,
            persona,
            wait,
            background,
        } = args;

        if prompt.trim().is_empty() {
            return Err("Give a `prompt`.".to_owned());
        }

        if let Some(model) = &model
            && !beep_proto::node::agent::valid_model(model)
        {
            return Err(format!("{model:?} is not a model name."));
        }

        let checkout = worktree_plan(worktree.as_deref())?;
        let prompt = Self::tagged(parent, self.reach.who.session.as_ref(), &prompt);
        let target = self.reach.target(machine.as_deref())?;
        let cwd = match project {
            Some(project) => {
                if cwd.is_some() {
                    return Err("Give either `project` or `cwd`, not both.".to_owned());
                }

                let mesh = registered(self.reach.mesh.as_ref())?;
                let on = target.as_ref().map_or(mesh.me(), |m| m.id);
                Some(crate::agents::projects::folder(mesh, &project, on)?)
            }
            None => cwd,
        };

        let harness = trimmed(harness.as_deref()).map(str::to_owned);
        let persona = match trimmed(persona.as_deref()) {
            None => None,
            Some(_) if target.is_some() => {
                return Err(
                    "A persona runs on this machine only: start it without `machine`.".to_owned(),
                );
            }
            Some(name) => {
                let at = cwd.clone().unwrap_or_else(|| parent.info().cwd);
                let wanted = harness.clone().unwrap_or_else(|| parent.agent.clone());
                Some(find_persona(at, name.to_owned(), wanted).await?)
            }
        };
        // The persona's own harness when none is named and this machine has
        // it. Its `model` is left out: the file names it as its harness does
        // (`opus`, `inherit`), which need not be an id the thread's harness
        // takes, so only an explicit `model` picks one.
        let harness = match (harness, &persona) {
            (Some(harness), _) => harness,
            (None, Some(persona))
                if self
                    .agents
                    .catalog
                    .named(persona.harness.as_ref())
                    .is_some() =>
            {
                persona.harness.as_ref().to_owned()
            }
            (None, _) => parent.agent.clone(),
        };

        let model = model.map(ModelId::new).or_else(|| {
            (harness == parent.agent)
                .then(|| parent.info().model)
                .flatten()
        });

        // Decided once, here. A child given no folder starts in the parent's
        // project, and an assistant's threads stay its own.
        let independent = match &cwd {
            Some(cwd) if !parent.info().assistant => {
                let on = target.as_ref().map(|machine| machine.id);
                other_project(self.reach.mesh.clone(), parent.info().cwd, cwd.clone(), on).await
            }
            _ => false,
        };
        let link = ParentLink {
            // Deleting on close is for a child that ends with its parent.
            background: background && !independent,
            independent,
            reopens: true,
            ..self.agents.family.link_for(parent, self.reach.who)?
        };
        let start = ChildStart {
            harness,
            prompt,
            cwd,
            model,
            review: None,
            account: parent.account.clone(),
            title,
            persona,
            checkout,
        };
        let view = match target {
            None => self.start_here(parent, link, start).await?,
            Some(machine) => self.start_there(&machine, parent, link, start).await?,
        };

        Ok(json_of(&if wait { self.waited(view).await } else { view }))
    }

    async fn start_here(
        &self,
        parent: &Arc<Session>,
        link: ParentLink,
        mut start: ChildStart,
    ) -> Result<ChildView, String> {
        // A child that asks for a worktree, of an agent in the worktree its
        // start plan made, branches from that worktree's branch.
        if start.checkout.is_some()
            && start.cwd.is_none()
            && let Some(tree) = parent
                .info()
                .start_tree
                .and_then(|tree| tree.folder)
                .filter(|folder| Path::new(folder).is_dir())
        {
            start.cwd = Some(tree);
        }

        if start.checkout.is_some()
            && start.cwd.is_none()
            && crate::fs::git_read::checkout(Path::new(&parent.info().cwd)).is_none()
        {
            return Err("`worktree` needs a project or a `cwd` in a git checkout.".to_owned());
        }

        let cwd = start.cwd.take().unwrap_or_else(|| parent.info().cwd);
        start.cwd = Some(cwd);
        let child = self.agents.starter.start_child(link, start).await?;

        Ok(self.reach.view_here(&child))
    }

    /// Sends the start to `machine`, which starts the child and checks the
    /// limits again. The child is noted before the order goes: an answer
    /// that never comes leaves it running, and it keeps its place until the
    /// machine's own check closes it.
    async fn start_there(
        &self,
        machine: &Machine,
        parent: &Arc<Session>,
        link: ParentLink,
        start: ChildStart,
    ) -> Result<ChildView, String> {
        let mesh = self.reach.mesh()?;
        let tool = match start.checkout {
            Some(_) => Tool::StartAgentWorktree,
            None => Tool::StartAgent,
        };
        let cwd = match start.cwd {
            Some(cwd) => cwd,
            None => project_folder(mesh, &parent.info().cwd, machine.id)?,
        };
        let order = PeerStart {
            harness: start.harness,
            prompt: start.prompt,
            cwd: Some(cwd),
            model: start.model.map(|model| model.as_ref().to_owned()),
            parent: link,
            account: start.account,
            title: start.title,
            worktree: start
                .checkout
                .as_ref()
                .and_then(CheckoutPlan::branch)
                .map(str::to_owned),
            standalone: false,
            persona: None,
        };
        let me = &self.reach.who.session;
        let kid = RemoteKid {
            independent: order.parent.independent,
            ..RemoteKid::expected(me, machine.id, &machine.name)
        };
        let started = kid.start;
        self.agents.links.adopt_remote(parent, kid);

        let text = match Call::to_machine(mesh, me, machine)
            .ask(tool, &order, REMOTE_LIMIT)
            .await
        {
            Answer::Text(text) => text,
            Answer::Refused(why) => {
                self.agents.links.forget_expected(me, started);

                // A node from before worktrees reads the new tool as unknown
                // and refuses it before it starts anything.
                return Err(
                    if tool == Tool::StartAgentWorktree && why.contains(UNKNOWN_TOOL) {
                        format!(
                            "{} runs a node too old to start in a worktree. Update it, or give a \
                         `cwd` instead.",
                            machine.name
                        )
                    } else {
                        why
                    },
                );
            }
            Answer::Silent(why) => {
                return Err(format!(
                    "{why} The agent may have started anyway: it keeps its place for two \
                     minutes, and closes itself if nothing claims it."
                ));
            }
        };
        let view = parse_view(&machine.name, &text)?.named(&machine.name);
        self.agents.links.settle_remote(
            me,
            machine.id,
            started,
            &ChildId::from(view.id.as_str()).session,
        );

        Ok(view)
    }

    async fn status(&self, id: &str) -> Result<Reply, String> {
        // A review's id: its reviewer is gone once it is done.
        if let Some(run) = self
            .agents
            .reviews
            .review_for(self.reach.who, &ChildId::from(id).session)
        {
            return Ok(super::review::standing(run));
        }

        Ok(json_of(&self.view_of(id).await?))
    }

    async fn view_of(&self, id: &str) -> Result<ChildView, String> {
        match self.reach.find(id) {
            Ok(Found::Here(child)) => Ok(self.reach.view_here(&child)),
            Ok(Found::There(kid)) => self.view_there(&kid).await,
            Err(none) => {
                let child = ChildId::from(id);

                if !matches!(self.reach.target(child.machine), Ok(None)) {
                    return Err(none);
                }

                self.agents.reopen.until_reopened().await;
                let saved = self
                    .agents
                    .reopen
                    .saved_child(self.reach.who, &child.session);
                saved
                    .map(|saved| closed_view(saved).named(&self.reach.my_name()))
                    .ok_or(none)
            }
        }
    }

    async fn view_there(&self, kid: &RemoteKid) -> Result<ChildView, String> {
        let view = fetch_view(self.reach.mesh()?, &self.reach.who.session, kid).await?;

        if view.state == "ended" {
            self.agents.links.end_remote(kid);
        }

        Ok(view.named(&kid.name))
    }

    async fn send(&self, parent: &Session, id: &str, text: String) -> Result<Reply, String> {
        if text.trim().is_empty() {
            return Err("Give the `text` to send.".to_owned());
        }

        let child = ChildId::from(id);

        if matches!(self.reach.target(child.machine), Ok(None)) {
            let tagged = Self::tagged(parent, self.reach.who.session.as_ref(), &text);
            let sent = self
                .agents
                .starter
                .send_to_child(self.reach.who, &child.session, &tagged)
                .await;

            if let Some(sent) = sent {
                sent?;
                return Ok(ok("Sent. It reads it at its next step."));
            }
        }

        let Ok(Found::There(kid)) = self.reach.find(id) else {
            return self.message(parent, id, &text).await;
        };
        let text = Self::tagged(parent, self.reach.who.session.as_ref(), &text);
        let args = PeerCall::message(kid.id.clone(), text);
        let call = Call::to_kid(self.reach.mesh()?, &self.reach.who.session, &kid);
        // Before the send: a child that opens again asks whether it is kept.
        self.agents.links.revive_remote(&kid);

        match call.ask(Tool::SendToAgent, &args, REMOTE_LIMIT).await {
            Answer::Text(reply) => {
                // Its row may have read as ended until it was open.
                self.agents.links.revive_remote(&kid);
                Ok(ok(reply))
            }
            Answer::Refused(why) => {
                if kid.ended {
                    self.agents.links.end_remote(&kid);
                }

                Err(why)
            }
            // It may have opened: its row says if it did not.
            Answer::Silent(why) => Err(why),
        }
    }

    /// `text` to an agent the caller did not start, here or on its machine,
    /// tagged with the caller's full id so the agent can answer.
    async fn message(&self, sender: &Session, id: &str, text: &str) -> Result<Reply, String> {
        let text = Self::tagged(
            sender,
            &full_id(self.reach.who.session.as_ref(), &self.reach.my_name()),
            text,
        );
        let id = ChildId::from(id);

        match self.reach.target(id.machine)? {
            None => {
                self.agents.starter.reopen_closed(&id.session).await?;
                self.agents
                    .family
                    .message(&self.reach.who.session, &id.session, text)
                    .await?
            }
            Some(machine) => {
                let args = PeerCall::message(id.session, text);
                Call::to_machine(self.reach.mesh()?, &self.reach.who.session, &machine)
                    .ask_ok(Tool::SendToAgent, &args, REMOTE_LIMIT)
                    .await?;
            }
        }

        Ok(ok(
            "Sent. It reads it at its next step and answers only if it sends one back.",
        ))
    }

    /// Every live agent but the caller, on every machine that answers in
    /// time, only those in `project` when given.
    async fn everyone(&self, project: Option<String>) -> Result<Reply, String> {
        let project = match project {
            None => None,
            Some(name) => {
                let mesh = registered(self.reach.mesh.as_ref())?;
                Some(crate::agents::projects::project_name(mesh, &name)?)
            }
        };
        let mut views: Vec<ChildView> = in_the_mesh(
            &self.agents.sessions,
            &self.agents.links,
            self.reach.mesh.as_ref(),
            &self.reach.who.session,
            None,
            None,
        )
        .await
        .into_iter()
        .map(|listed| listed.view)
        .collect();

        if let Some(project) = project {
            views.retain(|view| view.project.as_ref() == Some(&project));
        }

        Ok(json_of(&views))
    }

    async fn stop(&self, id: &str) -> Result<Reply, String> {
        match self.reach.find(id)? {
            Found::Here(child) => child.close().await,
            Found::There(kid) => {
                // It keeps its place until its machine says it stopped.
                stop_remote(self.reach.mesh()?, &self.reach.who.session, &kid, false)
                    .await
                    .map_err(|e| {
                        format!("{e} It is not stopped and still counts as running: try again.")
                    })?;
                self.agents.links.end_remote(&kid);
            }
        }

        Ok(ok(
            "Stopped. Its session ended and stays in the user's list.",
        ))
    }

    /// Every child of the caller, here and elsewhere.
    async fn list(&self) -> Reply {
        let here = self.reach.my_name();
        let children = self.agents.sessions.children_of(self.reach.who);
        self.reach.shown(children.iter().map(|child| &**child));
        let mut views: Vec<ChildView> = children
            .iter()
            .filter_map(|child| {
                watched::read(&child.live, |live| {
                    let id = live.agent_session.as_ref()?;
                    let view =
                        ChildView::of(&live.info, id).reopening(&live.info, live.closed_by_user);
                    Some(view.named(&here))
                })
            })
            .collect();
        // Those not open since the node restarted.
        self.agents.reopen.until_reopened().await;
        let open: Vec<SessionId> = children.iter().map(|child| child.link_name()).collect();
        views.extend(
            self.agents
                .reopen
                .saved_children(self.reach.who)
                .into_iter()
                .filter(|saved| !open.contains(&saved.info.id))
                .map(|saved| closed_view(saved).named(&here)),
        );
        // One whose start got no answer has no id to ask for yet.
        let mut kids = self.agents.links.remote_kids(&self.reach.who.session);
        kids.retain(|kid| !kid.pending());
        let there = futures::future::join_all(kids.iter().map(|kid| self.view_there(kid))).await;

        for (kid, view) in kids.iter().zip(there) {
            views.push(view.unwrap_or_else(|e| ChildView {
                id: format!("{}@{}", kid.id, kid.name),
                machine: kid.name.clone(),
                state: "unreachable".to_owned(),
                error: Some(e),
                ..Default::default()
            }));
        }

        json_of(&views)
    }

    /// Waits for `view`'s turn to end, at most `WAIT_LIMIT`: an agent's tool
    /// call must come back before its client gives up, so a long job is
    /// checked with agent_status instead. A child here wakes the wait through
    /// its `live`, one on another machine through its note.
    async fn waited(&self, view: ChildView) -> ChildView {
        // What this wait answers goes in no note.
        let waiting = self
            .agents
            .links
            .waits
            .hold(&self.reach.who.session, &view.id);
        let live = match self.reach.find(&view.id) {
            Ok(Found::Here(child)) => Some(child.live.clone()),
            Ok(Found::There(_)) | Err(_) => None,
        };
        let mut view =
            wait_for_settled(
                &waiting,
                live,
                view,
                |id| async move { self.view_of(&id).await },
            )
            .await;

        if view.state == "idle" {
            view.note = Some(
                "Continue it with send_to_agent. Left alone it may close after a minute, and \
                 send_to_agent reopens it; stop_agent closes it now."
                    .to_owned(),
            );
        }

        view
    }
}

/// A child that is not open here, as it was saved.
fn closed_view(saved: SavedSession) -> ChildView {
    let by_user = saved.closed_by_user;
    let mut info = saved.info;
    info.state.status = Status::Ended;

    ChildView::of(&info, &info.id).reopening(&info, by_user)
}

/// Reads `view` again with `read` each time `waiting` or `live` says to,
/// until it is settled or `WAIT_LIMIT` is over.
async fn wait_for_settled<F>(
    waiting: &Waiting,
    mut live: Option<watch::Receiver<Live>>,
    mut view: ChildView,
    read: impl Fn(String) -> F,
) -> ChildView
where
    F: Future<Output = Result<ChildView, String>>,
{
    let deadline = sleep(WAIT_LIMIT);
    tokio::pin!(deadline);

    while !view.settled() {
        // A change before the hold and the clone went unseen.
        match read(view.id.clone()).await {
            Ok(next) => view = next,
            Err(e) => {
                view.note = Some(e);
                return view;
            }
        }

        if view.settled() {
            break;
        }

        let gone = tokio::select! {
            () = waiting.woken() => false,
            changed = async {
                match live.as_mut() {
                    Some(live) => live.changed().await.is_err(),
                    None => std::future::pending().await,
                }
            } => changed,
            () = &mut deadline => {
                view.note = Some(format!(
                    "Still working after {} seconds. Call agent_status with this id to \
                     check again.",
                    WAIT_LIMIT.as_secs()
                ));
                return view;
            }
        };

        if gone {
            live = None;
        }
    }

    view
}

/// Whether the folder `to`, on the machine `on` (`None` for this one), is of
/// another project than `from` here: the registered projects say, else the
/// main checkouts, else whether one folder holds the other.
async fn other_project(
    mesh: Option<Mesh>,
    from: String,
    to: String,
    on: Option<EndpointId>,
) -> bool {
    tokio::task::spawn_blocking(move || {
        let local = |folder: &str| {
            crate::machine::env::locate::folder(Some(folder)).unwrap_or_else(|_| folder.into())
        };
        let from = local(&from);
        let to = match on {
            None => local(&to),
            Some(_) => to.into(),
        };

        if let Some(mesh) = &mesh {
            let project = |folder: &Path, machine| {
                crate::agents::projects::of_folder(mesh, &folder.to_string_lossy(), machine)
            };

            if let (Some(mine), Some(theirs)) = (
                project(&from, mesh.me()),
                project(&to, on.unwrap_or_else(|| mesh.me())),
            ) {
                return mine != theirs;
            }
        }

        if on.is_some() {
            return true;
        }

        let main = |folder: &Path| {
            crate::logs::found::folder_place::of_folder(folder).map(|place| place.main)
        };

        match (main(&from), main(&to)) {
            (Some(mine), Some(theirs)) => mine != theirs,
            _ => !(from.starts_with(&to) || to.starts_with(&from)),
        }
    })
    .await
    .unwrap_or(false)
}

/// The plan that starts a child in a new worktree on branch `worktree`, when
/// one is named.
fn worktree_plan(worktree: Option<&str>) -> Result<Option<CheckoutPlan>, String> {
    let Some(branch) = trimmed(worktree) else {
        return Ok(None);
    };

    if !valid_branch(branch) {
        return Err(format!("{branch:?} is not a branch name."));
    }

    Ok(Some(CheckoutPlan::NamedWorktree {
        base: None,
        branch: branch.to_owned(),
    }))
}

/// The custom agent called `name` for the folder `at` and the user's own,
/// the one for `harness` first (`custom_agents::persona`).
async fn find_persona(at: String, name: String, harness: String) -> Result<CustomAgent, String> {
    let home = dirs::home_dir();

    tokio::task::spawn_blocking(move || {
        let folder =
            crate::machine::env::locate::folder(Some(&at)).map_err(|e| format!("{e:#}"))?;
        crate::custom_agents::persona(&folder, home.as_deref(), &name, &harness)
    })
    .await
    .map_err(|e| format!("The custom agents were not read: {e}"))?
}

/// Whether `parent`, as another node's call names it, is the caller `who`.
fn same_link(parent: &ParentLink, who: &Who) -> Result<(), String> {
    if parent.machine != who.machine {
        return Err("The link names another machine than the one calling.".to_owned());
    }

    if parent.session != who.session {
        return Err("The link names another session than the one calling.".to_owned());
    }

    Ok(())
}

async fn serve_peer(agents: &Agents, peer: EndpointId, request: &Request) -> Result<Reply, String> {
    let who = Who {
        machine: Some(peer),
        session: request.session.clone(),
    };
    let is_companion = agents
        .links
        .mesh()
        .is_some_and(|mesh| mesh.is_companion(peer));
    let child_view = |child: &Session| {
        let info = child.info();
        let by_user = watched::read(&child.live, |live| live.closed_by_user);
        json_of(&ChildView::of(&info, &child.link_name()).reopening(&info, by_user))
    };

    match request.tool {
        Tool::StartAgent | Tool::StartAgentWorktree => {
            let order: PeerStart = parse(&request.args)?;
            if order.prompt.trim().is_empty() {
                return Err("Give the `prompt` to start the agent with.".to_owned());
            }
            if let Some(model) = order.model.as_deref()
                && !beep_proto::node::agent::valid_model(model)
            {
                return Err(format!("Invalid model id {model:?}."));
            }
            let harness_arg = trimmed(Some(order.harness.as_str())).map(str::to_owned);
            let persona = match trimmed(order.persona.as_deref()) {
                None => None,
                Some(name) => {
                    let at = order
                        .cwd
                        .clone()
                        .or_else(|| dirs::home_dir().map(|dir| dir.display().to_string()))
                        .unwrap_or_else(|| ".".to_owned());
                    let wanted = harness_arg
                        .clone()
                        .or_else(|| agents.catalog.auto_harness().map(|kind| kind.name))
                        .unwrap_or_default();
                    Some(find_persona(at, name.to_owned(), wanted).await?)
                }
            };
            let harness = match (harness_arg, &persona) {
                (Some(harness), _) => harness,
                (None, Some(persona))
                    if agents.catalog.named(persona.harness.as_ref()).is_some() =>
                {
                    persona.harness.as_ref().to_owned()
                }
                (None, _) => agents.catalog.auto_or_refusal().await?,
            };
            let start = ChildStart {
                harness,
                prompt: order.prompt,
                cwd: order.cwd,
                model: order.model.map(ModelId::new),
                review: None,
                account: order.account,
                title: order.title,
                persona,
                checkout: worktree_plan(order.worktree.as_deref())?,
            };
            let child = if is_companion {
                if !order.standalone {
                    return Err("Companions may only start standalone sessions.".to_owned());
                }
                agents.starter.start_standalone(peer, start).await?
            } else {
                same_link(&order.parent, &who)?;
                agents.starter.start_child(order.parent, start).await?
            };

            Ok(child_view(&child))
        }
        // A manager's node gives a session here a parent: the call's session
        // is the manager there, and `peer` its machine.
        Tool::AgentAdopt => {
            let order: PeerAdopt = parse(&request.args)?;
            same_link(&order.parent, &who)?;

            let child = agents
                .sessions
                .get(&order.id)
                .ok_or_else(|| format!("There is no session {} here.", order.id))?;

            if order.undo {
                agents.family.release(&child, &order.parent).await?;
            } else if agents.family.take_in(&child, order.parent).await? {
                agents.family.watch_parent(&child, Since::Now);
            }

            Ok(child_view(&child))
        }
        // A child's node asks the node of its parent whether it is kept: the
        // call's session is the parent here, and `peer` the machine of the child.
        Tool::AgentParent => {
            let call: PeerCall = parse(&request.args)?;
            let key = Into::<SessionId>::into(call.text.unwrap_or_default());
            let keeps = agents
                .family
                .keeps_child(peer, &request.session, &call.id, &key);

            Ok(ok(if keeps { KEPT } else { GONE }))
        }
        // A child on `peer` finished a turn or asks the user: the call's
        // session is its parent here.
        Tool::AgentNote => {
            let note: ChildNote = parse(&request.args)?;
            agents
                .family
                .note_from(peer, &request.session, &note)
                .await?;

            Ok(ok("Told."))
        }
        // How many live agents under a root run here.
        Tool::AgentCount => {
            let call: CountCall = parse(&request.args)?;

            Ok(ok(agents
                .sessions
                .live_descendants(call.root_machine, &call.root)
                .to_string()))
        }
        // To its own child, or to any agent here as a message from another.
        Tool::SendToAgent => {
            let call: PeerCall = parse(&request.args)?;
            let Some(text) = call.text.filter(|text| !text.trim().is_empty()) else {
                return Ok(fail("Give the `text` to send."));
            };

            if is_companion {
                let name = agents
                    .links
                    .mesh()
                    .map(|mesh| mesh.name_of(peer))
                    .unwrap_or_else(|| "companion".to_owned());

                match agents.sessions.companion_session(peer, &call.id) {
                    Some(session) => {
                        Family::tell_companion(&session, peer, &name, text).await?;
                    }
                    // One started outside Beep.
                    #[cfg(unix)]
                    None => {
                        let from = peer.fmt_short().to_string();
                        let tagged = crate::tags::from_teammate(&from, &name, &text);
                        crate::agents::native_thread::send(agents, &call.id, &tagged)
                            .await
                            .map_err(|e| format!("{e:#}"))?;
                    }
                    #[cfg(not(unix))]
                    None => return Err(format!("There is no session {} here.", call.id)),
                }
            } else {
                match agents.starter.send_to_child(&who, &call.id, &text).await {
                    Some(sent) => sent?,
                    None => {
                        agents.starter.reopen_closed(&call.id).await?;
                        agents.family.message(&who.session, &call.id, text).await?;
                    }
                }
            }

            Ok(ok("Sent. It reads it at its next step."))
        }
        Tool::AnswerAgent => {
            if !is_companion {
                return Err("Only a paired companion may call answer_agent.".to_owned());
            }
            let call: PeerAnswer = parse(&request.args)?;
            if call.reply.trim().is_empty() {
                return Ok(fail("Give the `reply` to answer with."));
            }
            let session = agents
                .sessions
                .companion_session(peer, &call.id)
                .ok_or_else(|| format!("There is no session {} here.", call.id))?;
            Family::answer_companion(&session, call.question, call.reply).await?;

            Ok(child_view(&session))
        }
        Tool::AgentStatus | Tool::StopAgent => {
            let call: PeerCall = parse(&request.args)?;
            if request.tool == Tool::AgentStatus
                && call.device.is_none()
                && let Some(run) = agents.reviews.review_for_peer(peer, &call.id)
            {
                return Ok(super::review::standing(run));
            }
            // One about to come back after a restart is not yet gone: a stop
            // refused here would leave it running once it is back.
            if !is_companion && agents.sessions.child_of(&who, &call.id).is_err() {
                agents.reopen.until_reopened().await;

                if request.tool == Tool::AgentStatus
                    && let Some(saved) = agents.reopen.saved_child(&who, &call.id)
                {
                    return Ok(json_of(&closed_view(saved)));
                }
            }

            let child = if is_companion {
                agents
                    .sessions
                    .companion_session(peer, &call.id)
                    .ok_or_else(|| format!("There is no session {} here.", call.id))?
            } else {
                agents.sessions.child_of(&who, &call.id)?
            };

            if request.tool == Tool::AgentStatus
                && is_companion
                && let Some(device) = call.device
            {
                agents
                    .sessions
                    .set_device(&child.id, Some(device))
                    .await
                    .map_err(|e| format!("{e:#}"))?;
            }

            Ok(match request.tool {
                Tool::AgentStatus => child_view(&child),
                _ if call.turn_only => {
                    // Refused when no turn runs. A parent's node from 0.5.0
                    // and before asks without `stop_all`.
                    agents.family.stop_turn(&child, call.stop_all).await;
                    ok("Its turn is stopped.")
                }
                _ => {
                    child.close().await;
                    ok("Stopped.")
                }
            })
        }
        other => Err(format!("A node does not serve {other} for another node.")),
    }
}

/// The folder on `target` that holds the same synced project as `cwd`
/// here, with the same path inside it.
fn project_folder(mesh: &Mesh, cwd: &str, target: EndpointId) -> Result<String, String> {
    let specs: Vec<SyncSpec> = crate::agents::projects::sync_specs(mesh)
        .into_iter()
        .map(|(_, spec)| spec)
        .collect();

    folder_on(&specs, mesh.me(), Path::new(cwd), target).ok_or_else(|| {
        format!(
            "{cwd} is in no project that machine has a checkout of. Give `cwd`, a folder on \
             that machine."
        )
    })
}

/// The `target`'s path for `cwd`, a path of `me`, from the projects that
/// both sync.
fn folder_on(specs: &[SyncSpec], me: EndpointId, cwd: &Path, target: EndpointId) -> Option<String> {
    specs.iter().find_map(|spec| {
        let mine = Path::new(spec.folders.get(&me)?);
        let theirs = Path::new(spec.folders.get(&target)?);
        let inside = cwd.strip_prefix(mine).ok()?;
        Some(theirs.join(inside).display().to_string())
    })
}

#[cfg(all(test, unix))]
#[path = "../tests/tools_children.rs"]
mod tests;
