use super::*;

/// The runtime a test's store spawns on, whether or not the test has one of its own.
fn runtime() -> tokio::runtime::Handle {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().expect("a runtime"));

    RUNTIME.handle().clone()
}
use std::collections::VecDeque;

fn starts() -> (tempfile::TempDir, PathBuf, Arc<Starts>) {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let kept = dir.path().join("starts");
    let starts = Arc::new(Starts::load(
        kept.clone(),
        dir.path().join("cache"),
        runtime(),
    ));
    (dir, kept, starts)
}

fn start(stage: Stage) -> Start {
    Start {
        id: StartId::new(),
        machine_id: "build-box-id".into(),
        machine_name: "build-box".into(),
        agent: "claude".into(),
        cwd: None,
        prompt: "Fix the build".into(),
        model: Some("opus".into()),
        effort: None,
        fast: None,
        checkout: None,
        images: Vec::new(),
        assistant: false,
        account: None,
        continues: None,
        continues_agent: None,
        title: None,
        why: String::new(),
        at: SystemTime::UNIX_EPOCH,
        stage,
    }
}

fn keep(starts: &Starts, start: Start) -> StartId {
    let id = start.id;
    starts.with(|held| held.keep(start));
    id
}

fn started(start: &Start, session: &str) -> Tried {
    Tried::Started(Box::new(StartedAgent {
        session: MachineSession {
            id: session.into(),
            ..start.row()
        },
        why: String::new(),
    }))
}

/// How a start stands, as the lists show it.
fn shown(starts: &Starts, id: StartId) -> String {
    starts.read(|held| match held.get(id) {
        None => "gone".into(),
        Some(start) => match (&start.stage, start.row().doing) {
            (Stage::Failed { reason }, _) => format!("failed: {reason}"),
            (_, Some(doing)) => doing,
            (_, None) => "nothing".into(),
        },
    })
}

/// A machine that answers each try in turn, and what the runner did, with
/// how the start stood each time.
struct Fake {
    starts: Arc<Starts>,
    tries: VecDeque<Tried>,
    log: Vec<String>,
}

impl Fake {
    fn new(starts: &Arc<Starts>, tries: impl IntoIterator<Item = Tried>) -> Self {
        Self {
            starts: starts.clone(),
            tries: tries.into_iter().collect(),
            log: Vec::new(),
        }
    }
}

impl Link for Fake {
    async fn online(&mut self, start: &Start) {
        self.log
            .push(format!("online: {}", shown(&self.starts, start.id)));
    }

    async fn open(&mut self, start: &Start) -> Tried {
        self.log
            .push(format!("open: {}", shown(&self.starts, start.id)));

        self.tries
            .pop_front()
            .unwrap_or_else(|| Tried::Refused("no more tries".into()))
    }

    async fn pause(&mut self) {
        self.log.push("pause".into());
    }

    fn changed(&mut self, _: StartId) {
        self.log.push("changed".into());
    }

    async fn started(&mut self, start: Start, started: StartedAgent) {
        self.log.push(format!(
            "started {} ({})",
            started.session.id,
            shown(&self.starts, start.id)
        ));
    }

    async fn close(&mut self, started: StartedAgent) {
        self.log.push(format!("closed {}", started.session.id));
    }
}

#[tokio::test]
async fn a_try_that_did_not_reach_the_machine_waits_and_goes_again() {
    let (_dir, _, starts) = starts();
    let kept = start(Stage::Starting);
    let mut link = Fake::new(
        &starts,
        [Tried::Unreached, Tried::Unreached, started(&kept, "s1")],
    );
    let id = keep(&starts, kept);

    run(&starts, id, &mut link).await;

    let opens = link.log.iter().filter(|l| l.starts_with("open")).count();
    let pauses = link.log.iter().filter(|l| *l == "pause").count();
    assert_eq!((opens, pauses), (3, 2));
    assert!(
        link.log
            .contains(&"online: Waiting for build-box".to_string())
    );
    assert_eq!(
        link.log.last().map(String::as_str),
        Some("started s1 (gone)")
    );
}

#[tokio::test]
async fn a_link_dropped_after_the_start_went_fails_it_without_trying_again() {
    let (_dir, _, starts) = starts();
    let mut link = Fake::new(&starts, [Tried::Dropped]);
    let id = keep(&starts, start(Stage::Starting));

    run(&starts, id, &mut link).await;

    let opens = link.log.iter().filter(|l| l.starts_with("open")).count();
    assert_eq!(opens, 1);
    assert_eq!(
        shown(&starts, id),
        "failed: The link to build-box dropped while it started. It may be running: check the list, or retry."
    );
}

#[test]
fn a_start_sent_when_the_app_quit_comes_back_failed_and_a_waiting_one_runs() {
    let (dir, kept, starts) = starts();
    let sent = keep(&starts, start(Stage::Starting));
    let waiting = keep(&starts, start(Stage::Waiting));
    starts.sync();
    drop(starts);

    let again = Starts::load(kept, dir.path().join("cache"), runtime());

    assert_eq!(
        shown(&again, sent),
        "failed: The link to build-box dropped while it started. It may be running: check the list, or retry."
    );
    assert_eq!(shown(&again, waiting), "Waiting for build-box");
    assert_eq!(again.with(Held::waiting), [waiting]);
    // Its runner runs already.
    assert!(again.with(Held::waiting).is_empty());
}
