use super::*;
use crate::tools::Node;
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
async fn a_node_that_may_not_run_commands_here_gets_no_files_sent() {
    let lending_off = Caller {
        commands_off: Some("Let Beep use this computer is off".to_owned()),
        ..caller(Table::Peer(iroh::SecretKey::generate().public()))
    };
    let send = Request {
        session: SessionId::from("a3f9c1"),
        tool: Tool::SendFilesFrom,
        args: r#"{"machine":"box-b","paths":["/etc/hosts"]}"#.to_owned(),
        approved: Default::default(),
    };
    let Reply::Done { text, failed } = answer(send, lending_off).await else {
        panic!("not done");
    };
    assert!(
        failed && text.contains("Let Beep use this computer is off"),
        "{text}"
    );
}

#[tokio::test]
async fn a_nodes_file_and_sync_requests_reach_the_transfer_handlers() {
    let table = Table::Peer(iroh::SecretKey::generate().public());
    let receiving = caller(table);
    let send = Request {
        session: SessionId::from("a3f9c1").to_owned(),
        tool: Tool::SendFiles,
        args: "{}".to_owned(),
        approved: Default::default(),
    };
    let Reply::Done { text, failed } = answer(send, receiving.clone()).await else {
        panic!("not done");
    };
    assert!(
        failed && text.contains("file transfers did not start"),
        "{text}"
    );
    let sync = Request {
        session: SessionId::from("a3f9c1").to_owned(),
        tool: Tool::SyncProject,
        args: r#"{"project":"game"}"#.to_owned(),
        approved: Default::default(),
    };
    let Reply::Done { text, failed } = answer(sync, receiving).await else {
        panic!("not done");
    };
    assert!(failed && text.contains("Sync did not start"), "{text}");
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
async fn background_run_stops_at_its_timeout() {
    use beep_proto::node::process::TaskState;

    let table = Table::Peer(iroh::SecretKey::generate().public());
    let mut changes = crate::events::system().subscribe();
    let command = if cfg!(windows) {
        "Write-Output ready; Start-Sleep -Seconds 300"
    } else {
        "sleep 300 & echo $!; wait"
    };
    let request = Request {
        args: serde_json::json!({"command": command, "background": true, "timeout_secs": 1})
            .to_string(),
        ..run_on()
    };
    let Reply::Done { text, failed } = answer(request, caller(table)).await else {
        panic!("no start reply");
    };
    assert!(!failed, "{text}");
    let id = text
        .split("Job id: ")
        .nth(1)
        .unwrap()
        .split('.')
        .next()
        .unwrap()
        .parse()
        .map(TaskId)
        .unwrap();
    let ended = timeout(Duration::from_secs(15), async {
        loop {
            let status = tasks::answer(table, TaskRequest::Status { id }).await;
            if let TaskReply::Status { task, lines, .. } = status
                && !task.state.is_running()
            {
                return (task.state, lines);
            }

            // Subscribe before starting, so no state change can be missed.
            let _ = changes.recv().await;
        }
    })
    .await;

    if ended.is_err() {
        tasks::answer(table, TaskRequest::Stop { id }).await;
    }

    let (state, lines) = ended.expect("the background job honors its one-second timeout");
    assert_eq!(state, TaskState::Stopped);
    assert!(!lines.is_empty(), "the command actually started");

    #[cfg(target_os = "linux")]
    {
        let pid: u32 = lines[0].parse().unwrap();
        timeout(Duration::from_secs(5), async {
            loop {
                let stat = tokio::fs::read_to_string(format!("/proc/{pid}/stat"))
                    .await
                    .unwrap_or_default();
                if !stat
                    .rsplit_once(") ")
                    .is_some_and(|(_, rest)| !rest.starts_with('Z'))
                {
                    break;
                }

                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the timeout also stops the child process");
    }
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

/// What a desktop from before a tool answers it with is what `too_old` looks for.
#[tokio::test]
async fn a_desktop_that_does_not_know_a_tool_is_seen_as_too_old() {
    let table = Table::Peer(iroh::SecretKey::generate().public());
    let request = Request {
        tool: Tool::Unknown,
        ..run_on()
    };
    let reply = answer(request, caller(table)).await;

    assert!(crate::peer_stream::too_old(&reply), "{reply:?}");
}

#[tokio::test]
async fn a_node_gets_a_projects_answer_from_a_desktop_and_a_refusal_otherwise() {
    struct Projects;

    impl ProjectTools for Projects {
        fn call(&self, _args: String) -> futures::future::BoxFuture<'_, Reply> {
            Box::pin(async {
                Reply::Done {
                    text: "no hosts".to_owned(),
                    failed: false,
                }
            })
        }

        fn settings(&self, _args: String) -> futures::future::BoxFuture<'_, Reply> {
            Box::pin(async {
                Reply::Done {
                    text: "set".to_owned(),
                    failed: false,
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

    let table = Table::Peer(iroh::SecretKey::generate().public());
    let request = Request {
        tool: Tool::Projects,
        args: r#"{"action":"hosts"}"#.to_owned(),
        ..run_on()
    };
    let with = Caller {
        project_tools: Some(Arc::new(Projects)),
        ..caller(table)
    };

    let Reply::Done { text, failed } = answer(request.clone(), with).await else {
        panic!("not done");
    };
    assert!(!failed && text == "no hosts", "{text}");

    let Reply::Done { text, failed } = answer(request, caller(table)).await else {
        panic!("not done");
    };
    assert!(failed && text.contains("only the Beep desktop"), "{text}");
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

/// A team's gateway starts issue sessions on any machine of the mesh with
/// the project: from a desktop's own node, and on a desktop.
#[tokio::test]
async fn team_pickup_is_taken_from_a_desktop_and_on_one() {
    let pickup = Request {
        session: SessionId::default(),
        tool: Tool::TeamPickup,
        args: "{}".to_owned(),
        approved: Default::default(),
    };
    let node = Table::Peer(iroh::SecretKey::generate().public());
    let desktop = Caller {
        desktop_here: true,
        ..caller(node)
    };

    for caller in [caller(Table::Shared), desktop] {
        let Reply::Done { text, failed } = answer(pickup.clone(), caller).await else {
            panic!("not done");
        };
        // Past the gate: this test machine acts for no team.
        assert!(failed);
        assert_eq!(text, "This machine does not act for a team.");
    }
}

/// A desktop that acts for a team lists a node's agents through its
/// controller connection.
#[tokio::test]
async fn a_desktop_lists_a_nodes_agents() {
    let dir = tempfile::tempdir().unwrap();
    let node = Node::test(dir.path()).await;
    let request = |tool, args: &str| Request {
        session: SessionId::default(),
        tool,
        args: args.to_owned(),
        approved: Default::default(),
    };

    let Reply::Done { text, failed } =
        answer(request(Tool::ListAgents, "{}"), Caller::of(&node)).await
    else {
        panic!("not done");
    };
    assert!(!failed, "{text}");
    assert_eq!(text, "[]");

    let start = request(Tool::StartAgent, r#"{"harness":"codex","prompt":"hi"}"#);
    let Reply::Done { failed, .. } = answer(start, Caller::of(&node)).await else {
        panic!("not done");
    };
    assert!(failed);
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
async fn a_desktops_start_agent_is_refused_while_commands_are_off() {
    let agents = Some(Arc::new(crate::agents::Agents::new(
        crate::agents::Parts::default(),
    )));
    let start = Request {
        tool: Tool::StartAgent,
        args: r#"{"harness":"codex","prompt":"hi"}"#.to_owned(),
        ..note()
    };
    let off = Caller {
        from: Some(iroh::SecretKey::generate().public()),
        agents,
        commands_off: Some("box doesn't run commands: Let Beep use this computer is off".into()),
        ..caller(Table::Shared)
    };
    let Reply::Done { text, failed } = answer(start, off).await else {
        panic!("not a done reply");
    };
    assert!(
        failed && text.contains("Let Beep use this computer is off"),
        "{text}"
    );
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
    // safe project actions (`hosts`, `create`, `clone`, `found`, `import`) reach `project_tools`.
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
