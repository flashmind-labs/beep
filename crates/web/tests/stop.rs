//! The program told to stop while it starts.
#![cfg(unix)]

use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[test]
fn a_stop_during_the_start_ends_the_program_cleanly() {
    let dir = tempfile::tempdir().expect("a folder");
    let assets = dir.path().join("assets");
    std::fs::create_dir(&assets).expect("made");
    for name in [
        "web.html",
        "login.html",
        "bridge.js",
        "login.js",
        "center.js",
    ] {
        std::fs::write(assets.join(name), name).expect("written");
    }
    let data = dir.path().join("data");
    // Nothing of whoever runs the tests: no home, no folder of their session.
    let mut server = Command::new(env!("CARGO_BIN_EXE_beep-web"))
        .env_clear()
        .envs(std::env::var_os("PATH").map(|path| ("PATH", path)))
        .env("HOME", dir.path())
        .env("XDG_CONFIG_HOME", dir.path().join("config"))
        .env("XDG_DATA_HOME", dir.path().join("share"))
        .env("XDG_CACHE_HOME", dir.path().join("cache"))
        .env("XDG_STATE_HOME", dir.path().join("state"))
        .env("XDG_RUNTIME_DIR", dir.path())
        .env("BEEP_WEB_DATA", &data)
        .env("BEEP_WEB_ASSETS", &assets)
        .env("BEEP_WEB_LISTEN", "127.0.0.1:0")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("started");
    let limit = Instant::now() + Duration::from_secs(30);
    // The folder is made as the start begins.
    while !data.exists() {
        assert!(Instant::now() < limit, "the server starts");
        std::thread::sleep(Duration::from_millis(1));
    }

    let told = Command::new("kill")
        .args(["-TERM", &server.id().to_string()])
        .status()
        .expect("told");
    assert!(told.success());
    let ended = loop {
        if let Some(status) = server.try_wait().expect("waited") {
            break status;
        }
        if Instant::now() > limit {
            server.kill().expect("killed");
            panic!("the server did not stop");
        }
        std::thread::sleep(Duration::from_millis(20));
    };

    assert!(ended.success(), "{ended}");
}
