use super::AppPaths;
use tempfile::TempDir;

#[test]
fn desktop_folder_names_match_legacy_tauri_identifiers() {
    assert_eq!(
        AppPaths::desktop_folder_name(false),
        "com.flashmind.beep.desktop"
    );
    assert_eq!(
        AppPaths::desktop_folder_name(true),
        "com.flashmind.beep.desktop.dev"
    );
}

#[test]
fn well_known_paths_resolve_under_data_dir() {
    let dir = TempDir::new().expect("tempdir");
    let paths = AppPaths::new(dir.path().to_path_buf()).expect("app paths");

    assert_eq!(paths.root(), dir.path());
    assert_eq!(paths.local_node_dir(), dir.path().join("node"));
    assert_eq!(paths.usage_file(), dir.path().join("usage.msgpack"));
    assert_eq!(paths.identity_key(), dir.path().join("identity.key"));
    assert_eq!(paths.state_file(), dir.path().join("state.json"));
}
