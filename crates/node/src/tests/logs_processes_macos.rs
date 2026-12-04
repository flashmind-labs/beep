use super::*;
use std::process::Command as StdCommand;

fn pack_procargs(argc: libc::c_int, exec_path: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut raw = Vec::new();
    raw.extend_from_slice(&argc.to_ne_bytes());
    raw.extend_from_slice(exec_path);
    raw.push(0);
    let align = size_of::<usize>();
    let exec_len = exec_path.len() + 1;
    let padded = (exec_len + align - 1) & !(align - 1);
    raw.resize(ARGC_BYTES + padded, 0);
    raw.extend_from_slice(payload);
    raw
}

#[test]
fn procargs_stops_at_argc_before_environment() {
    let raw = pack_procargs(
        3,
        b"/usr/bin/git",
        b"git\0status\0--short\0GITHUB_TOKEN=secret\0",
    );
    assert_eq!(parse_procargs(&raw).as_deref(), Some("git status --short"));
}

#[test]
fn procargs_keeps_empty_leading_arg_out_of_environment() {
    let raw = pack_procargs(2, b"/bin/sleep", b"\x002\0CANARY_ENV=secret\0");
    assert_eq!(parse_procargs(&raw).as_deref(), Some("2"));
}

#[tokio::test]
async fn snapshot_reads_spawned_child_arguments_and_tracks_exit() {
    let mut child = StdCommand::new("/bin/sleep")
        .arg("30")
        .spawn()
        .expect("spawn sleep");
    let pid = child.id();
    let table = snapshot().await.expect("process snapshot");
    let entry = table.get(&pid).expect("child in process snapshot").clone();

    assert_eq!(entry.parent, std::process::id());
    assert!(
        entry.command.contains("sleep 30"),
        "unexpected command: {}",
        entry.command
    );
    assert!(alive(&entry));

    let _ = child.kill();
    let _ = child.wait();
    assert!(!alive(&entry));
}
