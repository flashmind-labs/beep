use std::path::{Path, PathBuf};

use beep_plugins::{
    Builtin, Handler, Host, Placement, PluginId, PluginStatus, Policy, Reach, Topic,
};
use tokio::sync::watch;

use super::{install::Installer, topics};
use crate::{App, host::WeakApp};

/// Sent to every view with all placements each time they change.
const CHANGED: &str = "plugins-changed";
/// Sent to every view with the topics plugins follow each time they change.
const WANTED: &str = "plugins-wanted";
/// Sent to every view when a plugin is added, removed or changes state.
const STATUS: &str = "plugins-status";

/// Starts the host on the plugins folder and the task that follows the mesh topics its
/// plugins want: `dev_dir` if the host names one, else the app data folder's.
pub(crate) async fn start(app: &App, data: &Path, net: Reach, dev_dir: Option<PathBuf>) {
    app.manage(Installer::new());
    let policy = match dev_dir {
        Some(_) => Policy::Dev,
        None => Policy::Managed,
    };
    let dir = dev_dir.unwrap_or_else(|| data.join("plugins"));
    let (wanted, followed) = watch::channel(Vec::new());
    let handler = Views {
        app: app.downgrade(),
        wanted,
    };

    let started = tokio::task::spawn_blocking(move || {
        super::install::clean_stale(&dir);
        Host::start(dir, handler, policy, &builtins(), net)
    })
    .await;

    match started {
        Ok(Ok(host)) => {
            app.manage(host);
            tokio::spawn(topics::follow(app.clone(), followed));
        }
        Ok(Err(e)) => log::warn!("plugins unavailable: {e}"),
        Err(e) => log::warn!("plugins unavailable: {e}"),
    }
}

/// The composer cat's files, which are embedded in the app and shipped as a
/// built-in plugin. `plugins/examples/composer-cat` is the source.
const COMPOSER_CAT: &[(&str, &[u8])] = &[
    (
        "beep-plugin.json",
        include_bytes!("../../../../plugins/examples/composer-cat/beep-plugin.json"),
    ),
    (
        "main.js",
        include_bytes!("../../../../plugins/examples/composer-cat/main.js"),
    ),
    (
        "art/cat-ask.png",
        include_bytes!("../../../../plugins/examples/composer-cat/art/cat-ask.png"),
    ),
    (
        "art/cat-blink.png",
        include_bytes!("../../../../plugins/examples/composer-cat/art/cat-blink.png"),
    ),
    (
        "art/cat-ear.png",
        include_bytes!("../../../../plugins/examples/composer-cat/art/cat-ear.png"),
    ),
    (
        "art/cat-happy.png",
        include_bytes!("../../../../plugins/examples/composer-cat/art/cat-happy.png"),
    ),
    (
        "art/cat-idle.png",
        include_bytes!("../../../../plugins/examples/composer-cat/art/cat-idle.png"),
    ),
    (
        "art/cat-sad.png",
        include_bytes!("../../../../plugins/examples/composer-cat/art/cat-sad.png"),
    ),
    (
        "art/cat-startled.png",
        include_bytes!("../../../../plugins/examples/composer-cat/art/cat-startled.png"),
    ),
    (
        "art/cat-tail-a.png",
        include_bytes!("../../../../plugins/examples/composer-cat/art/cat-tail-a.png"),
    ),
    (
        "art/cat-tail-b.png",
        include_bytes!("../../../../plugins/examples/composer-cat/art/cat-tail-b.png"),
    ),
    (
        "art/cat-type-a.png",
        include_bytes!("../../../../plugins/examples/composer-cat/art/cat-type-a.png"),
    ),
    (
        "art/cat-type-b.png",
        include_bytes!("../../../../plugins/examples/composer-cat/art/cat-type-b.png"),
    ),
    (
        "art/cat-yawn-a.png",
        include_bytes!("../../../../plugins/examples/composer-cat/art/cat-yawn-a.png"),
    ),
    (
        "art/cat-yawn-b.png",
        include_bytes!("../../../../plugins/examples/composer-cat/art/cat-yawn-b.png"),
    ),
];

/// The skins that ship with the app. `plugins/skins` is the source.
const DOT_MATRIX: &[(&str, &[u8])] = &[(
    "beep-plugin.json",
    include_bytes!("../../../../plugins/skins/dot-matrix/beep-plugin.json"),
)];
const HARDWARE_DARK: &[(&str, &[u8])] = &[(
    "beep-plugin.json",
    include_bytes!("../../../../plugins/skins/hardware-dark/beep-plugin.json"),
)];

/// The plugins that ship with the app, off until the user turns them on. The ids are
/// checked by a test against the embedded manifests.
fn builtins() -> Vec<Builtin> {
    [
        ("composer-cat", COMPOSER_CAT),
        ("dot-matrix", DOT_MATRIX),
        ("hardware-dark", HARDWARE_DARK),
    ]
    .into_iter()
    .filter_map(|(id, files)| {
        Some(Builtin {
            id: id.parse::<PluginId>().ok()?,
            files,
        })
    })
    .collect()
}

/// Tells the views what the host reports.
struct Views {
    /// Weak: the app holds the host, which holds this.
    app: WeakApp,
    /// The topics plugins follow, for the task that follows them on the mesh.
    wanted: watch::Sender<Vec<Topic>>,
}

impl Views {
    fn tell(&self, event: &'static str, payload: impl serde::Serialize) {
        if let Some(app) = self.app.upgrade()
            && let Err(e) = app.emit(event, payload)
        {
            log::debug!("a page missed {event}: {e}");
        }
    }
}

impl Handler for Views {
    fn shown(&self, placements: &[Placement]) {
        self.tell(CHANGED, placements);
    }

    fn wanted(&self, topics: &[Topic]) {
        self.wanted.send_replace(topics.to_vec());
        self.tell(WANTED, topics);
    }

    fn status_changed(&self, statuses: &[PluginStatus]) {
        self.tell(STATUS, statuses);
    }
}
