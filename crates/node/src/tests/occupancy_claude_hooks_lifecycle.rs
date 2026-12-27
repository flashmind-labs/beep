use super::*;
use std::fs;

const COMMAND: &str = "'/opt/beep/beep-node' --dir '/srv/node' hook";

#[test]
fn invalid_settings_are_left_untouched() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("settings.json");
    fs::write(&path, "{unfinished").unwrap();
    assert!(Installation::at(path.clone(), COMMAND.into()).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "{unfinished");

    fs::remove_file(&path).unwrap();
    let installation = Installation::at(path.clone(), COMMAND.into()).unwrap();
    fs::write(&path, "{edited").unwrap();
    drop(installation);
    assert_eq!(fs::read_to_string(&path).unwrap(), "{edited");
}
