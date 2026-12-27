use super::*;

#[test]
fn settings_without_a_key_are_never_replaced() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    State::load_or_start(dir, "box").unwrap();
    let settings = fs::read_to_string(dir.join(SETTINGS_FILE)).unwrap();
    fs::remove_file(dir.join(KEY_FILE)).unwrap();
    assert!(State::load_or_start(dir, "other").is_err());
    assert_eq!(
        fs::read_to_string(dir.join(SETTINGS_FILE)).unwrap(),
        settings
    );
    assert!(!dir.join(KEY_FILE).exists());
}

/// A node.toml from a node that was linked to a server, or that still
/// has `webhook_listen` (#339), loads; saving drops what is gone.
#[test]
fn old_settings_load_and_saving_drops_them() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    State::load_or_start(dir, "box").unwrap();
    let path = dir.join(SETTINGS_FILE);
    let old = fs::read_to_string(&path).unwrap()
        + "server = \"abc\"\nwebhook_listen = \"[fd00::12]:7480\"\n";
    fs::write(&path, old).unwrap();
    assert_eq!(State::load(dir).unwrap().name, "box");
    save_search(dir, &Search::from("~")).unwrap();
    let saved = fs::read_to_string(&path).unwrap();
    assert!(!saved.contains("webhook_listen"), "{saved}");
    assert!(!saved.contains("server"), "{saved}");
}
