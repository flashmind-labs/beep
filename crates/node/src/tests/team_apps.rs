use super::*;
use crate::agents::Parts;
use crate::tools::Caller;
use crate::{
    run::tasks::Table,
    team::board::tests::{Forge, repo},
};
use beep_proto::SessionId;
use iroh::{Endpoint, SecretKey, endpoint::presets};
use std::sync::Arc;

async fn link() -> TeamLink {
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .bind()
        .await
        .expect("an endpoint");

    TeamLink::new(endpoint, Arc::new(Forge::default()))
}

async fn answer(caller: &Caller, request: &Request) -> Reply {
    super::answer(
        caller.team.as_ref(),
        caller.mesh.as_ref(),
        caller.desktop_here,
        request,
    )
    .await
}

fn caller(link: &TeamLink, table: Table, desktop_here: bool) -> Caller {
    Caller {
        table,
        from: None,
        desktop_here,
        commands_off: None,
        transfers: None,
        agents: None,
        project_tools: None,
        team: Some(link.clone()),
        mesh: None,
    }
}

fn request(tool: Tool, args: serde_json::Value) -> Request {
    Request {
        session: SessionId::default(),
        tool,
        args: args.to_string(),
        approved: Default::default(),
    }
}

fn done(reply: Reply) -> (String, bool) {
    match reply {
        Reply::Done { text, failed } => (text, failed),
        other => panic!("not done: {other:?}"),
    }
}

/// Only the node this machine elects for the team, or a desktop, starts
/// sessions on its issues here.
#[tokio::test]
async fn pickup_is_taken_only_from_the_gateway() {
    let link = link().await;
    let dir = tempfile::tempdir().expect("a folder");
    let offers = crate::link::Offers::local(
        Parts::default(),
        crate::machine::provision::Provision::new(dir.path()),
    );
    let gateway = SecretKey::generate().public();
    link.publish(|served| {
        served.gateways.insert(repo(), gateway);
    });
    let order = serde_json::json!({
        "repo": serde_json::to_value(repo()).expect("a repo"),
        "number": 52,
        "title": "Fix it",
        "url": "https://github.com/org/repo/issues/52",
    });
    let pickup = |table| {
        let caller = Caller {
            agents: Some(offers.agents.clone()),
            ..caller(&link, table, true)
        };
        crate::tools::peer_tools::answer(request(Tool::TeamPickup, order.clone()), caller)
    };

    let (text, failed) = done(pickup(Table::Peer(SecretKey::generate().public())).await);
    assert!(
        failed && text.contains("does not act for the team"),
        "{text}"
    );

    // Past the gate: this test machine is in no mesh.
    for table in [Table::Peer(gateway), Table::Shared] {
        let (text, failed) = done(pickup(table).await);
        assert!(failed && text == "This machine is in no mesh.", "{text}");
    }
}

#[tokio::test]
async fn rosters_and_invites_are_taken_only_on_a_desktop() {
    let link = link().await;
    let peer = Table::Peer(SecretKey::generate().public());

    for tool in [Tool::TeamRoster, Tool::TeamInvite] {
        let (text, failed) = done(
            answer(
                &caller(&link, peer, false),
                &request(tool, serde_json::json!({})),
            )
            .await,
        );

        assert!(
            failed && text == "Only a desktop records teams.",
            "{tool}: {text}"
        );
    }
}
