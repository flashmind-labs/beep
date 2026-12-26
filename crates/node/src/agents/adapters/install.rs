//! Installs an agent's ACP adapter in the node's folder: Node.js from
//! nodejs.org first when the node has none, then the adapter's npm package
//! with that Node's npm. Each is staged, then renamed into place whole.

use super::{
    layout::{self, Installed},
    node_dist::{self, NodeDist},
};
use crate::{
    known::{Adapter, Known},
    machine::provision::{curl, listed_sha256, remove_dir, unpack, verify},
    process::command,
    process::spawn_env,
};
use anyhow::{Context, Result, bail};
use semver::Version;
use std::{
    env,
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{task::spawn_blocking, time::timeout};

/// The longest one `npm install` may take.
const NPM_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// The longest `npm view` may take: it is a check made in the background.
const VIEW_TIMEOUT: Duration = Duration::from_secs(60);
/// The longest unpacking Node.js or asking it its version may take.
const LOCAL_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// A version of an adapter installed in a stage folder, not yet in its own.
pub(in crate::agents) struct Staged {
    pub(in crate::agents) known: &'static Known,
    folder: PathBuf,
    version: Version,
    /// The node that runs it.
    pub(in crate::agents) node: PathBuf,
    /// Its script, in the stage folder.
    pub(in crate::agents) script: PathBuf,
}

/// Installs the adapter of `known` under the adapters' folder `root`, and
/// Node.js beside it when it is not there yet: the newest version that is
/// at least the one the node asks for, in a folder of its own.
pub(in crate::agents) async fn adapter(root: &Path, known: &'static Known) -> Result<Installed> {
    let Adapter::Npm { package, min, .. } = known.adapter else {
        bail!("{} has no adapter to install", known.name);
    };
    let node = node(root).await.context("needs Node.js")?;
    let staged = stage_version(
        root,
        &node,
        known,
        &format!("{package}@>={min}"),
        known.name,
    )
    .await?;
    commit(root, staged).await
}

/// Installs the newest release of `known`'s package into a stage folder
/// when npm has one newer than the newest installed. `None` when the
/// adapter is up to date, or the node has no Node.js of its own yet
/// (`adapter` installs the first one). `commit` puts it in place once it
/// is known to work.
pub(in crate::agents) async fn stage_update(
    root: &Path,
    known: &'static Known,
) -> Result<Option<Staged>> {
    let Adapter::Npm { package, .. } = known.adapter else {
        return Ok(None);
    };
    let Some(have) = layout::installed_in(root, known) else {
        return Ok(None);
    };
    let latest = latest(root, &have.node, package).await?;

    if have.version.as_ref().is_some_and(|have| *have >= latest) {
        return Ok(None);
    }

    log::info!("{} adapter {latest} found, installing it", known.name);
    let stage = format!("{}-update", known.name);
    let spec = format!("{package}@{latest}");
    stage_version(root, &have.node, known, &spec, &stage)
        .await
        .map(Some)
}

/// Installs the npm `spec` of `known`'s package into the stage folder named
/// for `stage`.
async fn stage_version(
    root: &Path,
    node: &Path,
    known: &'static Known,
    spec: &str,
    stage: &str,
) -> Result<Staged> {
    let Adapter::Npm { bin, package, .. } = known.adapter else {
        bail!("{} has no adapter to install", known.name);
    };
    let folder = layout::stage(root, stage);
    remove_dir(&folder).await?;
    tokio::fs::create_dir_all(&folder)
        .await
        .with_context(|| format!("creating {}", folder.display()))?;
    let staged =
        npm_install(root, node, spec, &folder).await.and_then(|()| {
            match layout::script_in(&folder, package, bin) {
                Some((script, Some(version))) => Ok((script, version)),
                _ => bail!("{package} installed no {bin} with a version"),
            }
        });

    match staged {
        Ok((script, version)) => Ok(Staged {
            known,
            folder,
            version,
            node: node.to_owned(),
            script,
        }),
        Err(e) => {
            clean(&folder).await;
            Err(e)
        }
    }
}

/// Renames the `staged` install whole into the folder of its version. A
/// folder that is whole already is left alone, as an agent may run from it.
pub(in crate::agents) async fn commit(root: &Path, staged: Staged) -> Result<Installed> {
    let Staged {
        known,
        folder,
        version,
        node,
        ..
    } = staged;
    let Adapter::Npm { bin, package, .. } = known.adapter else {
        bail!("{} has no adapter to install", known.name);
    };
    let target = layout::prefix(root, known.name, &version);

    if layout::script_in(&target, package, bin).is_some() {
        clean(&folder).await;
    } else {
        remove_dir(&target).await?;
        tokio::fs::create_dir_all(layout::agent_dir(root, known.name))
            .await
            .with_context(|| format!("creating the folder of {}", known.name))?;
        tokio::fs::rename(&folder, &target)
            .await
            .with_context(|| format!("moving {} into place", target.display()))?;
    }

    let (script, _) = layout::script_in(&target, package, bin)
        .with_context(|| format!("{bin} is gone from {}", target.display()))?;
    Ok(Installed::new(node, script, Some(version), known))
}

/// Removes the stage folder of `staged`, which did not work.
pub(in crate::agents) async fn discard(staged: Staged) {
    clean(&staged.folder).await;
}

/// The node's own `node`, downloaded when it is not there yet.
async fn node(root: &Path) -> Result<PathBuf> {
    let node_root = layout::node_root(root);
    let program = layout::node_program(&node_root, env::consts::OS);

    if program.is_file() {
        return Ok(program);
    }

    let musl = env::consts::OS == "linux" && node_dist::is_musl(Path::new("/"));
    let dist =
        node_dist::node_dist(env::consts::OS, env::consts::ARCH, musl).with_context(|| {
            format!(
                "Node.js has no build for {} {}",
                env::consts::OS,
                env::consts::ARCH
            )
        })?;
    let stage = layout::stage(root, "node");
    remove_dir(&stage).await?;
    tokio::fs::create_dir_all(&stage)
        .await
        .with_context(|| format!("creating {}", stage.display()))?;
    let unpacked = download_node(&dist, &stage).await;
    let unpacked = match unpacked {
        Ok(unpacked) => unpacked,
        Err(e) => {
            clean(&stage).await;
            return Err(e);
        }
    };
    swap_in(&unpacked, &node_root).await?;
    clean(&stage).await;
    Ok(program)
}

/// Downloads, checks and unpacks the newest LTS of `dist` into `stage`;
/// the folder it unpacked to, with a `node` that runs.
async fn download_node(dist: &NodeDist, stage: &Path) -> Result<PathBuf> {
    let index = curl(&dist.index_url(), None).await?;
    let index = String::from_utf8(index).context("reading Node.js's list of releases")?;
    let version = dist.newest_lts(&index)?;
    log::info!("downloading Node.js {version}");
    let archive = dist.archive(&version);
    let sums = curl(&dist.sums_url(&version), None).await?;
    let sums = String::from_utf8(sums).context("reading SHASUMS256.txt")?;
    let sha256 = listed_sha256(&sums, &archive)
        .with_context(|| format!("{archive} is not in SHASUMS256.txt"))?
        .to_owned();
    let download = stage.join(&archive);
    curl(&dist.url(&version), Some(&download)).await?;
    let file = download.clone();
    spawn_blocking(move || verify(&file, &sha256)).await??;
    unpack(&download, stage).await?;
    let unpacked = stage.join(dist.folder(&version));
    let program = layout::node_program(&unpacked, env::consts::OS);
    let mut version_of = command(&program);
    version_of.arg("--version");
    let out = run(&mut version_of, LOCAL_TIMEOUT)
        .await
        .context("the downloaded node does not run")?;
    log::info!("Node.js {} unpacked", String::from_utf8_lossy(&out).trim());
    Ok(unpacked)
}

/// The newest release of `package` npm knows, asked with the npm of the
/// node's Node.js in the adapters' folder `root`.
async fn latest(root: &Path, node: &Path, package: &str) -> Result<Version> {
    let mut view = npm(root, node);
    view.args([
        "view",
        package,
        "version",
        "--json=false",
        "--loglevel=error",
    ])
    .current_dir(root);
    let out = run(&mut view, VIEW_TIMEOUT)
        .await
        .with_context(|| format!("npm view {package}"))?;
    let said = String::from_utf8_lossy(&out);
    Version::parse(said.trim()).with_context(|| format!("npm gave {:?} as a version", said.trim()))
}

/// A command running the npm of the node's Node.js in the adapters' folder
/// `root`; its `node` goes first on `PATH` for the install scripts.
fn npm(root: &Path, node: &Path) -> tokio::process::Command {
    let script = layout::npm_script(&layout::node_root(root), env::consts::OS);
    let mut npm = command(node);
    spawn_env::apply(&mut npm, spawn_env::Scope::Probe);
    npm.arg(script).env("PATH", path_with_node(node));
    npm
}

/// Installs `package` under the npm prefix `prefix`.
async fn npm_install(root: &Path, node: &Path, package: &str, prefix: &Path) -> Result<()> {
    let mut install = npm(root, node);
    install
        .args([
            "install",
            "--no-audit",
            "--no-fund",
            "--omit=dev",
            "--loglevel=error",
            "--prefix",
        ])
        .arg(prefix)
        .arg(package)
        .current_dir(prefix);
    run(&mut install, NPM_TIMEOUT)
        .await
        .with_context(|| format!("npm install {package}"))?;
    Ok(())
}

/// The `PATH` processes get, with `node`'s folder first.
fn path_with_node(node: &Path) -> OsString {
    let inherited = spawn_env::search_path().unwrap_or_default();
    let dirs = node
        .parent()
        .map(Path::to_owned)
        .into_iter()
        .chain(env::split_paths(&inherited));
    env::join_paths(dirs).unwrap_or(inherited)
}

/// Runs `command` to the end within `limit`; its output, or why it failed
/// with what it said on stderr.
async fn run(command: &mut tokio::process::Command, limit: Duration) -> Result<Vec<u8>> {
    let output = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .output();
    let out = timeout(limit, output)
        .await
        .context("it took too long")?
        .context("it did not start")?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        let last: Vec<&str> = said.lines().rev().take(5).collect();
        let last: Vec<&str> = last.into_iter().rev().collect();
        bail!("{}: {}", out.status, last.join(" / "));
    }

    Ok(out.stdout)
}

/// Puts the finished `staged` folder at `target`, replacing what was
/// there, which was not whole or it would not be installed again.
async fn swap_in(staged: &Path, target: &Path) -> Result<()> {
    remove_dir(target).await?;
    tokio::fs::rename(staged, target)
        .await
        .with_context(|| format!("moving {} into place", target.display()))
}

/// Removes a stage folder, saying so when it cannot.
async fn clean(stage: &Path) {
    if let Err(e) = remove_dir(stage).await {
        log::warn!("could not clean up {}: {e:#}", stage.display());
    }
}
