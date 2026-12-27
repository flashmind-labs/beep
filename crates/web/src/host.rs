//! The backend as `beep-web` makes it: its folders, what it can tell of this computer, and
//! what it asks of its host, most of which a server cannot do.

use crate::{
    config::Config,
    previews::Downloads,
    socket::{Backend, Hub},
};
use anyhow::{Context, Result};
use beep_app::{
    App, Call, Capabilities, Dirs, HostEvent, HostFacts, OpenTarget, Parts, Ran, Reply, Running,
    error::{DesktopError, Result as Answered},
};
use beep_proto::watched;
use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    thread,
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
};

fn refused(why: &str) -> Ran {
    Ran::Now(Err(Value::String(why.into())))
}

/// Runs the backend's command `name`, or says the web has none.
pub fn run(name: &str, call: Call) -> Ran {
    if !beep_app::known(name) {
        log::debug!("no command `{name}` on the web");
        return refused(UNAVAILABLE);
    }

    match name {
        // Saves are downloads: no folder of the server is one to pick.
        "set_save_folder" => refused(UNAVAILABLE),
        "agent_tree_save_many" => refused(NO_FOLDERS),
        name if SAVES.contains(&name) => download(name, call),
        name => beep_app::run(name, call),
    }
}

/// Runs a command that saves a file, then offers the file to the page that asked.
fn download(name: &str, call: Call) -> Ran {
    let (app, view) = (call.app.clone(), call.view.label().to_owned());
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

/// Starts the backend on the data folder.
pub(crate) async fn start(
    config: &Config,
) -> Result<(Backend, Running, mpsc::UnboundedReceiver<HostEvent>)> {
    let data = config.data.clone();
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
        autostart: Box::new(|| false),
        permissions: Default::default,
        downloads: Box::new(move || match fs::create_dir_all(&saves) {
            Ok(()) => Some(saves.clone()),
            Err(e) => {
                log::warn!("no folder for saved files: {e}");
                None
            }
        }),
        looking_at: Box::new(move || watched::read(&looked_at, Clone::clone)),
    };
    let dirs = Dirs {
        cache: data.join("cache"),
        data,
        home,
    };
    let app = App::new(dirs, facts, events);

    let parts = Parts {
        name: config.name.clone(),
        version: env!("CARGO_PKG_VERSION"),
        capabilities: CAPABILITIES,
        preview_origin: PREVIEW_ORIGIN.into(),
        extra: Vec::new(),
        always_lent: true,
        logs: None,
    };
    let running = beep_app::start(&app, parts).await?;
    let backend = Backend {
        app,
        run,
        closed: beep_app::closed,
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
                    .and_then(|session| self.downloads.offer(session, path))
                    .ok_or_else(unavailable)?;
                let offer = json!({ "url": format!("/download/{token}"), "name": name });

                self.app.send_to(view, "web-download", offer)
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
/// Notifications, opening the center and the list of what waits are dropped.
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
        _ => return,
    };

    match (answer, done) {
        // A caller that gave up hears nothing.
        (Some(answer), done) => drop(answer.send(done)),
        (None, Err(e)) => log::warn!("{e}"),
        (None, Ok(())) => {}
    }
}

#[cfg(test)]
#[path = "tests/host.rs"]
mod tests;
