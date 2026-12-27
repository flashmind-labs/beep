//! The backend as `beep-web` makes it: its folders, what it can tell of this computer, and
//! what it asks of its host, most of which a server cannot do.

use crate::{config::Config, socket::Backend};
use anyhow::{Context, Result};
use beep_app::{
    App, Call, Capabilities, Dirs, HostEvent, HostFacts, Parts, Ran, Running, error::DesktopError,
};
use beep_proto::watched;
use serde_json::Value;
use std::{env, path::PathBuf, thread};
use tokio::sync::{mpsc, watch};

pub const UNAVAILABLE: &str = "This is not available on the web.";

/// Where pages agents made would be served from: the web serves none yet.
const PREVIEW_ORIGIN: &str = "https://preview.invalid/";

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

/// Runs the backend's command `name`, or says the web has none.
pub fn run(name: &str, call: Call) -> Ran {
    if !beep_app::known(name) {
        log::debug!("no command `{name}` on the web");
        return Ran::Now(Err(Value::String(UNAVAILABLE.into())));
    }

    beep_app::run(name, call)
}

/// Starts the backend on the data folder.
pub(crate) async fn start(config: &Config) -> Result<(Backend, Running)> {
    let data = config.data.clone();
    let home = env::var_os("HOME").map_or_else(|| data.clone(), PathBuf::from);
    let (events, asked) = mpsc::unbounded_channel();
    let (looking, looked_at) = watch::channel(Vec::new());
    let facts = HostFacts {
        version: env!("CARGO_PKG_VERSION").into(),
        autostart: Box::new(|| false),
        permissions: Default::default,
        downloads: Box::new(|| None),
        looking_at: Box::new(move || watched::read(&looked_at, Clone::clone)),
    };
    let dirs = Dirs {
        cache: data.join("cache"),
        data,
        home,
    };
    let app = App::new(dirs, facts, events);
    answer_events(asked)?;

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

    Ok((backend, running))
}

/// A thread of its own: a command blocks its caller on the answer.
fn answer_events(mut asked: mpsc::UnboundedReceiver<HostEvent>) -> Result<()> {
    thread::Builder::new()
        .name("host".into())
        .spawn(move || {
            while let Some(event) = asked.blocking_recv() {
                answer(event);
            }
        })
        .context("starting the host thread")?;

    Ok(())
}

/// Says to a caller that waits that the web cannot do what it asked. Notifications, opening
/// the center and the list of what waits are dropped.
fn answer(event: HostEvent) {
    let answer = match event {
        HostEvent::Open { answer, .. } | HostEvent::Reveal { answer, .. } => answer,
        _ => return,
    };

    if let Some(answer) = answer {
        // A caller that gave up hears nothing.
        let _ = answer.send(Err(DesktopError::BadRequest(UNAVAILABLE.into())));
    }
}

#[cfg(test)]
#[path = "tests/host.rs"]
mod tests;
