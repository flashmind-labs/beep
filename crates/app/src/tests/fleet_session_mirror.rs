use super::*;
use iroh::SecretKey;
use tokio::sync::oneshot;

/// One question to a machine, which the test answers.
struct Ask {
    machine: EndpointId,
    scan: bool,
    reply: oneshot::Sender<Option<Vec<MachineSession>>>,
}

struct Fake {
    online: Vec<EndpointId>,
    asks: mpsc::UnboundedSender<Ask>,
}

impl Fake {
    async fn ask(&self, machine: EndpointId, scan: bool) -> Option<Vec<MachineSession>> {
        let (reply, answer) = oneshot::channel();
        let _ = self.asks.send(Ask {
            machine,
            scan,
            reply,
        });
        answer.await.ok().flatten()
    }
}

impl Outside for Fake {
    fn online(&self) -> Vec<EndpointId> {
        self.online.clone()
    }
    fn me(&self) -> EndpointId {
        mac()
    }
    fn members(&self) -> Option<HashSet<EndpointId>> {
        None
    }
    async fn list(&self, machine: EndpointId) -> Option<Vec<Linked>> {
        let rows = self.ask(machine, false).await?;
        Some(rows.into_iter().map(top).collect())
    }
    async fn scan(&self, machine: EndpointId) -> Option<Vec<MachineSession>> {
        self.ask(machine, true).await
    }
    fn drawn(&self, _: Drawn) {}
    async fn hold(&self, _: EndpointId) -> bool {
        std::future::pending().await
    }
}

struct Rig {
    mirror: SessionMirror,
    asks: mpsc::UnboundedReceiver<Ask>,
}

fn rig(online: Vec<EndpointId>, kept: Vec<MachineSession>) -> Rig {
    let (asks, asked) = mpsc::unbounded_channel();
    Rig {
        mirror: SessionMirror::start(Fake { online, asks }, kept),
        asks: asked,
    }
}

/// A session no agent started.
fn top(session: MachineSession) -> Linked {
    Linked {
        session,
        parent: None,
        reviewer: false,
    }
}

/// This Mac, as the fake outside names it.
fn mac() -> EndpointId {
    machine(0)
}

/// The next question to a machine; a test that waits for one that never
/// comes fails instead of hanging.
async fn next(asks: &mut mpsc::UnboundedReceiver<Ask>) -> Ask {
    timeout(Duration::from_secs(5), asks.recv())
        .await
        .expect("a machine is asked")
        .expect("the mirror runs")
}

fn machine(seed: u8) -> EndpointId {
    SecretKey::from_bytes(&[seed; 32]).public()
}

fn session(machine: EndpointId, id: &str, status: AgentStatus) -> MachineSession {
    MachineSession {
        reply: None,
        changes: None,
        machine_id: machine.to_string(),
        machine_name: "build-box".into(),
        id: id.into(),
        agent: "claude".into(),
        title: None,
        cwd: "/srv/project".into(),
        status,
        doing: None,
        started_at: UNIX_EPOCH,
        last_activity: UNIX_EPOCH,
        external: false,
        question: None,
        subagents: 0,
        model: None,
        assistant: false,
        account: None,
        persona: None,
        place: None,
        continues: None,
    }
}

fn external(machine: EndpointId, id: &str, status: AgentStatus) -> MachineSession {
    MachineSession {
        external: true,
        ..session(machine, id, status)
    }
}

fn ids(rows: &Rows, machine: EndpointId) -> Vec<String> {
    let machine = machine.to_string();
    let mut ids: Vec<String> = rows
        .iter()
        .filter(|row| row.machine_id == machine)
        .map(|row| row.id.to_string())
        .collect();
    ids.sort();
    ids
}

async fn rows_where(mirror: &SessionMirror, ready: impl Fn(&Rows) -> bool) -> Arc<Rows> {
    let mut rows = mirror.watch();
    timeout(
        Duration::from_secs(5),
        watched::wait_for(&mut rows, |rows| ready(rows)),
    )
    .await
    .expect("the rows come")
    .expect("the mirror runs");
    watched::read(&rows, Arc::clone)
}

#[tokio::test]
async fn a_machine_absent_from_the_first_listing_keeps_its_kept_rows() {
    let (a, b) = (machine(1), machine(2));
    let kept = vec![
        session(a, "a1", AgentStatus::Running {}),
        session(b, "b1", AgentStatus::Running {}),
        external(b, "b2", AgentStatus::Running {}),
    ];
    let mut rig = rig(vec![a], kept);

    // A read lists and scans the one online machine.
    rig.mirror.rows();
    for _ in 0..2 {
        let ask = next(&mut rig.asks).await;
        assert_eq!(ask.machine, a);
        let found = if ask.scan {
            Vec::new()
        } else {
            vec![session(a, "a3", AgentStatus::Running {})]
        };
        ask.reply.send(Some(found)).unwrap();
    }
    let rows = rows_where(&rig.mirror, |rows| rows.live(a)).await;

    assert_eq!(ids(&rows, a), ["a3"]);
    assert_eq!(ids(&rows, b), ["b1", "b2"]);
    assert_eq!(rows.machines[&b].source, Source::Kept);
}
