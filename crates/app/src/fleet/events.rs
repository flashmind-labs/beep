//! All windows share one duplex stream per subscription on each demanded node.

use super::{
    Fleet, Machines, MeshState,
    outbox::{
        Primed, Reading, Sink, WindowOutbox, compact_topics, controller_topic, home_sources,
        validate,
    },
    terminal_rows,
    view_signal::{Change, Interest, ring},
};
use crate::{
    App, Channel, State, View,
    disk::lock,
    error::{DesktopError, Result},
};
use beep_mesh::{Key, Snapshots};
use beep_proto::node::events::{AGENT_MODELS_TOPIC, CallReply, Operation, Topic};
use beep_proto::watched;
use iroh::EndpointId;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{oneshot, watch},
    task::JoinSet,
    time::timeout,
};
use tokio_util::task::AbortOnDropHandle;
use uuid::Uuid;

mod commands;
mod subscriptions;
#[cfg(test)]
use commands::Registered;
use commands::{Call, Commands, command_stream};
use subscriptions::{TOOL_UPDATES, subscription_stream};

#[derive(Default)]
pub struct Events {
    commands: Commands,
    manager: Mutex<Option<AbortOnDropHandle<()>>>,
}

impl Events {
    pub fn start(&self, app: App, fleet: Arc<Fleet>) {
        let outbox = app.state::<WindowOutbox>();
        let mut manager = lock(&self.manager);

        if manager.as_ref().is_none_or(|job| job.is_finished()) {
            *manager = Some(AbortOnDropHandle::new(tokio::spawn(run(
                app.clone(),
                fleet,
                outbox.demand(),
                self.commands.clone(),
            ))));
        }

        drop(manager);
        outbox.changed();
    }

    pub async fn call(
        &self,
        outbox: &WindowOutbox,
        window: &str,
        machine: EndpointId,
        operation: Operation,
    ) -> Result<Option<CallReply>> {
        if !outbox.has_window(window) {
            return Ok(None);
        }

        self.call_machine(machine, operation, Duration::from_secs(125))
            .await
    }

    pub async fn call_machine(
        &self,
        machine: EndpointId,
        operation: Operation,
        limit: Duration,
    ) -> Result<Option<CallReply>> {
        let sender = lock(&self.commands)
            .get(&machine)
            .map(|(_, sender)| sender.clone());
        let Some(sender) = sender else {
            return Ok(None);
        };
        let (reply, result) = oneshot::channel();
        timeout(
            Duration::from_secs(5),
            sender.send(Call { operation, reply }),
        )
        .await
        .map_err(|_| DesktopError::Lost("the machine".into()))?
        .map_err(|_| DesktopError::Lost("the machine".into()))?;
        let result = timeout(limit, result)
            .await
            .map_err(|_| DesktopError::Unsure("the machine".into()))?
            .map_err(|_| DesktopError::Unsure("the machine".into()))?;
        result.map(Some).map_err(DesktopError::BadRequest)
    }
}

/// Keeps the nodes pushing the `agents` rows the tray lists while every window is hidden, and
/// starts the streams.
#[cfg(desktop)]
pub async fn hold_tray(app: App) {
    let interests = vec![Interest {
        machine: None,
        topic: Topic::new("agents"),
    }];

    if let Err(error) = app.state::<WindowOutbox>().hold_set("tray", interests) {
        log::warn!("the tray cannot follow the sessions: {error}");
    }

    app.state::<Events>()
        .start(app.clone(), app.state::<Arc<Fleet>>().inner().clone());
}

/// Changes a reader's topics, or ends it when `topics` is null. With `paused`, a hidden window
/// stops receiving updates but keeps its streams for a grace period, and showing it again
/// sends only what changed.
pub async fn mesh_topics(
    app: App,
    window: View,
    events: State<WindowOutbox>,
    id: Uuid,
    topics: Option<Vec<Interest>>,
    paused: Option<bool>,
) -> Result<()> {
    if let Some(topics) = &topics {
        validate(topics)?;
    }

    let label = window.label();

    match (paused, topics) {
        (None, Some(topics)) => events.retopic(label, id, topics)?,
        (None, None) => events.remove(label, id),
        (Some(true), topics) => {
            if events.pause(label, id, topics)? {
                let grace = events.grace();
                tokio::spawn(async move {
                    tokio::time::sleep(grace).await;
                    app.state::<WindowOutbox>().changed();
                });
            }
        }
        (Some(false), topics) => match events.resume(label, id, topics)? {
            Some(Primed::Full) => ring(&app, Change::Topic(Topic::new("*"))),
            Some(Primed::Changes | Primed::Expired) => ring(&app, Change::Resumed),
            None => {}
        },
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)] // The host passes each command argument separately.
pub async fn mesh_watch(
    app: App,
    window: View,
    fleet: Machines,
    events: State<WindowOutbox>,
    id: Uuid,
    topics: Vec<Interest>,
    on_event: Channel<Value>,
    since: Option<u64>,
) -> Result<()> {
    validate(&topics)?;
    let send: Sink = Arc::new(move |update| {
        serde_json::to_value(update).is_ok_and(|update| on_event.send(update).is_ok())
    });
    let label = window.label();
    let Some((mut stopped, primed)) =
        events.register(label, id, topics, send, || app.view(label).is_some(), since)?
    else {
        return Ok(());
    };
    let _reading = Reading {
        events: &events,
        window: window.label().to_owned(),
        id,
    };
    app.state::<Events>()
        .start(app.clone(), fleet.inner().clone());

    // Retained controller views can be evicted while another window stays subscribed.
    if primed == Primed::Full {
        ring(&app, Change::Topic(Topic::new("*")));
    }

    tokio::select! {
        _ = stopped.changed() => {}
        () = window.closed() => {}
    }

    Ok(())
}

fn topics_for(interests: &[Interest], machine: EndpointId, local: EndpointId) -> Vec<Topic> {
    let id = machine.to_string();
    let mut topics: Vec<_> = interests
        .iter()
        .filter(|interest| {
            interest.machine.as_ref().is_none_or(|wanted| wanted == &id)
                && (machine == local || !controller_topic(&interest.topic))
                && interest.topic.name() != "tools"
        })
        .map(|interest| interest.topic.clone())
        .collect();
    if machine != local
        && interests
            .iter()
            .any(|interest| interest.machine.is_none() && interest.topic.name() == "home")
    {
        topics.extend(home_sources());
    }

    // The tools view lists what each node found, so every node is asked for it.
    if interests
        .iter()
        .any(|interest| interest.machine.is_none() && interest.topic.name() == "tools")
    {
        topics.push(Topic::new(TOOL_UPDATES));
    }

    topics.sort();
    topics.dedup();
    compact_topics(topics)
}

/// Controller view topics drawn by `views`. `machine-details` follows `machines`.
const VIEW_TOPICS: [&str; 10] = [
    "home",
    "machines",
    "tools",
    "projects",
    "sync",
    "usage",
    "accounts",
    "forge",
    "terminals",
    "moves",
];

fn wants_view_topic(interests: &[Interest], name: &str) -> bool {
    let topic = Topic::new(name);
    interests.iter().any(|interest| interest.wants_view(&topic))
}

/// Controller view topics newly demanded by `after` that `before` did not already
/// cover, plus whether `telemetry` became newly demanded.
fn newly_wanted_topics(before: &[Interest], after: &[Interest]) -> (Vec<Topic>, bool) {
    let added = VIEW_TOPICS
        .into_iter()
        .filter(|name| !wants_view_topic(before, name) && wants_view_topic(after, name))
        .map(Topic::new)
        .collect();
    let telemetry = !wants_view_topic(before, "telemetry") && wants_view_topic(after, "telemetry");
    (added, telemetry)
}

/// Controller topics affected when a replicated mesh state `key` changes.
fn invalidate_mesh_projections(projections: &super::projections::Projections, key: &Key) {
    match key {
        Key::Project(name) | Key::Sync(name) => projections.forget_syncthing(name),
        Key::ProjectSync => projections.forget_all_syncthing(),
        Key::Credential(_) => projections.forget_all_models(),
        Key::Harness(name) => {
            let agent = name.split('/').next().unwrap_or(name);
            projections.forget_models_of(agent);
        }
        Key::Pi(
            beep_proto::node::mesh_state::PiField::DefaultModel
            | beep_proto::node::mesh_state::PiField::DefaultProvider,
        ) => {
            projections.forget_models_of("pi");
        }
        _ => {}
    }
}

fn mesh_key_topics(key: &Key) -> &'static [&'static str] {
    match key {
        Key::Project(_) | Key::Group(_) | Key::Pin(_) | Key::ProjectSkills(_) => &["projects"],
        Key::Sync(_) | Key::ProjectSync => &["projects", "sync"],
        Key::Credential(_) | Key::Harness(_) | Key::Flsh | Key::Pi(_) | Key::Unmoved(_) => {
            &["accounts"]
        }
        Key::MachineName(_) | Key::Temporary(_) | Key::Observer(_) => &["machines"],
        Key::Terminal(_) => &["terminals"],
        Key::SessionMove(_) => &["moves", "home"],
        Key::SkillSync
        | Key::Assistant
        | Key::Editor
        | Key::Docker
        | Key::ToolUpdates
        | Key::Dictation
        | Key::Voice
        | Key::InstructionVersion(_)
        | Key::NoticeRead(_)
        | Key::CredentialSkip(_)
        | Key::SkillLibrary(_)
        | Key::SkillLibraryCheck(_)
        | Key::SkillLibraryChecker(_)
        | Key::Team(_)
        | Key::Contact(_)
        | Key::Other(_) => &[],
    }
}

fn mesh_is_open(mesh: &watch::Receiver<MeshState>) -> bool {
    watched::read(mesh, |opened| matches!(opened, MeshState::Open(_)))
}

/// Whether the loop has nothing to subscribe to: no view wants a topic and no wait holds one.
fn nothing_wanted(interests: &[Interest], held: bool) -> bool {
    interests.is_empty() && !held
}

/// Resolves when a view wants a topic or a wait holds one.
async fn wake(
    demand: &mut watch::Receiver<Vec<Interest>>,
    holds: &mut watch::Receiver<Vec<(EndpointId, Topic)>>,
) -> std::result::Result<(), watch::error::RecvError> {
    tokio::select! {
        woken = watched::wait_for(demand, |interests| !interests.is_empty()) => woken,
        woken = watched::wait_for(holds, |holds| !holds.is_empty()) => woken,
    }
}

/// Resolves when what views want or what waits hold changes.
async fn demand_or_hold_changed(
    demand: &mut watch::Receiver<Vec<Interest>>,
    holds: &mut watch::Receiver<Vec<(EndpointId, Topic)>>,
) -> std::result::Result<(), watch::error::RecvError> {
    tokio::select! {
        changed = demand.changed() => changed,
        changed = holds.changed() => changed,
    }
}

/// The topics to subscribe to on each machine: what views want plus what waits hold.
fn wanted_topics(
    snapshots: &Snapshots,
    interests: &[Interest],
    machines: &[EndpointId],
    me: EndpointId,
) -> BTreeMap<EndpointId, Vec<Topic>> {
    let mut wanted: BTreeMap<_, _> = machines
        .iter()
        .filter_map(|&machine| {
            let topics = topics_for(interests, machine, me);
            (!topics.is_empty()).then_some((machine, topics))
        })
        .collect();
    snapshots.add_holds(&mut wanted, machines);

    wanted
}

async fn run(
    app: App,
    fleet: Arc<Fleet>,
    mut demand: watch::Receiver<Vec<Interest>>,
    commands: Commands,
) {
    let mut mesh = fleet.reach.opened();
    let mut mesh_changes = fleet.mesh().map(|mesh| mesh.changes());
    let mut status = fleet.status.changes();
    let mut holds = fleet.reach.snapshots().holds();
    let mut local = beep_node::events::system().subscribe();
    let mut revision = watched::read_and_update(&mut status, |status| *status);
    let mut materialized = Vec::new();
    let mut workers = JoinSet::new();
    let mut command_workers: BTreeMap<EndpointId, tokio::task::AbortHandle> = BTreeMap::new();
    let mut subscriptions: BTreeMap<(EndpointId, Topic), tokio::task::AbortHandle> =
        BTreeMap::new();

    loop {
        while workers.try_join_next().is_some() {}
        let interests = watched::read_and_update(&mut demand, Clone::clone);
        let held = watched::read_and_update(&mut holds, |holds| !holds.is_empty());

        if nothing_wanted(&interests, held) {
            command_workers.clear();
            subscriptions.clear();
            workers.abort_all();
            fleet.reach.snapshots().reconcile(&BTreeMap::new());
            materialized.clear();

            if wake(&mut demand, &mut holds).await.is_err() {
                return;
            }
            revision = watched::read_and_update(&mut status, |status| *status);
            continue;
        }

        // A window follows a terminal by its id, its node knows it by number.
        let interests =
            terminal_rows::node_interests(interests, &terminal_rows::places(&fleet), |machine| {
                terminal_rows::old_node(&fleet, machine)
            });
        let mut machines = if mesh_is_open(&mesh) {
            fleet.online()
        } else {
            Vec::new()
        };
        machines.push(fleet.me);
        machines.sort();
        machines.dedup();
        let mut wanted = wanted_topics(fleet.reach.snapshots(), &interests, &machines, fleet.me);

        // The pickers' models change when a session a node starts hears others than it kept.
        if wants_view_topic(&interests, "accounts") || wants_view_topic(&interests, "machines") {
            for host in super::agents::hosts(&fleet) {
                let Some(&machine) = machines
                    .iter()
                    .find(|machine| machine.to_string() == host.machine_id)
                else {
                    continue;
                };

                if !host.agents.is_empty() {
                    let topics = wanted.entry(machine).or_default();
                    topics.push(Topic::new(AGENT_MODELS_TOPIC));
                    topics.sort();
                    topics.dedup();
                }
            }
        }
        fleet.reach.snapshots().reconcile(&wanted);
        command_workers.retain(|machine, task| {
            if wanted.contains_key(machine) {
                true
            } else {
                task.abort();
                false
            }
        });
        subscriptions.retain(|(machine, topic), task| {
            if wanted
                .get(machine)
                .is_some_and(|topics| topics.contains(topic))
            {
                true
            } else {
                task.abort();
                false
            }
        });

        for (machine, topics) in wanted {
            // A phone has no node to ask for its own events: a worker for it
            // would fail and retry for as long as the app runs.
            if machine == fleet.me && !fleet.reach.hosts() {
                continue;
            }

            command_workers.entry(machine).or_insert_with(|| {
                app.state::<WindowOutbox>().clear_node(machine);
                workers.spawn(command_stream(fleet.clone(), machine, commands.clone()))
            });

            for topic in topics {
                subscriptions
                    .entry((machine, topic.clone()))
                    .or_insert_with(|| {
                        workers.spawn(subscription_stream(
                            app.clone(),
                            fleet.clone(),
                            machine,
                            topic,
                        ))
                    });
            }
        }

        if materialized != interests {
            let (added, telemetry_added) = newly_wanted_topics(&materialized, &interests);

            for topic in added {
                ring(&app, Change::Topic(topic));
            }

            if telemetry_added {
                app.state::<WindowOutbox>().publish_views(
                    fleet.me,
                    Topic::new("telemetry"),
                    telemetry(&fleet),
                );
            }

            materialized = interests.clone();
        }

        tokio::select! {
            changed = demand_or_hold_changed(&mut demand, &mut holds) => if changed.is_err() { return; },
            changed = mesh.changed() => {
                if changed.is_err() { return; }
                watched::read_and_update(&mut mesh, |_| ());
                command_workers.clear(); subscriptions.clear(); workers.abort_all();
                app.state::<WindowOutbox>().keep_only(fleet.me);
                fleet.reach.snapshots().reconcile(&BTreeMap::new());
                fleet.projections().forget_all_syncthing();
                fleet.projections().forget_all_models();
                mesh_changes = fleet.mesh().map(|mesh| mesh.changes());
                beep_node::events::system().changed(Topic::new("projects"));
                beep_node::events::system().changed(Topic::new("accounts"));
            },
            changed = async { match &mut mesh_changes { Some(changes) => changes.recv().await, None => std::future::pending().await } } => {
                match changed {
                    Ok(key) => {
                        invalidate_mesh_projections(fleet.projections(), &key);
                        if let Key::Project(name) = &key
                            && name.matches('/').count() == 1
                        {
                            app.state::<Arc<beep_fleet::Session>>().forget();
                            ring(&app, Change::Topic(Topic::new("forge")));
                        } else if matches!(key, Key::Credential(_)) {
                            app.state::<Arc<beep_fleet::Session>>().forget_accounts();
                        }
                        for &topic in mesh_key_topics(&key) {
                            beep_node::events::system().changed(Topic::new(topic));
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        fleet.projections().forget_all_syncthing();
                        fleet.projections().forget_all_models();
                        for topic in ["projects", "accounts", "machines", "sync"] {
                            beep_node::events::system().changed(Topic::new(topic));
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        mesh_changes = None;
                    }
                }
            },
            changed = status.changed() => {
                if changed.is_err() { return; }
                let current = watched::read_and_update(&mut status, |status| *status);

                if current.machines != revision.machines {
                    app.state::<Arc<beep_fleet::Session>>().forget_accounts();
                    fleet.projections().forget_all_syncthing();
                    beep_node::events::system().changed(Topic::new("machines"));
                    beep_node::events::system().changed(Topic::new("accounts"));
                }

                if current.telemetry != revision.telemetry && interests.iter().any(|interest| matches!(interest.topic.name(), "telemetry" | "*")) {
                    beep_node::events::system().changed(Topic::new("telemetry"));
                }
                revision = current;
            },
            changed = local.recv() => match changed {
                Ok(change) if change.topic.name() == "telemetry" => {
                    app.state::<WindowOutbox>().publish_views(fleet.me, change.topic, telemetry(&fleet));
                },
                // This node's sync status also comes as a snapshot of its own sync stream, which tells
                // a transfer's progress from its end.
                Ok(change) if change.topic.name() == "sync" => {
                    ring(&app, Change::Sync { moving: true });
                },
                Ok(change) if matches!(change.topic.name(), "machines" | "tools" | "projects" | "home" | "usage" | "accounts" | "terminals" | "moves") => {
                    ring(&app, Change::Topic(change.topic));
                },
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    ring(&app, Change::Topic(Topic::new("*")));
                    app.state::<WindowOutbox>().publish_views(fleet.me, Topic::new("telemetry"), telemetry(&fleet));
                },
                _ => {},
            },
            Some(result) = workers.join_next() => if let Err(error) = result { log::debug!("event reader stopped: {error}"); },
        }
    }
}

fn telemetry(fleet: &Fleet) -> serde_json::Value {
    let stats: Vec<_> = fleet
        .status
        .stats()
        .into_iter()
        .map(|sample| {
            serde_json::json!({
                "id": sample.id,
                "sampled_at": crate::beep::epoch_ms(sample.sampled_at),
                "disks": sample.disks,
                "memory_used_mb": sample.memory_used_mb,
                "memory_total_mb": sample.memory_total_mb,
                "load": sample.load,
            })
        })
        .collect();
    serde_json::json!({ "stats": stats, "traffic": fleet.status.traffic() })
}

#[cfg(test)]
#[path = "../tests/fleet_events.rs"]
mod tests;

#[cfg(all(test, desktop))]
#[path = "../tests/fleet_view_closed.rs"]
mod view_closed;
