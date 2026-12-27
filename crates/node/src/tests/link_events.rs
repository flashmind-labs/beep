use super::*;
use beep_proto::node::{
    events::{Query, Read, Reply, Value},
    local_link, process,
};
use std::time::Duration;
use tokio_util::task::AbortOnDropHandle;

async fn next(rx: &mut LinkRx) -> Reply {
    loop {
        let reply = timeout(Duration::from_secs(10), rx.recv::<Reply>())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if !matches!(reply, Reply::Pong { id: 0 }) {
            return reply;
        }
    }
}

async fn start(offers: Offers) -> (LinkTx, LinkRx, AbortOnDropHandle<Result<()>>) {
    start_as(offers, false).await
}

async fn start_as(offers: Offers, local: bool) -> (LinkTx, LinkRx, AbortOnDropHandle<Result<()>>) {
    let link = local_link();
    let task = AbortOnDropHandle::new(tokio::spawn(serve(
        link.node.0,
        link.node.1,
        offers,
        iroh::SecretKey::generate().public(),
        local,
    )));
    let (tx, mut rx) = link.caller;
    assert_eq!(next(&mut rx).await, Reply::Ready);
    (tx, rx, task)
}

async fn watch(tx: &mut LinkTx, rx: &mut LinkRx, id: u64, topics: Vec<Topic>, queries: Vec<Query>) {
    tx.send(&Request::Watch {
        id,
        topics,
        queries,
    })
    .await
    .unwrap();

    loop {
        if matches!(next(rx).await, Reply::Watching { id: ack } if ack == id) {
            break;
        }
    }
}

async fn state(rx: &mut LinkRx, topic: &Topic) -> events::Snapshot {
    loop {
        if let Reply::Snapshot(snapshot) = next(rx).await
            && &snapshot.topic == topic
        {
            return *snapshot;
        }
    }
}

#[tokio::test]
async fn adding_queries_preserves_default_snapshots_and_rejects_mutations() {
    let offers = Offers::default();
    let topic = Topic::keyed("plugin", "example");
    offers
        .agents
        .events
        .publish(topic.clone(), vec![1])
        .unwrap();
    let (mut tx, mut rx, _task) = start(offers).await;
    watch(&mut tx, &mut rx, 1, vec![topic.clone()], vec![]).await;
    state(&mut rx, &topic).await;
    let process_topic = Topic::new("processes");
    watch(
        &mut tx,
        &mut rx,
        2,
        vec![topic.clone()],
        vec![Query {
            id: 7,
            topic: process_topic.clone(),
            read: Read::Process(process::Request::List {}),
        }],
    )
    .await;
    let snapshot = state(&mut rx, &process_topic).await;
    assert_eq!(snapshot.query, Some(7));
    tx.send(&Request::Watch {
        id: 3,
        topics: vec![],
        queries: vec![Query {
            id: 8,
            topic: process_topic,
            read: Read::Process(process::Request::Start {
                command: "false".into(),
                cwd: None,
            }),
        }],
    })
    .await
    .unwrap();

    loop {
        match next(&mut rx).await {
            Reply::Error { id: 3, .. } => break,
            Reply::Snapshot(_) => {}
            other => panic!("unexpected invalid-query response: {other:?}"),
        }
    }
    // The rejected Watch leaves the previous subscription live.
    tx.send(&Request::Ping { id: 4 }).await.unwrap();

    loop {
        match next(&mut rx).await {
            Reply::Pong { id: 4 } => break,
            Reply::Snapshot(_) => {}
            other => panic!("unexpected ping response: {other:?}"),
        }
    }
}

mod node_caller {
    use super::*;
    use beep_proto::node::{
        events::FORGE_REACH_TOPIC,
        subscriptions::{Reply, Request},
    };

    async fn reply(rx: &mut LinkRx) -> Reply {
        loop {
            let reply = timeout(Duration::from_secs(10), rx.recv::<Reply>())
                .await
                .unwrap()
                .unwrap()
                .unwrap();

            if !matches!(reply, Reply::Pong { .. }) {
                return reply;
            }
        }
    }

    fn watch(id: u64, topic: Topic) -> Request {
        Request::Watch {
            id,
            topic,
            queries: Vec::new(),
            deltas: false,
            query_deltas: false,
        }
    }

    #[tokio::test]
    async fn a_node_is_refused_every_topic_but_agents_and_forge_reach() {
        let offers = Offers::default();
        let _events = offers.agents.events.forward_system();
        let link = local_link();
        let _task = AbortOnDropHandle::new(tokio::spawn(serve_subscriptions(
            link.node.0,
            link.node.1,
            offers.clone(),
            iroh::SecretKey::generate().public(),
            false,
            Reach::Node,
            false,
        )));
        let (mut tx, mut rx) = link.caller;
        assert!(matches!(reply(&mut rx).await, Reply::Ready));

        for (id, topic) in [
            (1, Topic::keyed("files", "/srv/project")),
            (2, Topic::new("terminals")),
            (3, Topic::keyed("agent", "s1")),
            (4, Topic::new("*")),
        ] {
            tx.send(&watch(id, topic)).await.unwrap();
            assert!(
                matches!(reply(&mut rx).await, Reply::Error { id: refused, .. } if refused == id)
            );
        }

        tx.send(&watch(5, Topic::new(FORGE_REACH_TOPIC)))
            .await
            .unwrap();
        let mut said = false;

        // How a host is reached is pushed when it changes, not asked for.
        while !said {
            match reply(&mut rx).await {
                Reply::Snapshot(snapshot) => {
                    if let Value::ForgeReach(reach) = snapshot.value {
                        said = reach
                            .hosts
                            .get("github.com")
                            .is_some_and(|host| host.reached);
                    }

                    if !said {
                        offers.agents.ci.record_reach("github.com", true);
                    }
                }
                Reply::Error { reason, .. } => panic!("{reason}"),
                _ => {}
            }
        }
    }
}
