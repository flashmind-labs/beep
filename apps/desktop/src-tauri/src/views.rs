//! Render controller-owned state once, then send the same snapshot to every window.

use crate::store::lock;
use crate::{
    agents::files_live::{self, FilesLive, Reserve},
    error::Result,
    fleet::{
        Fleet,
        outbox::WindowOutbox,
        session_mirror::Rows,
        view_signal::{Change, LiveRow, Update, View, Wants, changed_paths, ignored_paths},
    },
    machines::terminals,
};
use beep_app::App;
use beep_proto::node::events::{MOVE_PROGRESS_TOPIC, Topic};
use futures::{StreamExt, stream::FuturesUnordered};
use iroh::EndpointId;
use serde::Serialize;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager};
use tokio::{
    sync::{mpsc, watch},
    task::JoinSet,
};
use uuid::Uuid;

/// The least time between two sync views while files move, whose progress
/// changes twice a second on each machine.
const SYNC_GAP: Duration = Duration::from_secs(1);
/// The least time between two Home views for session changes, which come many
/// times a second while agents work; each draw lists every machine's sessions.
const HOME_GAP: Duration = Duration::from_secs(1);

pub(crate) struct Views {
    /// What the windows want, as `Events` last published it.
    wants: watch::Receiver<Arc<Wants>>,
    pending: Mutex<Pending>,
    /// The draws under way, which end with the app.
    tasks: Mutex<JoinSet<()>>,
    sync: Mutex<DrawPace>,
    home: Mutex<DrawPace>,
    /// The projects whose sync detail the last sync draw pushed for Home.
    unsettled: Mutex<BTreeSet<String>>,
    /// Views that changed while only hidden windows wanted them, drawn once one shows.
    deferred: Mutex<BTreeSet<&'static str>>,
}

/// When a paced view was drawn last, and whether a draw waits for its gap.
#[derive(Default)]
struct DrawPace {
    drawn: Option<Instant>,
    waiting: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Pace {
    Now,
    At(Instant),
    /// A draw waits already and will show this change too.
    Waiting,
}

impl Views {
    pub(crate) fn new(wants: watch::Receiver<Arc<Wants>>) -> Self {
        Self {
            wants,
            pending: Mutex::default(),
            tasks: Mutex::default(),
            sync: Mutex::default(),
            home: Mutex::default(),
            unsettled: Mutex::default(),
            deferred: Mutex::default(),
        }
    }

    fn wants(&self) -> Arc<Wants> {
        beep_proto::watched::read(&self.wants, Arc::clone)
    }

    /// The projects to push the sync detail of: those copying now, and those that were at the last
    /// draw, whose detail then shows how they ended.
    fn shown_unsettled(&self, now: BTreeSet<String>) -> BTreeSet<String> {
        let mut before = lock(&self.unsettled);
        let shown = now.union(&before).cloned().collect();
        *before = now;
        shown
    }
}

impl DrawPace {
    /// When to draw for a change; a frequent change waits for `gap` after the last
    /// draw, and any other change, such as the end of a transfer, draws now.
    fn next(&mut self, now: Instant, gap: Duration, frequent: bool) -> Pace {
        if !frequent {
            return Pace::Now;
        }

        if self.waiting {
            return Pace::Waiting;
        }

        match self.drawn.map(|drawn| drawn + gap) {
            Some(due) if due > now => {
                self.waiting = true;
                Pace::At(due)
            }
            _ => Pace::Now,
        }
    }
}

/// What waits to be drawn. Each topic draws on its own, so a slow one, such as the accounts
/// that probe every machine, never holds Home back; a topic draws once at a time.
#[derive(Default)]
struct Pending {
    topics: BTreeSet<&'static str>,
    /// The topics drawing now. A change to one meanwhile waits in `topics` and draws after.
    drawing: BTreeSet<&'static str>,
    projects: BTreeMap<Uuid, LiveRow>,
    drawing_projects: bool,
}

/// What to start drawing now.
#[derive(Debug, Default, PartialEq, Eq)]
struct Due {
    topics: Vec<&'static str>,
    projects: bool,
}

impl Pending {
    /// Moves the topics no draw holds into `drawing`, and the projects when none draw.
    fn due(&mut self) -> Due {
        let topics: Vec<&'static str> = self
            .topics
            .iter()
            .copied()
            .filter(|name| !self.drawing.contains(name))
            .collect();

        for name in &topics {
            self.topics.remove(name);
            self.drawing.insert(name);
        }

        let projects = !self.drawing_projects && !self.projects.is_empty();
        self.drawing_projects |= projects;
        Due { topics, projects }
    }

    /// Ends a draw of `name`: true when it changed meanwhile and draws again.
    fn again(&mut self, name: &'static str) -> bool {
        if self.topics.remove(name) {
            return true;
        }

        self.drawing.remove(name);
        false
    }
}

pub(crate) fn listen(app: &AppHandle) {
    for event in ["agent-title-changed", "reconnected"] {
        let handle = app.clone();
        app.state::<App>()
            .listen(event, move |_| changed(handle.clone(), Topic::new("home")));
    }
}

/// Draws Home again whenever the mirror's rows change. A busy agent changes them many
/// times a second, so the draws keep `HOME_GAP`.
pub(crate) async fn follow_rows(app: AppHandle, mut rows: watch::Receiver<Arc<Rows>>) {
    while rows.changed().await.is_ok() {
        paced(app.clone(), "home", true);
    }
}

/// Applies each change the features ring, in the order rung.
pub(crate) async fn follow_changes(app: AppHandle, mut changes: mpsc::UnboundedReceiver<Change>) {
    while let Some(change) = changes.recv().await {
        match change {
            Change::Topic(topic) => changed(app.clone(), topic),
            Change::Sync { moving } => sync_changed(app.clone(), moving),
            Change::Sessions(topic) => sessions_changed(app.clone(), topic),
            Change::Edited => session_edited(app.clone()),
            Change::Resumed => resumed(app.clone()),
            Change::Failed { topic, reason } => failed(&app, &topic, &reason),
            Change::Project(row) => project_changed(app.clone(), row),
            Change::TerminalsChanged { machine, topic } => {
                terminals::list_changed(&app.state::<App>(), machine, &topic)
            }
            Change::OutputPushed {
                machine,
                topic,
                value,
            } => terminals::output_pushed(&app.state::<App>(), machine, &topic, &value),
            Change::FilesHeard { machine, update } => files_heard(&app, machine, update),
        }
    }
}

/// A node pushed a folder's `files` topic: what the windows follow there is read again and sent
/// to the windows that follow it as views. The update goes on as it is when nothing is followed
/// there, and an initial one always does: its readers take the views, so they read nothing
/// again.
fn files_heard(app: &AppHandle, machine: EndpointId, update: Update) {
    let views = app.state::<Views>();
    let wanted = views.wants().node_wanted(machine, &update.topic);
    let initial = update.initial;

    match app
        .state::<App>()
        .state::<FilesLive>()
        .reserve(wanted, machine, &update)
    {
        Reserve::Unfollowed => {
            return app
                .state::<App>()
                .state::<WindowOutbox>()
                .dispatch_node(update);
        }
        Reserve::Busy => {}
        Reserve::Start => views.spawn(files_read(app.clone(), machine, update.clone())),
    }

    if initial {
        app.state::<App>()
            .state::<WindowOutbox>()
            .dispatch_node(update);
    }
}

/// Reads what is followed in a folder and sends it as views, again for the update that came
/// meanwhile.
async fn files_read(app: AppHandle, machine: EndpointId, mut update: Update) {
    loop {
        let changed = changed_paths(&update);
        let ignored = ignored_paths(&update);
        let views = files_live::read(&app.state::<App>(), machine, &update.topic, &changed).await;
        let events = app.state::<App>().state::<WindowOutbox>();

        if !views.is_empty() {
            events.push_node_views(
                machine,
                update.topic.clone(),
                update.revision,
                json!({ "views": views, "changed": changed, "ignored": ignored }),
            );
        } else if !update.initial {
            // Nothing to read: the windows still hear that the folder changed.
            events.dispatch_node(update.clone());
        }

        match app
            .state::<App>()
            .state::<FilesLive>()
            .next(machine, &update.topic)
        {
            Some(next) => update = next,
            None => return,
        }
    }
}

/// Source reads may wait for node projections, so they run outside the stream reader.
fn changed(app: AppHandle, topic: Topic) {
    let views = app.state::<Views>();
    let wants = views.wants();
    let affected = affected(topic.name());
    let mut pending = lock(&views.pending);

    for &name in affected {
        let topic = followed(name);

        if wants.controller_wanted(&topic) {
            pending.topics.insert(name);
        } else if wants.controller_held(&topic) {
            defer(&views, name);
        }
    }

    start(&app, &views, pending);
}

/// A window showed again: draw the views that changed while it was hidden.
fn resumed(app: AppHandle) {
    let views = app.state::<Views>();
    let wants = views.wants();
    let deferred = std::mem::take(&mut *lock(&views.deferred));
    let mut pending = lock(&views.pending);

    for name in deferred {
        if wants.controller_wanted(&followed(name)) {
            pending.topics.insert(name);
        } else {
            defer(&views, name);
        }
    }

    start(&app, &views, pending);
}

fn defer(views: &Views, name: &'static str) {
    lock(&views.deferred).insert(name);
}

/// A sync change; `moving` when it only reports files in transit, which waits for `SYNC_GAP`.
fn sync_changed(app: AppHandle, moving: bool) {
    paced(app, "sync", moving);
}

/// A machine's sessions, one session or the moves changed. Home lists every machine's
/// sessions for it, so it draws at most once a `HOME_GAP`.
fn sessions_changed(app: AppHandle, topic: Topic) {
    if topic.name() == MOVE_PROGRESS_TOPIC {
        changed(app, Topic::new("moves"));
    } else if matches!(topic.name(), "agents" | "agent" | "moves") {
        if topic.name() == "moves" {
            changed(app.clone(), Topic::new("moves"));
        }

        paced(app, "home", true);
    } else {
        changed(app, topic);
    }
}

/// The user changed a session on this desktop: Home draws at once, not after the gap that
/// keeps what machines push from drawing it many times a second.
fn session_edited(app: AppHandle) {
    paced(app, "home", false);
}

/// Draws `name` now, or once its gap after the last draw when the change is `frequent`.
fn paced(app: AppHandle, name: &'static str, frequent: bool) {
    let views = app.state::<Views>();
    let Some((pace, gap)) = views.pace(name) else {
        return changed(app.clone(), Topic::new(name));
    };
    let next = lock(pace).next(Instant::now(), gap, frequent);

    match next {
        Pace::Now => changed(app, Topic::new(name)),
        Pace::At(due) => {
            let app = app.clone();
            views.spawn(async move {
                tokio::time::sleep_until(due.into()).await;

                if let Some((pace, _)) = app.state::<Views>().pace(name) {
                    lock(pace).waiting = false;
                }

                changed(app, Topic::new(name));
            });
        }
        Pace::Waiting => {}
    }
}

impl Views {
    /// Event callbacks can run on the main thread, outside a Tokio runtime.
    fn spawn(&self, task: impl Future<Output = ()> + Send + 'static) {
        let mut tasks = lock(&self.tasks);
        while tasks.try_join_next().is_some() {}

        tasks.spawn_on(task, tauri::async_runtime::handle().inner());
    }

    /// The pace of a view that frequent changes draw, and its gap.
    fn pace(&self, name: &str) -> Option<(&Mutex<DrawPace>, Duration)> {
        match name {
            "sync" => Some((&self.sync, SYNC_GAP)),
            "home" => Some((&self.home, HOME_GAP)),
            _ => None,
        }
    }
}

/// Errors wake consumers without starting a read loop inside the source worker.
fn failed(app: &AppHandle, topic: &Topic, reason: &str) {
    let machine = app.state::<Arc<Fleet>>().id();
    let events = app.state::<App>().state::<WindowOutbox>();

    for &name in affected(topic.name()) {
        let views: Vec<_> = commands(name)
            .iter()
            .map(|&command| View::failed(command, json!({}), reason))
            .collect();

        if !views.is_empty() {
            events.publish_views(machine, views_topic(name), json!({ "views": views }));
        }
    }
}

fn commands(name: &str) -> &'static [&'static str] {
    match name {
        "home" => &["center_home", "agent_sessions", "session_moves"],
        "machines" => &[
            "list_machines",
            "mac_control",
            "updatable_machines",
            "agent_hosts",
            "device_hosts",
            "machine_clocks",
        ],
        "tools" => &["tool_updates"],
        "projects" => &["projects_on_top", "project_groups"],
        "sync" => &["project_sync"],
        "usage" => &["usage_get"],
        "terminals" => &["terminals_all"],
        "accounts" => &["agent_accounts"],
        _ => &[],
    }
}

fn project_changed(app: AppHandle, mut row: LiveRow) {
    let views = app.state::<Views>();
    let mut pending = lock(&views.pending);
    if let Some(previous) = pending.projects.get(&row.project_id) {
        // What the newer row carries wins; one that carries nothing keeps the earlier read.
        row.lists_read = row
            .lists_read
            .take()
            .or_else(|| previous.lists_read.clone());
        row.runs_read = row.runs_read.take().or_else(|| previous.runs_read.clone());
        row.lists |= previous.lists;
        row.runs |= previous.runs;
    } else if pending.projects.len() >= 128 {
        return;
    }

    pending.projects.insert(row.project_id, row);
    start(&app, &views, pending);
}

fn start(app: &AppHandle, views: &Views, mut pending: std::sync::MutexGuard<'_, Pending>) {
    let due = pending.due();
    drop(pending);

    if due == Due::default() {
        return;
    }

    for name in due.topics {
        views.spawn(draw(app.clone(), name));
    }

    if due.projects {
        views.spawn(draw_projects(app.clone()));
    }
}

fn affected(name: &str) -> &'static [&'static str] {
    match name {
        "*" => &[
            "home",
            "machines",
            "machine-details",
            "tools",
            "projects",
            "sync",
            "usage",
            "accounts",
            "forge",
            "terminals",
            "moves",
        ],
        // Home shows no processes.
        "agents" | "agent" | "home" => &["home"],
        "machines" => &["machines", "machine-details", "home", "tools"],
        "tools" => &["tools"],
        "projects" => &["projects", "home"],
        "sync" => &["sync"],
        "usage" => &["usage"],
        // A harness switched on or off changes the hosts the machines view offers.
        "accounts" => &["accounts", "machines", "machine-details"],
        "forge" => &["forge"],
        // Any machine's terminals changed; the list of every terminal is read again.
        "terminals" => &["terminals"],
        // The progress of each move, as its target says.
        "moves" => &["moves"],
        _ => &[],
    }
}

/// The topic a window follows to be sent the views of `name`: the machines' details are their own
/// draw, so the slow reads of the harnesses and the pages never hold up the list of machines.
fn followed(name: &str) -> Topic {
    Topic::new(match name {
        "machine-details" => "machines",
        name => name,
    })
}

/// Where the views of `name` are published. A node's own topic of that name has its own
/// updates, so the views ride a keyed topic under it: a window that follows the topic hears both.
fn views_topic(name: &str) -> Topic {
    match name {
        "terminals" | "moves" => Topic::keyed(name, "views"),
        "machine-details" => Topic::keyed("machines", "details"),
        _ => Topic::new(name),
    }
}

/// Draws `name` and publishes it, again while it changes as it draws.
async fn draw(app: AppHandle, name: &'static str) {
    loop {
        let topic = followed(name);
        let wants = app.state::<Views>().wants();

        if wants.controller_wanted(&topic) {
            if let Some((pace, _)) = app.state::<Views>().pace(name) {
                lock(pace).drawn = Some(Instant::now());
            }

            let data = snapshot(&app, name).await;

            if !data.is_empty() {
                let machine = app.state::<Arc<Fleet>>().id();
                app.state::<App>().state::<WindowOutbox>().publish_views(
                    machine,
                    views_topic(name),
                    json!({ "views": data }),
                );
            }
        } else if wants.controller_held(&topic) {
            defer(&app.state::<Views>(), name);
        }

        let views = app.state::<Views>();
        let mut pending = lock(&views.pending);

        if !pending.again(name) {
            return;
        }
    }
}

/// Publishes the followed projects that changed, together.
async fn draw_projects(app: AppHandle) {
    loop {
        let projects = {
            let views = app.state::<Views>();
            let mut pending = lock(&views.pending);

            if pending.projects.is_empty() {
                pending.drawing_projects = false;
                return;
            }

            std::mem::take(&mut pending.projects)
        };

        let draws = projects
            .into_values()
            .map(|row| crate::projects::live::emit_snapshot(app.state::<App>().inner(), row))
            .collect::<FuturesUnordered<_>>();

        draws.collect::<()>().await;
    }
}

fn append<T: Serialize>(views: &mut Vec<View>, command: &'static str, result: Result<T>) {
    match result {
        Ok(value) => views.extend(View::new(command, json!({}), value)),
        Err(error) => views.push(View::failed(command, json!({}), &error.to_string())),
    }
}

async fn snapshot(app: &AppHandle, name: &'static str) -> Vec<View> {
    let mut views = Vec::new();
    metrics::counter!("beep_view_render_total", "name" => name).increment(1);

    match name {
        "home" => {
            let (home, sessions, moves) = tokio::join!(
                crate::home::center_home(app.clone()),
                crate::home::sessions(app),
                crate::home::moves(app)
            );
            append(&mut views, "center_home", home);
            append(&mut views, "agent_sessions", sessions);
            append(&mut views, "session_moves", moves);
        }
        "machines" => {
            append(
                &mut views,
                "list_machines",
                crate::machines::list::list_machines(app.state::<App>().state()).await,
            );
            let backend = app.state::<App>().inner().clone();
            views.extend(View::new(
                "mac_control",
                json!({}),
                crate::settings::app::mac_control(
                    backend.clone(),
                    backend.state(),
                    backend.state(),
                    backend.state(),
                ),
            ));
            views.extend(View::new(
                "updatable_machines",
                json!({}),
                app.state::<Arc<Fleet>>().status().updatable(),
            ));
            append(
                &mut views,
                "agent_hosts",
                crate::fleet::agents::agent_hosts(app.state::<App>().state()).await,
            );
            views.extend(View::new(
                "device_hosts",
                json!({}),
                crate::machines::list::device_hosts(app.state::<App>().state()),
            ));
            // The clocks follow the same status change as the list.
            views.extend(View::new(
                "machine_clocks",
                json!({}),
                app.state::<Arc<Fleet>>().status().clocks_off(),
            ));
        }
        "machine-details" => {
            views.extend(
                crate::projects::page::page_views(
                    &app.state::<App>(),
                    crate::projects::page::Page::Machines,
                )
                .await,
            );
            views.extend(crate::fleet::agents::harness_views(&app.state::<Arc<Fleet>>()).await);
            views.extend(
                crate::fleet::agents::model_views(&app.state::<App>(), &app.state::<Arc<Fleet>>())
                    .await,
            );
            views.extend(crate::machines::add::ticket_views(&app.state::<App>()).await);
        }
        "tools" => {
            let found = crate::fleet::tool_updates::all(&app.state::<Arc<Fleet>>()).await;
            views.extend(View::new("tool_updates", json!({}), found));
        }
        "projects" => {
            append(
                &mut views,
                "projects_on_top",
                crate::projects::list::projects_on_top(
                    app.state::<App>().state(),
                    app.state::<App>().state(),
                )
                .await,
            );
            append(
                &mut views,
                "project_groups",
                crate::projects::groups::project_groups(
                    app.state::<App>().state(),
                    app.state::<App>().state(),
                )
                .await,
            );
            views.extend(
                crate::projects::page::page_views(
                    &app.state::<App>(),
                    crate::projects::page::Page::Machines,
                )
                .await,
            );
        }
        "sync" => {
            let rows = crate::projects::file_sync::project_sync(
                app.state::<App>().state(),
                app.state::<App>().state(),
            )
            .await;
            let moving = rows
                .as_deref()
                .map(crate::projects::file_sync::unsettled)
                .unwrap_or_default();
            append(&mut views, "project_sync", rows);
            views.extend(
                crate::projects::page::page_views(
                    &app.state::<App>(),
                    crate::projects::page::Page::Sync,
                )
                .await,
            );
            // Home shows a copying project's detail without a page following it.
            let shown = app.state::<Views>().shown_unsettled(moving);
            views
                .extend(crate::projects::page::sync_detail_views(&app.state::<App>(), shown).await);
        }
        "usage" => append(
            &mut views,
            "usage_get",
            crate::center::usage::usage_get(app.state(), app.state(), false).await,
        ),
        "moves" => {
            if let Ok(moves) = crate::agents::sessions::moves(app.state::<App>().state()).await {
                let pushed = crate::notices::pushed_moves(app);
                views.extend(
                    crate::agents::moving::progress_views(
                        &app.state::<App>().state(),
                        &moves,
                        &pushed,
                    )
                    .await,
                );
            }
        }
        "terminals" => append(
            &mut views,
            "terminals_all",
            crate::machines::terminals::all_now(
                &app.state::<App>(),
                &app.state::<Arc<Fleet>>(),
                &app.state::<App>()
                    .state::<crate::machines::list::MachineLists>(),
            )
            .await,
        ),
        "forge" => append(
            &mut views,
            "git_items",
            crate::projects::git_items::git_items(
                app.state::<App>().state(),
                app.state::<App>().state(),
            )
            .await,
        ),
        "accounts" => {
            append(
                &mut views,
                "agent_accounts",
                crate::agents::accounts::agent_accounts(app.state::<App>().state()).await,
            );
        }
        _ => {}
    }

    views
}

#[cfg(test)]
#[path = "tests/views.rs"]
mod tests;
