use super::*;
use iroh::SecretKey;
use tokio::time::sleep;

fn sample_machine(seed: u8) -> EndpointId {
    SecretKey::from_bytes(&[seed; 32]).public()
}

#[tokio::test]
async fn projected_discards_in_flight_refresh_invalidated_by_mutation() {
    let cache = Projected::<u32, Vec<String>>::new(
        Duration::from_secs(10),
        Duration::from_millis(20),
        Duration::from_secs(2),
    );
    cache.put(1, vec!["s1".into(), "s2".into()]);

    // Force stale and start in-flight refreshes on keys 1 and 3.
    cache.forget(&1);
    let _ = cache
        .read_or_default(
            1,
            Vec::new,
            PartialEq::eq,
            || {},
            || async {
                sleep(Duration::from_millis(80)).await;
                Ok(vec!["s1".into(), "s2".into()])
            },
        )
        .await;
    let _ = cache
        .read_or_default(
            3,
            Vec::new,
            PartialEq::eq,
            || {},
            || async {
                sleep(Duration::from_millis(80)).await;
                Ok(vec!["remote-ok".into()])
            },
        )
        .await;

    // Mutating key 1 invalidates key 1, while mutating key 2 leaves key 3's slow refresh intact.
    cache.forget(&1);
    cache.put(2, vec!["local".into()]);
    sleep(Duration::from_millis(100)).await;

    assert_eq!(
        cache.peek(&1),
        None,
        "stale pre-mutation refresh must not resurrect forgotten entries"
    );
    assert_eq!(
        cache.peek(&3),
        Some(vec!["remote-ok".into()]),
        "mutating another key must not discard an unrelated machine's slow refresh"
    );
}

#[test]
fn projected_orders_reads_by_when_they_began() {
    let cache = Projected::<u32, String>::new(
        Duration::from_secs(10),
        Duration::from_millis(20),
        Duration::from_secs(2),
    );
    cache.put(1, "main".into());
    let before_write = cache.begin(&1);
    let other = cache.begin(&2);

    cache.put(1, "feature".into());
    cache.put(2, "elsewhere".into());

    assert!(!cache.put_begun(1, "main".into(), before_write));
    assert_eq!(cache.peek(&1), Some("feature".into()));
    assert!(cache.put_begun(3, "new".into(), cache.begin(&3)));
    assert!(!cache.put_begun(2, "stale".into(), other));

    // Of two overlapping reads the later one wins, whichever ends first; the earlier one
    // ending last is dropped.
    let first = cache.begin(&4);
    let second = cache.begin(&4);
    assert!(cache.put_begun(4, "second".into(), second));
    assert!(!cache.put_begun(4, "first".into(), first));
    assert_eq!(cache.peek(&4), Some("second".into()));

    let first = cache.begin(&5);
    let second = cache.begin(&5);
    assert!(cache.put_begun(5, "first".into(), first));
    assert!(cache.put_begun(5, "second".into(), second));
    assert_eq!(cache.peek(&5), Some("second".into()));
}

fn found_gh() -> Value {
    use beep_proto::node::tool_update::{Available, Tool};

    Value::ToolUpdates(vec![Available {
        tool: Tool::Gh,
        version: "2.0.0".into(),
        latest: "2.1.0".into(),
    }])
}

#[test]
fn a_machine_that_pushes_its_tool_updates_is_not_asked() {
    let pushes = ToolPushes::default();
    let machine = sample_machine(1);

    assert_eq!(pushes.get(machine), None);
    assert!(pushes.heard(machine, &found_gh()));

    let Some(updates) = pushes.get(machine) else {
        panic!("the list was not kept");
    };
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].tool, Tool::Gh);
    // The same list again changes nothing.
    assert!(!pushes.heard(machine, &found_gh()));
    // Before its first check ends the node says nothing is found.
    assert!(pushes.heard(machine, &Value::Missing));
    assert_eq!(pushes.get(machine), Some(Vec::new()));
}

#[test]
fn a_machine_that_pushes_its_terminals_is_not_asked_until_its_stream_ends() {
    let pushes = TerminalPushes::default();
    let machine = sample_machine(4);
    let shell = Task {
        id: beep_proto::node::process::TaskId(1),
        command: "zsh".into(),
        state: beep_proto::node::process::TaskState::Running,
    };

    assert!(pushes.get(machine).is_none());
    pushes.heard(
        machine,
        Some(&Value::Terminals(PtyReply::Terminals {
            terminals: vec![shell],
        })),
    );
    assert_eq!(pushes.get(machine).map(|list| list.len()), Some(1));

    // An error from a node that predates the topic, or the end of the stream, ask again.
    pushes.heard(machine, None);
    assert!(pushes.get(machine).is_none());
    pushes.heard(
        machine,
        Some(&Value::Terminals(PtyReply::Terminals {
            terminals: Vec::new(),
        })),
    );
    pushes.forget(machine);
    assert!(pushes.get(machine).is_none());
}

fn listed() -> AgentModels {
    AgentModels {
        pick: beep_proto::AgentModelPick::Listed {},
        current: None,
        models: Vec::new(),
        named: false,
    }
}

#[test]
fn models_are_forgotten_for_a_machine_after_a_harness_change_and_for_an_agent_after_an_account_change()
 {
    let projections = Projections::default();
    let (one, two) = (sample_machine(1), sample_machine(2));

    for (machine, agent) in [(one, "claude"), (one, "codex"), (two, "claude")] {
        projections
            .models
            .put((machine, agent.to_owned()), listed());
    }

    projections.forget_models_on(one);
    assert!(
        projections
            .models
            .peek(&(one, "claude".to_owned()))
            .is_none()
    );
    assert!(
        projections
            .models
            .peek(&(one, "codex".to_owned()))
            .is_none()
    );
    assert!(
        projections
            .models
            .peek(&(two, "claude".to_owned()))
            .is_some()
    );

    projections.models.put((one, "codex".to_owned()), listed());
    projections.forget_models_of("claude");
    assert!(
        projections
            .models
            .peek(&(two, "claude".to_owned()))
            .is_none()
    );
    assert!(
        projections
            .models
            .peek(&(one, "codex".to_owned()))
            .is_some()
    );

    projections.models.put((two, "flsh".to_owned()), listed());
    projections.forget_all_models();
    assert!(
        projections
            .models
            .peek(&(one, "codex".to_owned()))
            .is_none()
    );
    assert!(projections.models.peek(&(two, "flsh".to_owned())).is_none());
}
