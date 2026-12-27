use super::*;
use std::time::Duration;

fn saved(folder: &tempfile::TempDir, name: &str) -> PathBuf {
    let path = folder.path().join(name);
    std::fs::write(&path, "a line").expect("written");
    path
}

#[tokio::test(start_paused = true)]
async fn a_download_token_lasts_a_minute_and_its_file_ten() {
    let folder = tempfile::tempdir().expect("a folder");
    let downloads = Downloads::new(folder.path().to_owned());
    let path = saved(&folder, "a.log");
    let token = downloads
        .offer(SessionId(1), path.clone())
        .expect("offered");

    tokio::time::sleep(DOWNLOAD_LIFE).await;
    assert_eq!(downloads.take(&token, SessionId(1)), None);
    assert!(path.exists());

    tokio::time::sleep(KEPT).await;
    // The removal runs off the runtime.
    while path.exists() {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

#[tokio::test]
async fn only_a_saved_file_is_offered() {
    let saves = tempfile::tempdir().expect("a folder");
    let elsewhere = tempfile::tempdir().expect("a folder");
    let downloads = Downloads::new(saves.path().to_owned());

    let outside = saved(&elsewhere, "a.log");
    assert_eq!(downloads.offer(SessionId(1), outside.clone()), None);
    assert_eq!(downloads.offer(SessionId(1), saves.path().to_owned()), None);
    assert!(outside.exists());
}
