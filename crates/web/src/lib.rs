//! Beep in a browser: a server that is a device of the mesh, with a login in front of the
//! backend the desktop app uses. Whoever passes the login can run commands on every machine
//! of its owner.

mod admin;
mod assistants;
mod auto_add;
pub mod config;
mod host;
pub mod login;
mod pages;
mod previews;
mod serve;
mod socket;

pub use admin::{reset_login, restored};
pub use assistants::client_document_allowed;
pub use auto_add::MIN_FREE;
pub use config::Config;
pub use host::{UNAVAILABLE, run};
pub use socket::Backend;

/// The log files kept besides the one that is written, and the most bytes of each.
const LOG_FILES: usize = 4;
const LOG_BYTES: u64 = 5 * 1024 * 1024;

use anyhow::{Context, Result, bail};
use assistants::{Assistants, CompanionHandle};
use beep_app::{App, Running};
use beep_proto::logging::RollingFile;
use login::Login;
use previews::Downloads;
use secrecy::{ExposeSecret, SecretString};
use socket::Hub;
use std::{
    fs::{self, File, TryLockError},
    net::SocketAddr,
    path::Path,
    sync::Arc,
    time::Duration,
};
use tokio::net::TcpListener;

/// The most a stop waits before it writes what is kept and goes. With the runtime's own
/// stop it ends within 8 s, inside the 10 s a container is given.
const STOP_LIMIT: Duration = Duration::from_secs(6);

/// What a request reaches.
#[derive(Clone)]
pub(crate) struct Web {
    config: Arc<Config>,
    login: Login,
    hub: Hub,
    app: App,
    downloads: Downloads,
    refusals: Arc<pages::Refusals>,
    assistants: Assistants,
    companion: CompanionHandle,
}

/// Holds `data` for one server, for as long as the file is open: two would write one mesh.
fn hold(data: &Path) -> Result<File> {
    let path = data.join("lock");
    let file = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;

    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => bail!(
            "Another beep-web already runs on {}. Stop it, or set BEEP_WEB_DATA to another folder.",
            data.display()
        ),
        Err(TryLockError::Error(e)) => {
            Err(e).with_context(|| format!("locking {}", path.display()))
        }
    }
}

/// A server that is ready to answer. It takes connections once `run`.
pub struct Server {
    listener: TcpListener,
    address: SocketAddr,
    web: Web,
    running: Option<Running>,
    /// The hold on the data folder, for a server with a backend of its own.
    held: Option<File>,
}

/// The log in the data folder, which the node shares and a page downloads. The terminal
/// keeps what must not be in it, such as the setup code.
pub fn log_file(data: &Path) -> Result<RollingFile> {
    let file = data.join(host::LOGS).join("beep.log");

    Ok(RollingFile::new(&file, LOG_FILES)?.max_bytes(LOG_BYTES))
}

/// `hold`, for a command that needs the server stopped. It makes nothing in a folder no
/// server has run on.
fn hold_stopped(data: &Path) -> Result<Option<File>> {
    let path = data.join("lock");
    if !path.try_exists()? {
        return Ok(None);
    }
    let file = File::open(&path).with_context(|| format!("opening {}", path.display()))?;
    file.try_lock()
        .with_context(|| format!("beep-web runs on {}. Stop beep-web first.", data.display()))?;

    Ok(Some(file))
}

/// Makes the data folder, for its owner alone.
fn private_folder(path: &Path) -> Result<()> {
    fs::create_dir_all(path).with_context(|| format!("making {}", path.display()))?;
    #[cfg(unix)]
    fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .with_context(|| format!("closing {} to others", path.display()))?;

    Ok(())
}

async fn bind(config: &Config) -> Result<TcpListener> {
    config.check()?;
    for file in [
        "web.html",
        "login.html",
        "bridge.js",
        "login.js",
        "center.js",
    ] {
        anyhow::ensure!(
            config.assets.join(file).is_file(),
            "no {file} in {}: run `npm --prefix apps/desktop run build` or set BEEP_WEB_ASSETS",
            config.assets.display()
        );
    }

    TcpListener::bind(config.listen)
        .await
        .with_context(|| format!("listening on {}", config.listen))
}

impl Server {
    /// Starts the backend on the data folder and listens. Connections wait until `run`, so no
    /// page asks before the backend is ready.
    pub async fn start(config: Config) -> Result<Self> {
        private_folder(&config.data)?;
        // Before anything on the folder is read or removed.
        let held = hold(&config.data)?;
        let listener = bind(&config).await?;
        let (backend, running, asked) = host::start(&config).await?;
        let mut server = Self::open(config, listener, backend, Some(running)).await?;
        server.held = Some(held);
        let web = &server.web;
        host::answer_events(
            asked,
            web.app.clone(),
            web.hub.clone(),
            web.downloads.clone(),
        )?;

        Ok(server)
    }

    /// A server in front of `backend`, for tests.
    pub async fn with_backend(config: Config, backend: Backend) -> Result<Self> {
        let listener = bind(&config).await?;
        private_folder(&config.data)?;

        Self::open(config, listener, backend, None).await
    }

    async fn open(
        config: Config,
        listener: TcpListener,
        backend: Backend,
        running: Option<Running>,
    ) -> Result<Self> {
        let login = Login::start(
            &admin::database(&config.data),
            config.is_public(),
            config.limits.clock.clone(),
        )?;
        let assistants = Assistants::open(login.clone()).await?;
        let app = backend.app.clone();
        let companion = CompanionHandle::start(
            app.clone(),
            admin::assistants_folder(&config.data),
            assistants.grants.clone(),
        );
        // The command that joins a mesh asks it too.
        app.manage(companion.clone());
        let downloads = Downloads::new(host::saves(&config.data));
        let hub = socket::start(backend, login.clone());
        // Without it `reset-login` edits the database, which the server notices.
        #[cfg(unix)]
        if let Err(e) = admin::listen(
            &config.data,
            login.clone(),
            hub.clone(),
            assistants.grants.clone(),
            companion.clone(),
        ) {
            log::warn!("`reset-login` cannot reach this server: {e:#}");
        }

        Ok(Self {
            address: listener.local_addr()?,
            listener,
            web: Web {
                config: Arc::new(config),
                login,
                hub,
                app,
                downloads,
                refusals: Arc::default(),
                assistants,
                companion,
            },
            running,
            held: None,
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// The code `/api/setup` needs, while there is no password.
    pub async fn setup_code(&self) -> Result<Option<SecretString>> {
        self.web.login.with(|store| store.setup_code()).await
    }

    /// Answers until `stop` resolves, then saves what is kept.
    pub async fn run(self, stop: impl Future<Output = ()>) -> Result<()> {
        // Until what is kept is saved.
        let _held = self.held;
        let limits = self.web.config.limits.clone();
        let hub = self.web.hub.clone();
        // Previews and downloads stand outside the pages' guard: their answers carry a
        // sandbox in place of the app's policy. So does what an assistant asks, which
        // no browser sends.
        let routes = pages::router(self.web.clone(), assistants::pages())
            .merge(assistants::router(self.web.clone()))
            .merge(previews::router(self.web));
        tokio::select! {
            () = serve::serve(self.listener, routes, &limits) => {}
            () = stop => {}
        }
        // The open sockets outlive the accept loop.
        hub.stop_calls();
        if let Some(running) = self.running {
            running.stop(STOP_LIMIT).await;
        }

        Ok(())
    }
}

/// SIGTERM or Ctrl+C. The signals are taken from this call on, so one that comes while the
/// server starts is not lost.
fn asked_to_stop() -> Result<impl Future<Output = ()>> {
    #[cfg(unix)]
    let (mut term, mut interrupt) = {
        use tokio::signal::unix::{SignalKind, signal};

        (
            signal(SignalKind::terminate()).context("taking SIGTERM")?,
            signal(SignalKind::interrupt()).context("taking SIGINT")?,
        )
    };

    Ok(async move {
        #[cfg(unix)]
        tokio::select! {
            _ = term.recv() => {}
            _ = interrupt.recv() => {}
        }
        #[cfg(not(unix))]
        let _ = tokio::signal::ctrl_c().await;

        log::info!("stopping");
    })
}

/// Runs `beep-web` until it is told to stop.
pub async fn serve(config: Config) -> Result<()> {
    let mut stop = std::pin::pin!(asked_to_stop()?);
    let public = config.url.is_some();
    if !config.listen.ip().is_loopback() && !public {
        log::warn!(
            "listening beyond this computer with no BEEP_WEB_URL: a login takes the password only"
        );
    }
    let server = tokio::select! {
        server = Server::start(config) => server?,
        // Nothing a page changed yet: there is nothing to save.
        () = &mut stop => return Ok(()),
    };
    log::info!("Beep web listens on {}", server.address());
    if let Some(code) = server.setup_code().await? {
        // To the terminal only: a log file would keep it.
        eprintln!(
            "No password yet. Open {} and use the setup code: {}",
            if public {
                "your BEEP_WEB_URL".to_owned()
            } else {
                format!("http://localhost:{}", server.address().port())
            },
            code.expose_secret()
        );
    }

    server.run(stop).await
}
