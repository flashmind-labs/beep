use super::*;
use crate::agents::{AgentKind, SavedSession};
use crate::agents::{Agents, Begin, Parts, send_session};
use crate::logs::found::{Agent, Seen};
use crate::team::{asks::Delivery, link::TeamLink};
use beep_proto::node::agent::{Request, ToolWork};
use beep_proto::watched;
use iroh::EndpointId;
use std::{collections::BTreeMap, path::Path};
use tokio::time::timeout;

/// An ACP adapter in shell: it logs what it reads to `$1`, answers each
/// prompt at once, except one that starts with `hang`, which ends when the
/// turn is cancelled, says "It is done." to one that holds `say it` and
/// names its session on one that holds `name it`.
/// Each run names its session after its process.
const ADAPTER: &str = r#"
id() { printf '%s\n' "$line" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p'; }
reply() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$(id)" "$1"; }
read -r line; printf '%s\n' "$line" >> "$1"
reply '{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}'
while read -r line; do
  printf '%s\n' "$line" >> "$1"
  case "$line" in
    *'"session/new"'*) reply '{"sessionId":"s-'$$'"}' ;;
    *'"session/load"'*) reply '{}' ;;
    *'"text":"hang'*) prompt=$(id) ;;
    *'"session/cancel"'*) [ -n "$prompt" ] && printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"cancelled"}}\n' "$prompt" ;;
    *'name it'*) printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s-%s","update":{"sessionUpdate":"session_info_update","title":"Named by the agent"}}}\n' "$$"; reply '{"stopReason":"end_turn"}' ;;
    *'edit and say it'*) printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s-%s","update":{"sessionUpdate":"tool_call","toolCallId":"t1","title":"Edit","kind":"edit","status":"completed"}}}\n' "$$"; printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s-%s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"It is done."}}}}\n' "$$"; reply '{"stopReason":"end_turn","usage":{"totalTokens":42,"inputTokens":40,"outputTokens":2}}' ;;
    *'say it'*) printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s-%s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"It is done."}}}}\n' "$$"; reply '{"stopReason":"end_turn","usage":{"totalTokens":42,"inputTokens":40,"outputTokens":2}}' ;;
    *'"session/prompt"'*) reply '{"stopReason":"end_turn"}' ;;
    *'"method"'*'"id"'*|*'"id"'*'"method"'*) reply '{}' ;;
  esac
done
"#;

fn kind(name: &str, log: &Path) -> AgentKind {
    AgentKind {
        name: name.into(),
        program: "sh".into(),
        args: vec![
            "-c".into(),
            ADAPTER.into(),
            "fake-adapter".into(),
            log.display().to_string(),
        ],
        env: BTreeMap::new(),
        compact: None,
        compact_models: Vec::new(),
        default_model: None,
        bridge: None,
    }
}

async fn until(session: &Session, done: impl FnMut(&Live) -> bool) {
    let mut live = session.live.clone();
    timeout(Duration::from_secs(20), watched::wait_for(&mut live, done))
        .await
        .expect("the session got there in time")
        .expect("the session is kept");
}

/// A session the user began, once it took its first prompt.
async fn root(agents: &Agents, harness: &AgentKind, dir: &Path) -> Arc<Session> {
    let session = agents
        .starter
        .start(
            harness,
            Some(&dir.to_string_lossy()),
            Begin {
                prompt: Some("go".into()),
                ..Begin::default()
            },
        )
        .await
        .expect("the session starts");
    until(&session, |live| {
        live.agent_session.is_some() && live.info.turns == 1
    })
    .await;
    session
}

fn start(harness: &str, prompt: &str, dir: &Path) -> ChildStart {
    ChildStart {
        harness: harness.into(),
        prompt: prompt.into(),
        cwd: Some(dir.to_string_lossy().into_owned()),
        model: None,
        review: None,
        account: None,
        title: None,
        persona: None,
        checkout: None,
    }
}

/// A child of `parent`, started the way `start_agent` starts one here.
async fn child_of(
    agents: &Agents,
    parent: &Arc<Session>,
    harness: &str,
    prompt: &str,
    dir: &Path,
) -> Arc<Session> {
    let who = agents.family.who_of(parent);
    let link = agents.family.link_for(parent, &who).expect("within limits");
    agents
        .starter
        .start_child(link, start(harness, prompt, dir))
        .await
        .expect("the child starts")
}

struct Rig {
    dir: tempfile::TempDir,
    agents: Agents,
    top: AgentKind,
    kid: AgentKind,
}

impl Rig {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let top = kind("top", &dir.path().join("top.log"));
        let kid = kind("kid", &dir.path().join("kid.log"));
        let agents = Agents::new(Parts {
            kinds: vec![top.clone(), kid.clone()],
            ..Parts::default()
        });
        // No restart to wait for.
        agents.reopen.reopened.send_replace(true);
        Self {
            dir,
            agents,
            top,
            kid,
        }
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(name)).unwrap_or_default()
    }
}

#[tokio::test]
async fn the_depth_a_caller_on_another_machine_passes_is_checked_here() {
    let rig = Rig::new();
    let far = SecretKeyFor::id();
    let link = |depth| ParentLink {
        machine: Some(far),
        session: "p1".into(),
        key: "p1".into(),
        root_machine: Some(far),
        root: "p0".into(),
        depth,
        others: 0,
        agent: "kid".into(),
        mode: None,
        background: false,
        independent: false,
        reopens: false,
    };
    let refused = rig
        .agents
        .starter
        .start_child(link(MAX_DEPTH + 1), start("kid", "go", rig.dir.path()))
        .await
        .unwrap_err();
    assert!(refused.contains("3 levels deep"), "{refused}");
    // A link that claims depth 0 is no way round it either.
    let refused = rig
        .agents
        .starter
        .start_child(link(0), start("kid", "go", rig.dir.path()))
        .await
        .unwrap_err();
    assert!(refused.contains("levels deep"), "{refused}");
    let child = rig
        .agents
        .starter
        .start_child(link(MAX_DEPTH), start("kid", "go", rig.dir.path()))
        .await
        .expect("the last level starts");
    assert_eq!(child.info().parent.expect("a link").root, "p0");
    rig.agents.shutdown().await;
}

#[tokio::test]
async fn an_agent_reaches_only_its_own_children() {
    let rig = Rig::new();
    let mine = root(&rig.agents, &rig.top, rig.dir.path()).await;
    let theirs = root(&rig.agents, &rig.top, rig.dir.path()).await;
    let child = child_of(&rig.agents, &mine, "kid", "work", rig.dir.path()).await;
    let id = child.link_name();
    let me = rig.agents.family.who_of(&mine);
    let other = rig.agents.family.who_of(&theirs);
    assert!(rig.agents.sessions.child_of(&me, &id).is_ok());
    let refused = rig
        .agents
        .sessions
        .child_of(&other, &id)
        .expect_err("not theirs");
    // It says no more than for an agent that does not exist.
    let nothing = rig
        .agents
        .sessions
        .child_of(&other, &SessionId::from("nothing"))
        .expect_err("no such agent");
    assert_eq!(refused, nothing.replace("nothing", id.as_ref()));
    // Another machine's session with the same id is another caller.
    let abroad = Who {
        machine: Some(SecretKeyFor::id()),
        session: me.session.clone(),
    };
    assert!(rig.agents.sessions.child_of(&abroad, &id).is_err());
    // A session reaches neither its parent nor itself.
    assert!(
        rig.agents
            .sessions
            .child_of(&me, &mine.link_name())
            .is_err()
    );
    let child_who = Who {
        machine: None,
        session: id.clone(),
    };
    assert!(
        rig.agents
            .sessions
            .child_of(&child_who, &mine.link_name())
            .is_err()
    );
    rig.agents.shutdown().await;
}

/// A finished child leaves history to its parent's family, which still
/// lists it, with what it used, from the note a restarted node reads.
#[tokio::test]
async fn a_finished_child_stays_in_its_family_and_out_of_history() {
    let rig = Rig::new();
    let parent = root(&rig.agents, &rig.top, rig.dir.path()).await;
    let brief = crate::tags::from_session(parent.link_name().as_ref(), "Lead", "edit and say it");
    let child = child_of(&rig.agents, &parent, "kid", &brief, rig.dir.path()).await;
    until(&child, |live| live.info.turns == 1).await;
    let (top, kid) = (parent.link_name(), child.link_name());
    let (turns, _) = rig.agents.timeline.family(std::slice::from_ref(&top));
    let turn = turns
        .iter()
        .find(|turn| turn.session == kid)
        .expect("the child's turn is recorded");
    assert_eq!(turn.root.as_ref(), Some(&top));
    assert_eq!(turn.tool_works, [ToolWork::Edit]);
    assert_eq!(turn.reply, "It is done.");
    let sent: Vec<_> = turn
        .messages
        .iter()
        .map(|message| (&message.from, message.text.as_str()))
        .collect();
    assert_eq!(sent, [(&top, "edit and say it")]);
    // The Timeline lists chats only.
    let (listed, _) = rig.agents.timeline.query(None, None, 0);
    assert!(listed.iter().all(|turn| turn.session != kid));
    child.close().await;
    let note = rig.agents.reopen.saved_sessions();
    rig.agents.shutdown().await;
    let mut away = note.clone();

    for link in away.iter_mut().filter_map(|kept| kept.info.parent.as_mut()) {
        link.machine = Some(SecretKeyFor::id());
        link.independent = true;
    }

    let restarted = Rig::new();
    restarted.agents.reopen.keep_saved(note);
    let (members, more) = restarted
        .agents
        .reopen
        .family_of(std::slice::from_ref(&top))
        .expect("a family");
    let member = members
        .iter()
        .find(|info| info.id == kid)
        .expect("the child is a member");
    assert_eq!((member.tokens, member.turns), (42, 1));
    assert_eq!(member.state.status, Status::Ended);
    assert_eq!((members.len(), more), (2, false));

    let seen = |id: &SessionId| Seen {
        agent: Agent::Claude,
        id: id.clone(),
        cwd: restarted.dir.path().to_path_buf(),
        started_at: 0,
        last_activity: 0,
        title: None,
        file: None,
    };
    let mut history = vec![seen(&top), seen(&kid)];
    restarted.agents.listings.drop_subagents(&mut history);
    assert_eq!(history, [seen(&top)]);

    // A member's own id gives its family too.
    let (members, _) = restarted
        .agents
        .reopen
        .family_of(std::slice::from_ref(&kid))
        .expect("a family");
    assert_eq!(members.len(), 2);

    // With its parent deleted it is a chat of its own.
    restarted.agents.reopen.forget_saved(&top);
    let mut history = vec![seen(&kid)];
    restarted.agents.listings.drop_subagents(&mut history);
    assert_eq!(history, [seen(&kid)]);

    // Deleting the root leaves an independent child on its own, its turns too.
    let mut alone = away.clone();
    for link in alone
        .iter_mut()
        .filter_map(|kept| kept.info.parent.as_mut())
    {
        link.machine = None;
    }
    restarted.agents.reopen.keep_saved(alone);
    let moved = restarted.agents.reopen.orphan(&top);
    assert_eq!(moved, [(kid.clone(), None)]);
    rig.agents.timeline.delete_session(&top, &moved);
    let (listed, _) = rig.agents.timeline.query(None, None, 0);
    assert_eq!(
        listed.iter().map(|turn| &turn.session).collect::<Vec<_>>(),
        [&kid]
    );

    // An independent one of a parent on another machine is listed too.
    restarted.agents.reopen.keep_saved(away);
    let mut history = vec![seen(&kid)];
    restarted.agents.listings.drop_subagents(&mut history);
    assert_eq!(history, [seen(&kid)]);
    restarted.agents.shutdown().await;
}

/// Stop ends the parent's own turn and leaves the agents it started
/// working; Stop all stops them too (#565).
#[tokio::test]
async fn stop_leaves_a_parent_s_children_working_and_stop_all_stops_them() {
    let rig = Rig::new();
    let parent = root(&rig.agents, &rig.top, rig.dir.path()).await;
    let child = child_of(&rig.agents, &parent, "kid", "hang on", rig.dir.path()).await;
    until(&child, |live| live.status() == Status::Working).await;
    let id = parent.info().id;

    send_session(&rig.agents, "top", &id, Request::Cancel {})
        .await
        .expect("the parent takes the stop");
    assert!(!rig.read("kid.log").contains("session/cancel"));
    assert_eq!(child.info().state.status, Status::Working);

    send_session(&rig.agents, "top", &id, Request::StopAll {})
        .await
        .expect("the parent takes the stop");
    until(&child, |live| live.status() == Status::Idle).await;
    assert!(rig.read("kid.log").contains("session/cancel"));
    rig.agents.shutdown().await;
}

#[tokio::test]
async fn a_resumed_session_goes_on_under_its_parent_in_its_mode() {
    let rig = Rig::new();
    let parent = root(&rig.agents, &rig.top, rig.dir.path()).await;
    let who = rig.agents.family.who_of(&parent);
    let mut link = rig
        .agents
        .family
        .link_for(&parent, &who)
        .expect("within limits");
    link.agent = "kid".into();
    let cwd = rig.dir.path().to_string_lossy().into_owned();
    let child = rig
        .agents
        .starter
        .start(
            &rig.kid,
            Some(&cwd),
            Begin {
                prompt: Some("work".into()),
                mode: Some("plan".into()),
                parent: Some(link),
                ..Begin::default()
            },
        )
        .await
        .expect("the child starts in plan mode");
    until(&child, |live| live.info.mode.as_deref() == Some("plan")).await;
    let before = child.info();
    child.close().await;
    let held = SavedSession {
        info: before.clone(),
        effort: None,
        fast: None,
        account: None,
        named: false,
        closed_by_user: false,
        closing_done: false,
    };
    let begin = rig
        .agents
        .starter
        .resumed_begin(&SessionId::from("agent-id"), held);
    assert_eq!(begin.parent, before.parent);
    assert_eq!(begin.mode.as_deref(), Some("plan"));
    assert_eq!(begin.resume, Some(SessionId::from("agent-id")));
    // The parent runs here: the resumed child ends with it again.
    assert!(begin.follows.is_some());
    rig.agents.shutdown().await;
}

// The child closes once its parent has been gone or silent for
// `ORPHAN_AFTER`, on the pushed word and the clock only.
#[tokio::test(start_paused = true)]
async fn a_child_closes_once_its_parent_has_been_gone_or_silent_for_long_enough() {
    use links::Parent;
    use orphans::{ORPHAN_AFTER, orphaned};
    use tokio::{sync::mpsc, task::yield_now, time::advance};

    let (tx, heard) = mpsc::channel(4);
    let mut orphan = tokio::spawn(orphaned(heard));
    // A parent that keeps it never orphans it.
    tx.send(Parent::Keeps).await.unwrap();
    // Gone or silent starts the clock; only the time passing closes it.
    tx.send(Parent::Gone).await.unwrap();
    yield_now().await;
    advance(ORPHAN_AFTER / 2).await;
    tx.send(Parent::Silent).await.unwrap();
    yield_now().await;
    assert!(!orphan.is_finished());
    // Hearing from the parent in between starts it over.
    tx.send(Parent::Keeps).await.unwrap();
    tx.send(Parent::Gone).await.unwrap();
    yield_now().await;
    advance(ORPHAN_AFTER - Duration::from_secs(1)).await;
    yield_now().await;
    assert!(!orphan.is_finished());
    advance(Duration::from_secs(2)).await;
    assert!((&mut orphan).await.unwrap());

    // A follow that ends orphans nothing.
    let (tx, heard) = mpsc::channel(4);
    tx.send(Parent::Gone).await.unwrap();
    drop(tx);
    assert!(!orphaned(heard).await);
}

#[tokio::test]
async fn a_parents_node_says_which_remote_children_it_keeps() {
    let rig = Rig::new();
    let parent = root(&rig.agents, &rig.top, rig.dir.path()).await;
    let name = parent.link_name();
    let (there, other) = (SecretKeyFor::id(), SecretKeyFor::id());
    let mut kid = RemoteKid::expected(&name, there, "box");
    kid.id = "k1".into();
    rig.agents.links.adopt_remote(&parent, kid.clone());
    assert!(rig.agents.family.keeps_child(
        there,
        &name,
        &SessionId::from("k1"),
        &SessionId::default()
    ));
    // By the id it started under, too.
    assert!(rig.agents.family.keeps_child(
        there,
        &name,
        &SessionId::from("agent-id"),
        &SessionId::from("k1")
    ));
    // Not another machine's, not another child.
    assert!(!rig.agents.family.keeps_child(
        other,
        &name,
        &SessionId::from("k1"),
        &SessionId::default()
    ));
    assert!(!rig.agents.family.keeps_child(
        there,
        &name,
        &SessionId::from("k9"),
        &SessionId::default()
    ));
    assert!(!rig.agents.family.keeps_child(
        there,
        &SessionId::from("no-such-parent"),
        &SessionId::from("k1"),
        &SessionId::default()
    ));
    // One marked ended that asks was opened again: it is kept.
    rig.agents.links.end_remote(&kid);
    assert!(rig.agents.family.keeps_child(
        there,
        &name,
        &SessionId::from("k1"),
        &SessionId::default()
    ));
    rig.agents.links.end_remote(&kid);
    // The parent's end stops its remote children, but not an independent one,
    // also as a restarted node reads it from its note.
    let independent = RemoteKid {
        id: "k2".into(),
        independent: true,
        ..RemoteKid::expected(&name, there, "box")
    };
    let note = serde_json::to_string(&independent).expect("the note is written");
    rig.agents
        .links
        .adopt_remote(&parent, serde_json::from_str(&note).expect("it reads"));
    let mut kid = RemoteKid::expected(&name, there, "box");
    kid.id = "k3".into();
    rig.agents.links.adopt_remote(&parent, kid.clone());
    assert_eq!(remote::stopped(&rig.agents.links.remote, &name), [kid]);
    // A start that got no answer is kept for a while, whichever id the
    // machine gave it.
    rig.agents
        .links
        .adopt_remote(&parent, RemoteKid::expected(&name, other, "far"));
    assert!(rig.agents.family.keeps_child(
        other,
        &name,
        &SessionId::from("anything"),
        &SessionId::default()
    ));
    // Of two starts at once, each answer settles its own.
    let mut second = RemoteKid::expected(&name, there, "box");
    second.independent = true;
    let first = RemoteKid::expected(&name, there, "box");
    for kid in [&first, &second] {
        rig.agents.links.adopt_remote(&parent, kid.clone());
    }
    for (start, id) in [(second.start, "b"), (first.start, "a")] {
        rig.agents
            .links
            .settle_remote(&name, there, start, &SessionId::from(id));
    }
    let settled: Vec<_> = rig
        .agents
        .links
        .remote_kids(&name)
        .into_iter()
        .filter(|kid| ["a", "b"].contains(&kid.id.as_ref()))
        .map(|kid| (kid.id.to_string(), kid.independent))
        .collect();
    assert_eq!(settled, [("a".to_owned(), false), ("b".to_owned(), true)]);
    // A parent that ended for good keeps nothing.
    parent.close().await;
    assert!(!rig.agents.family.keeps_child(
        other,
        &name,
        &SessionId::from("anything"),
        &SessionId::default()
    ));
    rig.agents.shutdown().await;
}

/// Endpoint ids for tests.
struct SecretKeyFor;

impl SecretKeyFor {
    fn id() -> EndpointId {
        iroh::SecretKey::generate().public()
    }
}

#[tokio::test]
async fn another_machine_s_agent_lists_and_messages_any_agent_until_the_user_speaks() {
    use beep_proto::node::tools::{Reply, Request as ToolRequest, Tool};

    let rig = Rig::new();
    let session = root(&rig.agents, &rig.top, rig.dir.path()).await;
    let id = session.link_name();
    let far = SecretKeyFor::id();
    let call = |tool: Tool, args: serde_json::Value| {
        crate::tools::children::answer_peer(
            &rig.agents,
            far,
            ToolRequest {
                session: "far-agent".into(),
                tool,
                args: args.to_string(),
                approved: Default::default(),
            },
        )
    };

    let Reply::Done {
        text,
        failed: false,
    } = crate::agents::family::peer::listed(&rig.agents.sessions, &rig.agents.links, "{}")
    else {
        panic!("the list is served");
    };
    assert!(text.contains(&format!("\"id\":\"{id}\"")), "{text}");

    let send = || {
        call(
            Tool::SendToAgent,
            serde_json::json!({ "id": id, "text": "hello" }),
        )
    };
    for _ in 0..crate::agents::session::PEER_MESSAGES {
        let reply = send().await;
        assert!(
            matches!(&reply, Reply::Done { failed: false, .. }),
            "{reply:?}"
        );
    }
    let refused = send().await;
    assert!(
        matches!(&refused, Reply::Done { failed: true, .. }),
        "{refused:?}"
    );

    send_session(
        &rig.agents,
        "top",
        &session.id,
        Request::Prompt {
            text: "carry on".into(),
        },
    )
    .await
    .expect("the user's prompt goes");
    let reply = send().await;
    assert!(
        matches!(&reply, Reply::Done { failed: false, .. }),
        "{reply:?}"
    );
    // Messages go as steers, merged into as few turns as the agent allows.
    until(&session, |live| {
        live.info.turns >= 3 && live.info.state.queued == 0 && live.status() == Status::Idle
    })
    .await;
    let delivered = rig.read("top.log").matches("hello").count();
    assert_eq!(
        delivered,
        usize::try_from(crate::agents::session::PEER_MESSAGES).expect("a small count") + 1
    );

    rig.agents.shutdown().await;
}

#[tokio::test]
async fn a_teammate_reaches_no_session_the_user_stopped() {
    let rig = Rig::new();
    let session = root(&rig.agents, &rig.top, rig.dir.path()).await;
    session
        .order(Command::Prompt("hang on".to_owned().into()))
        .await
        .expect("the session takes the prompt");
    until(&session, |live| live.status() == Status::Working).await;
    session
        .order(Command::Cancel { by_user: true })
        .await
        .expect("the session takes the stop");
    until(&session, |live| live.status() == Status::Idle).await;
    let id = session.link_name();
    let card = format!("{id}@build-box");

    for delivery in [Delivery::Ask, Delivery::Reply] {
        let given = rig
            .agents
            .family
            .deliver_from_teammate(&id, &card, delivery, "Can I take #52?".to_owned())
            .await;
        assert_eq!(given, Err(format!("{card} was stopped by its user")));
    }

    let log = rig.read("top.log");
    assert!(!log.contains("Can I take #52?"), "{log}");
    rig.agents.shutdown().await;
}

/// What this machine answers when `from` hands `text` to the session on `card`.
async fn handed(
    link: &TeamLink,
    agents: &Agents,
    from: Option<EndpointId>,
    card: &str,
    delivery: Delivery,
) -> (String, bool) {
    let args = serde_json::json!({ "card": card, "delivery": delivery, "text": "Can I take #52?" });
    let request = beep_proto::node::tools::Request {
        session: SessionId::default(),
        tool: beep_proto::node::tools::Tool::TeamDeliver,
        args: args.to_string(),
        approved: Default::default(),
    };

    match crate::tools::team::answer(link, agents, from, &request).await {
        beep_proto::node::tools::Reply::Done { text, failed } => (text, failed),
        other => panic!("not done: {other:?}"),
    }
}

#[tokio::test]
async fn a_teammate_reaches_only_a_team_session_through_its_gateway() {
    use crate::team::home::{Checkout, ForgeCli, Project};
    use beep_proto::team::{TeamRecord, TeamRepo};

    let rig = Rig::new();
    let session = root(&rig.agents, &rig.top, rig.dir.path()).await;
    let card = format!("{}@build-box", session.link_name());
    let endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .bind()
        .await
        .expect("an endpoint");
    // Handing a text on asks the forge nothing.
    let link = TeamLink::new(endpoint, Arc::new(ForgeCli));
    let repo = || "github.com/org/repo".parse::<TeamRepo>().expect("a repo");
    let elected = iroh::SecretKey::generate().public();
    let gateway = Some(elected);
    let agents = &rig.agents;

    let (text, failed) = handed(&link, agents, gateway, &card, Delivery::Ask).await;
    assert!(
        failed && text.contains("works on no team's project"),
        "{text}"
    );

    let mut record = TeamRecord::new(repo(), Vec::new());
    record.asks = false;
    let folder = rig.dir.path().to_owned();
    link.with(|rosters| rosters.refresh([(repo(), record)].into()));
    link.publish(|served| {
        served.gateways.insert(repo(), elected);
    });
    link.edit_home(|home| {
        let checkout = Some(Checkout {
            folder,
            remote: String::new(),
        });
        let project = Project {
            name: "org/repo".to_owned(),
            checkout,
            devices: Vec::new(),
        };
        home.projects.insert(repo(), project);
    });

    let elsewhere = Some(iroh::SecretKey::generate().public());
    let (text, failed) = handed(&link, agents, elsewhere, &card, Delivery::Reply).await;
    assert!(
        failed && text.contains("does not act for the team"),
        "{text}"
    );

    let (text, failed) = handed(&link, agents, gateway, &card, Delivery::Ask).await;
    assert!(failed && text.contains("takes no messages"), "{text}");
    assert!(!rig.read("top.log").contains("Can I take #52?"));

    let (text, failed) = handed(&link, agents, gateway, &card, Delivery::Reply).await;
    assert!(!failed, "{text}");
    rig.agents.shutdown().await;
}

#[test]
fn a_teammate_s_words_never_answer_what_the_user_is_asked() {
    let mut live = Live::default();
    live.info.state.status = Status::Asking;
    assert_eq!(
        notes::open_to_teammates(&live, "s1@build-box"),
        Err("s1@build-box is waiting on its user".to_owned())
    );

    live.info.state.status = Status::Working;
    assert_eq!(notes::open_to_teammates(&live, "s1@build-box"), Ok(false));
    live.info.state.status = Status::Idle;
    assert_eq!(notes::open_to_teammates(&live, "s1@build-box"), Ok(true));
}

#[tokio::test]
async fn another_machines_manager_gives_a_session_here_a_parent_only_as_itself() {
    use beep_proto::node::tools::{Reply, Request as ToolRequest, Tool};

    let rig = Rig::new();
    let session = root(&rig.agents, &rig.kid, rig.dir.path()).await;
    let far = SecretKeyFor::id();
    let link = ParentLink {
        machine: Some(far),
        session: "p1".into(),
        key: "p1".into(),
        root_machine: Some(far),
        root: "p1".into(),
        depth: 1,
        others: 0,
        agent: "top".into(),
        mode: None,
        background: false,
        independent: false,
        reopens: false,
    };
    let adopt = |from: &str, id: &SessionId, link: &ParentLink| {
        crate::tools::children::answer_peer(
            &rig.agents,
            far,
            ToolRequest {
                session: from.into(),
                tool: Tool::AgentAdopt,
                args: serde_json::json!({ "id": id, "parent": link }).to_string(),
                approved: Default::default(),
            },
        )
    };
    let refused = |reply: Reply| match reply {
        Reply::Done { text, failed: true } => text,
        other => panic!("not refused: {other:?}"),
    };
    let named = ParentLink {
        machine: Some(SecretKeyFor::id()),
        ..link.clone()
    };

    assert!(refused(adopt("p1", &session.id, &named).await).contains("another machine"));
    assert!(refused(adopt("p2", &session.id, &link).await).contains("another session"));
    assert!(refused(adopt("p1", &"nobody".into(), &link).await).contains("There is no session"));
    assert!(session.info().parent.is_none());

    let Reply::Done {
        text,
        failed: false,
    } = adopt("p1", &session.id, &link).await
    else {
        panic!("the session is taken in");
    };
    let view: crate::agents::child_view::ChildView =
        serde_json::from_str(&text).expect("a child view");
    assert_eq!(view.id, session.link_name().to_string());
    assert_eq!(session.info().parent, Some(link.clone()));
    // Asked again, it is the same; a session with another parent is not taken.
    assert!(matches!(
        adopt("p1", &session.id, &link).await,
        Reply::Done { failed: false, .. }
    ));
    let other = ParentLink {
        session: "p2".into(),
        ..link.clone()
    };
    assert!(refused(adopt("p2", &session.id, &other).await).contains("already has a parent"));
    rig.agents.shutdown().await;
}
