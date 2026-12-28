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
    App, Call, Capabilities, Dirs, HostEvent, HostFacts, OpenTarget, Parts, Ran, Reply, Running,
    error::{DesktopError, Result as Answered},
};
use beep_node::link::state::{self, Search};
use beep_proto::watched;
use serde_json::{Value, json, value::RawValue};
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};
use tokio::{
    runtime::Handle,
    sync::{mpsc, watch},
};

pub const UNAVAILABLE: &str = "This is not available on the web.";

/// Where pages agents made are served from, on the host of the page that shows them.
const PREVIEW_ORIGIN: &str = "/preview/";
/// The commands that write a file to the saves folder and answer with its path.
const SAVES: [&str; 4] = [
    "agent_file_save",
    "agent_preview_export",
    "agent_tree_save",
    "save_machine_log",
];
const SAVE_NAME: &str = "Downloads";
/// How long a folder that holds nothing is left to the save it was made for.
const UNUSED: Duration = Duration::from_secs(60 * 60);
const NO_FOLDERS: &str = "Folders, and several files at once, do not download on the web. \
    Download one file at a time.";

const CAPABILITIES: Capabilities = Capabilities {
    local_host: true,
    metrics_recording: false,
    autostart: false,
    image_clipboard: false,
    desktop_control: false,
    option_taps: false,
    native_files: false,
    syncthing: false,
    plugins: false,
    forwards: false,
    app_window: false,
    own_window: false,
    notices: false,
    voice: false,
    reports: false,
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
    if let Some(ran) = crate::auto_add::run(name, &call) {
        return ran;
    }

    if !beep_app::known(name) {
        log::debug!("no command `{name}` on the web");
        return refused(UNAVAILABLE);
    }

    match name {
        // It would listen on the server.
        "machine_forward_port" if !CAPABILITIES.forwards => refused(UNAVAILABLE),
        // Saves are downloads: no folder of the server is one to pick.
        "set_save_folder" => refused(UNAVAILABLE),
        "agent_tree_save_many" => refused(NO_FOLDERS),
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

/// Runs a command that saves a file, then offers the file to the page that asked.
fn download(name: &str, call: Call) -> Ran {
    let (app, view) = (call.app.clone(), call.view.label().to_owned());
    sweep(&saves(&app.dirs().data));
    let saved = beep_app::run(name, call);

    Ran::Later(Box::pin(async move {
        let reply = match saved {
            Ran::Now(reply) => reply,
            Ran::Later(reply) => reply.await,
        }?;
        let text = |e: &dyn std::fmt::Display| Value::String(e.to_string());
        let Reply::Json(path) = &reply else {
            return Err(Value::String("the save named no file".into()));
        };
        let path: PathBuf = serde_json::from_str(path.get()).map_err(|e| text(&e))?;

        tokio::task::spawn_blocking(move || {
            app.ask(|answer| HostEvent::Open {
                view: Some(view),
                target: OpenTarget::File(path),
                answer,
            })
        })
        .await
        .map_err(|e| text(&e))?
        .map_err(|e| text(&e))?;

        Ok(reply)
    }))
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
        downloads: Box::new(move || Some(save_folder(&saves))),
        looking_at: Box::new(move || watched::read(&looked_at, Clone::clone)),
    };
    let dirs = Dirs {
        cache: data.join("cache"),
        data,
        home,
    };
    let app = App::new(dirs, facts, events);

    let parts = Parts {
        version: env!("CARGO_PKG_VERSION"),
        capabilities: CAPABILITIES,
        preview_origin: PREVIEW_ORIGIN.into(),
        extra: Vec::new(),
        always_lent: true,
        logs: None,
    };
    let running = beep_app::start(&app, parts).await?;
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

/// Hands a saved file or a link to the page that asked for it, and says to any other caller
/// that waits that the web cannot do what it asked: nothing is opened on the server.
/// Of the list of what waits, the pages hear how long it is; notifications and opening the
/// center are dropped.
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
        HostEvent::Notify(_) | HostEvent::OpenCenter(_) => return,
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
