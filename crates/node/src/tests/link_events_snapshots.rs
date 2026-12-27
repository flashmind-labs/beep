use super::*;

async fn stepped_snapshot(snapshots: &mut Snapshots) -> Option<Reply> {
    let next = snapshots.next();
    tokio::pin!(next);

    loop {
        if let std::task::Poll::Ready(result) = futures::poll!(&mut next) {
            return result.unwrap().map(|(_, reply)| reply);
        }
        // Keep paused time fixed while the blocking encoder completes.
        tokio::task::yield_now().await;
    }
}

fn sources(topics: &[Topic]) -> Vec<(Topic, Projected)> {
    let mut snapshots = Snapshots::new();
    snapshots.replace(&Offers::default(), topics, &[], &BTreeMap::new());
    snapshots
        .entries
        .into_iter()
        .map(|((topic, _), entry)| (topic, entry.source))
        .collect()
}

#[test]
fn a_released_readers_topics_get_what_a_released_node_gave() {
    let all = sources(&[Topic::new("*")]);

    assert!(
        all.iter().all(|(topic, _)| {
            !matches!(topic.name(), "devices" | "device-list" | "tool-updates")
        })
    );
    // A released node had no source for `devices`, and a released reader
    // cannot decode the list.
    assert!(sources(&[Topic::new("devices")]).is_empty());
    assert_eq!(
        sources(&[Topic::new("device-list"), Topic::new("tool-updates")])
            .into_iter()
            .map(|(_, source)| source)
            .collect::<Vec<_>>(),
        vec![Projected::Devices, Projected::ToolUpdates]
    );
}

fn agents_snapshots(deltas: bool) -> Snapshots {
    let mut snapshots = Snapshots::new();
    snapshots.follow_deltas(deltas);
    snapshots.replace(
        &Offers::default(),
        &[Topic::new("agents")],
        &[],
        &BTreeMap::new(),
    );
    snapshots
}

fn list(sessions: Vec<SessionInfo>) -> Value {
    Value::Sessions(Box::new(SessionsReply::Sessions { sessions }))
}

/// Hands `snapshots` what a read of the `agents` list found, as the read does
/// before it is encoded, and returns what it sends.
async fn heard(snapshots: &mut Snapshots, value: Value) -> Option<Reply> {
    let key = (Topic::new("agents"), None);
    let value = shown(&key, value);
    let (bytes, digest) = measure_and_hash(&value).unwrap();
    let generation = snapshots.generation;
    snapshots.entries.get_mut(&key).unwrap().running = true;
    snapshots.reads.spawn(async move {
        Completed {
            generation,
            key,
            result: Ok((value, bytes, digest)),
            ignored: Vec::new(),
        }
    });

    stepped_snapshot(snapshots).await
}

/// A session of the node at second `tick` of a long turn. The first twelve
/// run: each writes a longer message, takes on context and tokens, touches
/// files, and starts a new tool call every few seconds.
fn session_at(n: u64, tick: u64) -> SessionInfo {
    let running = n < 8;
    let tick = if running { tick } else { 0 };
    let mut body = String::from("I will look at the code first.\n");

    while body.len() < usize::try_from(tick * 60).unwrap().min(4096) {
        body.push_str("Reading the module and its callers to see what changes. ");
    }

    SessionInfo {
        id: format!("session{n}").as_str().into(),
        agent: "claude".into(),
        cwd: "/srv/project".into(),
        title: Some(format!("Task {n}")),
        started_at: 1_000 + n,
        state: beep_proto::node::agent::State {
            status: if running {
                beep_proto::node::agent::Status::Working
            } else {
                beep_proto::node::agent::Status::Idle
            },
            summary: if running {
                format!("Edit file{}.rs", tick / (3 + n % 4))
            } else {
                String::new()
            },
            files_touched: (0..(tick / 3).min(40))
                .map(|f| format!("src/file{f}.rs"))
                .collect(),
            ..Default::default()
        },
        last_message: body,
        context: Some(beep_proto::AgentContext {
            used: tick * 1_000,
            size: 200_000,
        }),
        tokens: tick * 1_500,
        cost_usd: Some(tick as f64 / 100.0),
        last_activity: 2_000 + n,
        ..Default::default()
    }
}

fn sessions_at(tick: u64) -> Vec<SessionInfo> {
    (0..12).map(|n| session_at(n, tick)).collect()
}

/// A desktop up to 0.10.33 sends no flag and reads no delta.
#[tokio::test]
async fn a_follower_that_asked_for_no_deltas_always_gets_the_whole_list() {
    let mut snapshots = agents_snapshots(false);
    heard(&mut snapshots, list(sessions_at(10))).await;
    let mut next = sessions_at(10);
    next[1].state.summary = "Run the tests".into();

    assert!(matches!(
        heard(&mut snapshots, list(next)).await,
        Some(Reply::Snapshot(whole)) if matches!(whole.value, Value::Sessions(_))
    ));
}

#[test]
fn a_topic_naming_one_task_reads_that_task_alone() {
    use beep_proto::node::process::TaskId;

    let one = Topic::keyed("process-output", "3");

    assert_eq!(
        sources(std::slice::from_ref(&one)),
        vec![(one.clone(), Projected::Task(TaskId(3)))]
    );
    // A desktop from before follows every task's output and still gets the list.
    let every = Topic::new("process-output");
    assert_eq!(
        sources(std::slice::from_ref(&every)),
        vec![(
            Topic::new("processes"),
            Projected::Read(Read::Process(beep_proto::node::process::Request::List {}))
        )]
    );
    // A task starting or ending reads that task again, and so does any task's output.
    assert!(affected(&one, &Topic::new("processes")));
    assert!(affected(&one, &Topic::new("process-output")));
}
