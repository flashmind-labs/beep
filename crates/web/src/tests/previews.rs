use super::*;

fn saved(folder: &tempfile::TempDir, name: &str) -> PathBuf {
    let path = folder.path().join(name);
    std::fs::write(&path, "a line").expect("written");
    path
}

#[cfg(unix)]
#[tokio::test]
async fn what_leads_out_of_the_saves_folder_is_not_offered() {
    let root = tempfile::tempdir().expect("a folder");
    let saves = root.path().join("saves");
    std::fs::create_dir(&saves).expect("made");
    let outside = saved(&root, "secret");
    let downloads = Downloads::new(saves.clone());
    let link = saves.join("link");
    std::os::unix::fs::symlink(&outside, &link).expect("linked");

    assert_eq!(downloads.offer(SessionId(1), &link), None);
    assert_eq!(
        downloads.offer(SessionId(1), &saves.join("../secret")),
        None
    );
    assert!(outside.exists());
}
