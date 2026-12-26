use super::{
    Target, UpdateError, UpdateOutcome, Version, aside, listed_sha256, replace, run_with,
    swap_aside, unpack, verify,
};
use flate2::{Compression, write::GzEncoder};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{Cursor, Write},
    sync::Arc,
};
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

fn make_tar_gz(name: &str, body: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    {
        let mut builder = tar::Builder::new(&mut encoder);
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        builder.append_data(&mut header, name, body).unwrap();
        builder.finish().unwrap();
    }
    encoder.finish().unwrap()
}

fn make_zip(name: &str, body: &[u8]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        writer
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(body).unwrap();
        writer.finish().unwrap();
    }
    cursor.into_inner()
}

async fn serve_files(files: HashMap<String, Vec<u8>>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let files = Arc::new(files);
    let task = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let files = files.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let Ok(n) = stream.read(&mut buf).await else {
                    return;
                };
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/");
                if let Some(body) = files.get(path) {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes()).await;
                    let _ = stream.write_all(body).await;
                } else {
                    let _ = stream
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                }
                let _ = stream.shutdown().await;
            });
        }
    });
    (format!("http://{addr}"), task)
}

#[test]
fn version_compares_numerically_and_strips_v_prefix() {
    let v1: Version = "v0.1.9".parse().unwrap();
    let v2: Version = "0.1.10".parse().unwrap();
    let v3: Version = "0.2".parse().unwrap();
    let v4: Version = "0.2.0".parse().unwrap();
    assert!(v1 < v2);
    assert!(v2 < v3);
    assert_eq!(v3, v4);
    assert_eq!(v1.to_string(), "0.1.9");
    assert!("".parse::<Version>().is_err());
    assert!("0.2.beta".parse::<Version>().is_err());
}

#[test]
fn target_archives_and_unpacking_work_for_tar_gz_and_zip() {
    let ver: Version = "0.2.1".parse().unwrap();
    assert_eq!(
        Target::LinuxX86_64.archive(&ver),
        "beep-companion-0.2.1-x86_64-unknown-linux-musl.tar.gz"
    );
    assert_eq!(
        Target::WindowsX86_64.archive(&ver),
        "beep-companion-0.2.1-x86_64-pc-windows-msvc.zip"
    );

    let tgz = make_tar_gz("beep-companion", b"linux-bin");
    let digest = hex::encode(Sha256::digest(&tgz));
    let sums = format!("{digest}  beep-companion-0.2.1-x86_64-unknown-linux-musl.tar.gz\n");
    assert_eq!(
        listed_sha256(
            &sums,
            "beep-companion-0.2.1-x86_64-unknown-linux-musl.tar.gz"
        ),
        Some(digest.as_str())
    );
    verify(
        "beep-companion-0.2.1-x86_64-unknown-linux-musl.tar.gz",
        &tgz,
        &sums,
    )
    .unwrap();
    assert_eq!(
        unpack(Target::LinuxX86_64, "archive.tar.gz", &tgz).unwrap(),
        b"linux-bin"
    );

    let zipped = make_zip("beep-companion.exe", b"win-bin");
    assert_eq!(
        unpack(Target::WindowsX86_64, "archive.zip", &zipped).unwrap(),
        b"win-bin"
    );
}

#[test]
fn replace_and_swap_aside_preserve_contents_and_recover() {
    let dir = TempDir::new().unwrap();
    let exe = dir.path().join("beep-companion");
    fs::write(&exe, b"old-binary").unwrap();
    replace(&exe, b"new-binary").unwrap();
    assert_eq!(fs::read(&exe).unwrap(), b"new-binary");

    let fresh = dir.path().join(".beep-companion.new");
    fs::write(&fresh, b"third-binary").unwrap();
    let old = aside(&exe);
    swap_aside(&exe, &fresh, &old).unwrap();
    assert_eq!(fs::read(&exe).unwrap(), b"third-binary");
    assert_eq!(fs::read(&old).unwrap(), b"new-binary");
}

#[tokio::test]
async fn run_with_checks_verifies_and_replaces_binary() {
    let target = Target::LinuxX86_64;
    let next: Version = "0.2.1".parse().unwrap();
    let current: Version = "0.2.0".parse().unwrap();
    let archive = target.archive(&next);
    let packed = make_tar_gz("beep-companion", b"fresh-0.2.1-binary");
    let sum = hex::encode(Sha256::digest(&packed));

    let mut files = HashMap::new();
    files.insert("/latest.txt".into(), b"0.2.1\n".to_vec());
    files.insert(format!("/0.2.1/{archive}"), packed);
    files.insert(
        "/0.2.1/SHA256SUMS".into(),
        format!("{sum}  {archive}\n").into_bytes(),
    );

    let (base, server) = serve_files(files).await;
    let dir = TempDir::new().unwrap();
    let exe = dir.path().join("beep-companion");
    fs::write(&exe, b"old-0.2.0-binary").unwrap();

    // --check reports Available without touching the binary.
    let checked = run_with(&base, &current, None, target, &exe, true)
        .await
        .unwrap();
    assert_eq!(
        checked,
        UpdateOutcome::Available {
            current: "0.2.0".into(),
            latest: "0.2.1".into(),
        }
    );
    assert_eq!(fs::read(&exe).unwrap(), b"old-0.2.0-binary");

    // Full update verifies checksum and replaces the binary.
    let updated = run_with(&base, &current, None, target, &exe, false)
        .await
        .unwrap();
    assert_eq!(
        updated,
        UpdateOutcome::Updated {
            current: "0.2.0".into(),
            latest: "0.2.1".into(),
            path: exe.clone(),
        }
    );
    assert_eq!(fs::read(&exe).unwrap(), b"fresh-0.2.1-binary");

    // Already on 0.2.1 reports UpToDate.
    let same = run_with(&base, &next, None, target, &exe, false)
        .await
        .unwrap();
    assert_eq!(
        same,
        UpdateOutcome::UpToDate {
            current: "0.2.1".into(),
            latest: "0.2.1".into(),
        }
    );

    // Newer local build reports Ahead.
    let newer: Version = "0.3.0".parse().unwrap();
    let ahead = run_with(&base, &newer, None, target, &exe, false)
        .await
        .unwrap();
    assert_eq!(
        ahead,
        UpdateOutcome::Ahead {
            current: "0.3.0".into(),
            latest: "0.2.1".into(),
        }
    );

    server.abort();
}

#[tokio::test]
async fn run_with_rejects_bad_checksum_without_modifying_binary() {
    let target = Target::LinuxX86_64;
    let next: Version = "0.2.1".parse().unwrap();
    let current: Version = "0.2.0".parse().unwrap();
    let archive = target.archive(&next);
    let packed = make_tar_gz("beep-companion", b"tampered");

    let mut files = HashMap::new();
    files.insert("/latest.txt".into(), b"0.2.1\n".to_vec());
    files.insert(format!("/0.2.1/{archive}"), packed);
    files.insert(
        "/0.2.1/SHA256SUMS".into(),
        format!("{}  {archive}\n", "0".repeat(64)).into_bytes(),
    );

    let (base, server) = serve_files(files).await;
    let dir = TempDir::new().unwrap();
    let exe = dir.path().join("beep-companion");
    fs::write(&exe, b"original-binary").unwrap();

    let err = run_with(&base, &current, None, target, &exe, false)
        .await
        .unwrap_err();
    assert!(matches!(err, UpdateError::Checksum { .. }), "{err}");
    assert_eq!(fs::read(&exe).unwrap(), b"original-binary");

    server.abort();
}
