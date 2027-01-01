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

#[test]
fn an_extra_accounts_chats_are_read_in_place() {
    let home = tempfile::tempdir().expect("a folder");
    let own = home.path().join("claude");
    let accounts = home.path().join("profiles");
    let account = accounts.join("776f726b");
    let line = concat!(
        r#"{"type":"user","cwd":"/srv/project","timestamp":"2027-01-01T00:00:00Z","#,
        r#""message":{"role":"user","content":"hello"}}"#,
        "\n",
    );

    // The own chat is the folder's newest, so an unclaimed `claude` there would be taken for
    // its runner.
    let now = SystemTime::now();
    let written = |path: &std::path::Path, age: u64| {
        std::fs::File::options()
            .write(true)
            .open(path)
            .and_then(|file| file.set_modified(now - Duration::from_secs(age)))
            .expect("its time");
    };
    for (root, id, age) in [(&own, ID, 0), (&account, OTHER, 60)] {
        let folder = root.join("projects/-srv-project");
        std::fs::create_dir_all(&folder).expect("the folder");
        let path = folder.join(format!("{id}.jsonl"));
        std::fs::write(&path, line).expect("the transcript");
        written(&path, age);
    }
    // A `claude` of the account, in the folder both ran in.
    std::fs::create_dir_all(account.join("sessions")).expect("the folder");
    std::fs::write(
        account.join("sessions/7.json"),
        format!(r#"{{"pid":7,"sessionId":"{OTHER}","status":"busy"}}"#),
    )
    .expect("the pid file");
    crate::logs::claude_dir::set_accounts(accounts);

    let store = Store::in_root(&own).expect("a store");
    let snapshot = Snapshot::of(&store, vec![process(7, "/srv/project")], HashMap::new());
    let listed = list(&store, &snapshot, 10, None).expect("listed");
    let presences: HashMap<&str, Presence> = listed
        .iter()
        .map(|session| (session.id.as_ref(), session.presence))
        .collect();

    assert_eq!(presences[OTHER], Presence::Working);
    assert_ne!(
        presences[ID],
        Presence::Running,
        "not the account's process"
    );
    assert!(
        store
            .find(&OTHER.into())
            .is_some_and(|path| path.starts_with(&account))
    );

    // Opened alone, without a pid file, the account's older chat leaves the folder's `claude`
    // to the newer one: deleting it must not end that process.
    let unclaimed = Snapshot {
        processes: vec![process(8, "/srv/project")],
        ..Snapshot::default()
    };
    let open_other = || list(&store, &unclaimed, 1, Some(&OTHER.into())).expect("listed");
    let own_chat = own.join(format!("projects/-srv-project/{ID}.jsonl"));
    written(&own_chat, 120);
    assert_eq!(open_other()[0].pid, Some(8), "the folder's newest now");
    // Written again, which leaves its folder unchanged.
    written(&own_chat, 0);
    assert_eq!(open_other()[0].pid, None);
}
