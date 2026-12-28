//! The backend as `beep-web` makes it: its folders, what it can tell of this computer, and
//! what it asks of its host, most of which a server cannot do.

use crate::{
    assistants::CompanionHandle,
    config::Config,
    previews::Downloads,
    socket::{Backend, Hub},
};
use anyhow::{Context, Result};
use beep_app::{
    App, Buttons, Call, Capabilities, Dirs, HostEvent, HostFacts, Notice, OpenTarget, Parts, Ran,
    Reply, Running,
    error::{DesktopError, Result as Answered},
};
use beep_node::{
    link::state::{self, Search},
    machine::service::logs::Logs,
};
use beep_proto::watched;
use beep_report::redact;
use serde_json::{
    Value, json,
    value::{RawValue, to_raw_value},
};
use std::{
    env,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};
use tokio::{
    runtime::Handle,
    sync::{mpsc, watch},
};
use zip::{ZipWriter, write::SimpleFileOptions};

pub const UNAVAILABLE: &str = "This is not available on the web.";

/// Where pages agents made are served from, on the host of the page that shows them.
const PREVIEW_ORIGIN: &str = "/preview/";
/// The commands that write a file to the saves folder and answer with its path.
const SAVES: [&str; 5] = [
    "agent_file_save",
    "agent_preview_export",
    "agent_tree_save",
    "agent_tree_save_many",
    "save_machine_log",
];
const SAVE_NAME: &str = "Downloads";
/// How long a folder that holds nothing is left to the save it was made for.
const UNUSED: Duration = Duration::from_secs(60 * 60);
/// The log's folder, in the data folder.
pub(crate) const LOGS: &str = "logs";

tokio::task_local! {
    /// The folder the save that runs writes to, picked before it so that one that fails can
    /// be taken away whole.
    static SAVE: PathBuf;
}

const CAPABILITIES: Capabilities = Capabilities {
    local_host: true,
    metrics_recording: false,
    autostart: false,
    image_clipboard: false,
    desktop_control: false,
    option_taps: false,
    native_files: false,
    syncthing: false,
    plugins: true,
    forwards: false,
    app_window: false,
    own_window: false,
    notices: false,
    voice: true,
    reports: true,
    login_sessions: true,
    assistants: true,
    auto_projects: true,
};

/// The most lines of the pages' errors the log takes in a minute, from all of them.
const PAGE_LINES: u32 = 30;
/// The most bytes of one of them.
const PAGE_LINE: usize = 2 * 1024;
static PAGE_ERRORS: Mutex<PageErrors> = Mutex::new(PageErrors {
    since: None,
    lines: 0,
});

/// The minute that counts the pages' errors.
struct PageErrors {
    since: Option<Instant>,
    lines: u32,
}

impl PageErrors {
    /// The line to log for `message`, on one line and cut to size, or none past the limit.
    fn take(&mut self, message: &str, now: Instant) -> Option<String> {
        let fresh = self
            .since
            .is_none_or(|since| now.duration_since(since) >= Duration::from_secs(60));
        if fresh {
            *self = Self {
                since: Some(now),
                lines: 0,
            };
        }
        if self.lines >= PAGE_LINES {
            return None;
        }
        self.lines += 1;

        let mut line = String::with_capacity(message.len().min(PAGE_LINE));
        for c in message.chars() {
            let c = if c.is_control() { ' ' } else { c };
            if line.len() + c.len_utf8() > PAGE_LINE {
                break;
            }
            line.push(c);
        }

        Some(line)
    }
}

/// Writes an error of a page to the log. What a page says as information is not kept.
fn log_page(call: &Call) -> Ran {
    let info = call.args.get("info").and_then(Value::as_bool) == Some(true);
    if !info && let Some(message) = call.args.get("message").and_then(Value::as_str) {
        let line = PAGE_ERRORS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take(message, Instant::now());
        if let Some(line) = line {
            log::error!(target: "webview", "{line}");
        }
    }

    Ran::Now(Ok(Reply::Json(RawValue::NULL.to_owned())))
}

fn refused(why: &str) -> Ran {
    Ran::Now(Err(Value::String(why.into())))
}

/// Runs the backend's command `name`, or says the web has none.
pub fn run(name: &str, call: Call) -> Ran {
    if name == "log_webview" {
        return log_page(&call);
    }
    if name == "mesh_join" {
        return join(call);
    }
    if name == "open_log" {
        return open_log(call);
    }
    if let Some(ran) = crate::auto_add::run(name, &call) {
        return ran;
    }

    if !beep_app::known(name) {
        log::debug!("no command `{name}` on the web");
        return refused(UNAVAILABLE);
    }

    match name {
        // The pages the hub says are looked at count, not what a page says of itself.
        "plugins_visible" => Ran::Now(Ok(Reply::Json(RawValue::NULL.to_owned()))),
        // It would listen on the server.
        "machine_forward_port" if !CAPABILITIES.forwards => refused(UNAVAILABLE),
        // Saves are downloads: no folder of the server is one to pick.
        "set_save_folder" => refused(UNAVAILABLE),
        name if SAVES.contains(&name) => download(name, call),
        name => beep_app::run(name, call),
    }
}

/// Joins a mesh. The companion of the assistants leaves before, or the server would count it
/// as another device of its own mesh and stay there, and the grants of that mesh end after.
fn join(call: Call) -> Ran {
    let Some(companion) = call.app.try_state::<CompanionHandle>() else {
        return beep_app::run("mesh_join", call);
    };
    let companion = companion.inner().clone();

    Ran::Later(Box::pin(async move {
        let joining = companion.before_join().await;
        let joined = match beep_app::run("mesh_join", call) {
            Ran::Now(reply) => reply,
            Ran::Later(reply) => reply.await,
        };
        joining.done().await;

        joined
    }))
}

/// Runs a command that saves a file, then offers the file to the page that asked. A folder
/// is offered as a zip of it.
fn download(name: &str, call: Call) -> Ran {
    let (app, view) = (call.app.clone(), call.view.label().to_owned());
    let save = Save::new(&app);
    let saved = SAVE.sync_scope(save.folder.clone(), || beep_app::run(name, call));

    Ran::Later(Box::pin(async move {
        let reply = match saved {
            Ran::Now(reply) => reply,
            Ran::Later(reply) => SAVE.scope(save.folder.clone(), reply).await,
        }?;
        let Reply::Json(path) = &reply else {
            return Err(Value::String("the save named no file".into()));
        };
        let path: PathBuf = serde_json::from_str(path.get()).map_err(text)?;
        let path = tokio::task::spawn_blocking(move || zipped(path))
            .await
            .map_err(text)?
            .map_err(|e| text(format!("{e:#}")))?;
        let reply = to_raw_value(&path).map_err(text)?;
        offer(app, view, path).await?;
        save.offered();

        Ok(Reply::Json(reply))
    }))
}

/// Offers a redacted copy of the log to the page that asked: the log itself stays.
fn open_log(call: Call) -> Ran {
    let (app, view) = (call.app.clone(), call.view.label().to_owned());

    Ran::Later(Box::pin(async move {
        let save = Save::new(&app);
        let logs = Logs::in_directory(app.dirs().data.join(LOGS));
        let path = save.folder.join("beep-web.log");
        let copy = path.clone();
        let folder = save.folder.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            let log = logs.window(0, usize::MAX)?;
            fs::create_dir_all(folder)?;
            // As a problem report: nothing that reads like a secret leaves the server.
            fs::write(copy, redact(&log)?).context("copying the log")
        })
        .await
        .map_err(text)?
        .map_err(|e| text(format!("{e:#}")))?;
        offer(app, view, path).await?;
        save.offered();

        Ok(Reply::Json(RawValue::NULL.to_owned()))
    }))
}

fn text(e: impl ToString) -> Value {
    Value::String(e.to_string())
}

/// Hands the saved file at `path` to page `view`.
async fn offer(app: App, view: String, path: PathBuf) -> Result<(), Value> {
    tokio::task::spawn_blocking(move || {
        app.ask(|answer| HostEvent::Open {
            view: Some(view),
            target: OpenTarget::File(path),
            answer,
        })
    })
    .await
    .map_err(text)?
    .map_err(text)
}

/// The folder of one save. Dropped before its file was offered, it goes with all in it.
struct Save {
    folder: PathBuf,
    kept: bool,
}

impl Save {
    fn new(app: &App) -> Self {
        let saves = saves(&app.dirs().data);
        sweep(&saves);

        Self {
            folder: save_folder(&saves),
            kept: false,
        }
    }

    /// The download takes the folder away from now on.
    fn offered(mut self) {
        self.kept = true;
    }
}

impl Drop for Save {
    fn drop(&mut self) {
        // The folder and the one of this save around it.
        if !self.kept
            && let Some(save) = self.folder.parent()
            && let Err(e) = fs::remove_dir_all(save)
            && e.kind() != io::ErrorKind::NotFound
        {
            log::warn!("removing a failed save: {e}");
        }
    }
}

/// `path` as it downloads: a folder becomes a zip beside it and goes.
fn zipped(path: PathBuf) -> Result<PathBuf> {
    if !path.is_dir() {
        return Ok(path);
    }
    let mut name = path
        .file_name()
        .context("the folder has no name")?
        .to_owned();
    name.push(".zip");
    let to = path.with_file_name(name);
    zip_folder(&path, &to).context("zipping the folder")?;
    fs::remove_dir_all(&path).context("removing the zipped folder")?;

    Ok(to)
}

/// Writes what is in `folder` to the zip at `to`, one file at a time. A link is neither
/// followed nor kept.
fn zip_folder(folder: &Path, to: &Path) -> Result<()> {
    let mut zip = ZipWriter::new(File::create_new(to)?);
    let options = SimpleFileOptions::default();
    let mut folders = vec![(folder.to_owned(), String::new())];

    while let Some((folder, within)) = folders.pop() {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let name = entry.file_name();
            // Some readers take `\` for a folder, and `..\` would then leave the zip's own.
            let name = name
                .to_str()
                .filter(|name| !name.contains('\\'))
                .with_context(|| format!("{name:?} is not a name a zip can hold"))?;
            let name = format!("{within}{name}");
            let kind = entry.file_type()?;

            if kind.is_dir() {
                zip.add_directory(name.as_str(), options)?;
                folders.push((entry.path(), format!("{name}/")));
            } else if kind.is_file() {
                zip.start_file(name, options)?;
                io::copy(&mut File::open(entry.path())?, &mut zip)?;
            }
        }
    }
    zip.finish()?;

    Ok(())
}

/// Where saved files wait to be downloaded.
pub(crate) fn saves(data: &Path) -> PathBuf {
    data.join("cache").join("downloads")
}

/// Takes away the folders of saves that wrote nothing, after [`UNUSED`].
fn sweep(saves: &Path) {
    // With no folder yet there is nothing to take away.
    let Ok(entries) = fs::read_dir(saves) else {
        return;
    };
    for entry in entries.flatten() {
        let age = entry.metadata().and_then(|made| made.modified());
        if age.is_ok_and(|made| made.elapsed().is_ok_and(|age| age > UNUSED)) {
            // Neither goes while it holds a file.
            let _ = fs::remove_dir(entry.path().join(SAVE_NAME));
            let _ = fs::remove_dir(entry.path());
        }
    }
}

/// A folder for one save, so that no two write the same file, under the name the page then
/// shows. The save makes it.
fn save_folder(saves: &Path) -> PathBuf {
    saves
        .join(hex::encode(rand::random::<[u8; 8]>()))
        .join(SAVE_NAME)
}

/// Starts the backend on the data folder.
pub(crate) async fn start(
    config: &Config,
) -> Result<(Backend, Running, mpsc::UnboundedReceiver<HostEvent>)> {
    let data = config.data.clone();
    // Where the container puts projects, saved at the first start.
    if let Some(projects) = &config.projects {
        let projects = projects.to_str().context("BEEP_WEB_PROJECTS is not text")?;
        let search = Search::from(projects);
        state::start_search(&data.join("node"), &config.name, &search)
            .context("saving the projects folder")?;
    }
    let home = env::var_os("HOME").map_or_else(|| data.clone(), PathBuf::from);
    let (events, asked) = mpsc::unbounded_channel();
    let (looking, looked_at) = watch::channel(Vec::new());
    let saves = saves(&data);
    // What a run before this one left has no token now.
    if let Err(e) = fs::remove_dir_all(&saves)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("removing old saved files: {e}");
    }
    let facts = HostFacts {
        version: env!("CARGO_PKG_VERSION").into(),
        name: {
            let name = config.name.clone();
            Arc::new(move || name.clone())
        },
        autostart: Box::new(|| false),
        permissions: Default::default,
        // A save that runs under `download` has its folder already.
        downloads: Box::new(move || {
            let picked = SAVE.try_with(Clone::clone);
            Some(picked.unwrap_or_else(|_| save_folder(&saves)))
        }),
        looking_at: Box::new(move || watched::read(&looked_at, Clone::clone)),
    };
    let dirs = Dirs {
        cache: data.join("cache"),
        data,
        home,
    };
    let app = App::new(dirs, facts, events);

    let log_dir = app.dirs().data.join(LOGS);
    let parts = Parts {
        name: "web",
        version: env!("CARGO_PKG_VERSION"),
        capabilities: CAPABILITIES,
        preview_origin: PREVIEW_ORIGIN.into(),
        extra: Vec::new(),
        always_lent: true,
        log_dir: Some(log_dir),
        // The server itself and its network are not a plugin's to ask.
        plugin_reach: beep_plugins::Reach::Public,
        // A development folder runs plugins nobody allowed.
        plugin_dev_dir: None,
    };
    let running = beep_app::start(&app, parts).await?;
    pause_unseen_plugins(&app, looking.subscribe());
    crate::auto_add::start(&app, &config.data);
    let backend = Backend {
        app,
        run,
        closed: beep_app::closed,
        left: beep_app::left,
        looking,
    };

    Ok((backend, running, asked))
}

/// Plugins draw while a page is looked at, as the hub knows it: a page that lost its
/// connection cannot say so itself.
fn pause_unseen_plugins(app: &App, mut looked_at: watch::Receiver<Vec<String>>) {
    let Some(plugins) = app.try_state::<beep_plugins::Host>() else {
        return;
    };
    tokio::spawn(async move {
        loop {
            plugins.set_looking(watched::read_and_update(&mut looked_at, Clone::clone));
            if looked_at.changed().await.is_err() {
                break;
            }
        }
    });
}

/// What it takes to hand something to the page that asked.
struct ToPage {
    app: App,
    hub: Hub,
    downloads: Downloads,
}

impl ToPage {
    fn open(&self, view: &str, target: OpenTarget) -> Answered<()> {
        match target {
            OpenTarget::Url(url) => self.app.send_to(view, "web-open", json!({ "url": url })),
            OpenTarget::File(path) => {
                let name = path
                    .file_name()
                    .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
                let token = Handle::current()
                    .block_on(self.hub.session_of(view.to_owned()))
                    .and_then(|session| self.downloads.offer(session, &path));
                let offered = token.ok_or_else(unavailable).and_then(|token| {
                    let offer = json!({ "url": format!("/download/{token}"), "name": name });
                    self.app.send_to(view, "web-download", offer)
                });

                // A page that is gone by now downloads nothing.
                offered.inspect_err(|_| self.downloads.discard(&path))
            }
        }
    }
}

fn unavailable() -> DesktopError {
    DesktopError::BadRequest(UNAVAILABLE.into())
}

/// A thread of its own: a command blocks its caller on the answer.
pub(crate) fn answer_events(
    mut asked: mpsc::UnboundedReceiver<HostEvent>,
    app: App,
    hub: Hub,
    downloads: Downloads,
) -> Result<()> {
    let runtime = Handle::current();
    let to = ToPage {
        app,
        hub,
        downloads,
    };
    thread::Builder::new()
        .name("host".into())
        .spawn(move || {
            let _runtime = runtime.enter();
            while let Some(event) = asked.blocking_recv() {
                answer(event, Some(&to));
            }
        })
        .context("starting the host thread")?;

    Ok(())
}

/// What a page shows of `notice`. Of its buttons a browser has Allow and Deny only: no
/// command does what Update does.
fn noticed(notice: &Notice) -> Value {
    let answer = notice
        .buttons
        .as_ref()
        .filter(|buttons| matches!(buttons, Buttons::Answer(_)));
    // What names it, so that pages of a browser show it once: the key of the question it asks,
    // else one of its own, as the same words told again are another notification.
    let id = match answer {
        Some(Buttons::Answer(key)) => key.clone(),
        _ => format!("notice:{}", hex::encode(rand::random::<[u8; 8]>())),
    };

    json!({
        "id": id,
        "title": notice.title,
        "body": notice.body,
        "target": notice.target,
        "buttons": answer.map(Buttons::titles),
    })
}

/// Hands a saved file or a link to the page that asked for it, and says to any other caller
/// that waits that the web cannot do what it asked: nothing is opened on the server.
/// Of the list of what waits, the pages hear how long it is. Every page hears a notification,
/// which its browser shows once. Opening the center is dropped.
fn answer(event: HostEvent, to: Option<&ToPage>) {
    let (done, answer) = match event {
        HostEvent::Open {
            view: Some(view),
            target,
            answer,
        } => {
            let done = to.ok_or_else(unavailable);
            (done.and_then(|to| to.open(&view, target)), answer)
        }
        HostEvent::Open { answer, .. } | HostEvent::Reveal { answer, .. } => {
            (Err(unavailable()), answer)
        }
        // The app tells every page, shown or not, so a hidden tab's title counts them.
        HostEvent::Waiting(waiting) => {
            if let Some(to) = to
                && let Err(e) = to.app.emit("web-waiting", waiting.len())
            {
                log::debug!("telling the pages what waits: {e}");
            }
            return;
        }
        HostEvent::Notify(notice) => {
            if let Some(to) = to
                && let Err(e) = to.app.emit("web-notice", noticed(&notice))
            {
                log::debug!("telling the pages of a notification: {e}");
            }
            return;
        }
        HostEvent::OpenCenter(_) => return,
        // The type may gain variants: a new one that waits hears nothing and fails.
        _ => {
            log::warn!("the web does not know what the backend asked of it");
            return;
        }
    };

    match (answer, done) {
        // A caller that gave up hears nothing.
        (Some(answer), done) => drop(answer.send(done)),
        (None, Err(e)) => log::warn!("{e}"),
        (None, Ok(())) => {}
    }
}
