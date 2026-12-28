//! `beep-web reset-login`: a second process tells the running server, over a socket in the
//! data folder that only its owner reaches, so what is open closes at once.

use crate::{assistants::store as grants, login::Store};
#[cfg(unix)]
use crate::{
    assistants::{CompanionHandle, store::Grants},
    login::Login,
    socket::Hub,
};
use anyhow::{Context, Result};
use secrecy::SecretString;
use std::{
    fs, io,
    path::{Path, PathBuf},
};
#[cfg(unix)]
use std::{fs::File, os::fd::AsRawFd};

const DATABASE: &str = "login.sqlite";
/// The folder of what the server keeps for its assistants.
const ASSISTANTS: &str = "assistants";
#[cfg(unix)]
const SOCKET: &str = "admin.sock";
#[cfg(unix)]
const RESET: &str = "reset-login";
/// The longest path a Unix socket's address holds everywhere.
#[cfg(unix)]
const LONGEST: usize = 103;

/// `beep-web restored`: tells the next start that `data` was put back from a backup.
pub fn restored(data: &Path) -> Result<()> {
    let _stopped = crate::hold_stopped(data)?;

    let blobs = data.join("node").join("blobs");

    beep_node::files::sync::mark_restored(&blobs, "BEEP_WEB_DATA")?;

    // A backup holds grants that were revoked since.
    if database(data).try_exists()? {
        Store::open(&database(data), false)
            .and_then(|store| grants::forget(&store))
            .context("removing the assistants")?;
    }
    remove_assistants(data)
}

/// Where the server keeps its companion for assistants.
pub(crate) fn assistants_folder(data: &Path) -> PathBuf {
    data.join(ASSISTANTS)
}

fn remove_assistants(data: &Path) -> Result<()> {
    let folder = assistants_folder(data);
    match fs::remove_dir_all(&folder) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("removing {}", folder.display()))
        }
        _ => Ok(()),
    }
}

pub(crate) fn database(data: &Path) -> PathBuf {
    data.join(DATABASE)
}

/// The path to bind or reach the socket of `data` by, good while the folder given with it is
/// open. On Linux a path too long for a socket's address goes through this process's own
/// descriptor of the folder.
#[cfg(unix)]
fn socket(data: &Path) -> std::io::Result<(PathBuf, Option<File>)> {
    let path = data.join(SOCKET);

    if !cfg!(target_os = "linux") || path.as_os_str().len() <= LONGEST {
        return Ok((path, None));
    }
    let folder = File::open(data)?;
    let path = format!("/proc/self/fd/{}/{SOCKET}", folder.as_raw_fd()).into();

    Ok((path, Some(folder)))
}

/// Clears the login and the assistants, and ends the sessions' pages.
#[cfg(unix)]
async fn reset_running(
    login: &Login,
    hub: &Hub,
    grants: Grants,
    companion: &CompanionHandle,
) -> Result<SecretString> {
    let (ended, code) = login
        .with(move |store| {
            let ended = store.reset()?;
            grants.reset(store)?;

            anyhow::Ok((ended, store.setup_code()))
        })
        .await??;
    hub.end(ended);
    // It takes the companion out of the mesh before its folder goes.
    companion.forget().await?;

    code.context("no setup code after a reset")
}

/// Answers `reset-login` while the server runs.
#[cfg(unix)]
pub(crate) fn listen(
    data: &Path,
    login: Login,
    hub: Hub,
    grants: Grants,
    companion: CompanionHandle,
) -> Result<()> {
    use secrecy::ExposeSecret;
    use std::os::unix::fs::PermissionsExt;
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
        net::UnixListener,
    };

    let (path, _folder) = socket(data).context("opening the data folder")?;
    // A server that stopped leaves its socket behind.
    let _ = fs::remove_file(&path);
    let listener =
        UnixListener::bind(&path).with_context(|| format!("listening in {}", data.display()))?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;

    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let (login, hub) = (login.clone(), hub.clone());
            let (grants, companion) = (grants.clone(), companion.clone());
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

                match reset_running(&login, &hub, grants, &companion).await {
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

        // No data folder means no server.
        let reached = match socket(data) {
            Ok((path, _folder)) => UnixStream::connect(path).await.ok(),
            Err(_) => None,
        };

        if let Some(mut server) = reached {
            server.write_all(format!("{RESET}\n").as_bytes()).await?;
            let mut code = String::new();
            server.read_to_string(&mut code).await?;
            let code = code.trim();
            anyhow::ensure!(!code.is_empty(), "the server could not reset the login");

            return Ok(Some(code.to_owned().into()));
        }
    }

    Store::open(&database(data), false)
        .and_then(|mut store| {
            store.reset()?;
            grants::forget(&store)
        })
        .context("resetting the login")?;
    remove_assistants(data)?;

    Ok(None)
}
