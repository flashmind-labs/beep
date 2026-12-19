//! Add missing Forgejo servers to the native teacli config while connected.

use crate::fs::fsat;
use anyhow::{Context, Result};
use beep_proto::node::ForgejoLogin;
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

#[cfg(test)]
pub(super) fn config_path(dir: &Path) -> Option<PathBuf> {
    Some(dir.join("test-home/.config/teacli/teacli.ini"))
}

#[cfg(not(test))]
pub(super) fn config_path(_: &Path) -> Option<PathBuf> {
    let root = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| dirs::home_dir().map(|home| home.join(".config")))?;
    Some(root.join("teacli/teacli.ini"))
}

const START: &str = "\n# BEGIN Beep Forgejo logins\n";
const END: &str = "# END Beep Forgejo logins\n";

pub(super) fn configure(dir: &Path, path: &Path, logins: &[ForgejoLogin]) -> Result<()> {
    let legacy = if cfg!(windows) {
        "teacli.cmd"
    } else {
        "teacli"
    };
    remove(&dir.join("shims").join(legacy))?;
    remove(&dir.join("teacli/teacli.ini"))?;

    let path = match path.canonicalize() {
        Ok(target) => target,
        Err(e) if e.kind() == io::ErrorKind::NotFound => path.to_owned(),
        Err(e) => return Err(e.into()),
    };
    let current = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    let mut next = current.clone();
    if let Some(start) = current.find(START) {
        let end = current[start..]
            .find(END)
            .context("incomplete Beep login block")?;
        next.replace_range(start..start + end + END.len(), "");
    }

    let mut names = Vec::new();
    let mut urls = Vec::new();
    for line in next.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            names.push(name.trim().to_owned());
        } else if let Some((key, value)) = line.split_once('=')
            && key.trim() == "url"
        {
            urls.push(value.trim().trim_end_matches('/').to_owned());
        }
    }

    let mut shared = String::new();
    for login in logins {
        let url = login.url.trim_end_matches('/');
        if urls.iter().any(|known| known == url) {
            continue;
        }
        let mut name = host_of(url);
        while names.contains(&name) {
            name.push_str("-beep");
        }
        let token = login.token.expose();
        anyhow::ensure!(
            !url.contains(['\n', '\r']) && !token.contains(['\n', '\r']),
            "invalid Forgejo login"
        );
        shared.push_str(&format!("[{name}]\nurl = {url}\ntoken = {token}\n"));
        names.push(name);
        urls.push(url.to_owned());
    }
    if !shared.is_empty() {
        next.push_str(START);
        next.push_str(&shared);
        next.push_str(END);
    }

    if next == current {
        return Ok(());
    }
    if next.is_empty() {
        return remove(&path);
    }
    write_private(&path, next.as_bytes())
}

/// `git.example.com` from `https://git.example.com:3000/forge`, with the
/// port when there is one.
fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split('/').next().unwrap_or(rest);
    host.replace(':', "-")
}

/// Replace the config with an owner-readable file.
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("the config has a folder")?;
    fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;

    let partial = parent.join(".teacli.ini.beep");
    remove(&partial)?;
    let mut file = fsat::private(OpenOptions::new().write(true).create_new(true))
        .open(&partial)
        .with_context(|| format!("creating {}", partial.display()))?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&partial, path).with_context(|| format!("writing {}", path.display()))
}

fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("removing {}", path.display()))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
#[path = "../../tests/machine_provision_teacli.rs"]
mod tests;
