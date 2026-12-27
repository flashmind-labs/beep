use super::*;
use tokio::sync::mpsc;

fn interest(name: &str, machine: Option<EndpointId>) -> Interest {
    Interest {
        machine: machine.map(|id| id.to_string()),
        topic: Topic::new(name),
    }
}
fn register(
    events: &WindowOutbox,
    label: &str,
    id: Uuid,
    topics: Vec<Interest>,
    send: Sink,
) -> watch::Receiver<()> {
    let reader = events
        .registry
        .lock()
        .unwrap()
        .register(label, id, topics, send)
        .unwrap()
        .unwrap();
    events.changed();
    reader
}

#[tokio::test]
async fn a_lost_command_reply_has_an_unknown_outcome_and_is_not_replayed() {
    let events = Events::default();
    let outbox = WindowOutbox::new(iroh::SecretKey::generate().public());
    let machine = iroh::SecretKey::generate().public();
    let _reader = register(
        &outbox,
        "view",
        Uuid::new_v4(),
        vec![interest("agents", None)],
        Arc::new(|_| true),
    );
    let (sender, mut input) = mpsc::channel(1);
    events
        .commands
        .lock()
        .unwrap()
        .insert(machine, (Uuid::new_v4(), sender));
    let receive = async {
        let call = input.recv().await.unwrap();
        drop(call.reply);
    };
    let operation = Operation::Process(beep_proto::node::process::Request::List {});
    let (result, ()) = tokio::join!(events.call(&outbox, "view", machine, operation), receive);
    assert!(matches!(result, Err(DesktopError::Unsure(_))));
    assert!(input.try_recv().is_err());
}
