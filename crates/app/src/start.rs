//! Building every shared state and task, in order, for both hosts, and stopping them.
//! Entry points: `prepare`, `start`, `closed`.

use crate::{
    App, Capabilities, State, agents,
    beep::{
        identity,
        state::{Prefs, StateFile},
    },
    fleet::{self, Fleet},
    machines, notes, notices, palette, palette_store, projects, report, settings,
    store::{
        on_screen::OnScreen, ui_storage::UiStorage, view_cache::ViewCache, view_memory::ViewMemory,
    },
    views::{self, Views},
    voice_usage::{self, VoiceUsage},
};
#[cfg(desktop)]
use crate::{plugins, voice};
#[cfg(desktop)]
use beep_node::{link::Protocol, machine::service::logs::Logs};
use beep_proto::port::bind_endpoint;
use iroh::{Endpoint, SecretKey};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::{runtime::Handle, time::timeout};

pub fn build_capabilities(capabilities: State<Capabilities>) -> Capabilities {
    *capabilities
}

/// What `start` takes from its host.
pub struct Parts {
    /// What a problem report calls the app, such as `desktop`.
    pub name: &'static str,
    pub version: &'static str,
    pub capabilities: Capabilities,
    /// Where the host serves the previews of agents' pages from.
    pub preview_origin: String,
    /// What this computer's node serves besides the node's own, such as desktop control.
    #[cfg(desktop)]
    pub extra: Vec<Arc<dyn Protocol>>,
    /// This computer is lent to the mesh whatever its preferences say, and no window offers to
    /// turn that off: serving the mesh is what the host is for.
    #[cfg(desktop)]
    pub always_lent: bool,
    /// The folder of the host's own log, which the embedded node logs to and a problem
    /// report reads.
    pub log_dir: Option<PathBuf>,
    /// What plugins' requests may reach.
    #[cfg(desktop)]
    pub plugin_reach: beep_plugins::Reach,
    /// A folder of plugins in development, which run without an approval record, in place of
    /// the app data folder's.
    #[cfg(desktop)]
    pub plugin_dev_dir: Option<PathBuf>,
}

/// The shared part of the app while it runs.
pub struct Running {
    app: App,
    endpoint: Endpoint,
}

/// The endpoint the app is on.
async fn bind(key: SecretKey) -> anyhow::Result<Endpoint> {
    // A test of a host's program names a loopback address: only that is bound, with no relay
    // and no discovery. A release is built without `test-support`.
    #[cfg(feature = "test-support")]
    if let Ok(address) = std::env::var("BEEP_TEST_BIND") {
        let endpoint = Endpoint::builder(iroh::endpoint::presets::Minimal)
            .secret_key(key)
            .transport_config(beep_mesh::transport_config())
            .clear_ip_transports()
            .bind_addr(address.parse::<std::net::SocketAddr>()?)?
            .bind()
            .await?;
        // For a test that asked for any port to tell the devices that join.
        for bound in endpoint.bound_sockets() {
            log::info!("test bind {bound}");
        }
        return Ok(endpoint);
    }

    bind_endpoint(key, beep_mesh::transport_config()).await
}

/// Manages what a window asks for as soon as it opens: what the build can do, the previews of
/// agents' pages, the UI storage its page is seeded with and what each window was told about
/// showing. A host that opens windows before `start` calls it first, once for each `App`, with
/// the parts it then gives `start`; `start` calls it otherwise.
pub fn prepare(app: &App, parts: &Parts) -> anyhow::Result<()> {
    if app.try_state::<Arc<UiStorage>>().is_some() {
        return Ok(());
    }

    #[cfg(all(unix, desktop))]
    beep_node::machine::raise_open_files();
    let dir = identity::data_dir(app)?;
    app.manage(Arc::new(UiStorage::load(dir.join("ui-storage.json"))));
    app.manage(OnScreen::default());
    app.manage(parts.capabilities);
    let origin = agents::artifacts::PreviewOrigin::new(&parts.preview_origin)?;
    // Where the page is elsewhere than the app, its windows are a browser's tabs.
    let tabs = !parts.capabilities.app_window;
    app.manage(agents::artifacts::Pages::new(origin).per_window(tabs));

    Ok(())
}

/// Opens what the app keeps, joins the mesh and starts every shared task. The tasks run on the
/// runtime this is awaited on. Runs once for each `App`.
///
/// A host that shows notifications with buttons spawns `notices::follow_actions` itself.
/// `HostEvent::Waiting` is sent only when what waits changes, so a host keeps the last list.
pub async fn start(app: &App, parts: Parts) -> anyhow::Result<Running> {
    prepare(app, &parts)?;

    // What the last run kept, and the endpoint.
    let runtime = Handle::current();
    let dir = identity::data_dir(app)?;
    let cache = app.dirs().cache.clone();
    let identity = identity::load_or_create(&dir.join("identity.key"))?;
    let prefs = Prefs::load(StateFile::new(dir.join("state.json")));
    let views = Arc::new(ViewCache::load(
        dir.join("views.json"),
        parts.version,
        runtime.clone(),
    ));
    app.manage(Arc::new(ViewMemory::load(dir.join("view-memory.json"))));

    let palette_store = palette_store::PaletteStore::load(&views);
    app.manage(palette::PaletteCache::load(
        &palette_store,
        parts.capabilities,
    )?);
    app.manage(palette_store);
    #[cfg(desktop)]
    app.manage(Arc::new(palette_store::copies::Copies::load(&dir)));
    app.manage(views.clone());
    // A folder of its own: an older app cannot draw the folds its pages hold.
    let kept = agents::kept_transcripts::KeptTranscripts::new(dir.join("chat-pages"));
    kept.remove_old(dir.join("transcripts"));
    app.manage(Arc::new(kept));
    app.manage(Arc::new(agents::opened::Opened::default()));
    app.manage(Arc::new(agents::outbox::Outbox::load(
        dir.join("outbox"),
        cache.join("outbox"),
        runtime.clone(),
    )));
    app.manage(Arc::new(agents::starts::Starts::load(
        dir.join("starts"),
        cache.join("starts"),
        runtime.clone(),
    )));
    let endpoint = bind(identity::secret_key(&identity)).await?;
    app.manage(prefs);

    // This computer's node, and the mesh it is in, which opens in the background. The files
    // the app uploads are served to the nodes that fetch them.
    let uploads = agents::uploads::Uploads::new(cache.join("chat-files"));
    let upload_server: Arc<dyn iroh::protocol::DynProtocolHandler> = Arc::new(uploads.server());
    #[cfg(desktop)]
    let machine = machines::this_mac::Machine::new(
        &endpoint,
        &dir.join("node"),
        (app.facts().name)(),
        Some(projects::agent::tools(app)),
        parts.extra,
        parts.log_dir.clone().map(Logs::in_directory),
    )
    .lent_always(parts.always_lent);
    #[cfg(desktop)]
    let fleet = Arc::new(
        Fleet::new(
            endpoint.clone(),
            &dir.join("node"),
            machine.name(),
            machine.offers(),
        )
        .await
        .named_by(app.facts().name.clone())
        .with_uploads(upload_server),
    );
    // A phone embeds no node: it observes the mesh a desktop pairs it with, if any.
    #[cfg(mobile)]
    let machine = machines::this_mac::Machine;
    #[cfg(mobile)]
    let fleet = {
        let mesh = dir.join("workspace").join(endpoint.id().to_string());
        Arc::new(Fleet::observer(endpoint.clone(), &mesh).with_uploads(upload_server))
    };
    app.manage(report::Origin {
        app: parts.name,
        version: parts.version,
        log_dir: parts.log_dir,
    });
    app.manage(fleet.clone());
    app.manage(fleet::session_lists::SessionLists::start(
        app.clone(),
        fleet.clone(),
    ));
    let opened_files = cache.join("agent-files");
    let files = uploads.cache.clone();
    app.manage(files.clone());
    app.manage(uploads);
    tokio::spawn(async move {
        loop {
            agents::media::sweep_open_files(&opened_files).await;
            files.sweep().await;
            tokio::time::sleep(agents::media::SWEEP_EVERY).await;
        }
    });

    // What the projects pages read, kept for the run of the app.
    let session = beep_fleet::Session::new(
        fleet.reach().clone(),
        beep_fleet::Options {
            usage_file: Some(dir.join("usage.msgpack")),
            sync_checkouts_at_start: !parts.capabilities.auto_projects,
            ..beep_fleet::Options::default()
        },
    )?;
    let mut changes = session.changes().expect("taken once at startup");
    let followed = app.clone();
    tokio::spawn(async move {
        while let Some(changed) = changes.recv().await {
            projects::live::changed(&followed, changed);
        }
    });
    app.manage(session.clone());
    app.manage(Arc::new(VoiceUsage::load(
        dir.join("voice-usage.json"),
        runtime.clone(),
    )));
    let opening = fleet.clone();
    tokio::spawn(async move { opening.run().await });
    app.manage(machine);
    app.manage(machines::list::MachineLists::default());
    app.manage(machines::add::Tickets::default());
    // A phone app is suspended once the browser comes up, and a forward's listener with it.
    #[cfg(desktop)]
    app.manage(machines::forwards::Forwards::default());
    // A phone has no dictation and no voice.
    #[cfg(desktop)]
    {
        app.manage(voice::Dictations::default());
        app.manage(voice::Voices::default());
        app.manage(Arc::new(voice::LocalDictation::default()));
        app.manage(Arc::new(voice::LocalEngine::default()));
    }
    app.manage(agents::files_live::FilesLive::default());

    // The mirror of the sessions, and the views drawn of it.
    let mirror = fleet::session_mirror::SessionMirror::start(
        fleet::session_mirror::Desk {
            app: app.clone(),
            fleet: fleet.clone(),
        },
        fleet::session_mirror::kept(&views),
    );
    let kept = views.clone();
    tokio::spawn(fleet::session_mirror::keep(mirror.watch(), move |rows| {
        fleet::session_mirror::save(&kept, rows)
    }));
    let (views_signal, changes) = fleet::view_signal::ViewSignal::new();
    app.manage(views_signal);
    tokio::spawn(views::follow_rows(app.clone(), mirror.watch()));
    app.state::<fleet::session_lists::SessionLists>()
        .follow(mirror.watch());
    app.manage(Arc::new(mirror));
    app.manage(projects::live::Followed::default());
    app.manage(projects::team_live::TeamLive::default());
    app.manage(notices::Looks::default());
    app.manage(settings::gh_sign_in::GhSignIn::default());
    app.manage(agents::accounts::ClaudeSignIn::default());
    app.manage(agents::kept_transcripts::AgentsShown::default());
    app.manage(agents::follow::Follows::default());
    app.manage(fleet::events::Events::default());
    app.manage(fleet::outbox::WindowOutbox::new(fleet.me));
    app.manage(Views::new(
        app.state::<fleet::outbox::WindowOutbox>().wants(),
        runtime.clone(),
    ));
    // What it applies is managed above: a change handled before that would panic it.
    tokio::spawn(views::follow_changes(app.clone(), changes));
    tokio::spawn(agents::files_live::follow(app.clone()));
    views::listen(app);
    app.manage(Arc::new(notes::Notes::load(
        dir.join("notes.json"),
        runtime,
    )));

    // Reads at once, and notes what it finds: the notes are managed above.
    let (forge_reads, forge_read) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(notices::follow_reads(app.clone(), forge_read));
    tokio::spawn(projects::git_items::forge_source(
        app.clone(),
        app.state::<fleet::outbox::WindowOutbox>().forge(),
        forge_reads,
    ));
    tokio::spawn(
        session
            .clone()
            .follow_usage(app.state::<fleet::outbox::WindowOutbox>().usage()),
    );
    app.manage(machines::terminals::Attached::default());
    app.manage(machines::devices::Attached::default());
    app.state::<machines::this_mac::Machine>().start();
    app.state::<machines::this_mac::Machine>()
        .sync(&app.state::<Prefs>());

    #[cfg(desktop)]
    plugins::start(app, &dir, parts.plugin_reach, parts.plugin_dev_dir).await;

    // Messages kept from the last run go once their machines answer.
    agents::outbox::resume(app);
    // Starts kept from the last run go once their machines are online.
    agents::starts::resume(app);

    let (following, direct) = fleet::alerts::start(fleet.clone());
    tokio::spawn(following);
    tokio::spawn(notices::serve(app.clone(), direct));
    tokio::spawn(palette::lists::follow(app.clone()));
    tokio::spawn(voice_usage::follow(app.clone()));
    #[cfg(desktop)]
    tokio::spawn(machines::node_updates::follow(app.clone()));
    // A tray follows the `agents` rows, which no window pauses: the nodes keep pushing them
    // while every window is hidden.
    #[cfg(desktop)]
    tokio::spawn(fleet::events::hold_tray(app.clone()));
    tokio::spawn(notices::follow_waiting(app.clone()));
    tokio::spawn(settings::skill_libraries::follow(
        fleet.clone(),
        session.clone(),
    ));
    tokio::spawn(notices::follow(app.clone(), fleet.clone(), session));
    tokio::spawn(projects::team_live::follow(app.clone(), fleet.clone()));
    tokio::spawn(notes::follow_reads(app.clone(), fleet.clone()));
    tokio::spawn(agents::sessions::follow_titles(app.clone(), fleet));

    Ok(Running {
        app: app.clone(),
        endpoint,
    })
}

/// Ends all that a closed page or window held: its view, previews, follows, outbox interests, terminals,
/// devices and runs. Both hosts call it: when a window is destroyed on the desktop, and when a
/// page is gone on the web. Before `start` has returned it ends what there is.
pub fn closed(app: &App, label: &str) {
    left(app, label);
    app.close_view(label);

    #[cfg(desktop)]
    if let Some(plugins) = app.try_state::<beep_plugins::Host>() {
        plugins.close_view(label);
    }
    if let Some(shown) = app.try_state::<agents::kept_transcripts::AgentsShown>() {
        shown.clear(label);
    }
    if let Some(pages) = app.try_state::<agents::artifacts::Pages>() {
        pages.closed(label);
    }
    if let Some(follows) = app.try_state::<agents::follow::Follows>() {
        follows.clear(label);
    }
    agents::outbox::window_closed(app, label);
    if let Some(outbox) = app.try_state::<fleet::outbox::WindowOutbox>() {
        outbox.clear(label);
    }
    if let Some(followed) = app.try_state::<projects::live::Followed>() {
        followed.clear(label);
    }
    if let Some(team) = app.try_state::<projects::team_live::TeamLive>() {
        team.clear(app, label);
    }
    if let Some(lists) = app.try_state::<fleet::session_lists::SessionLists>() {
        lists.closed(label);
    }
    if let Some(terminals) = app.try_state::<machines::terminals::Attached>() {
        terminals.clear(label);
    }
    if let Some(devices) = app.try_state::<machines::devices::Attached>() {
        devices.clear(label);
    }
    if let Some(on_screen) = app.try_state::<OnScreen>() {
        on_screen.clear(label);
    }
}

/// View `label` lost its connection, so what needs someone on the other end stops, such as a
/// microphone. The view may come back with all else it holds. The web calls it when a page's
/// socket goes or the page says it unloads, and `closed` calls it on both hosts. It can run
/// more than once for a view. The view's sink already says that it has no connection.
#[cfg_attr(mobile, allow(unused_variables))]
pub fn left(app: &App, label: &str) {
    #[cfg(desktop)]
    {
        if let Some(dictations) = app.try_state::<voice::Dictations>() {
            dictations.clear(label);
        }
        if let Some(voices) = app.try_state::<voice::Voices>() {
            voices.clear(label);
        }
    }
}

/// The page in window `label` started to load again, so what the page before it was still
/// doing for the backend will not end. A desktop calls it at each load.
pub fn reloaded(app: &App, label: &str) {
    agents::outbox::window_closed(app, label);
}

impl Running {
    /// The endpoint this device is on, for a host that reports on it.
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// Saves what a quit must not lose and stops the rest, which the returned future waits for:
    /// what is open is noted for the next start, the mesh stops and the sign-ins end. A host
    /// that stops waiting still calls `flush`.
    pub fn begin_stop(&self) -> impl Future<Output = ()> + Send + 'static + use<> {
        let app = &self.app;
        app.state::<Prefs>().save();
        fleet::session_mirror::save(
            &app.state::<Arc<ViewCache>>(),
            &app.state::<Arc<fleet::session_mirror::SessionMirror>>()
                .current()
                .sessions(),
        );
        let claude = app
            .state::<agents::accounts::ClaudeSignIn>()
            .stop_and_wait();
        let gh = app.state::<settings::gh_sign_in::GhSignIn>().stop_on_quit();
        let fleet = app.state::<Arc<Fleet>>().inner().clone();
        let noting = app.state::<machines::this_mac::Machine>().quit();

        async move {
            tokio::join!(noting, fleet.stop(), claude, gh);
        }
    }

    /// Writes what is kept in memory, the last thing a quit does.
    pub fn flush(&self) {
        let app = &self.app;
        app.state::<Arc<ViewCache>>().flush();
        app.state::<Arc<UiStorage>>().flush();
        app.state::<Arc<ViewMemory>>().flush();
        app.state::<Arc<agents::outbox::Outbox>>().sync();
        app.state::<Arc<agents::starts::Starts>>().sync();
        #[cfg(desktop)]
        beep_node::kill_tasks();
    }

    /// `begin_stop`, waited for up to `limit`, then `flush` in either case. It does not end
    /// every task: the host then shuts its runtime down with a limit.
    pub async fn stop(self, limit: Duration) {
        stop_within(limit, self.begin_stop(), || self.flush()).await;
    }
}

async fn stop_within(limit: Duration, stopping: impl Future<Output = ()>, flush: impl FnOnce()) {
    if timeout(limit, stopping).await.is_err() {
        log::warn!("stopping took more than {limit:?}");
    }

    flush();
}

#[cfg(test)]
#[path = "tests/start.rs"]
mod tests;
