use super::*;
use crate::agents::compaction::{Policy, Route};
use futures::{SinkExt, sink, stream};
use serde_json::json;

fn actor() -> Actor {
    let (live, _) = watch::channel(Live::default());
    Actor {
        live,
        history: None,
        alerts: Arc::default(),
        checkouts: Arc::default(),
        node_stopping: Arc::default(),
        occupied: None,
        moving: false,
        agent: "test-agent".into(),
        acp_session: Some(SessionId::new("session-test")),
        banner: None,
        replays: false,
        reading_cost: false,
        offers: Offers {
            takes_images: Some(false),
            thinking: Some(SessionConfigId::new("effort")),
            switch: Some(ModelSwitch::ConfigOption(SessionConfigId::new("model"))),
            ..Offers::new()
        },
        ready_for_prompts: true,
        recovery: None,
        resend: None,
        left_plan_for: None,
        returning: None,
        compactor: Compactor::new(Route::Advertised, Policy::Off),
        backlog: Backlog::default(),
        sent: 0,
        context_turn: false,
        kept_title: false,
        turn: None,
        held_end: None,
        stop_within: Duration::from_secs(1),
        running: HashSet::new(),
        brief: None,
        standing: None,
        asked: VecDeque::new(),
        next_question: 1,
        stderr: VecDeque::new(),
        replies: FuturesUnordered::new(),
    }
}

async fn with_actor(test: impl AsyncFnOnce(Actor, ConnectionTo<Agent>)) {
    let outgoing = sink::drain::<String>().sink_map_err(|error| match error {});
    let transport =
        agent_client_protocol::Lines::new(outgoing, stream::pending::<std::io::Result<String>>());
    Builder::new(Client)
        .connect_with(transport, async |cx| {
            test(actor(), cx).await;
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_steer_waits_for_the_turn_the_user_stopped() {
    with_actor(async |mut actor, cx| {
        actor.offers.steering = acp::Steering::Method;
        actor.sent += 1;
        actor.turn = Some(Turn::new(actor.sent));
        actor
            .command(&cx, Command::Cancel { by_user: true })
            .unwrap()
            .unwrap();
        actor
            .backlog
            .push(Prompt::from("it's dark now".to_owned()), true);

        actor.steer_now(&cx).unwrap();

        assert!(!actor.backlog.is_steering());
        assert_eq!(actor.backlog.waiting(), 1);
    })
    .await;
}

#[tokio::test]
async fn taking_steers_back_also_takes_the_one_sent_to_the_agent() {
    with_actor(async |mut actor, cx| {
        // The reply, and whether the adapter still takes steers after it.
        let replies = [
            (
                Ok(json!({"outcome": "promptRequired"})),
                acp::Steering::Method,
            ),
            (Ok(json!({"outcome": "failed"})), acp::Steering::None),
            (
                Err(agent_client_protocol::Error::internal_error()),
                acp::Steering::None,
            ),
        ];

        for (reply, still_steers) in replies {
            actor.offers.steering = acp::Steering::Method;
            actor
                .backlog
                .begin_steer(Prompt::from("old text".to_owned()));
            actor.show_queued();
            assert_eq!(
                watched::read_sent(&actor.live, |live| live.info.state.queued_messages.clone()),
                ["old text"]
            );

            actor.command(&cx, Command::DropSteers).unwrap().unwrap();

            assert_eq!(
                watched::read_sent(&actor.live, |live| live.info.state.queued),
                0
            );

            // The adapter could not inject it: it must not come back as a prompt.
            actor.steered(&cx, reply).unwrap();
            assert!(!actor.backlog.has_prompts());
            assert!(!actor.backlog.is_steering());
            assert!(actor.turn.is_none());
            assert_eq!(actor.offers.steering, still_steers);
        }
    })
    .await;
}

#[test]
fn a_dropped_server_tool_call_does_not_fail_the_turn() {
    let failed = |message: &str, kind: Option<&str>| {
        let mut e = agent_client_protocol::Error::internal_error();
        e.message = message.to_owned();
        e.data = kind.map(|kind| json!({"errorKind": kind}));
        e
    };
    let stuck = |ids: &str| {
        failed(
            &format!(
                "Internal error: Claude ended the turn without returning results for tool calls: {ids}"
            ),
            Some("incomplete_tool_call"),
        )
    };

    assert!(lost_server_tools(&stuck("srvtoolu_01a")));
    assert!(lost_server_tools(&stuck("srvtoolu_01a, srvtoolu_01b")));
    assert!(!lost_server_tools(&stuck("srvtoolu_01a, toolu_01c")));
    assert!(!lost_server_tools(&stuck("")));
    assert!(!lost_server_tools(&failed(
        "Internal error: srvtoolu_01a",
        None
    )));
}

#[test]
fn the_adapter_banner_is_left_out_once() {
    let mut actor = actor();
    actor.banner = Some("pi v1.0.0".into());

    assert!(actor.is_banner("pi v1.0.0"));
    assert!(!actor.is_banner("pi v1.0.0"));
    assert!(!actor.is_banner("an answer"));

    actor.acp_session = None;
    assert!(actor.is_banner("pi v1.0.0"));

    actor.replays = true;
    assert!(!actor.is_banner("a replayed answer"));
}

#[tokio::test]
async fn a_steer_during_an_autonomous_turn_goes_out_as_a_prompt() {
    with_actor(async |mut actor, cx| {
        actor.offers.steering = acp::Steering::Method;
        actor
            .live
            .send_modify(|live| live.info.state.status = Status::Idle);

        let spawned = |id: &str| {
            Event::Task(acp::AsyncTask::Spawned {
                async_task_id: id.into(),
                name: "Claude is working".into(),
                task_type: "turn".into(),
                description: String::new(),
                can_stop: true,
                output_file_path: None,
                tool_call_id: None,
            })
        };
        let ended = |id: &str| {
            Event::Task(acp::AsyncTask::StateUpdate {
                async_task_id: id.into(),
                state: "completed".into(),
                summary: None,
                output_file_path: None,
                tool_call_id: None,
            })
        };

        actor.event(&cx, spawned("turn-1")).unwrap();
        assert_eq!(
            watched::read_sent(&actor.live, Live::status),
            Status::Working
        );
        assert!(actor.turn.is_none());

        actor
            .command(&cx, Command::Steer("where are the keys?".to_owned().into()))
            .unwrap()
            .unwrap();
        assert!(actor.turn.is_some(), "sent as a prompt");
        assert!(!actor.backlog.has_prompts());
        assert!(!actor.backlog.is_steering());
        assert_eq!(
            watched::read_sent(&actor.live, |live| live.info.state.queued),
            0
        );

        // End that prompt and the autonomous turn; test a steer held behind an open question.
        let request = actor.turn.as_ref().unwrap().request;
        actor
            .reply(
                &cx,
                Reply::Prompt {
                    request,
                    result: Ok(PromptResponse::new(
                        agent_client_protocol::v1::schema::StopReason::EndTurn,
                    )),
                },
            )
            .unwrap();
        actor.event(&cx, ended("turn-1")).unwrap();
        assert_eq!(watched::read_sent(&actor.live, Live::status), Status::Idle);

        actor.event(&cx, spawned("turn-2")).unwrap();
        let (reply, _answer) = oneshot::channel();
        actor
            .command(
                &cx,
                Command::Ask {
                    question: super::super::Asking {
                        text: "Proceed?".into(),
                        detail: None,
                        options: Vec::new(),
                    },
                    reply,
                },
            )
            .unwrap()
            .unwrap();
        actor
            .command(&cx, Command::Steer("after question".to_owned().into()))
            .unwrap()
            .unwrap();
        assert!(actor.turn.is_none(), "waits while the question is open");
        assert_eq!(actor.backlog.waiting(), 1);

        let id = watched::read_sent(&actor.live, |live| live.info.question.as_ref().unwrap().id);
        actor
            .command(
                &cx,
                Command::Answer {
                    question: id,
                    reply: "yes".into(),
                },
            )
            .unwrap()
            .unwrap();
        assert!(actor.turn.is_some(), "sent once the question clears");
        assert!(!actor.backlog.has_prompts());

        // End the prompt, hold a steer directly, and verify task completion drains it too.
        let request = actor.turn.as_ref().unwrap().request;
        actor
            .reply(
                &cx,
                Reply::Prompt {
                    request,
                    result: Ok(PromptResponse::new(
                        agent_client_protocol::v1::schema::StopReason::EndTurn,
                    )),
                },
            )
            .unwrap();
        actor
            .backlog
            .push(Prompt::from("held until task ends".to_owned()), true);
        actor.show_queued();
        actor.event(&cx, ended("turn-2")).unwrap();
        assert!(
            actor.turn.is_some(),
            "autonomous turn end drains waiting steers"
        );
        assert!(!actor.backlog.has_prompts());
    })
    .await;
}

#[tokio::test]
async fn a_steer_during_compaction_waits_for_compaction_to_finish() {
    with_actor(async |mut actor, cx| {
        actor.offers.steering = acp::Steering::Method;
        actor.compactor = Compactor::new(Route::Advertised, Policy::AtTokens(100));
        actor.live.send_modify(|live| {
            live.info.context = Some(beep_proto::AgentContext {
                used: 150,
                size: 200,
            });
            live.commands.push(beep_proto::node::agent::AgentCommand {
                name: "compact".into(),
                description: String::new(),
                hint: String::new(),
            });
        });

        actor.turn_done(&cx, StopReason::EndTurn, None, false);
        assert!(actor.compactor.running());
        assert!(actor.turn.is_none());

        actor
            .command(&cx, Command::Steer("after compact".to_owned().into()))
            .unwrap()
            .unwrap();
        assert!(actor.turn.is_none(), "waits while /compact runs");
        assert_eq!(actor.backlog.waiting(), 1);

        actor
            .reply(
                &cx,
                Reply::Compacted(Ok(PromptResponse::new(
                    agent_client_protocol::v1::schema::StopReason::EndTurn,
                ))),
            )
            .unwrap();
        assert!(!actor.compactor.running());
        assert!(actor.turn.is_some(), "sent once /compact finishes");
        assert!(!actor.backlog.has_prompts());
    })
    .await;
}

#[tokio::test]
async fn a_failed_reply_for_an_echoed_steer_after_a_stop_keeps_steering_on() {
    with_actor(async |mut actor, cx| {
        actor.offers.steering = acp::Steering::Method;
        actor
            .backlog
            .begin_steer(Prompt::from("make it blue".to_owned()));
        actor.backlog.steering_mut().unwrap().shown = true;

        actor
            .command(&cx, Command::Cancel { by_user: false })
            .unwrap()
            .unwrap();
        actor
            .steered(&cx, Err(agent_client_protocol::Error::internal_error()))
            .unwrap();

        assert_eq!(actor.offers.steering, acp::Steering::Method);
        assert!(!actor.backlog.has_prompts());
    })
    .await;
}

#[tokio::test]
async fn prompt_steering_supersedes_running_turn_without_ending_it_early() {
    with_actor(async |mut actor, cx| {
        actor.offers.steering = acp::Steering::Prompt;
        actor
            .command(&cx, Command::Prompt("start migration".to_owned().into()))
            .unwrap()
            .unwrap();
        assert_eq!(
            actor.turn.as_ref().map(|t| (t.number, t.request)),
            Some((1, 1))
        );

        actor
            .command(&cx, Command::Steer("child one done".to_owned().into()))
            .unwrap()
            .unwrap();
        assert_eq!(
            actor
                .turn
                .as_ref()
                .map(|t| (t.number, t.request, t.steering)),
            Some((1, 1, Some(2)))
        );

        // A second steer arriving before request 1 yields waits briefly in the backlog.
        actor
            .command(&cx, Command::Steer("child two done".to_owned().into()))
            .unwrap()
            .unwrap();
        assert_eq!(actor.backlog.waiting(), 2);

        let response_with_tokens = |tokens: u64| {
            let mut done =
                PromptResponse::new(agent_client_protocol::v1::schema::StopReason::EndTurn);
            done.usage = Some(agent_client_protocol::v1::schema::Usage::new(
                tokens, tokens, 0,
            ));
            done
        };

        // Request 1 yields to request 2; request 3 immediately goes out for the second steer.
        actor
            .reply(
                &cx,
                Reply::Prompt {
                    request: 1,
                    result: Ok(response_with_tokens(100)),
                },
            )
            .unwrap();
        assert_eq!(
            actor
                .turn
                .as_ref()
                .map(|t| (t.number, t.request, t.steering)),
            Some((1, 2, Some(3)))
        );
        assert_eq!(
            watched::read_sent(&actor.live, Live::status),
            Status::Working
        );
        assert_eq!(watched::read_sent(&actor.live, |live| live.info.turns), 0);

        // Request 2 yields to request 3; queue is now empty and turn 1 still runs.
        actor
            .reply(
                &cx,
                Reply::Prompt {
                    request: 2,
                    result: Ok(response_with_tokens(50)),
                },
            )
            .unwrap();
        assert_eq!(
            actor
                .turn
                .as_ref()
                .map(|t| (t.number, t.request, t.steering)),
            Some((1, 3, None))
        );
        assert_eq!(
            watched::read_sent(&actor.live, |live| live.info.state.queued),
            0
        );
        assert_eq!(
            watched::read_sent(&actor.live, Live::status),
            Status::Working
        );

        // Request 3 ends the turn; all three usages count toward the session's tokens.
        actor
            .reply(
                &cx,
                Reply::Prompt {
                    request: 3,
                    result: Ok(response_with_tokens(25)),
                },
            )
            .unwrap();
        assert!(actor.turn.is_none());
        let (status, turns, tokens, entries) = watched::read_sent(&actor.live, |live| {
            (
                live.status(),
                live.info.turns,
                live.info.tokens,
                live.transcript(10).0,
            )
        });
        assert_eq!(status, Status::Idle);
        assert_eq!(turns, 1);
        assert_eq!(tokens, 175);
        let texts: Vec<&str> = entries.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(
            texts,
            ["start migration", "child one done", "child two done"]
        );
    })
    .await;
}

#[tokio::test]
async fn prompt_steering_waits_behind_forms_and_permission_rejections() {
    let (events_tx, mut events_rx) = mpsc::channel(4);
    let outgoing = sink::drain::<String>().sink_map_err(|error| match error {});
    let incoming = stream::iter([Ok::<_, std::io::Error>(
        json!({
            "jsonrpc": "2.0",
            "id": "e1",
            "method": "elicitation/create",
            "params": {
                "mode": "form",
                "sessionId": "session-test",
                "message": "Which mode?",
                "requestedSchema": {
                    "type": "object",
                    "properties": {
                        "q0": {"type": "string", "title": "Which mode?"}
                    }
                }
            }
        })
        .to_string(),
    )])
    .chain(stream::pending());
    let transport = agent_client_protocol::Lines::new(outgoing, incoming);

    Builder::new(Client)
        .on_receive_dispatch(
            async move |dispatch: Dispatch, _cx| {
                if let Dispatch::Request(message, responder) = dispatch {
                    let _ = events_tx
                        .send(Event::Elicitation(message, Box::new(responder.cast())))
                        .await;
                    return Ok(Handled::Yes);
                }
                Ok(Handled::No {
                    message: dispatch,
                    retry: false,
                })
            },
            on_receive_dispatch!(),
        )
        .connect_with(transport, async |cx| {
            let mut actor = actor();
            actor.offers.steering = acp::Steering::Prompt;
            actor
                .command(&cx, Command::Prompt("start".to_owned().into()))
                .unwrap()
                .unwrap();

            // Simulate Antigravity rejecting an in-flight steer because a question just opened.
            actor
                .command(&cx, Command::Steer("early steer".to_owned().into()))
                .unwrap()
                .unwrap();
            let mut busy = agent_client_protocol::Error::internal_error();
            busy.message =
                "the running prompt is waiting for a permission or question answer; answer it or send session/cancel, then send this prompt again".into();
            actor
                .reply(
                    &cx,
                    Reply::Prompt {
                        request: 2,
                        result: Err(busy),
                    },
                )
                .unwrap();
            assert_eq!(
                actor.turn.as_ref().map(|t| (t.request, t.steering, t.steer_after)),
                Some((1, None, false)),
                "original prompt stays open and steer remains eligible after the question"
            );
            assert_eq!(actor.backlog.waiting(), 1);

            // Open an elicitation form: a tagged child notice must queue, not answer the form.
            let elicitation = events_rx.recv().await.expect("elicitation arrived");
            actor.event(&cx, elicitation).unwrap();
            let child_note =
                crate::tags::from_child("c1@build-box", "Helper", "finished", "Passed.");
            actor
                .command(&cx, Command::Steer(child_note.into()))
                .unwrap()
                .unwrap();
            assert_eq!(
                actor.asked.len(),
                1,
                "tagged child message does not consume the open form"
            );
            assert_eq!(actor.backlog.waiting(), 2);

            // Plain user text answers the form and dispatches both waiting steers as one prompt.
            actor
                .command(&cx, Command::Steer("fast".to_owned().into()))
                .unwrap()
                .unwrap();
            assert!(actor.asked.is_empty());
            assert_eq!(
                actor.turn.as_ref().and_then(|t| t.steering),
                Some(3),
                "answering the form dispatches the merged steers"
            );
            Ok(())
        })
        .await
        .unwrap();
}

fn lost(session: &str) -> agent_client_protocol::Error {
    let mut e = agent_client_protocol::Error::new(
        agent_client_protocol::ErrorCode::RESOURCE_NOT_FOUND,
        "Resource not found",
    );
    e.data = Some(json!({"sessionId": session}));
    e
}

fn recovery() -> Recovery {
    Recovery {
        cwd: PathBuf::from("/srv/project"),
        mcp_servers: Vec::new(),
        subagents: true,
        system: None,
    }
}

#[tokio::test]
async fn a_lost_session_is_resumed_and_the_prompt_sent_again_once() {
    with_actor(async |mut actor, cx| {
        actor.recovery = Some(recovery());
        actor.backlog.push(Prompt::from("hello".to_owned()), false);
        actor.next_prompt(&cx);
        let request = actor.sent;

        actor
            .prompt_replied(&cx, request, Err(lost("session-test")))
            .unwrap();

        assert!(actor.turn.is_none());
        assert!(actor.resend.is_some());
        assert!(!actor.can_prompt());
        assert_eq!(watched::read_sent(&actor.live, |live| live.info.turns), 0);

        assert!(
            actor
                .reply(&cx, Reply::Recovered(Ok(json!({}))))
                .unwrap()
                .is_none()
        );

        assert!(actor.resend.is_none());
        let turn = actor.turn.as_ref().expect("the prompt went again");
        assert!(turn.sent.is_none());
        let users = watched::read_sent(&actor.live, |live| {
            live.transcript(10)
                .0
                .iter()
                .filter(|entry| entry.kind == EntryKind::User)
                .count()
        });
        assert_eq!(users, 1);

        // Lost again: the turn fails rather than resuming a second time.
        let request = turn.request;
        actor
            .prompt_replied(&cx, request, Err(lost("session-test")))
            .unwrap();

        assert!(actor.turn.is_none());
        assert!(actor.resend.is_none());
        assert_eq!(
            watched::read_sent(&actor.live, |live| live.info.state.last_stop),
            Some(StopReason::Failed)
        );
    })
    .await;
}

#[tokio::test]
async fn another_sessions_lost_error_fails_the_turn() {
    with_actor(async |mut actor, cx| {
        actor.recovery = Some(recovery());
        actor.backlog.push(Prompt::from("hello".to_owned()), false);
        actor.next_prompt(&cx);
        let request = actor.sent;

        actor
            .prompt_replied(&cx, request, Err(lost("another-session")))
            .unwrap();

        assert!(actor.resend.is_none());
        assert_eq!(
            watched::read_sent(&actor.live, |live| live.info.state.last_stop),
            Some(StopReason::Failed)
        );
    })
    .await;
}

/// A turn lost its session and is waiting for the resume.
fn recovering(actor: &mut Actor, cx: &ConnectionTo<Agent>) {
    actor.recovery = Some(recovery());
    actor.backlog.push(Prompt::from("hello".to_owned()), false);
    actor.next_prompt(cx);
    let request = actor.sent;
    actor
        .prompt_replied(cx, request, Err(lost("session-test")))
        .unwrap();
    assert!(actor.resend.is_some());
}

fn last_turn(actor: &Actor) -> (Option<StopReason>, Option<String>) {
    watched::read_sent(&actor.live, |live| {
        (live.info.state.last_stop, live.info.state.error.clone())
    })
}

#[tokio::test]
async fn stopping_while_the_session_resumes_sends_nothing() {
    with_actor(async |mut actor, cx| {
        recovering(&mut actor, &cx);

        actor
            .command(&cx, Command::Cancel { by_user: true })
            .unwrap()
            .unwrap();
        assert_eq!(last_turn(&actor).0, Some(StopReason::Cancelled));

        actor.reply(&cx, Reply::Recovered(Ok(json!({})))).unwrap();

        assert!(actor.turn.is_none());
        assert!(actor.can_prompt());
    })
    .await;
}

#[tokio::test]
async fn a_session_that_cannot_resume_fails_the_turn_and_takes_prompts() {
    with_actor(async |mut actor, cx| {
        recovering(&mut actor, &cx);

        actor
            .reply(
                &cx,
                Reply::Recovered(Err(agent_client_protocol::Error::internal_error())),
            )
            .unwrap();

        let (stop, error) = last_turn(&actor);
        assert_eq!(stop, Some(StopReason::Failed));
        assert!(error.unwrap().contains("reopen the session"));
        assert!(actor.resend.is_none());
        assert!(actor.can_prompt());
    })
    .await;
}

#[tokio::test]
async fn a_lost_session_without_resume_fails_with_a_hint() {
    with_actor(async |mut actor, cx| {
        actor.backlog.push(Prompt::from("hello".to_owned()), false);
        actor.next_prompt(&cx);
        let request = actor.sent;

        actor
            .prompt_replied(&cx, request, Err(lost("session-test")))
            .unwrap();

        let (stop, error) = last_turn(&actor);
        assert_eq!(stop, Some(StopReason::Failed));
        assert!(error.unwrap().contains("reopen it to continue"));
    })
    .await;
}
