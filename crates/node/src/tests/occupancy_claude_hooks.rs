use super::*;

const COMMAND: &str = "'/opt/beep/beep-node' --dir '/srv/node' hook";

#[test]
fn install_adds_each_event_once_and_keeps_other_hooks() {
    let mut settings = json!({
        "model": "opus",
        "hooks": {
            "Stop": [{ "hooks": [{ "type": "command", "command": "say done" }] }]
        }
    });
    let names: Vec<&str> = EVENTS.iter().map(|&(event, _)| event).collect();
    assert_eq!(add(&mut settings, COMMAND).unwrap(), names);
    assert!(add(&mut settings, COMMAND).unwrap().is_empty());
    assert_eq!(settings["hooks"]["Stop"].as_array().unwrap().len(), 2);
    assert_eq!(settings["model"], "opus");
    assert_eq!(installed(&settings), names);
    // An older install's background Stop hook becomes one Claude Code
    // waits for.
    settings["hooks"]["Stop"][1]["hooks"][0] = handler(COMMAND, false);
    assert_eq!(add(&mut settings, COMMAND).unwrap(), ["Stop"]);
    assert_eq!(
        settings["hooks"]["Stop"][1]["hooks"][0],
        handler(COMMAND, true)
    );
    assert_eq!(remove_matching(&mut settings, is_ours), EVENTS.len());
    assert_eq!(
        settings,
        json!({
            "model": "opus",
            "hooks": {
                "Stop": [{ "hooks": [{ "type": "command", "command": "say done" }] }]
            }
        })
    );
    let mut empty = Value::Null;
    add(&mut empty, COMMAND).unwrap();
    remove_matching(&mut empty, is_ours);
    assert_eq!(empty, json!({}));
}

#[test]
fn settings_of_the_wrong_shape_are_refused() {
    assert!(add(&mut json!([1]), COMMAND).is_err());
    assert!(add(&mut json!({ "hooks": { "Stop": {} } }), COMMAND).is_err());
}

#[test]
fn the_command_quotes_its_paths() {
    assert_eq!(
        hook_command(Path::new("/opt/it's/beep-node"), Path::new("/srv/node")),
        r"'/opt/it'\''s/beep-node' --dir '/srv/node' hook"
    );
    assert!(is_ours(
        &json!({ "command": hook_command(Path::new("/opt/beep-node"), Path::new("/x")) })
    ));
}

#[cfg(unix)]
#[test]
fn install_keeps_a_linked_settings_file_and_its_mode() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("dotfiles.json");
    let link = dir.path().join("settings.json");
    fs::write(&real, "{}").unwrap();
    fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();

    install(&link, "beep-node hook").unwrap();

    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert!(
        fs::read_to_string(&real)
            .unwrap()
            .contains("beep-node hook")
    );
    let mode = fs::metadata(&real).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}
