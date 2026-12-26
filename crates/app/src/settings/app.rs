//! The app's own settings: what it keeps in `state.json`, and what only the host
//! can tell.

use crate::{
    App, HostEvent, OpenTarget, State, View,
    beep::{identity, state::Prefs},
    error::{DesktopError, Result},
    fleet::Machines,
    machines::{ThisMacView, this_mac::Machine},
    platform::saves_dir,
};
use beep_proto::node::desktop::Permissions;
use serde::Serialize;
use std::path::PathBuf;
use url::Url;

/// What only the host can tell of this computer.
pub struct HostFacts {
    /// The app's version.
    pub version: String,
    /// Whether the app starts at login, read at each call.
    pub autostart: fn(&App) -> bool,
    /// What macOS grants the app, read at each call.
    pub permissions: fn() -> Permissions,
    /// The labels of the windows the user looks at, which hold no notice back for what they
    /// show.
    pub looking_at: fn(&App) -> Vec<String>,
}

#[derive(Serialize)]
pub struct Settings {
    name: String,
    version: String,
    autostart: bool,
    /// Coding agents notify when they ask or finish a turn.
    agent_notices: bool,
    /// Review requests and assignments on git hosts notify.
    forge_notices: bool,
    /// Where saves go now.
    save_folder: Option<PathBuf>,
    /// Whether that folder was picked rather than Downloads.
    save_folder_picked: bool,
    /// Updates to every release, patches included.
    developer: bool,
    /// Machines running an older beep-node update themselves when seen online.
    node_auto_update: bool,
    /// Tapping Option twice opens or hides the bar.
    option_taps: bool,
}

pub fn settings(app: App, prefs: State<Prefs>) -> Settings {
    let facts = app.state::<HostFacts>();

    Settings {
        name: identity::computer_name(),
        version: facts.version.clone(),
        autostart: (facts.autostart)(&app),
        agent_notices: prefs.agent_notices(),
        forge_notices: prefs.forge_notices(),
        save_folder: saves_dir(&app).ok(),
        save_folder_picked: prefs.save_folder().is_some(),
        developer: prefs.developer(),
        node_auto_update: prefs.node_auto_update(),
        option_taps: prefs.option_taps(),
    }
}

/// Saves go to `folder`, one picked on this computer.
pub fn set_save_folder(prefs: State<Prefs>, folder: PathBuf) -> Result<()> {
    if !folder.is_absolute() || !folder.is_dir() {
        return Err(DesktopError::BadRequest(format!(
            "{} is not a folder on this computer.",
            folder.display()
        )));
    }

    prefs.set_save_folder(Some(folder));
    Ok(())
}

/// Saves go to Downloads again.
pub fn use_downloads(prefs: State<Prefs>) {
    prefs.set_save_folder(None);
}

/// Whether coding agents notify when they ask or finish a turn.
pub fn set_agent_notices(prefs: State<Prefs>, enabled: bool) {
    prefs.set_agent_notices(enabled);
}

/// Whether review requests and assignments on git hosts notify.
pub fn set_forge_notices(prefs: State<Prefs>, enabled: bool) {
    prefs.set_forge_notices(enabled);
}

/// Whether machines running an older beep-node update themselves when seen online.
pub fn set_node_auto_update(prefs: State<Prefs>, enabled: bool) {
    prefs.set_node_auto_update(enabled);
}

/// What Settings shows under This Mac.
pub fn mac_control(
    app: App,
    prefs: State<Prefs>,
    machine: State<Machine>,
    fleet: Machines,
) -> ThisMacView {
    let permissions = (app.state::<HostFacts>().permissions)();
    machine.view(&prefs, fleet.id(), permissions)
}

/// Lends this Mac to the other devices of the mesh, or not.
pub fn set_mac_control(
    app: App,
    prefs: State<Prefs>,
    machine: State<Machine>,
    fleet: Machines,
    enabled: bool,
) -> Result<ThisMacView> {
    if !cfg!(desktop) {
        return Err(DesktopError::BadRequest(
            "A phone does not host local work.".into(),
        ));
    }

    prefs.set_use_mac(enabled);
    machine.sync(&prefs);
    Ok(mac_control(app, prefs, machine, fleet))
}

/// Opens a link from a reply in the browser, never in the bar.
pub fn open_url(app: App, view: View, url: String) -> Result<()> {
    open_link(&app, Some(view.label().to_owned()), url)
}

/// Opens web link `url`, for window `view` when one asked.
pub fn open_link(app: &App, view: Option<String>, url: String) -> Result<()> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(DesktopError::BadRequest("only web links open".into()));
    }

    let url = Url::parse(&url).map_err(anyhow::Error::from)?;
    app.ask(|answer| HostEvent::Open {
        view,
        target: OpenTarget::Url(url),
        answer,
    })
}
