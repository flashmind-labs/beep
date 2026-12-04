//! Points Cargo at the kache the node installed, once, in the user's Cargo
//! config (`configure`). A wrapper the user chose stays.

use anyhow::{Context, Result};
use std::{
    env,
    ffi::OsStr,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use toml_edit::{DocumentMut, Item, Table, value};

/// The variables that set Cargo's compiler wrapper.
const VARIABLES: [&str; 2] = ["RUSTC_WRAPPER", "CARGO_BUILD_RUSTC_WRAPPER"];
/// The largest Cargo config read.
const MAX_CONFIG: u64 = 1024 * 1024;

/// What one Cargo config file says about the compiler wrapper.
#[derive(Debug, PartialEq, Eq)]
enum Wrapper {
    /// Nothing.
    Unset,
    /// A path inside the node's own `bin`, which Beep may update.
    Beep,
    /// The user's choice, or a setting that may hold one (an `include`).
    Theirs,
}

/// Sets `build.rustc-wrapper` in the Cargo home's config to `kache`, unless
/// the environment or the config already chooses a wrapper. Blocking.
pub(super) fn configure(kache: &Path, bin: &Path) -> Result<()> {
    if VARIABLES.iter().any(|name| env::var_os(name).is_some()) {
        log::info!("kache not set as Cargo's wrapper: the environment sets one");
        return Ok(());
    }

    let Some(home) = cargo_home() else {
        return Ok(());
    };
    let (plain, toml) = (home.join("config"), home.join("config.toml"));
    let (Some(plain_text), Some(toml_text)) = (read(&plain), read(&toml)) else {
        return Ok(());
    };
    // Cargo prefers `config.toml`; the older `config` is kept when it is
    // the only one.
    let (path, text, other) = if plain_text.is_some() && toml_text.is_none() {
        (plain, plain_text, toml_text)
    } else {
        (toml, toml_text, plain_text)
    };

    match edit(text.as_deref(), other.as_deref(), kache, bin) {
        Some(edited) => {
            let dir = path.parent().context("a config file has a folder")?;
            fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
            write_atomic(&path, edited.as_bytes())?;
            log::info!("kache set as Cargo's wrapper; path={}", path.display());
        }
        None => log::debug!("Cargo's wrapper left as it is"),
    }

    Ok(())
}

/// `$CARGO_HOME` when it is absolute, else `~/.cargo`.
fn cargo_home() -> Option<PathBuf> {
    env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| dirs::home_dir().map(|home| home.join(".cargo")))
}

/// The file's text, `Some(None)` when there is no file, and `None` (logged)
/// when it cannot be read, so it is left alone.
fn read(path: &Path) -> Option<Option<String>> {
    use io::Read;

    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Some(None),
        Err(e) => {
            log::info!("kache not set as Cargo's wrapper: {}: {e}", path.display());
            return None;
        }
    };
    let mut text = String::new();

    match file.take(MAX_CONFIG).read_to_string(&mut text) {
        Ok(_) => Some(Some(text)),
        Err(e) => {
            log::info!("kache not set as Cargo's wrapper: {}: {e}", path.display());
            None
        }
    }
}

/// `text` (the config to write, `None` when it is missing) with the wrapper
/// set to `kache`, or `None` when nothing is to change. `other` is the
/// config Cargo reads alongside it.
fn edit(text: Option<&str>, other: Option<&str>, kache: &Path, bin: &Path) -> Option<String> {
    if other.is_some_and(|other| wrapper_in(other, bin) != Some(Wrapper::Unset)) {
        return None;
    }

    let text = text.unwrap_or_default();
    let found = wrapper_in(text, bin)?;

    if found == Wrapper::Theirs {
        return None;
    }

    let mut doc: DocumentMut = text.parse().ok()?;
    let root = doc.as_table_mut();
    let build = root
        .entry("build")
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_like_mut()?;
    build.insert("rustc-wrapper", value(kache.to_string_lossy().into_owned()));
    let edited = doc.to_string();

    (edited != text).then_some(edited)
}

/// The wrapper `text` sets, `None` when it is not valid TOML.
fn wrapper_in(text: &str, bin: &Path) -> Option<Wrapper> {
    let doc: DocumentMut = text.parse().ok()?;
    let root = doc.as_table();
    let env_set = root
        .get("env")
        .and_then(Item::as_table_like)
        .is_some_and(|env| VARIABLES.iter().any(|name| env.contains_key(name)));

    if root.contains_key("include") || env_set {
        return Some(Wrapper::Theirs);
    }

    let Some(build) = root.get("build") else {
        return Some(Wrapper::Unset);
    };
    let Some(build) = build.as_table_like() else {
        return Some(Wrapper::Theirs);
    };

    Some(match build.get("rustc-wrapper") {
        None => Wrapper::Unset,
        Some(item) if item.as_str().is_some_and(|path| inside(path, bin)) => Wrapper::Beep,
        Some(_) => Wrapper::Theirs,
    })
}

fn inside(path: &str, bin: &Path) -> bool {
    Path::new(path).starts_with(bin)
}

/// Replaces `path` with `bytes` in one rename, keeping its permissions.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("a config file has a folder")?;
    let name = path.file_name().unwrap_or(OsStr::new("config"));
    let temp = dir.join(format!(
        ".{}.beep-{}.tmp",
        name.to_string_lossy(),
        std::process::id()
    ));
    let written = (|| -> io::Result<()> {
        let mut file = fs::File::create(&temp)?;

        if let Ok(meta) = fs::metadata(path) {
            file.set_permissions(meta.permissions())?;
        }

        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temp, path)
    })();

    if let Err(e) = written {
        // The temporary file is ours; a failed removal leaves only it.
        if let Err(removed) = fs::remove_file(&temp)
            && removed.kind() != io::ErrorKind::NotFound
        {
            log::debug!(
                "temporary file kept; path={} error={removed}",
                temp.display()
            );
        }

        return Err(e).with_context(|| format!("writing {}", path.display()));
    }

    Ok(())
}

#[cfg(test)]
#[path = "../../tests/machine_provision_kache.rs"]
mod tests;
