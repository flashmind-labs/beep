//! The command line on its own, with no node running.

use beep_proto::report::Receipt;
use beep_report::{Answer, Period, read_manifest};
#[cfg(unix)]
use flate2::{Compression, write::GzEncoder};
#[cfg(unix)]
use sha2::{Digest, Sha256};
use std::{
    io::{Cursor, ErrorKind, Read, Write},
    net::TcpListener,
    process::{Command, Output, Stdio},
    thread::{self, JoinHandle},
};
use tempfile::TempDir;
use zip::ZipArchive;

/// A node folder with a key and settings, as a first `run` leaves it.
fn set_up_dir() -> TempDir {
    let dir = TempDir::new().expect("a temp folder");
    let key = iroh::SecretKey::generate();
    std::fs::write(dir.path().join("key"), key.to_bytes()).expect("the key is written");
    std::fs::write(dir.path().join("node.toml"), "name = \"build-box\"\n")
        .expect("settings are written");
    dir
}

/// A report server on a free local port, and its URL.
fn stand_in() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a free local port binds");
    let addr = listener
        .local_addr()
        .expect("a bound listener has an address");
    (listener, format!("http://{addr}"))
}

/// Answers one post with a receipt and hands back the body it read.
fn take_one(listener: TcpListener) -> JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("the report is posted");
        let mut read = Vec::new();
        let mut chunk = [0u8; 8192];
        let head_end = loop {
            let n = stream.read(&mut chunk).expect("the request reads");
            assert!(n > 0, "the request ended before its headers");
            read.extend_from_slice(&chunk[..n]);

            if let Some(at) = read.windows(4).position(|w| w == b"\r\n\r\n") {
                break at + 4;
            }
        };
        let head = String::from_utf8_lossy(&read[..head_end]).to_lowercase();
        let length: usize = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .expect("a length")
            .trim()
            .parse()
            .expect("a number");
        let mut body = read[head_end..].to_vec();

        while body.len() < length {
            let n = stream.read(&mut chunk).expect("the body reads");
            assert!(n > 0, "the body ended early");
            body.extend_from_slice(&chunk[..n]);
        }

        let reply = rmp_serde::to_vec_named(&Receipt {
            reference: "R-TEST".into(),
        })
        .expect("a receipt encodes");
        let head = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/msgpack\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            reply.len()
        );
        stream.write_all(head.as_bytes()).expect("the reply writes");
        stream.write_all(&reply).expect("the reply writes");
        body
    })
}

/// Serves the release `latest`: its pointer, its archive holding `script` as
/// the binary and the checksums, the archive's own when `right`.
#[cfg(unix)]
fn releases(latest: &'static str, script: &str, right: bool) -> String {
    let mut tarball = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    let mut header = tar::Header::new_gnu();
    header.set_size(script.len() as u64);
    header.set_mode(0o755);
    tarball
        .append_data(&mut header, "beep-node", script.as_bytes())
        .expect("the binary is packed");
    let packed = tarball
        .into_inner()
        .and_then(GzEncoder::finish)
        .expect("the archive is written");
    let sum = if right {
        hex::encode(Sha256::digest(&packed))
    } else {
        "0".repeat(64)
    };
    let (listener, url) = stand_in();
    thread::spawn(move || {
        let mut archive = String::new();

        for stream in listener.incoming() {
            let mut stream = stream.expect("a request comes");
            let mut read = Vec::new();
            let mut chunk = [0u8; 8192];

            while !read.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = stream.read(&mut chunk).expect("the request reads");
                assert!(n > 0, "the request ended before its headers");
                read.extend_from_slice(&chunk[..n]);
            }

            let head = String::from_utf8_lossy(&read);
            let path = head.split_whitespace().nth(1).expect("a path");
            let name = path.rsplit('/').next().expect("a name");
            let body = if name.ends_with(".tar.gz") {
                archive = name.to_owned();
                packed.clone()
            } else if name == "SHA256SUMS" {
                format!("{sum}  {archive}\n").into_bytes()
            } else {
                latest.as_bytes().to_vec()
            };
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).expect("the reply writes");
            stream.write_all(&body).expect("the reply writes");
        }
    });
    url
}

#[cfg(unix)]
#[test]
fn an_update_with_a_wrong_sum_keeps_the_binary_and_a_good_one_replaces_it() {
    use std::os::unix::fs::PermissionsExt;
    // Under target, not /tmp: the copy of a debug binary is large.
    let dir = TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).expect("a temp folder");
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).expect("a bin folder");
    // A copy: the update replaces the binary that runs it.
    let binary = bin.join("beep-node");
    std::fs::copy(env!("CARGO_BIN_EXE_beep-node"), &binary).expect("the binary is copied");
    let original = std::fs::read(&binary).expect("the copy reads");
    let script = "#!/bin/sh\necho the new one\n";
    let update = |url: String| {
        Command::new(&binary)
            .arg("--dir")
            .arg(dir.path().join("node"))
            .args(["update", "--now"])
            .env_clear()
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("BEEP_NODE_BASE", url)
            .env("BEEP_NODE_TEST", "1")
            // No service of the user's is found, so none is restarted.
            .env("HOME", dir.path())
            .env("XDG_CONFIG_HOME", dir.path().join("config"))
            .output()
            .expect("the update runs")
    };
    let files = || {
        std::fs::read_dir(&bin)
            .expect("the folder reads")
            .map(|entry| entry.expect("an entry").file_name())
            .collect::<Vec<_>>()
    };

    let refused = update(releases("999.0.0", script, false));
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(!refused.status.success(), "{stderr}");
    assert!(stderr.contains("checksum"), "{stderr}");
    assert!(
        std::fs::read(&binary).expect("it is still there") == original,
        "the binary changed"
    );
    assert_eq!(files(), ["beep-node"]);

    let stdout = ran(&update(releases("999.0.0", script, true)));
    assert!(stdout.contains("Installed"), "{stdout}");
    assert_eq!(std::fs::read_to_string(&binary).expect("it reads"), script);
    let mode = std::fs::metadata(&binary)
        .expect("it exists")
        .permissions()
        .mode();
    assert_eq!(mode & 0o111, 0o111);
    assert_eq!(files(), ["beep-node"]);
}

/// `beep-node report` on `dir`, sending to `url`, with a home of its own.
fn report_command(dir: &TempDir, url: &str, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_beep-node"));
    command
        .arg("--dir")
        .arg(dir.path())
        .arg("report")
        .args(args)
        .env("BEEP_REPORT_URL", url)
        .env("HOME", dir.path())
        .env("XDG_CONFIG_HOME", dir.path().join("config"));
    command
}

/// `report_command` with `stdin` typed in.
fn report(dir: &TempDir, url: &str, args: &[&str], stdin: &str) -> Output {
    typed(report_command(dir, url, args), stdin)
}

fn typed(mut command: Command, stdin: &str) -> Output {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("beep-node runs");
    child
        .stdin
        .take()
        .expect("stdin is piped")
        .write_all(stdin.as_bytes())
        .expect("stdin takes it");
    child.wait_with_output().expect("beep-node finishes")
}

fn ran(out: &Output) -> String {
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "report failed: {stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    stdout
}

#[test]
fn report_with_no_node_sends_this_machines_log() {
    let dir = set_up_dir();
    let (listener, url) = stand_in();
    let posted = take_one(listener);
    let args = ["--yes", "--message", "it froze", "--period", "hour"];
    let stdout = ran(&report(&dir, &url, &args, ""));
    assert!(stdout.contains("Sent. Reference: R-TEST"), "{stdout}");
    let body = posted.join().expect("the stand-in ran");
    let manifest = read_manifest(&body).expect("a report zip");
    assert_eq!(manifest.text, "it froze");
    assert_eq!(manifest.period, Period::Hour);
    assert_eq!(manifest.machines.len(), 1, "{:?}", manifest.machines);
    assert_eq!(manifest.machines[0].answer, Answer::Answered);
    let mut zip = ZipArchive::new(Cursor::new(body)).expect("a zip");
    let name = manifest
        .files
        .iter()
        .map(|file| file.path.clone())
        .find(|path| path.ends_with("/status.txt"))
        .expect("a status file");
    let mut status = String::new();
    zip.by_name(&name)
        .expect("the status file is in the zip")
        .read_to_string(&mut status)
        .expect("the status reads");
    assert_eq!(status, "no node runs here");
}

#[test]
fn report_without_yes_sends_nothing_on_no() {
    let dir = set_up_dir();
    let (listener, url) = stand_in();
    let stdout = ran(&report(&dir, &url, &["--message", "it froze"], "n\n"));
    assert!(stdout.contains("Send this to Beep? [y/N]"), "{stdout}");
    assert!(!stdout.contains("Reference:"), "{stdout}");
    listener
        .set_nonblocking(true)
        .expect("the listener goes nonblocking");
    assert!(
        listener
            .accept()
            .is_err_and(|e| e.kind() == ErrorKind::WouldBlock),
        "something was posted"
    );
}
