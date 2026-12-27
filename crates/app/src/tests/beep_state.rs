use super::*;

/// A state file in a fresh directory of its own.
fn state_file(name: &str) -> StateFile {
    let dir = std::env::temp_dir().join(format!("beep-state-{}-{name}", std::process::id()));
    fs::create_dir_all(&dir).expect("the test directory is made");
    let path = dir.join("state.json");

    if path.exists() {
        fs::remove_file(&path).expect("an earlier run's file is removed");
    }

    StateFile::new(path)
}

#[test]
fn an_old_file_turns_the_mac_on_once() {
    // A file from before `mac_on`: its false was the old default.
    let file = state_file("old");
    fs::write(&file.0, r#"{"use_mac":false}"#).expect("the state is written");
    let mut saved = file.load();
    assert!(saved.uses_mac());
    file.save(&saved);
    assert!(file.load().uses_mac());
    // Turned off now, it stays off.
    saved.set_use_mac(false);
    file.save(&saved);
    assert!(!file.load().uses_mac());
    assert!(!file.load().use_mac);
}
