use super::*;

fn parse(json: &str) -> Saved {
    serde_json::from_str(json).expect("the state parses")
}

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
fn zoom_stays_in_range() {
    assert_eq!(parse("{}").zoom.percent(), 100);
    assert_eq!(parse(r#"{"zoom":130}"#).zoom.percent(), 130);
    assert_eq!(parse(r#"{"zoom":900}"#).zoom.percent(), 200);
    assert_eq!(Zoom::new(10).percent(), 70);
}

#[test]
fn a_fresh_install_uses_the_mac() {
    let file = state_file("fresh");
    assert!(file.load().uses_mac());
    file.save(&file.load());
    assert!(file.load().uses_mac());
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

#[test]
fn a_switch_set_in_this_version_keeps_its_value() {
    let file = state_file("saved");
    fs::write(&file.0, r#"{"use_mac":true,"mac_on":false}"#).expect("the state is written");
    assert!(!file.load().uses_mac());
    fs::write(&file.0, r#"{"use_mac":false,"mac_on":true}"#).expect("the state is written");
    assert!(file.load().uses_mac());
}
