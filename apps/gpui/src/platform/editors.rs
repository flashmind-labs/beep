//! The code editors installed on this computer, for a project's "Open in".

use anyhow::{Context as _, Result, bail};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
};

/// An editor a checkout can open in, in the order the page prefers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Editor {
    Zed,
    VsCode,
    Cursor,
}

impl Editor {
    const ALL: [Self; 3] = [Self::Zed, Self::VsCode, Self::Cursor];

    pub fn name(self) -> &'static str {
        match self {
            Self::Zed => "Zed",
            Self::VsCode => "VS Code",
            Self::Cursor => "Cursor",
        }
    }

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn bundles(self) -> &'static [&'static str] {
        match self {
            Self::Zed => &["Zed.app", "Zed Preview.app"],
            Self::VsCode => &["Visual Studio Code.app"],
            Self::Cursor => &["Cursor.app"],
        }
    }

    fn cli(self) -> &'static str {
        match self {
            Self::Zed => "zed",
            Self::VsCode => "code",
            Self::Cursor => "cursor",
        }
    }
}

/// How a found editor opens a folder.
enum Launch {
    /// `open -a <bundle> <folder>`.
    App(PathBuf),
    /// `<cli> <folder>`.
    Cli(PathBuf),
}

static FOUND: OnceLock<Vec<(Editor, Launch)>> = OnceLock::new();

/// Looks the editors up, once per run. It reads the disk, so call it off the UI thread.
pub fn find() {
    FOUND.get_or_init(|| {
        Editor::ALL
            .into_iter()
            .filter_map(|editor| {
                let launch = app(editor)
                    .map(Launch::App)
                    .or_else(|| which::which(editor.cli()).ok().map(Launch::Cli))?;
                Some((editor, launch))
            })
            .collect()
    });
}

/// The editors found here, preferred first; empty until [`find`] has run.
pub fn installed() -> Vec<Editor> {
    FOUND
        .get()
        .into_iter()
        .flatten()
        .map(|(editor, _)| *editor)
        .collect()
}

/// The editor's bundle in /Applications or ~/Applications.
#[cfg(target_os = "macos")]
fn app(editor: Editor) -> Option<PathBuf> {
    let mut dirs = vec![PathBuf::from("/Applications")];
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(Path::new(&home).join("Applications"));
    }

    editor
        .bundles()
        .iter()
        .flat_map(|bundle| dirs.iter().map(move |dir| dir.join(bundle)))
        .find(|path| path.is_dir())
}

#[cfg(not(target_os = "macos"))]
fn app(_: Editor) -> Option<PathBuf> {
    None
}

/// Opens `folder` in `editor`. It waits for the launcher, so call it off the UI thread.
pub fn open_in(editor: Editor, folder: &Path) -> Result<()> {
    if !folder.is_absolute() || !folder.is_dir() {
        bail!("{} is not a folder on this computer", folder.display());
    }
    let (_, launch) = FOUND
        .get()
        .into_iter()
        .flatten()
        .find(|(found, _)| *found == editor)
        .with_context(|| format!("{} is not installed", editor.name()))?;

    match launch {
        Launch::App(bundle) => run(Command::new("open").arg("-a").arg(bundle).arg(folder)),
        // A CLI may run for the editor's lifetime rather than just launch it.
        Launch::Cli(cli) => {
            let mut child = Command::new(cli)
                .arg(folder)
                .spawn()
                .context("Could not start the editor")?;
            std::thread::spawn(move || child.wait());
            Ok(())
        }
    }
}

fn run(command: &mut Command) -> Result<()> {
    let output = command.output().context("Could not start the editor")?;
    if output.status.success() {
        return Ok(());
    }

    let detail = String::from_utf8_lossy(&output.stderr);
    match detail.trim() {
        "" => bail!("The editor launcher exited with {}", output.status),
        detail => bail!("{detail}"),
    }
}

#[cfg(all(test, unix))]
#[path = "../tests/editors.rs"]
mod tests;
