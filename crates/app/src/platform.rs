//! What a command line tool needs on this computer, and the folder saved files go to.

#[cfg(not(target_os = "ios"))]
use crate::beep::state::Prefs;
use crate::{App, HostEvent, OpenTarget, error::Result};
use std::path::PathBuf;

/// Opens a file or folder with what the user's computer uses for it.
pub fn open(app: &App, path: PathBuf) -> Result<()> {
    app.ask(|answer| HostEvent::Open {
        view: None,
        target: OpenTarget::File(path),
        answer,
    })
}

/// Keeps a background tool such as `gh` or `git` from opening a console
/// window on Windows, where a GUI app's console child gets one unless told
/// otherwise. Interactive terminals use their PTY instead.
pub fn no_console(command: &mut tokio::process::Command) -> &mut tokio::process::Command {
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

/// `CREATE_NO_WINDOW` from `winbase.h`.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Where a saved file goes: the folder picked in Settings, or Downloads
/// when none is or it is gone. On an iPhone, the app's Documents folder,
/// which the Files app shows under "On My iPhone".
pub fn saves_dir(app: &App) -> Result<PathBuf> {
    let folder = save_folder(app)?;
    // A host may name a new folder for each save.
    std::fs::create_dir_all(&folder).map_err(anyhow::Error::from)?;

    Ok(folder)
}

/// Where the next save would go, without making anything.
pub fn save_folder(app: &App) -> Result<PathBuf> {
    #[cfg(target_os = "ios")]
    {
        Ok(app.dirs().home.join("Documents"))
    }
    #[cfg(not(target_os = "ios"))]
    {
        let picked = app
            .try_state::<Prefs>()
            .and_then(|prefs| prefs.save_folder())
            .filter(|folder| folder.is_dir());

        match picked {
            Some(folder) => Ok(folder),
            None => (app.facts().downloads)()
                .ok_or_else(|| anyhow::anyhow!("this computer has no Downloads folder").into()),
        }
    }
}
