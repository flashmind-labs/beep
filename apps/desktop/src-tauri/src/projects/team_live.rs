//! What a team page hears without asking again: the project's record and cards as `team-changed`,
//! and the invites waiting for this desktop as `team-invites`. A page reads once when it opens
//! (`team_record`, `team_cards`, `team_invites`). A window follows a project's team while its page
//! shows the project (`follow_project` and `unfollow_project`) and the project has a team: the
//! nodes push the cards under `team-cards` for the project, only the machine that acts for the
//! team answers with them. A phone follows no topic: it asks for them. The invites come from
//! this desktop's node. The record and the contacts are the mesh's, so a change to the mesh
//! sends them again.

use super::team::{InviteView, TeamCardsView, TeamView, invite_views, team_view};
use crate::store::lock;
use crate::{
    error::Result,
    fleet::{
        Fleet,
        projects::{FleetState, desk, named},
    },
};
use beep_app::App;
use beep_fleet::Session;
use beep_proto::node::{
    events::{TEAM_CARDS_TOPIC, TEAM_INVITES_TOPIC, Topic, Value},
    tools::{TeamCards, TeamInviteArgs},
};
use iroh::EndpointId;
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};
use tauri::{AppHandle, Manager, WebviewWindow};
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

/// What the nodes said of a team's cards.
pub(crate) enum Heard {
    Cards(TeamCards),
    /// The node does not act for the team.
    Missing,
}

impl Heard {
    /// What a snapshot of the cards topic says; `None` for one that is not the cards.
    pub(crate) fn of(value: Option<&Value>) -> Option<Self> {
        match value {
            Some(Value::TeamCards(cards)) => Some(Self::Cards(cards.clone())),
            Some(Value::Missing) => Some(Self::Missing),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(crate) struct TeamLive(Mutex<Held>);

#[derive(Default)]
struct Held {
    projects: BTreeMap<Uuid, Project>,
    /// The windows that read the invites.
    invites: BTreeSet<String>,
    waiting: Option<Vec<TeamInviteArgs>>,
    sent_invites: Option<Vec<InviteView>>,
}

#[derive(Clone, PartialEq, Serialize)]
struct TeamChanged {
    project_id: Uuid,
    record: Option<TeamView>,
    cards: Option<TeamCardsView>,
}

/// A project a window's page shows.
struct Project {
    name: String,
    /// Whether the project has a team: only then are its cards followed.
    team: bool,
    windows: BTreeSet<String>,
    /// The cards the machine that acts for the team gave last, and which machine it is.
    acting: Option<(EndpointId, TeamCards)>,
    /// What a phone, which follows no topic, was given when it asked.
    asked: Option<TeamCards>,
    /// What the windows were last sent.
    sent: Option<TeamChanged>,
}

impl Project {
    fn cards(&self) -> Option<&TeamCards> {
        self.acting
            .as_ref()
            .map(|(_, cards)| cards)
            .or(self.asked.as_ref())
    }
}

impl Held {
    /// Takes what `machine` said of the cards of `name`'s team; the projects it changes.
    fn cards_heard(&mut self, name: &str, machine: EndpointId, heard: Heard) -> Vec<Uuid> {
        let mut changed = Vec::new();

        for (id, project) in &mut self.projects {
            if project.name != name {
                continue;
            }

            match &heard {
                Heard::Cards(cards) => {
                    project.acting = Some((machine, cards.clone()));
                }
                Heard::Missing => {
                    if project
                        .acting
                        .as_ref()
                        .is_some_and(|(acting, _)| *acting == machine)
                    {
                        project.acting = None;
                    }
                }
            }

            changed.push(*id);
        }

        changed
    }

    /// The topics the nodes are asked for while the windows follow.
    #[cfg(desktop)]
    fn interests(&self, me: EndpointId) -> Vec<crate::fleet::view_signal::Interest> {
        use crate::fleet::view_signal::Interest;

        let cards = self
            .projects
            .values()
            .filter(|project| project.team)
            .map(|project| Interest {
                machine: None,
                topic: Topic::keyed(TEAM_CARDS_TOPIC, &project.name),
            });
        let invites = (!self.invites.is_empty()).then(|| Interest {
            machine: Some(me.to_string()),
            topic: Topic::new(TEAM_INVITES_TOPIC),
        });

        cards.chain(invites).collect()
    }

    /// `window`'s page left project `id`, or all it showed.
    fn hide(&mut self, window: &str, id: Option<Uuid>) {
        for (each, project) in &mut self.projects {
            if id.is_none_or(|id| id == *each) {
                project.windows.remove(window);
            }
        }

        self.projects
            .retain(|_, project| !project.windows.is_empty());
    }

    fn forget(&mut self, window: &str) {
        self.invites.remove(window);
        self.hide(window, None);
    }
}

impl TeamLive {
    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        lock(&self.0)
    }

    /// `window`'s page shows project `id`, which has a team or not: it hears the team's changes
    /// until the page leaves it.
    pub(crate) fn show(&self, app: &AppHandle, window: &str, id: Uuid, name: &str, team: bool) {
        {
            let mut held = self.held();
            let project = held.projects.entry(id).or_insert_with(|| Project {
                name: name.to_owned(),
                team,
                windows: BTreeSet::new(),
                acting: None,
                asked: None,
                sent: None,
            });
            project.windows.insert(window.to_owned());
            project.team = team;
        }
        self.hold(app);

        if team {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                // A phone follows no topic: it asks, and again when the mesh changes.
                #[cfg(mobile)]
                ask(&app, id).await;
                emit(&app, id).await;
            });
        }
    }

    /// `window`'s page left project `id`, or every project it showed.
    pub(crate) fn hide(&self, app: &AppHandle, window: &str, id: Option<Uuid>) {
        self.held().hide(window, id);
        self.hold(app);
    }

    /// Whether project `id` has a team, as the record last read says.
    pub(crate) fn teamed(&self, app: &AppHandle, id: Uuid, team: bool) {
        let changed = self
            .held()
            .projects
            .get_mut(&id)
            .is_some_and(|project| std::mem::replace(&mut project.team, team) != team);

        if changed {
            self.hold(app);
        }
    }

    /// `window` read the invites: it hears them change until it closes.
    pub(crate) fn follow_invites(&self, app: &AppHandle, window: &str) {
        self.held().invites.insert(window.to_owned());
        self.hold(app);
    }

    /// `window` closed.
    pub(crate) fn clear(&self, app: &AppHandle, window: &str) {
        self.held().forget(window);
        self.hold(app);
    }

    /// Keeps the nodes pushing what the windows follow, however the windows are shown.
    fn hold(&self, app: &AppHandle) {
        #[cfg(desktop)]
        {
            let fleet = app.state::<Arc<Fleet>>();
            let interests = self.held().interests(fleet.id());

            if let Err(error) = app
                .state::<App>()
                .state::<crate::fleet::outbox::WindowOutbox>()
                .hold_set("team", interests)
            {
                log::warn!("a team page cannot follow its team: {error}");
            }

            if !self.held().projects.is_empty() || !self.held().invites.is_empty() {
                app.state::<App>()
                    .state::<crate::fleet::events::Events>()
                    .start(app.state::<App>().inner().clone(), fleet.inner().clone());
            }
        }
        #[cfg(not(desktop))]
        let _ = app;
    }
}

#[tauri::command]
pub async fn team_record(
    app: AppHandle,
    fleet: FleetState<'_>,
    project_id: Uuid,
) -> Result<Option<TeamView>> {
    let (desk, name) = named(&fleet, project_id).await?;
    let record = team_view(&desk, &name)?;
    // A page that shows the project follows its team once it has one.
    app.state::<TeamLive>()
        .teamed(&app, project_id, record.is_some());

    Ok(record)
}

#[tauri::command]
pub async fn team_invites(
    app: AppHandle,
    window: WebviewWindow,
    fleet: FleetState<'_>,
) -> Result<Vec<InviteView>> {
    let desk = desk(&fleet).await?;
    app.state::<TeamLive>().follow_invites(&app, window.label());

    Ok(invite_views(&desk, desk.team_invites().await?))
}

/// A node answered on a project's cards topic.
fn cards_heard(app: &AppHandle, machine: EndpointId, topic: &Topic, heard: Heard) {
    let Some(name) = topic.key() else {
        return;
    };
    let changed = app
        .state::<TeamLive>()
        .held()
        .cards_heard(name, machine, heard);

    if changed.is_empty() {
        return;
    }

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        for id in changed {
            emit(&app, id).await;
        }
    });
}

/// Follows what the nodes say on the team topics, and the mesh: the record and the contacts are
/// its, so a change to it sends them again.
pub(crate) async fn follow(app: AppHandle, fleet: Arc<Fleet>) {
    let mut heard = fleet.heard();
    let mut changes = fleet.changes();

    loop {
        tokio::select! {
            said = heard.recv() => match said {
                Ok(said) => team_heard(&app, said.machine, &said.topic, said.value()),
                Err(RecvError::Closed) => return,
                // An answer was missed: take the current ones again, and ask as when the mesh changes.
                Err(RecvError::Lagged(_)) => {
                    heard = fleet.heard();

                    for said in fleet.heard_latest() {
                        team_heard(&app, said.machine, &said.topic, said.value());
                    }

                    mesh_changed(&app);
                }
            },
            changed = changes.changed() => {
                if !changed {
                    return;
                }

                mesh_changed(&app);
            }
        }
    }
}

/// A node answered on a team topic: the team pages hear it.
fn team_heard(app: &AppHandle, machine: EndpointId, topic: &Topic, value: Option<&Value>) {
    match topic.name() {
        TEAM_CARDS_TOPIC => {
            if let Some(heard) = Heard::of(value) {
                cards_heard(app, machine, topic, heard);
            }
        }
        TEAM_INVITES_TOPIC => {
            if let Some(Value::TeamInvites(invites)) = value {
                invites_heard(app, invites.clone());
            }
        }
        _ => {}
    }
}

/// The invites waiting on this desktop's node changed.
fn invites_heard(app: &AppHandle, invites: Vec<TeamInviteArgs>) {
    app.state::<TeamLive>().held().waiting = Some(invites);
    let app = app.clone();
    tauri::async_runtime::spawn(async move { emit_invites(&app).await });
}

/// The mesh changed: a team's record or a contact may have.
fn mesh_changed(app: &AppHandle) {
    let ids: Vec<Uuid> = app
        .state::<TeamLive>()
        .held()
        .projects
        .keys()
        .copied()
        .collect();
    let invites = app.state::<TeamLive>().held().waiting.is_some();

    if ids.is_empty() && !invites {
        return;
    }

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // Every project's team at once: each asks its own nodes.
        futures::future::join_all(ids.into_iter().map(|id| {
            let app = &app;

            async move {
                #[cfg(mobile)]
                ask(app, id).await;

                emit(app, id).await;
            }
        }))
        .await;

        emit_invites(&app).await;
    });
}

/// The cards of a team as its request gives them, for a phone, which follows no topic.
#[cfg(mobile)]
async fn ask(app: &AppHandle, id: Uuid) {
    let Some(name) = app
        .state::<TeamLive>()
        .held()
        .projects
        .get(&id)
        .map(|project| project.name.clone())
    else {
        return;
    };
    let Ok(desk) = desk(&app.state::<Arc<Session>>()).await else {
        return;
    };
    let cards = desk.team_cards(&name).await.ok();

    if let Some(project) = app.state::<TeamLive>().held().projects.get_mut(&id) {
        project.asked = cards;
    }
}

/// Tells the windows of project `id`'s team, unless they were told this already.
async fn emit(app: &AppHandle, id: Uuid) {
    let Ok(desk) = desk(&app.state::<Arc<Session>>()).await else {
        return;
    };
    let Some(name) = app
        .state::<TeamLive>()
        .held()
        .projects
        .get(&id)
        .map(|project| project.name.clone())
    else {
        return;
    };
    let record = match team_view(&desk, &name) {
        Ok(record) => record,
        Err(error) => {
            log::debug!("a team record was not read: {error}");
            return;
        }
    };
    app.state::<TeamLive>().teamed(app, id, record.is_some());
    let payload = {
        let live = app.state::<TeamLive>();
        let mut held = live.held();
        let Some(project) = held.projects.get_mut(&id) else {
            return;
        };
        let payload = TeamChanged {
            project_id: id,
            record,
            cards: project.cards().cloned().map(TeamCardsView::from),
        };

        if project.sent.as_ref() == Some(&payload) {
            return;
        }

        project.sent = Some(payload.clone());
        payload
    };

    if let Err(error) = crate::store::on_screen::emit_keyed(
        &app.state::<App>(),
        "team-changed",
        payload.project_id.to_string(),
        payload,
    ) {
        log::debug!("the team page missed an update: {error}");
    }
}

async fn emit_invites(app: &AppHandle) {
    let Some(waiting) = app.state::<TeamLive>().held().waiting.clone() else {
        return;
    };
    let Ok(desk) = desk(&app.state::<Arc<Session>>()).await else {
        return;
    };
    let payload = invite_views(&desk, waiting);
    {
        let live = app.state::<TeamLive>();
        let mut held = live.held();

        if held.sent_invites.as_ref() == Some(&payload) {
            return;
        }

        held.sent_invites = Some(payload.clone());
    }

    if let Err(error) =
        crate::store::on_screen::emit_latest(&app.state::<App>(), "team-invites", payload)
    {
        log::debug!("the invites page missed an update: {error}");
    }
}

#[cfg(test)]
#[path = "../tests/projects_team_live.rs"]
mod tests;
