//! What every call on the desktop needs: the mesh, the machines in it with a shell on each that is
//! online, and the git hosts.

use crate::{
    AsyncMutex,
    changed::Changed,
    error::{FleetError, Result},
    machines::Machines,
    peer::{PeerShell, Probe, probe},
};
use beep_mesh::{
    DeviceStatus, Mesh,
    machine::{
        search,
        sessions::{MoveState, found_folders},
    },
};
use beep_projects::{
    imports::machine::Machine, is_windows, issues::HostGates, repo_watch::http::HostCalls,
};
use beep_proto::{
    SessionId,
    node::{EnvReport, agent::SESSIONS_PROTOCOL, shell},
};
use futures::future::join_all;
use iroh::EndpointId;
use reqwest::{Client, redirect::Policy};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};
use tokio::{
    sync::{Semaphore, mpsc::UnboundedSender},
    time::timeout,
};

/// Calls to git hosts in flight at once.
const MAX_CALLS: usize = 8;
const HOST_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a machine the mesh says is online may take to say what it is: its link and its report,
/// so one that does not answer holds nothing up for longer.
const LOOK: Duration = Duration::from_secs(6);

/// The desktop's view of the mesh for one call.
pub struct Desk {
    pub(crate) machines: Arc<Machines>,
    pub(crate) mesh: Mesh,
    pub(crate) hosts: DesktopHosts,
    /// Where GitHub's API is, when it is not github.com.
    pub(crate) github_api: Option<String>,
}

impl Desk {
    /// A desk over `machines`, once its mesh is open.
    pub async fn open(machines: Arc<Machines>) -> Result<Self> {
        let (changes, _) = tokio::sync::mpsc::unbounded_channel();
        Self::with(machines, DesktopHosts::new(changes)?).await
    }

    /// A desk over `machines` that shares `hosts` with the others: one client for the session.
    pub(crate) async fn with(machines: Arc<Machines>, hosts: DesktopHosts) -> Result<Self> {
        let mesh = machines.mesh().await?;
        Ok(Self {
            machines,
            mesh,
            hosts,
            github_api: None,
        })
    }

    /// This Mac's own node, which answers at once.
    pub(crate) fn local(&self) -> EndpointId {
        self.machines.me()
    }

    /// The mesh's id: what other meshes know it by.
    pub fn mesh_id(&self) -> EndpointId {
        self.mesh.id()
    }

    /// Asks GitHub's API at `base` instead of github.com.
    pub fn github_api(mut self, base: &str) -> Self {
        self.github_api = Some(base.to_owned());
        self
    }

    /// Every code host of the mesh, with a shell on each that is online.
    pub(crate) async fn machines(&self) -> Vec<Machine> {
        self.seen()
            .await
            .into_iter()
            .map(|seen| seen.machine)
            .collect()
    }

    /// Every code host of the mesh with what it said about itself.
    pub(crate) async fn seen(&self) -> Vec<Seen> {
        self.look_all(self.mesh.code_hosts()).await
    }

    /// Only this Mac's own machine, without asking the others anything.
    pub(crate) async fn local_machine(&self) -> Option<Machine> {
        Some(self.seen_one(self.local()).await?.machine)
    }

    /// One machine of the mesh with what it said about itself, without asking the others.
    pub(crate) async fn seen_one(&self, machine: EndpointId) -> Option<Seen> {
        let status = self
            .mesh
            .code_hosts()
            .into_iter()
            .find(|status| status.device.id == machine)?;
        Some(self.look(status).await)
    }

    /// Fills in the "Projects in" folder of each machine with a shell, only those among `ids` when
    /// given; one that does not say keeps its home as the default.
    pub(crate) async fn learn_projects_in(&self, machines: &mut [Machine], ids: Option<&[&str]>) {
        let asks: Vec<_> = machines
            .iter()
            .enumerate()
            .filter(|(_, m)| m.shell.is_some() && ids.is_none_or(|ids| ids.contains(&&*m.id)))
            .filter_map(|(at, m)| Some((at, m.id.parse::<EndpointId>().ok()?)))
            .map(|(at, id)| async move {
                let ask = async {
                    let client = self.machines.client(id).await?;
                    Ok::<_, FleetError>(search(&client).await?)
                };
                (at, within_look(ask).await)
            })
            .collect();

        for (at, said) in join_all(asks).await {
            match said {
                Ok(folder) => machines[at].projects_in = Some(folder),
                Err(e) => log::info!("{} did not say its projects folder: {e}", machines[at].name),
            }
        }
    }

    async fn look_all(&self, statuses: Vec<DeviceStatus>) -> Vec<Seen> {
        join_all(statuses.into_iter().map(|status| self.look(status))).await
    }

    /// Only the code hosts among `ids`: a read of one project has no use for the others, and one
    /// that is slow to answer is not waited on.
    pub(crate) async fn seen_among(&self, ids: &[EndpointId]) -> Vec<Seen> {
        let wanted = self
            .mesh
            .code_hosts()
            .into_iter()
            .filter(|status| ids.contains(&status.device.id))
            .collect();
        self.look_all(wanted).await
    }

    async fn look(&self, status: DeviceStatus) -> Seen {
        let id: EndpointId = status.device.id;
        let mut machine = Machine {
            id: id.to_string(),
            name: status.device.name,
            online: status.online,
            os: None,
            home: None,
            projects_in: None,
            shell: None,
            sessions: None,
        };

        if !status.online {
            return Seen { machine, env: None };
        }

        let cached_offers = self.machines.last_offers(id);
        let cached_env = self.machines.last_env(id);
        let said = match (cached_offers, cached_env) {
            (Some(offers), Some(env)) => {
                within_look(async {
                    let client = self.machines.client(id).await?;
                    Ok((
                        client,
                        Probe {
                            offers,
                            env: Some(env),
                        },
                    ))
                })
                .await
            }
            (offers, env) => {
                let ask = async {
                    let client = self.machines.client(id).await?;
                    let mut probed = probe(&client).await?;

                    if probed.offers.is_empty()
                        && let Some(offers) = offers
                    {
                        probed.offers = offers;
                    }
                    if probed.env.is_none() {
                        probed.env = env;
                    }

                    Ok((client, probed))
                };
                within_look(ask).await
            }
        };
        let mut env = None;

        match said {
            Ok((client, said)) => {
                if said.offers(shell::PROTOCOL) {
                    let windows = said.env.as_ref().is_some_and(|env| is_windows(&env.os));
                    machine.shell = Some(Arc::new(PeerShell::new(client.clone(), windows)));
                }
                if said.offers(SESSIONS_PROTOCOL) {
                    machine.sessions = Some(Arc::new(move |limit| {
                        let client = client.clone();
                        Box::pin(async move { Ok(found_folders(&client, limit).await?) })
                    }));
                }
                machine.os = said.env.as_ref().map(|env| env.os.clone());
                machine.home = said.env.as_ref().map(|env| env.home.clone());
                env = said.env;
            }
            Err(e) => log::info!("{} did not say what it is: {e}", machine.name),
        }
        Seen { machine, env }
    }
}

/// A machine as the project code sees it, and what it reported about itself.
pub(crate) struct Seen {
    pub(crate) machine: Machine,
    pub(crate) env: Option<EnvReport>,
}

/// A checkout's remote URLs and when they were read.
type KeptRemotes = (Instant, Vec<String>);

/// The last known source on each machine and checkout path in one project.
pub(crate) type CheckoutSources = BTreeMap<(EndpointId, String), String>;

/// Calls to git hosts from this Mac, shared by every call of the session: one client, one limit
/// on calls in flight, and the replies and rate limits kept for the runs.
#[derive(Clone)]
pub(crate) struct DesktopHosts {
    pub(crate) client: Client,
    pub(crate) calls: Arc<Semaphore>,
    pub(crate) http: (Client, Arc<Semaphore>),
    pub(crate) kept: Arc<HostCalls>,
    /// Each project's checkout remotes and when they were read, for the hosts its runs are on.
    remotes: Arc<Mutex<HashMap<String, KeptRemotes>>>,
    sources: Arc<Mutex<HashMap<String, CheckoutSources>>>,
    /// The issue hosts each machine could not reach lately.
    pub(crate) gates: Arc<HostGates>,
    /// Held by the run reading Home's pull requests and issues.
    pub(crate) board_run: Arc<AsyncMutex<()>>,
    /// What nodes that push no sync status last said of it.
    pub(crate) direct_syncs: Arc<crate::direct_syncs::DirectSyncs>,
    /// Last move state reported by each target machine, used when a link glitches momentarily.
    moves: Arc<Mutex<HashMap<SessionId, MoveState>>>,
}

impl DesktopHosts {
    /// `changes` hears `Changed::Sync` when a node that pushes no sync status said something new
    /// of it.
    pub(crate) fn new(changes: UnboundedSender<Changed>) -> Result<Self> {
        let client = beep_proto::https::client()
            .connect_timeout(Duration::from_secs(3))
            .timeout(HOST_TIMEOUT)
            .user_agent("beep-desktop")
            // A redirect could send the token anywhere.
            .redirect(Policy::none())
            .build()
            .map_err(anyhow::Error::from)?;
        let calls = Arc::new(Semaphore::new(MAX_CALLS));
        Ok(Self {
            client: client.clone(),
            calls: calls.clone(),
            http: (client, calls),
            kept: Arc::default(),
            remotes: Arc::default(),
            sources: Arc::default(),
            gates: Arc::default(),
            board_run: Arc::default(),
            direct_syncs: Arc::new(crate::direct_syncs::DirectSyncs::new(changes)),
            moves: Arc::default(),
        })
    }

    pub(crate) fn move_state(&self, id: &SessionId) -> Option<MoveState> {
        self.moves().get(id).cloned()
    }

    pub(crate) fn keep_move_state(&self, id: &SessionId, state: MoveState) {
        self.moves().insert(id.clone(), state);
    }

    pub(crate) fn forget_move_state(&self, id: &SessionId) {
        self.moves().remove(id);
    }

    fn moves(&self) -> std::sync::MutexGuard<'_, HashMap<SessionId, MoveState>> {
        self.moves.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `project`'s remotes as read less than `within` ago.
    pub(crate) fn remotes(&self, project: &str, within: Duration) -> Option<Vec<String>> {
        let kept = self.remotes.lock().unwrap_or_else(PoisonError::into_inner);
        kept.get(project)
            .filter(|(at, _)| at.elapsed() < within)
            .map(|(_, urls)| urls.clone())
    }

    pub(crate) fn keep_remotes(&self, project: &str, urls: Vec<String>) {
        let mut kept = self.remotes.lock().unwrap_or_else(PoisonError::into_inner);
        kept.insert(project.to_owned(), (Instant::now(), urls));
    }

    pub(crate) fn seen_sources(&self, project: &str, found: &CheckoutSources) -> CheckoutSources {
        let mut sources = self.sources.lock().unwrap_or_else(PoisonError::into_inner);
        let kept = sources.entry(project.to_owned()).or_default();
        let before = kept.clone();
        kept.extend(found.clone());
        before
    }
}

/// `ask`, or a refusal when it takes longer than [`LOOK`].
async fn within_look<T>(ask: impl Future<Output = Result<T>>) -> Result<T> {
    timeout(LOOK, ask)
        .await
        .unwrap_or_else(|_| Err(FleetError::Refused("no answer in time".to_owned())))
}
