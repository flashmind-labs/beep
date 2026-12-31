use super::*;
use crate::tools::ProjectTools;
use beep_proto::SessionId;
use std::sync::Arc;

fn caller(table: Table) -> Caller {
    Caller {
        table,
        from: None,
        desktop_here: false,
        commands_off: None,
        transfers: None,
        agents: None,
        project_tools: None,
        team: None,
        mesh: None,
    }
}

fn run_on() -> Request {
    Request {
        session: SessionId::from("a3f9c1").to_owned(),
        tool: Tool::RunOn,
        args: r#"{"command":"echo ran-here"}"#.to_owned(),
        approved: Default::default(),
    }
}

#[tokio::test]
async fn a_node_runs_a_peers_command_when_it_shares_the_machine() {
    let table = Table::Peer(iroh::SecretKey::generate().public());
    let Reply::Done { text, failed } = answer(run_on(), caller(table)).await else {
        panic!("not done");
    };
    assert!(!failed && text.contains("ran-here"), "{text}");
    let off = Caller {
        commands_off: Some(
            "mac doesn't run commands: Let Beep use this computer is off in its Settings.".into(),
        ),
        ..caller(table)
    };
    let Reply::Done { text, failed } = answer(run_on(), off).await else {
        panic!("not done");
    };
    assert!(
        failed && text.contains("Let Beep use this computer is off"),
        "{text}"
    );
    assert!(!text.contains("ran-here") && !text.contains("offline"));
}

#[tokio::test]
async fn peer_requests_keep_accepting_extra_fields() {
    // Legacy peers include routing fields. They are already validated at
    // their own MCP boundary and must not be rejected by this receiver.
    let table = Table::Peer(iroh::SecretKey::generate().public());
    let request = Request {
        args: serde_json::json!({"command":"echo compatible", "machine":"build-box", "future_field":true}).to_string(),
        ..run_on()
    };
    let Reply::Done { text, failed } = answer(request, caller(table)).await else {
        panic!("no reply");
    };
    assert!(!failed && text.contains("compatible"), "{text}");
    assert!(parse::<JobArgs>(r#"{"id":"1", "future_field":true}"#).is_ok());
    assert!(parse::<SyncArgs>(r#"{"project":"example", "future_field":true}"#).is_ok());
}

/// Only a desktop saves the keys a node offers, and only for a node, never for an agent.
#[tokio::test]
async fn imported_keys_are_saved_by_a_desktop_for_a_node_only() {
    struct Saves;

    impl ProjectTools for Saves {
        fn call(&self, _args: String) -> futures::future::BoxFuture<'_, Reply> {
            Box::pin(async {
                Reply::Done {
                    text: "not used".to_owned(),
                    failed: true,
                }
            })
        }

        fn settings(&self, _args: String) -> futures::future::BoxFuture<'_, Reply> {
            Box::pin(async {
                Reply::Done {
                    text: "not used".to_owned(),
                    failed: true,
                }
            })
        }

        fn import_keys(&self, _args: String) -> futures::future::BoxFuture<'_, Reply> {
            Box::pin(async {
                Reply::Done {
                    text: "saved".to_owned(),
                    failed: false,
                }
            })
        }

        fn import_pi_settings(&self, _args: String) -> futures::future::BoxFuture<'_, Reply> {
            Box::pin(async {
                Reply::Done {
                    text: "saved".to_owned(),
                    failed: false,
                }
            })
        }
    }

    for (tool, args) in [
        (Tool::ImportKeys, r#"{"keys":[]}"#),
        (Tool::ImportPiSettings, r#"{"settings":[]}"#),
    ] {
        let request = Request {
            tool,
            args: args.to_owned(),
            ..run_on()
        };
        let peer = Table::Peer(iroh::SecretKey::generate().public());
        let desktop = Caller {
            from: Some(iroh::SecretKey::generate().public()),
            project_tools: Some(Arc::new(Saves)),
            ..caller(peer)
        };
        let own_agent = Caller {
            project_tools: Some(Arc::new(Saves)),
            ..caller(Table::Shared)
        };

        for (caller, saved) in [
            (desktop, true),
            (own_agent, false),
            (
                Caller {
                    from: Some(iroh::SecretKey::generate().public()),
                    ..self::caller(peer)
                },
                false,
            ),
        ] {
            let Reply::Done { text, failed } = answer(request.clone(), caller).await else {
                panic!("not done");
            };
            assert_eq!(!failed, saved, "{text}");
        }
    }
}

fn note() -> Request {
    Request {
        session: SessionId::from("a3f9c1").to_owned(),
        tool: Tool::AgentNote,
        args: "{}".to_owned(),
        approved: Default::default(),
    }
}

#[tokio::test]
async fn a_desktops_agent_call_is_answered_not_refused() {
    let agents = Some(Arc::new(crate::agents::Agents::new(
        crate::agents::Parts::default(),
    )));
    let from_desktop = Caller {
        from: Some(iroh::SecretKey::generate().public()),
        agents: agents.clone(),
        ..caller(Table::Shared)
    };
    let Reply::Done { text, failed } = answer(note(), from_desktop).await else {
        panic!("not a done reply");
    };
    assert!(!text.contains("own Beep MCP server"), "{text}");
    assert!(failed, "{text}");

    let own = Caller {
        from: None,
        agents,
        ..caller(Table::Shared)
    };
    let Reply::Done { text, failed } = answer(note(), own).await else {
        panic!("not a done reply");
    };
    assert!(failed && text.contains("own Beep MCP server"), "{text}");
}

#[tokio::test]
async fn a_companion_is_refused_controller_admin_and_team_tools() {
    use beep_mesh::{JOIN_ALPN, Mesh, PEER_ALPN};
    use iroh::{Endpoint, endpoint::presets, protocol::Router};

    let dir = tempfile::tempdir().expect("temp dir");
    let desktop_ep = Endpoint::builder(presets::Minimal)
        .transport_config(beep_mesh::transport_config())
        .bind()
        .await
        .expect("desktop endpoint");
    let desktop_mesh = Mesh::create(&dir.path().join("desktop"), desktop_ep.clone(), "desktop")
        .await
        .expect("desktop mesh");
    let (peer_proto, join_proto) = desktop_mesh.protocols();
    let desktop_router = Router::builder(desktop_ep.clone())
        .accept(PEER_ALPN, peer_proto)
        .accept(JOIN_ALPN, join_proto)
        .spawn();

    let ticket = desktop_mesh
        .invite_companion(Duration::from_secs(300))
        .await
        .expect("companion ticket");
    let comp_ep = Endpoint::builder(presets::Minimal)
        .transport_config(beep_mesh::transport_config())
        .bind()
        .await
        .expect("companion endpoint");
    let comp_id = comp_ep.id();
    let comp_mesh = Mesh::join(
        &dir.path().join("companion"),
        comp_ep.clone(),
        &ticket,
        "ext-companion",
    )
    .await
    .expect("companion joins");

    let comp_caller = Caller {
        from: Some(comp_id),
        desktop_here: true,
        mesh: Some(desktop_mesh.clone()),
        ..caller(Table::Peer(comp_id))
    };

    for tool in [
        Tool::ImportKeys,
        Tool::ImportPiSettings,
        Tool::Projects,
        Tool::TeamJoin,
        Tool::TeamRoster,
        Tool::TeamInvite,
        Tool::TeamApp,
        Tool::Team,
        Tool::TeamAsk,
        Tool::TeamDeliver,
        Tool::TeamPickup,
        Tool::AgentAdopt,
        Tool::AgentParent,
        Tool::AgentCount,
        Tool::AgentNote,
    ] {
        let req = Request {
            session: SessionId::from("companion"),
            tool,
            args: "{}".to_owned(),
            approved: Default::default(),
        };
        let Reply::Done { text, failed } = answer(req, comp_caller.clone()).await else {
            panic!("expected Reply::Done for {tool:?}");
        };
        assert!(
            failed && text.contains("mesh-admin or team rights"),
            "tool {tool:?} was not refused: failed={failed}, text={text}"
        );
    }

    // `join_team` smuggled inside `Tool::Projects` is refused for companions, while
    // safe project actions (`hosts`, `create`, `clone`, `found`, `import`, `remove`) reach `project_tools`.
    let join_smuggle = Request {
        session: SessionId::from("companion"),
        tool: Tool::Projects,
        args: r#"{"action":"join_team","ticket":"beepteam1x"}"#.to_owned(),
        approved: Default::default(),
    };
    let Reply::Done { text, failed } = answer(join_smuggle, comp_caller.clone()).await else {
        panic!("expected Reply::Done for join_team smuggle");
    };
    assert!(
        failed && text.contains("mesh-admin or team rights"),
        "{text}"
    );

    let allowed_projects = Request {
        session: SessionId::from("companion"),
        tool: Tool::Projects,
        args: r#"{"action":"hosts"}"#.to_owned(),
        approved: Default::default(),
    };
    let Reply::Done { text, failed } = answer(allowed_projects, comp_caller.clone()).await else {
        panic!("expected Reply::Done for allowed project action");
    };
    assert!(failed && text.contains("only the Beep desktop"), "{text}");

    // `Tool::BeepSettings` requires explicit approval even from a companion.
    let unapproved_settings = Request {
        session: SessionId::from("companion"),
        tool: Tool::BeepSettings,
        args: r#"{"key":"flsh.zdr","value":true}"#.to_owned(),
        approved: Default::default(),
    };
    let Reply::Done { text, failed } = answer(unapproved_settings, comp_caller.clone()).await
    else {
        panic!("expected Reply::Done for unapproved settings");
    };
    assert!(failed && text.contains("after the user approves"), "{text}");

    // With commands_off set, companion is refused compute/file/session tools too.
    let lending_off = Caller {
        commands_off: Some("Let Beep use this computer is off".to_owned()),
        ..comp_caller
    };
    for tool in [
        Tool::RunOn,
        Tool::SendFiles,
        Tool::SendFilesFrom,
        Tool::SyncProject,
        Tool::SendToAgent,
        Tool::AnswerAgent,
        Tool::StopAgent,
        Tool::HarnessInfo,
    ] {
        let req = Request {
            session: SessionId::from("companion"),
            tool,
            args: "{}".to_owned(),
            approved: Default::default(),
        };
        let Reply::Done { text, failed } = answer(req, lending_off.clone()).await else {
            panic!("expected Reply::Done for {tool:?}");
        };
        assert!(
            failed && text.contains("Let Beep use this computer is off"),
            "tool {tool:?} bypassed commands_off: failed={failed}, text={text}"
        );
    }

    drop(desktop_router);
    let _ = comp_mesh.close().await;
    let _ = desktop_mesh.close().await;
    comp_ep.close().await;
    desktop_ep.close().await;
}
