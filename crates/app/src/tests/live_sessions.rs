//! Two desktops on one mesh, each with its own node. A session on one shows on the other as it
//! happens, with no action in the app that shows it.

use super::*;
use crate::{
    events::FnSink,
    notes::{NoteKind, NoteTarget},
    state::StartSessionRequest,
};
use iroh_tickets::Ticket;
use std::{fs, os::unix::fs::PermissionsExt, process::Command};
use tempfile::TempDir;

/// How long one step may take, with two nodes starting in this process.
const LIMIT: Duration = Duration::from_secs(60);

/// A `codex-acp` that streams two pieces of text a turn and ends the turn when the file `go`
/// appears beside it.
const AGENT: &str = r#"#!/usr/bin/env python3
import json, os, sys, time
here = os.path.dirname(os.path.abspath(__file__))
def say(message):
    print(json.dumps({"jsonrpc": "2.0", **message}), flush=True)
def text(session, words):
    say({"method": "session/update", "params": {"sessionId": session, "update": {
        "sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": words}}}})
for line in sys.stdin:
    call = json.loads(line)
    method, params = call.get("method"), call.get("params") or {}
    result = {}
    if method == "initialize":
        result = {"protocolVersion": 1, "agentCapabilities": {"loadSession": True}, "authMethods": []}
    elif method == "session/new":
        result = {"sessionId": "agent-%d" % os.getpid()}
    elif method == "session/prompt":
        session = params["sessionId"]
        text(session, "First half")
        go = os.path.join(here, "go")
        while not os.path.exists(go):
            time.sleep(0.02)
        os.remove(go)
        text(session, ", second half")
        result = {"stopReason": "end_turn"}
    if "id" in call and method:
        say({"id": call["id"], "result": result})
"#;

struct Desktop {
    app: ControllerHandle,
    changed: Arc<Notify>,
    _dir: TempDir,
}

impl Desktop {
    fn start() -> Self {
        let dir = TempDir::new().expect("a folder");
        let changed = Arc::new(Notify::new());
        let told = Arc::clone(&changed);
        let app = AppController::start(
            AppPaths::new(dir.path().to_path_buf()).expect("paths"),
            Arc::new(FnSink(move |_| told.notify_waiters())),
            tokio::runtime::Handle::current(),
        )
        .expect("the app starts");

        Self {
            app,
            changed,
            _dir: dir,
        }
    }

    /// What `look` finds, read again only when the app says something changed.
    async fn until<T>(&self, what: &str, look: impl Fn(&AppController) -> Option<T>) -> T {
        timeout(LIMIT, async {
            loop {
                let mut changed = std::pin::pin!(self.changed.notified());
                changed.as_mut().enable();
                if let Some(found) = look(&self.app) {
                    return found;
                }
                changed.await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "never saw {what}; sessions {:?}, open {:?}",
                self.app.sessions(),
                self.app.open_session()
            )
        })
    }

    async fn unpaired(&self) {
        self.until("an unpaired app", |app| {
            (app.banner() == MeshBanner::Unpaired).then_some(())
        })
        .await;
    }

    async fn pair(&self, ticket: Option<&str>) {
        self.unpaired().await;
        self.app
            .setup_desktop(ticket)
            .expect("a setup")
            .await
            .expect("an answer")
            .expect("the mesh opens");
    }
}

fn row(app: &AppController, status: RowStatus) -> Option<SessionRow> {
    app.sessions()
        .into_iter()
        .find(|row| row.agent == "codex" && row.status == status)
}

/// The last reply of the open conversation, once its page loaded.
fn reply(app: &AppController) -> Option<String> {
    let open = app.open_session()?;
    (open.load == TranscriptLoad::Loaded).then_some(())?;
    open.entries
        .iter()
        .rev()
        .find(|entry| matches!(entry.kind, ChatEntryKind::Assistant { .. }))
        .map(|entry| entry.markdown.clone())
}

async fn follow(bin: &Path, work: &Path) {
    let go = || fs::write(bin.join("go"), "").expect("the turn may end");
    let owner = Desktop::start();
    owner.pair(None).await;
    let machine_id = owner
        .until("its own node", |app| {
            app.machines().into_iter().find(|m| m.is_local && m.online)
        })
        .await
        .id;
    // A whole ticket has the owner's addresses. A short one needs a lookup service to have them.
    let ticket = owner
        .app
        .inner
        .live_core()
        .expect("an open mesh")
        .mesh
        .invite(beep_mesh::DeviceKind::Desktop, LIMIT)
        .await
        .expect("a ticket")
        .encode_string();
    let viewer = Desktop::start();
    viewer.pair(Some(&ticket)).await;
    viewer
        .until("the owner online", |app| {
            app.machines()
                .into_iter()
                .find(|m| m.id == machine_id && m.online)
        })
        .await;

    let start = |prompt: &str| {
        owner.app.start_session(StartSessionRequest {
            machine_id: machine_id.clone(),
            project_id: None,
            cwd: Some(work.to_path_buf()),
            agent: "codex".into(),
            model: None,
            prompt: prompt.to_owned(),
            images: Vec::new(),
            title: None,
        });
    };
    start("Do the work");

    // A server the agent started there opens here through a forwarded port.
    let served = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a server");
    let port = served.local_addr().expect("an address").port();
    let answer = tokio::spawn(async move {
        use tokio::io::AsyncWriteExt;
        loop {
            let (mut tcp, _) = served.accept().await.expect("a visitor");
            let _ = tcp.write_all(b"hello").await;
        }
    });
    let local = viewer
        .app
        .forward_port(machine_id.clone(), port)
        .await
        .expect("an answer")
        .expect("a forward");
    assert_ne!(
        local, port,
        "the port is taken on this computer, by the server itself"
    );
    // Machines that have just paired can replace their link once, which ends what goes over it:
    // the visitor loads the page again.
    let said = timeout(LIMIT, async {
        loop {
            let mut said = String::new();
            let mut tcp = tokio::net::TcpStream::connect(("127.0.0.1", local))
                .await
                .expect("the forward listens");
            let read = tokio::io::AsyncReadExt::read_to_string(&mut tcp, &mut said).await;
            if read.is_ok() && !said.is_empty() {
                return said;
            }
        }
    })
    .await
    .expect("the answer arrives");
    assert_eq!(said, "hello");
    answer.abort();

    // The one who starts it reads along too, also with another conversation open before.
    owner
        .until("its own session streaming", |app| {
            reply(app).filter(|text| text == "First half")
        })
        .await;

    // The viewer hears of a session it did not start, opens it and reads along.
    let session = viewer
        .until("the session working", |app| row(app, RowStatus::Working))
        .await;
    viewer
        .app
        .select_session(session.machine_id.clone(), session.id.clone());
    viewer
        .until("the reply while it streams", |app| {
            reply(app).filter(|text| text == "First half")
        })
        .await;

    go();
    viewer
        .until("the whole reply", |app| {
            reply(app).filter(|text| text == "First half, second half")
        })
        .await;
    viewer
        .until("the end of the turn", |app| {
            let listed = app
                .sessions()
                .into_iter()
                .find(|row| row.id == session.id)?;
            let open = app.open_session()?;
            (!listed.is_running && !open.row.is_running).then_some(())
        })
        .await;

    // The next turn starts on the other desktop too.
    owner
        .until("its own session settled", |app| {
            app.sessions()
                .into_iter()
                .find(|row| row.id == session.id && !row.is_running)
        })
        .await;
    owner.app.send_prompt(SendPromptRequest {
        machine_id: session.machine_id.clone(),
        session_id: session.id.clone(),
        text: "Once more".into(),
        images: Vec::new(),
    });
    viewer
        .until("the next message, working", |app| {
            let open = app.open_session()?;
            let asked = open
                .entries
                .iter()
                .any(|entry| entry.kind == ChatEntryKind::User && entry.markdown == "Once more");
            (asked && open.row.is_running && row(app, RowStatus::Working).is_some()).then_some(())
        })
        .await;
    go();
    viewer
        .until("the second turn ended", |app| {
            let open = app.open_session()?;
            let replies = open
                .entries
                .iter()
                .filter(|entry| entry.markdown == "First half, second half")
                .count();
            (replies == 2 && !open.row.is_running && row(app, RowStatus::Working).is_none())
                .then_some(())
        })
        .await;

    // A session started over an open conversation is the one that streams from then on.
    start("Something else");
    owner
        .until("the second session streaming", |app| {
            let open = app.open_session()?;
            (open.row.id != session.id).then_some(())?;
            reply(app).filter(|text| text == "First half")
        })
        .await;
    go();
    owner
        .until("the second session's whole reply", |app| {
            reply(app).filter(|text| text == "First half, second half")
        })
        .await;

    // Both bells tell of the turn that ended, and one read is a read on the other.
    let ended = |app: &AppController, read: bool| {
        app.notes()
            .iter()
            .find(|note| {
                note.kind == NoteKind::Finished
                    && !matches!(&note.target, Some(NoteTarget::Session { session_id, .. })
                        if *session_id == session.id)
                    && note.read == read
            })
            .map(|note| note.id.clone())
    };
    owner
        .until("its note of the turn", |app| ended(app, false))
        .await;
    let note = viewer
        .until("the note of the turn", |app| ended(app, false))
        .await;
    viewer.app.read_notes(&[note]);
    owner
        .until("the note read elsewhere", |app| ended(app, true))
        .await;
}

const FOLLOW: &str = "controller::live_sessions::follow_from_another_desktop";

/// Run by the test below, in a home of its own.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the home and the agent the other test makes"]
async fn follow_from_another_desktop() {
    let home = PathBuf::from(std::env::var_os("HOME").expect("a home"));
    follow(&home.join("bin"), &home.join("work")).await;
}

#[test]
fn a_session_on_another_desktop_shows_as_it_happens() {
    let home = TempDir::new().expect("a home");
    let bin = home.path().join("bin");
    fs::create_dir_all(&bin).expect("a folder");
    fs::create_dir_all(home.path().join("work")).expect("a folder");
    for (name, script) in [
        ("codex-acp", AGENT),
        ("codex", "#!/bin/sh\necho codex 1.0\n"),
    ] {
        fs::write(bin.join(name), script).expect("a script");
        fs::set_permissions(bin.join(name), fs::Permissions::from_mode(0o755)).expect("runnable");
    }

    let ran = Command::new(std::env::current_exe().expect("this test"))
        .args([FOLLOW, "--exact", "--ignored", "--nocapture"])
        .env("HOME", home.path())
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("CODEX_HOME")
        .output()
        .expect("the test runs");
    let said = String::from_utf8_lossy(&ran.stdout);
    assert!(
        ran.status.success() && said.contains("1 passed"),
        "{said}\n{}",
        String::from_utf8_lossy(&ran.stderr)
    );
}
