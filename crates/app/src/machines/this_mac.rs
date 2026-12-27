//! This computer's local node: coding agents, terminals, files and desktop
//! control offered to the other devices while it is lent to the mesh.

use crate::disk::lock;
use crate::{
    beep::state::Prefs,
    machines::{ThisMacStatus, ThisMacView},
};
use beep_node::{
    agents::{Parts, detect, skills::Skills},
    link::{self, Bound, Offers, Protocol, state::Search},
    machine::{
        provision::{self, Provision},
        service::logs::Logs,
    },
    tools::{self, Node, ProjectTools, Socket},
};
use beep_proto::node::desktop::Permissions;
use iroh::{Endpoint, EndpointId};
use std::{
    future::pending,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::task::JoinHandle;

/// This Mac as a machine of the mesh. Owned by the app.
pub struct Machine {
    /// Reopens what was open when the app last quit, then keeps the note of
    /// what is open; `quit` stops it before the last word.
    keeping: Mutex<Option<JoinHandle<()>>>,
    /// The computer name, read once.
    name: String,
    /// The node's folder; its MCP socket goes here, or in a short per-user
    /// folder when this path is too long for one.
    dir: PathBuf,
    /// gh, teacli and the skills, and the credentials the mesh holds.
    provision: Arc<Provision>,
    /// What this node serves to the mesh: the same as `beep-node` serves,
    /// with agents found on the login shell's PATH (the app adopts it at
    /// start), plus desktop control.
    offers: Bound,
    /// The MCP server's socket, bound with the app and served by `start`.
    mcp: Mutex<Option<Socket>>,
    /// Lent to the mesh whatever the preferences say.
    always_lent: bool,
}

impl Machine {
    /// The machine whose node, on `endpoint`, keeps its tools, teacli config
    /// and sockets in `dir`. Its offers are made with the node's own values
    /// here, so every copy, the MCP server's and the fleet's, shares them.
    ///
    /// `extra` are the protocols the host adds, such as the Mac's desktop control.
    /// `logs` is the app's own file, which the embedded node logs to and shares.
    ///
    /// # Panics
    ///
    /// Outside a Tokio runtime.
    pub fn new(
        endpoint: &Endpoint,
        dir: &Path,
        name: String,
        project_tools: Option<Arc<dyn ProjectTools>>,
        extra: Vec<Arc<dyn Protocol>>,
        logs: Option<Logs>,
    ) -> Self {
        let provision = Provision::new(dir);
        // The socket's folder exists before the bind.
        let _ = std::fs::create_dir_all(dir);
        // Bound here so sessions start with the server; `start` serves it.
        let mcp = tools::bind(dir);
        let parts = Parts {
            kinds: detect(&[], Some(dir)),
            node_dir: Some(dir.to_path_buf()),
            launch: mcp.as_ref().map(Socket::launch),
            skills_dir: provision::skills_dir(),
            search: Some(dir.join("search.sqlite")),
            ..Parts::default()
        };
        let mut offers = Offers::local(parts, provision.clone()).bound(endpoint, dir, &name);
        // The assistant's project tools on this Mac reach this app.
        offers.project_tools = project_tools;
        offers.extra.extend(extra);

        if let Some(logs) = logs {
            offers.extra.push(Arc::new(logs.clone()));
            offers.log = logs;
        }
        // The user's coding agent skills reach the mesh's other machines.
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            offers.skills = Skills::under(home.into());
        }
        // Searches read the agents' logs ahead on tasks of their own.
        offers.offer_searches(dir, &Search::default());
        Self {
            keeping: Mutex::default(),
            name,
            dir: dir.to_path_buf(),
            provision,
            offers,
            mcp: Mutex::new(mcp),
            always_lent: false,
        }
    }

    /// The machine lent to the mesh whatever its preferences say, when `always`.
    #[must_use]
    pub fn lent_always(mut self, always: bool) -> Self {
        self.always_lent = always;
        self
    }

    fn lent(&self, prefs: &Prefs) -> bool {
        self.always_lent || prefs.use_mac()
    }

    /// Installs gh, teacli and the agent skills, and serves the agents' Beep
    /// MCP server, for the run of the app: agents on this Mac get the
    /// machine tools. Sessions run this app's executable as the server's
    /// command (`mcp_command`), which pipes to the socket the node bound,
    /// named in the session's environment.
    pub fn start(&self) {
        if let Err(e) = std::fs::create_dir_all(&self.dir) {
            log::warn!("not serving the Beep MCP server or noting what is open: {e}");
        }

        self.reopen();
        let dir = self.dir.clone();
        let provision = self.provision.clone();
        let offers = self.offers.clone();
        let mcp = lock(&self.mcp).take();
        tokio::spawn(async move {
            let _provision = installs().then(|| provision.start());
            let _adapters = offers
                .agents
                .catalog
                .install_adapters(dir.clone(), Vec::new());
            let _upkeep = offers.agents.start_upkeep();
            let _patches = offers.start_tool_patches();
            let _events = offers.agents.events.forward_system();
            let _mcp = mcp.map(|socket| tools::serve(socket, Node::of(&offers)));
            // Terminal Claude Code sessions report their state here; the
            // MCP server stops when this task does, with the app. The
            // phones on this Mac's adb go to the desktops that follow them.
            tokio::join!(
                async {
                    if let Err(e) = offers.occupancy.listen_hooks(&dir).await {
                        log::warn!("not taking Claude Code hooks: {e:#}");
                    }
                },
                async {
                    if let Err(e) = offers.occupancy.listen_presence(&dir).await {
                        log::warn!("not taking session presence: {e:#}");
                    }
                },
                beep_node::track_phones(),
            );
            pending::<()>().await;
        });
    }

    /// Sessions and terminals open when the app last quit or crashed open
    /// again, and the note of what is open is kept from then on.
    fn reopen(&self) {
        let dir = self.dir.clone();
        let offers = self.offers.clone();
        *lock(&self.keeping) = Some(tokio::spawn(async move {
            link::reopen_and_keep(&dir, &offers.agents).await;
        }));
    }

    /// For the app quitting: stops keeping the note, then notes what is
    /// open for the next start. Sessions that end from here on ended with
    /// the app and stay in the note.
    pub fn quit(&self) -> impl Future<Output = ()> + Send + 'static + use<> {
        let keeping = lock(&self.keeping).take();
        let dir = self.dir.clone();
        let offers = self.offers.clone();
        async move {
            if let Some(keeping) = keeping {
                keeping.abort();
                // Its write in flight lands before this one.
                let _ = keeping.await;
            }

            if let Err(e) = link::note_on_quit(&dir, &offers.agents) {
                log::warn!("what is open will not open again: {e:#}");
            }
        }
    }

    /// What this node serves.
    pub fn offers(&self) -> Bound {
        self.offers.clone()
    }

    /// The name this Mac has in the mesh.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// `permissions` are what macOS grants the app now.
    pub fn view(&self, prefs: &Prefs, id: EndpointId, permissions: Permissions) -> ThisMacView {
        let enabled = self.lent(prefs);
        ThisMacView {
            id: id.to_string(),
            name: self.name.clone(),
            enabled,
            status: if enabled {
                ThisMacStatus::Connected
            } else {
                ThisMacStatus::Off
            },
            permissions,
            always_on: self.always_lent,
        }
    }

    /// Lends this Mac to the other devices of the mesh, or not, to match the
    /// setting.
    pub fn sync(&self, prefs: &Prefs) {
        self.offers.lend_to_peers(self.lent(prefs));
    }
}

/// Whether tools are fetched and installed. A test of a host's program turns that off with
/// `BEEP_TEST_NO_INSTALLS`, so it asks the network for nothing; a release is built without
/// `test-support`.
fn installs() -> bool {
    #[cfg(feature = "test-support")]
    if std::env::var_os("BEEP_TEST_NO_INSTALLS").is_some() {
        log::info!("tools are not installed: a test asked for that");
        return false;
    }

    true
}

#[cfg(test)]
#[path = "../tests/machines_this_mac.rs"]
mod tests;
