use super::*;

const ID: &str = "0f3c2a9e-1111-4222-8333-944455556666";
const OTHER: &str = "7a1b2c3d-4e5f-4a6b-8c7d-8e9f0a1b2c3d";
static SEEN_ID: std::sync::LazyLock<SessionId> = std::sync::LazyLock::new(|| SessionId::from(ID));

fn seen(modified: SystemTime, newest: bool) -> Seen<'static> {
    Seen {
        id: &SEEN_ID,
        folder: "-srv-project",
        modified,
        newest_in_folder: newest,
    }
}

fn process(pid: u32, cwd: &str) -> Process {
    Process {
        pid,
        cwd: Some(PathBuf::from(cwd)),
        session: None,
    }
}

#[test]
fn a_process_in_the_folder_runs_its_newest_session_only() {
    let now = SystemTime::now();
    let old = now - Duration::from_secs(3600);
    let snapshot = Snapshot {
        processes: vec![process(7, "/srv/project")],
        ..Snapshot::default()
    };
    assert_eq!(
        presence(&seen(old, true), &snapshot, now),
        Found {
            presence: Presence::Running,
            pid: Some(7)
        }
    );
    assert_eq!(
        presence(&seen(old, false), &snapshot, now).presence,
        Presence::Stopped
    );
    // A process whose pid file names another session is not this one.
    let claimed = Snapshot {
        pid_files: vec![PidFile {
            pid: 7,
            session_id: OTHER.into(),
            status: None,
        }],
        ..snapshot
    };
    assert_eq!(
        presence(&seen(old, true), &claimed, now).presence,
        Presence::Stopped
    );
}
