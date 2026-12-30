use super::*;
use crate::team::board::tests::{Pair, login, repo};
use beep_proto::team::{Lane, TeamMsg};
#[cfg(unix)]
use std::time::Duration;
#[cfg(unix)]
use {
    crate::agents::Parts,
    crate::{
        agents::{AgentKind, Agents, Begin},
        membership::Membership,
        team::link::TeamLink,
        tools::Node,
    },
    beep_mesh::Mesh,
    beep_proto::watched,
    std::{collections::BTreeMap, sync::Arc},
    tokio::sync::watch,
};

const LIMIT: &str = "team_ask is limited to 10 messages an hour";

/// An ACP adapter in shell that answers each prompt at once.
#[cfg(unix)]
const ADAPTER: &str = r#"
id() { printf '%s\n' "$line" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p'; }
reply() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$(id)" "$1"; }
while read -r line; do
  case "$line" in
    *'"initialize"'*) reply '{"protocolVersion":1,"agentCapabilities":{}}' ;;
    *'"session/new"'*) reply '{"sessionId":"s-'$$'"}' ;;
    *'"session/prompt"'*) reply '{"stopReason":"end_turn"}' ;;
    *'"id"'*) reply '{}' ;;
  esac
done
"#;

/// The node a team link delivers to: one coding agent session that idles,
/// on a mesh of this machine alone.
#[cfg(unix)]
struct Landing {
    agents: Arc<Agents>,
    mesh: Membership,
    _dir: tempfile::TempDir,
}

#[cfg(unix)]
impl Landing {
    fn new() -> Self {
        let kind = AgentKind {
            name: "top".into(),
            program: "sh".into(),
            args: vec!["-c".into(), ADAPTER.into(), "fake-adapter".into()],
            env: BTreeMap::new(),
            compact: None,
            compact_models: Vec::new(),
            default_model: None,
            bridge: None,
        };

        let mesh = Membership::default();

        Self {
            agents: Arc::new(Agents::new(Parts {
                kinds: vec![kind],
                mesh: mesh.clone(),
                ..Parts::default()
            })),
            mesh,
            _dir: tempfile::tempdir().expect("a folder"),
        }
    }

    /// `node` with this landing's agents and mesh.
    fn node(&self, node: Node) -> Node {
        Node {
            agents: self.agents.clone(),
            mesh: self.mesh.clone(),
            ..node
        }
    }

    /// Starts the session once `link`'s device is on the mesh, and returns
    /// its card and how many turns it ran.
    async fn start(&self, link: &TeamLink) -> (String, watch::Receiver<crate::agents::live::Live>) {
        let mesh = Mesh::create(
            &self._dir.path().join("mesh"),
            link.endpoint().clone(),
            "build-box",
        )
        .await
        .expect("a mesh");
        self.mesh.set(mesh);
        let session = self
            .agents
            .starter
            .start(
                &self.agents.catalog.kinds()[0],
                self._dir.path().to_str(),
                Begin {
                    prompt: Some("hello".into()),
                    ..Begin::default()
                },
            )
            .await
            .expect("a session");
        let mut live = session.live.clone();
        tokio::time::timeout(
            Duration::from_secs(20),
            watched::wait_for(&mut live, |live| {
                live.agent_session.is_some() && live.info.turns == 1
            }),
        )
        .await
        .expect("the first turn ends")
        .expect("the session lives");

        (format!("{}@build-box", session.link_name()), live)
    }
}

/// The card of bob's session that asks.
const BOBS: &str = "s9@bobs-box";

fn card(id: &str, owner: &str) -> Card {
    Card {
        id: id.to_owned(),
        title: "Fix the fee model".to_owned(),
        lane: Lane::Working {},
        login: login(owner),
        machine: "Build box".to_owned(),
        issue: Some(52),
        pr: None,
        updated_at: SystemTime::now(),
    }
}

/// The board's gateway, alice's, following bob's board with his asking
/// session on it.
async fn served() -> Pair {
    on_board(Pair::new().await)
}

fn on_board(pair: Pair) -> Pair {
    let bob = pair.bob.clone();
    pair.gateway.publish(|served| {
        served.boards.set(&repo(), Vec::new());
        let teammates = served.teammates.entry(repo()).or_default();
        teammates.board(bob.mesh, &bob.login, vec![card(BOBS, "bob")]);
    });

    pair
}

fn ask(id: &str, to: Target, text: &str) -> TeamMsg {
    TeamMsg::Ask {
        id: id.to_owned(),
        repo: repo(),
        from: AgentRef {
            login: login("bob"),
            card: BOBS.to_owned(),
        },
        to,
        text: text.to_owned(),
        reply_to: None,
    }
}

#[test]
fn eleventh_ask_in_an_hour_fails() {
    let mut limit = AskLimit::default();
    let (session, other) = (SessionId::from("s1"), SessionId::from("s2"));
    let now = Instant::now();

    for _ in 0..10 {
        limit.take(&session, now).unwrap();
    }

    assert_eq!(limit.take(&session, now), Err(LIMIT.to_owned()));
    assert_eq!(limit.take(&other, now), Ok(()));

    // An ask that was not sent does not count.
    limit.give_back(&session);
    assert_eq!(limit.take(&session, now), Ok(()));
}

#[cfg(unix)]
#[tokio::test]
async fn ask_to_a_card_reaches_its_session_and_only_it_answers() {
    let landing = Landing::new();
    let pair = on_board(Pair::served_as(|node| landing.node(node)).await);
    let (card_id, mut live) = landing.start(&pair.gateway).await;
    let card = card(&card_id, "alice");
    pair.gateway
        .publish(|served| served.boards.set(&repo(), vec![card.clone()]));
    let to = Target::Agent {
        card: card.id.clone(),
    };

    // The teammate gets its reply once the session has the ask.
    pair.bob_link
        .reach(
            &pair.alice,
            &ask("00000000000000a2", to.clone(), "Can I take #52?"),
        )
        .await
        .unwrap();
    tokio::time::timeout(
        Duration::from_secs(20),
        watched::wait_for(&mut live, |live| live.info.turns == 2),
    )
    .await
    .expect("the session ran the ask")
    .unwrap();

    // Only the session asked answers, and only once.
    let answer = |card: &str| Outgoing {
        repo: repo(),
        from: AgentRef {
            login: login("alice"),
            card: card.to_owned(),
        },
        to: None,
        text: "Yes".to_owned(),
        reply_to: Some("00000000000000a2".to_owned()),
    };
    let other = pair.gateway.send_ask(answer("s3@alices-box")).await;
    assert!(other.unwrap_err().contains("No ask 00000000000000a2 waits"));
    // Bob's devices take no links here: an answer that did not reach him
    // still waits to be sent.
    let bob = pair.bob_link.endpoint().clone();
    let _refusing = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(async move {
        while let Some(incoming) = bob.accept().await {
            incoming.refuse();
        }
    }));
    assert!(pair.gateway.send_ask(answer(&card.id)).await.is_err());
    let again = pair.gateway.send_ask(answer(&card.id)).await;
    assert!(!again.unwrap_err().contains("No ask 00000000000000a2 waits"));
    landing.agents.shutdown().await;
}

#[tokio::test]
async fn asks_are_refused_when_switched_off_or_too_long() {
    let pair = served().await;
    pair.gateway.with(|rosters| {
        let mut record = rosters.get(&repo()).unwrap().clone();
        record.asks = false;
        rosters.refresh([(repo(), record)].into());
    });
    let to = Target::Person {
        login: login("alice"),
    };

    let off = pair
        .bob_link
        .reach(&pair.alice, &ask("00000000000000a4", to.clone(), "Hi"))
        .await;
    assert_eq!(
        off,
        Err("alice does not take messages from teammates' agents".to_owned())
    );

    pair.gateway.with(|rosters| {
        let mut record = rosters.get(&repo()).unwrap().clone();
        record.asks = true;
        rosters.refresh([(repo(), record)].into());
    });
    let long = "x".repeat(MAX_TEXT + 1);
    let refused = pair
        .bob_link
        .reach(&pair.alice, &ask("00000000000000a5", to, &long))
        .await;
    assert!(refused.is_err());
}

#[tokio::test]
async fn an_ask_in_another_members_name_is_refused() {
    let pair = served().await;
    let mut msg = ask(
        "00000000000000a6",
        Target::Person {
            login: login("alice"),
        },
        "Hi",
    );
    if let TeamMsg::Ask { from, .. } = &mut msg {
        from.login = login("alice");
    }

    assert!(pair.bob_link.reach(&pair.alice, &msg).await.is_err());
    assert_eq!(pair.gateway.asks(|asks| asks.taken.len()), 0);
}
