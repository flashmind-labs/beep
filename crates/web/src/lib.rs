//! Beep in a browser: a server that is a device of the mesh, with a login in front of the
//! backend the desktop app uses. Whoever passes the login can run commands on every machine
//! of its owner.

mod admin;
pub mod config;
mod host;
pub mod login;
mod pages;
mod previews;
mod socket;

pub use admin::reset_login;
pub use config::Config;
pub use host::{UNAVAILABLE, run};
pub use socket::Backend;

use anyhow::{Context, Result};
use beep_app::{App, Running};
use login::Login;
use previews::Downloads;
use secrecy::{ExposeSecret, SecretString};
use socket::Hub;
use std::{fs, future::IntoFuture, net::SocketAddr, path::Path, sync::Arc, time::Duration};
use tokio::net::TcpListener;

/// The most a stop waits before it writes what is kept and goes.
const STOP_LIMIT: Duration = Duration::from_secs(10);

/// What a request reaches.
#[derive(Clone)]
pub(crate) struct Web {
    config: Arc<Config>,
    login: Login,
    hub: Hub,
    app: App,
    downloads: Downloads,
}

/// A server that is ready to answer. It takes connections once `run`.
pub struct Server {
    listener: TcpListener,
    address: SocketAddr,
    web: Web,
    running: Option<Running>,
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
    anyhow::ensure!(
        config.assets.join("web.html").is_file(),
        "no built pages at {}: run `npm --prefix apps/desktop run build` or set BEEP_WEB_ASSETS",
        config.assets.display()
    );

    TcpListener::bind(config.listen)
        .await
        .with_context(|| format!("listening on {}", config.listen))
}

impl Server {
    /// Starts the backend on the data folder and listens. Connections wait until `run`, so no
    /// page asks before the backend is ready.
    pub async fn start(config: Config) -> Result<Self> {
        let listener = bind(&config).await?;
        private_folder(&config.data)?;
        let (backend, running, asked) = host::start(&config).await?;
        let server = Self::open(config, listener, backend, Some(running))?;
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

        Self::open(config, listener, backend, None)
    }

    fn open(
        config: Config,
        listener: TcpListener,
        backend: Backend,
        running: Option<Running>,
    ) -> Result<Self> {
        let login = Login::start(&admin::database(&config.data), config.is_public())?;
        let app = backend.app.clone();
        let downloads = Downloads::new(host::saves(&config.data));
        let hub = socket::start(backend, login.clone());
        #[cfg(unix)]
        admin::listen(&config.data, login.clone(), hub.clone())?;

        Ok(Self {
            address: listener.local_addr()?,
            listener,
            web: Web {
                config: Arc::new(config),
                login,
                hub,
                app,
                downloads,
            },
            running,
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
        // Previews and downloads stand outside the pages' guard: their answers carry a
        // sandbox in place of the app's policy.
        let routes = pages::router(self.web.clone()).merge(previews::router(self.web));
        let served = axum::serve(self.listener, routes).into_future();
        let served = tokio::select! {
            served = served => served.context("serving"),
            () = stop => Ok(()),
        };
        if let Some(running) = self.running {
            running.stop(STOP_LIMIT).await;
        }

        served
    }
}

/// SIGTERM or Ctrl+C.
async fn asked_to_stop() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};

        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            Err(e) => {
                log::warn!("no SIGTERM handler: {e}");
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;

    log::info!("stopping");
}

/// Runs `beep-web` until it is told to stop.
pub async fn serve(config: Config) -> Result<()> {
    let public = config.url.is_some();
    let server = Server::start(config).await?;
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

    server.run(asked_to_stop()).await
}
