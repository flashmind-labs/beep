//! `beep-web reset-login`: a second process tells the running server, over a socket in the
//! data folder that only its owner reaches, so what is open closes at once.

use crate::login::Store;
#[cfg(unix)]
use crate::{login::Login, socket::Hub};
use anyhow::{Context, Result};
use secrecy::SecretString;
use std::path::Path;

const DATABASE: &str = "login.sqlite";
#[cfg(unix)]
const SOCKET: &str = "admin.sock";
#[cfg(unix)]
const RESET: &str = "reset-login";

pub(crate) fn database(data: &Path) -> std::path::PathBuf {
    data.join(DATABASE)
}

/// Clears the login, and ends the sessions' pages.
#[cfg(unix)]
async fn reset_running(login: &Login, hub: &Hub) -> Result<SecretString> {
    let (ended, code) = login
        .with(|store| store.reset().map(|ended| (ended, store.setup_code())))
        .await??;
    hub.end(ended);

    code.context("no setup code after a reset")
}

/// Answers `reset-login` while the server runs.
#[cfg(unix)]
pub(crate) fn listen(data: &Path, login: Login, hub: Hub) -> Result<()> {
    use secrecy::ExposeSecret;
    use std::{fs, os::unix::fs::PermissionsExt};
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
        net::UnixListener,
    };

    let path = data.join(SOCKET);
    // A server that stopped leaves its socket behind.
    let _ = fs::remove_file(&path);
    let listener =
        UnixListener::bind(&path).with_context(|| format!("listening at {}", path.display()))?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;

    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let (login, hub) = (login.clone(), hub.clone());
            tokio::spawn(async move {
                let (read, mut write) = stream.into_split();
                let mut asked = String::new();
                if BufReader::new(read.take(64))
                    .read_line(&mut asked)
                    .await
                    .is_err()
                    || asked.trim() != RESET
                {
                    return;
                }

                match reset_running(&login, &hub).await {
                    Ok(code) => {
                        eprintln!("The login is reset. Setup code: {}", code.expose_secret());
                        let line = format!("{}\n", code.expose_secret());
                        let _ = write.write_all(line.as_bytes()).await;
                    }
                    Err(e) => log::error!("resetting the login: {e:#}"),
                }
            });
        }
    });

    Ok(())
}

/// Clears the password, the known browsers and every session: through the server when one
/// runs, in the database otherwise. Answers with the running server's new setup code.
pub async fn reset_login(data: &Path) -> Result<Option<SecretString>> {
    #[cfg(unix)]
    {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::UnixStream,
        };

        if let Ok(mut server) = UnixStream::connect(data.join(SOCKET)).await {
            server.write_all(format!("{RESET}\n").as_bytes()).await?;
            let mut code = String::new();
            server.read_to_string(&mut code).await?;
            let code = code.trim();
            anyhow::ensure!(!code.is_empty(), "the server could not reset the login");

            return Ok(Some(code.to_owned().into()));
        }
    }

    Store::open(&database(data), false)
        .and_then(|mut store| store.reset())
        .context("resetting the login")?;

    Ok(None)
}
