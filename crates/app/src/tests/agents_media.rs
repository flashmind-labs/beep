use super::*;
use std::{collections::VecDeque, future::ready};
use tempfile::TempDir;

fn chunk(size: u64, data: &[u8]) -> AgentFileChunk {
    AgentFileChunk {
        size,
        mime: "application/octet-stream".into(),
        data: data.to_vec(),
    }
}

#[tokio::test]
async fn invalid_chunks_leave_no_partial_file_or_changed_destination() {
    let dir = TempDir::new().unwrap();
    let to = dir.path().join("saved.bin");
    tokio::fs::write(&to, b"keep").await.unwrap();
    let oversized = AgentFileChunk {
        size: (AGENT_FILE_CHUNK + 1) as u64,
        mime: "application/octet-stream".into(),
        data: vec![0; AGENT_FILE_CHUNK + 1],
    };

    for chunks in [
        vec![chunk(2, b"a"), chunk(2, b"")],
        vec![chunk(3, b"a"), chunk(2, b"b")],
        vec![chunk(1, b"ab")],
        vec![oversized],
    ] {
        let mut chunks = VecDeque::from(chunks);
        let result = download_file(dir.path(), |_| ready(Ok(chunks.pop_front().unwrap()))).await;
        assert!(matches!(result, Err(DesktopError::BadRequest(_))));
        assert_eq!(tokio::fs::read(&to).await.unwrap(), b"keep");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

fn open_copy(dir: &Path, id: u64, size: u64, age: Duration, now: SystemTime) -> PathBuf {
    let path = dir.join(format!("{id:016x}-copy.bin"));
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(size).unwrap();
    file.set_modified(now.checked_sub(age).unwrap()).unwrap();
    path
}

#[cfg(unix)]
#[tokio::test]
async fn sweeps_never_follow_file_or_directory_symlinks() {
    let dir = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    let now = SystemTime::UNIX_EPOCH + KEEP * 10;
    let foreign = open_copy(outside.path(), 1, 3, KEEP + Duration::from_secs(1), now);
    let linked_file = dir.path().join("0000000000000002-linked.bin");
    std::os::unix::fs::symlink(&foreign, &linked_file).unwrap();

    prune_open_files(dir.path(), None, now, 0).await.unwrap();
    assert!(foreign.exists());
    assert!(
        std::fs::symlink_metadata(&linked_file)
            .unwrap()
            .file_type()
            .is_symlink()
    );

    let linked_dir = dir.path().join("linked-directory");
    std::os::unix::fs::symlink(outside.path(), &linked_dir).unwrap();
    prune_open_files(&linked_dir, None, now, 0).await.unwrap();
    assert!(foreign.exists());
}
