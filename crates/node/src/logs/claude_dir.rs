//! Where Claude Code keeps its files, and how it names a folder's sessions.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// Where the desktop keeps the extra accounts' config folders, in its data folder.
pub(crate) const ACCOUNTS_FOLDER: &str = "profiles/claude";

/// The folder that holds each extra account's config folder. The owner of account profiles
/// sets it once; a machine without profiles never does.
static ACCOUNTS: OnceLock<PathBuf> = OnceLock::new();

#[cfg(any(target_os = "macos", test))]
pub(crate) fn set_accounts(folder: PathBuf) {
    if ACCOUNTS.set(folder).is_err() {
        log::warn!("the folder of Claude accounts was set twice");
    }
}

pub(crate) fn accounts() -> Option<&'static Path> {
    ACCOUNTS.get().map(PathBuf::as_path)
}

/// The config folder of each extra account, signed out ones too: their chats stay history.
/// In order of folder name. Their files are read in place: linked into the default folder,
/// Claude Code would delete them by another account's retention setting.
pub(crate) fn account_dirs() -> Vec<PathBuf> {
    let Some(entries) = accounts().and_then(|folder| std::fs::read_dir(folder).ok()) else {
        return Vec::new();
    };
    let mut dirs: Vec<_> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect();
    dirs.sort();
    dirs
}

/// The transcripts folder that keeps `session`, run in `cwd`: Claude Code's own, else the extra
/// account's that has it. Its own when none has.
pub(crate) fn projects_keeping(cwd: &Path, session: &str) -> Option<PathBuf> {
    let own = config_dir()?.join("projects");
    let kept = Path::new(&slug(cwd)).join(format!("{session}.jsonl"));
    std::iter::once(own.clone())
        .chain(account_dirs().into_iter().map(|dir| dir.join("projects")))
        .find(|projects| projects.join(&kept).is_file())
        .or(Some(own))
}

/// Claude Code's own folder: `~/.claude`, unless `CLAUDE_CONFIG_DIR` says
/// otherwise. `None` without a home folder.
pub(crate) fn config_dir() -> Option<PathBuf> {
    config_dir_in(std::env::var_os("CLAUDE_CONFIG_DIR"), dirs::home_dir())
}

fn config_dir_in(set: Option<OsString>, home: Option<PathBuf>) -> Option<PathBuf> {
    match set {
        Some(dir) if !dir.is_empty() => Some(PathBuf::from(dir)),
        _ => home.map(|home| home.join(".claude")),
    }
}

/// The folder of Claude Code's transcripts here, when it has one:
/// `<config>/projects/<folder>/<session>.jsonl`, a subagent's in
/// `<session>/subagents/`.
pub(crate) fn projects_dir() -> Option<PathBuf> {
    Some(config_dir()?.join("projects")).filter(|projects| projects.is_dir())
}

/// The folder name Claude Code files a folder's sessions under: every
/// character other than a letter or digit becomes `-`.
pub(crate) fn slug(folder: &Path) -> String {
    folder
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}
