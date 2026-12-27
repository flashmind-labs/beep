use super::*;
use crate::STATE_FILE;
use crate::managed::{GitOrigin, Policy};
use crate::swap::{InstallSwap, ManageError};

fn id() -> PluginId {
    "cat-one".parse().unwrap()
}

fn write(dir: &Path, version: &str, permissions: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("beep-plugin.json"),
        format!(
            r#"{{ "id": "cat-one", "name": "Cat", "version": "{version}",
                  "permissions": [{permissions}] }}"#
        ),
    )
    .unwrap();
    std::fs::write(dir.join("main.js"), "// plugin").unwrap();
}

fn git(commit: &str) -> Origin {
    Origin::Git(GitOrigin {
        url: "https://github.com/owner/repo.git".to_owned(),
        reference: None,
        subfolder: None,
        commit: commit.parse().unwrap(),
    })
}

fn managed(root: &Path) -> Managed {
    Managed::load(root, Policy::Managed)
}

#[test]
fn an_id_installed_from_another_source_is_refused() {
    let root = tempfile::tempdir().unwrap();
    write(&root.path().join(".one"), "0.1.0", "");
    write(&root.path().join(".two"), "0.2.0", "");
    let state = managed(root.path());
    state
        .install(&root.path().join(".one"), Origin::Local)
        .unwrap();

    let refused = state.install(&root.path().join(".two"), git("aaaaaaa"));

    assert!(matches!(refused, Err(ManageError::AlreadyInstalled(found)) if found == id()));
    assert!(root.path().join(".two").is_dir());
}

#[test]
fn an_update_from_the_same_source_replaces_the_folder_and_shows_the_difference() {
    let root = tempfile::tempdir().unwrap();
    write(&root.path().join(".one"), "0.1.0", r#""ui.add""#);
    write(&root.path().join(".two"), "0.2.0", r#""sessions.read""#);
    let state = managed(root.path());
    state
        .install(&root.path().join(".one"), git("aaaaaaa"))
        .unwrap();
    state
        .update(&id(), None, |record| record.enabled = false)
        .unwrap();

    let shown = state
        .preview_install(root.path(), &root.path().join(".two"), &git("bbbbbbb"))
        .unwrap();
    assert_eq!(shown.kind, PreviewKind::Update);
    assert_eq!(shown.previous_version, Some(semver::Version::new(0, 1, 0)));
    assert_eq!(shown.added, [Permission::SessionsRead]);
    assert_eq!(shown.removed, [Permission::UiAdd]);

    state
        .install(&root.path().join(".two"), git("bbbbbbb"))
        .unwrap();

    let manifest = Manifest::read(&root.path().join("cat-one")).unwrap();
    assert_eq!(manifest.version, semver::Version::new(0, 2, 0));
    let record = state.record(&id()).unwrap();
    assert_eq!(record.approved, [Permission::SessionsRead]);
    assert!(!record.enabled, "an update keeps a plugin off");
    assert_eq!(record.origin, git("bbbbbbb"));
    assert!(!root.path().join(".old-cat-one").exists());
}

#[test]
fn a_folder_over_the_size_cap_is_refused() {
    let root = tempfile::tempdir().unwrap();
    write(root.path(), "0.1.0", "");
    std::fs::write(root.path().join("big.bin"), vec![0u8; 2048]).unwrap();

    assert!(matches!(
        check_tree(root.path(), 1024),
        Err(ManageError::TooLarge)
    ));
    assert!(check_tree(root.path(), 4096).is_ok());
}

#[cfg(unix)]
#[test]
fn a_symlink_that_leaves_the_folder_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let plugin = root.path().join("plugin");
    write(&plugin, "0.1.0", "");
    std::fs::write(root.path().join("secret.txt"), "x").unwrap();
    std::os::unix::fs::symlink("../secret.txt", plugin.join("link.txt")).unwrap();

    let refused = check_tree(&plugin, MAX_PLUGIN_BYTES);

    assert!(matches!(refused, Err(ManageError::Symlink(path)) if path == Path::new("link.txt")));
}

#[test]
fn an_interrupted_update_recovers_the_original_folder_and_record() {
    for placed_replacement in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join(".stage");
        write(&old, "0.1.0", r#""ui.add""#);
        managed(root.path()).install(&old, git("aaaaaaa")).unwrap();
        let file = root.path().join(STATE_FILE);
        let mut state: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        state["pending_install"] = serde_json::json!({"id": "cat-one", "replacing": true});
        std::fs::write(&file, serde_json::to_vec(&state).unwrap()).unwrap();

        let swap = InstallSwap::new(root.path(), &id());
        std::fs::rename(&swap.target, &swap.backup).unwrap();
        if placed_replacement {
            write(&swap.target, "0.2.0", r#""sessions.read""#);
        }

        let recovered = managed(root.path());
        recovered.recover_installs().unwrap();
        recovered.recover_installs().unwrap();

        assert_eq!(
            Manifest::read(&swap.target).unwrap().version,
            semver::Version::new(0, 1, 0)
        );
        assert_eq!(
            recovered.record(&id()).unwrap().approved,
            [Permission::UiAdd]
        );
        assert_eq!(recovered.record(&id()).unwrap().origin, git("aaaaaaa"));
        assert!(!swap.backup.exists());
    }
}
