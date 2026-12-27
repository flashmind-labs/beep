use super::*;
use std::time::Duration;

fn saved(folder: &tempfile::TempDir, name: &str) -> PathBuf {
    let path = folder.path().join(name);
    std::fs::write(&path, "a line").expect("written");
    path
}

/// A save can end while its page has no connection, so the address lasts as the file does.
#[tokio::test(start_paused = true)]
async fn a_download_token_lasts_as_long_as_its_file() {
    let folder = tempfile::tempdir().expect("a folder");
    let downloads = Downloads::new(folder.path().to_owned());
    let (used, left) = (saved(&folder, "a.log"), saved(&folder, "b.log"));
    let token = downloads.offer(SessionId(1), &used).expect("offered");
    let unused = downloads.offer(SessionId(1), &left).expect("offered");

    tokio::time::sleep(KEPT - Duration::from_secs(1)).await;
    assert!(downloads.take(&token, SessionId(1)).is_some());

    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(downloads.take(&unused, SessionId(1)), None);
    // The removal runs off the runtime.
    while left.exists() {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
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

#[tokio::test]
async fn only_a_saved_file_is_offered() {
    let saves = tempfile::tempdir().expect("a folder");
    let elsewhere = tempfile::tempdir().expect("a folder");
    let downloads = Downloads::new(saves.path().to_owned());

    let outside = saved(&elsewhere, "a.log");
    assert_eq!(downloads.offer(SessionId(1), &outside), None);
    assert_eq!(downloads.offer(SessionId(1), saves.path()), None);
    assert!(outside.exists());
}
