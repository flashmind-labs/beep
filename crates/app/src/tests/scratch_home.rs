//! A test that starts a node or a shell writes under `HOME`: agent settings, skills, shell
//! history. `HOME` is one per process, so each test binary that does takes this file in, and
//! gets a home of its own before `main`, while no other thread reads the environment.
//!
//! It is no part of `test-support`: that also reaches the programs a test runs, which get their
//! home from the test.

use std::{env, fs, path::PathBuf};

/// Name a folder of the real user's that is read before `HOME`, or say where their shell
/// writes.
const UNSET: &[&str] = &[
    "ANDROID_AVD_HOME",
    "ANDROID_USER_HOME",
    "BEEP_PRESENCE_FILE",
    "CARGO_HOME",
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
    "DBUS_SESSION_BUS_ADDRESS",
    "DOCKER_CONFIG",
    "FLASHMIND_HOME",
    "HISTFILE",
    "OPENCODE_DB",
    "PI_CODING_AGENT_SESSION_DIR",
    "ZDOTDIR",
];

fn folder() -> PathBuf {
    env::temp_dir().join(format!("beep-test-home-{}", std::process::id()))
}

#[ctor::ctor(unsafe)]
fn scratch_home() {
    let home = folder();
    let folders = [
        ("HOME", home.clone()),
        ("USERPROFILE", home.clone()),
        ("XDG_CACHE_HOME", home.join(".cache")),
        ("XDG_CONFIG_HOME", home.join(".config")),
        ("XDG_DATA_HOME", home.join(".local/share")),
        ("XDG_RUNTIME_DIR", home.join("run")),
        ("XDG_STATE_HOME", home.join(".local/state")),
    ];

    for (_, folder) in &folders {
        fs::create_dir_all(folder).expect("a scratch home is made");
    }

    #[cfg(unix)]
    fs::set_permissions(
        home.join("run"),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .expect("the runtime folder is closed");

    // SAFETY: this runs before `main`, on the only thread there is.
    unsafe {
        for (name, folder) in folders {
            env::set_var(name, folder);
        }

        for name in UNSET {
            env::remove_var(name);
        }
    }
}

#[dtor::dtor(unsafe)]
fn remove_scratch_home() {
    // What a process the tests left writes after this stays in the temp folder.
    let _ = fs::remove_dir_all(folder());
}
