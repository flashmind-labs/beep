use super::*;

fn id() -> PluginId {
    "cat-one".parse().unwrap()
}

fn git_origin() -> Origin {
    Origin::Git(GitOrigin {
        url: "https://github.com/owner/repo.git".to_owned(),
        reference: Some("main".to_owned()),
        subfolder: Some(PathBuf::from("plugins/cat")),
        commit: "0123456789abcdef0123456789abcdef01234567".parse().unwrap(),
    })
}

#[test]
fn the_file_has_a_stable_shape() {
    let root = tempfile::tempdir().unwrap();
    let managed = Managed::load(root.path(), Policy::Managed);
    managed
        .update(&id(), None, |record| {
            record.approved = vec![Permission::UiAdd];
            record.origin = git_origin();
        })
        .unwrap();

    let text = std::fs::read_to_string(root.path().join(STATE_FILE)).unwrap();

    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&text).unwrap(),
        serde_json::json!({
            "version": 1,
            "plugins": { "cat-one": {
                "enabled": true,
                "approved": ["ui.add"],
                "origin": { "kind": "git", "url": "https://github.com/owner/repo.git",
                            "ref": "main", "subfolder": "plugins/cat",
                            "commit": "0123456789abcdef0123456789abcdef01234567" }
            } }
        })
    );
}

#[test]
fn a_failed_write_keeps_the_old_record() {
    let root = tempfile::tempdir().unwrap();
    let managed = Managed::load(root.path(), Policy::Managed);
    managed.update(&id(), None, |_| {}).unwrap();
    // A folder where the state file goes makes the rename fail.
    std::fs::remove_file(root.path().join(STATE_FILE)).unwrap();
    std::fs::create_dir(root.path().join(STATE_FILE)).unwrap();

    let result = managed.update(&id(), None, |record| record.enabled = false);

    assert!(result.is_err());
    assert!(managed.record(&id()).unwrap().enabled);
    assert!(!root.path().join(".plugins.json.tmp").exists());
}

#[test]
fn a_corrupt_file_reads_as_empty_and_is_replaced_by_the_next_write() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join(STATE_FILE), "{ not json").unwrap();

    let managed = Managed::load(root.path(), Policy::Managed);
    assert!(managed.record(&id()).is_none());
    managed.update(&id(), None, |_| {}).unwrap();

    let again = Managed::load(root.path(), Policy::Managed);
    assert!(again.record(&id()).is_some());
}
