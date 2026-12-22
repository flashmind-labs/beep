use super::*;
use crate::agents::compaction::{Policy, Route};
use crate::agents::session::turns;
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
        models: None,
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
        pending_retry: None,
        retry_delay: turns::RETRY_DELAY,
        retry_window: turns::RETRY_WINDOW,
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
            let prompt = Prompt::from("old text".to_owned());
            let request = acp::steering(&SessionId::new("session-test"), &prompt).unwrap();
            let cancel = actor.send_cancellable(&cx, request, Reply::Steered);
            actor.backlog.begin_steer(prompt, cancel);
            actor.show_queued();
            assert_eq!(
                watched::read_sent(&actor.live, |live| live.info.state.queued_messages.clone()),
                ["old text"]
            );

            let (done, mut taken) = oneshot::channel();
            actor.backlog.take_back(&[], done).unwrap();
            actor.show_queued();
            assert!(taken.try_recv().is_err(), "waits for the agent");

            assert_eq!(
                watched::read_sent(&actor.live, |live| live.info.state.queued),
                0
            );

            // The adapter could not inject it: it must not come back as a prompt.
            actor.steered(&cx, reply).unwrap();
            assert_eq!(taken.try_recv(), Ok(Ok(())));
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
            .begin_steer(Prompt::from("make it blue".to_owned()), None);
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

#[test]
fn agy_error_classifier_retries_unknown_and_transient_codes_only() {
    use turns::{retryable_acp_error, retryable_agy_notice};

    for retryable in [
        "\n\u{26a0} NOT_FOUND (code 404): Requested entity was not found.\n",
        "\u{26a0}\u{fe0f} INTERNAL (code 500): Internal error encountered.",
        "\u{26a0} UNAVAILABLE (code 503): Service unavailable.",
        "\u{26a0} HTTP/1.1 502 Bad Gateway",
        "\u{26a0} MYSTERY_STATUS (code 525): Unexpected upstream failure.",
        "\u{26a0} NOT_FOUND: entity missing",
        "Earlier line\n\u{26a0} DEADLINE_EXCEEDED (code 504): timed out",
    ] {
        assert!(
            retryable_agy_notice(retryable).is_some(),
            "expected retryable: {retryable:?}"
        );
    }

    for skipped in [
        "\u{26a0} RESOURCE_EXHAUSTED (code 429): Quota exceeded",
        "\u{26a0} Model quota exhausted; resets in 2h",
        "\u{26a0} UNAVAILABLE (code 503): Server overloaded, try again later",
        "\u{26a0} UNAUTHENTICATED (code 401): Invalid credentials",
        "\u{26a0} PERMISSION_DENIED (code 403): Access denied",
        "\u{26a0} PAYMENT_REQUIRED (code 402): Billing issue",
        "\u{26a0} INVALID_ARGUMENT (code 400): Request invalid",
        "\u{26a0} CANCELLED (code 499): Request cancelled",
        "\u{26a0} Be careful editing this file",
        "\u{26a0} Note: exit code 0",
        "Done! All tests pass.",
    ] {
        assert!(
            retryable_agy_notice(skipped).is_none(),
            "expected non-retryable: {skipped:?}"
        );
    }

    let transient_rpc = agent_client_protocol::Error::internal_error()
        .data("NOT_FOUND (code 404): Requested entity was not found.");
    assert!(retryable_acp_error(&transient_rpc));

    let throttled_rpc = agent_client_protocol::Error::internal_error()
        .data("RESOURCE_EXHAUSTED (code 429): Too many requests");
    assert!(!retryable_acp_error(&throttled_rpc));

    let invalid_params = agent_client_protocol::Error::invalid_params().data("code 404");
    assert!(!retryable_acp_error(&invalid_params));
}

fn agy_notice(actor: &mut Actor, text: &str) {
    actor.live.send_modify(|live| {
        live.apply(&SessionUpdate::AgentMessageChunk(
            agent_client_protocol::v1::schema::ContentChunk::new(ContentBlock::Text(
                agent_client_protocol::v1::schema::TextContent::new(text),
            )),
        ));
    });
}

fn end_turn() -> PromptResponse {
    PromptResponse::new(agent_client_protocol::v1::schema::StopReason::EndTurn)
}

#[tokio::test]
async fn agy_retries_transient_error_notice_and_finishes_on_success() {
    with_actor(async |mut actor, cx| {
        actor.agent = "agy".into();
        actor
            .backlog
            .push(Prompt::from("review it".to_owned()), false);
        actor.next_prompt(&cx);
        let first = actor.sent;

        agy_notice(
            &mut actor,
            "\n\u{26a0} NOT_FOUND (code 404): Requested entity was not found.\n",
        );
        actor.prompt_replied(&cx, first, Ok(end_turn())).unwrap();

        assert!(actor.pending_retry.is_some());
        assert!(!actor.can_prompt());
        assert_eq!(
            watched::read_sent(&actor.live, Live::status),
            Status::Working
        );
        assert_eq!(watched::read_sent(&actor.live, |live| live.info.turns), 0);

        actor.retry_due(&cx);
        assert!(actor.pending_retry.is_none());
        let retry_request = actor.sent;
        assert_eq!(retry_request, first + 1);

        agy_notice(&mut actor, "Review complete.");
        actor
            .prompt_replied(&cx, retry_request, Ok(end_turn()))
            .unwrap();

        assert!(actor.pending_retry.is_none());
        assert!(actor.turn.is_none());
        assert_eq!(watched::read_sent(&actor.live, Live::status), Status::Idle);
        assert_eq!(watched::read_sent(&actor.live, |live| live.info.turns), 1);
    })
    .await;
}

#[tokio::test]
async fn agy_retries_at_least_three_times_then_gives_up_after_window() {
    with_actor(async |mut actor, cx| {
        actor.agent = "agy".into();
        actor.retry_delay = Duration::from_millis(1);
        actor.retry_window = Duration::ZERO;
        actor
            .backlog
            .push(Prompt::from("review it".to_owned()), false);
        actor.next_prompt(&cx);

        for attempt in 1..=turns::MIN_RETRIES {
            let request = actor.sent;
            agy_notice(
                &mut actor,
                "\n\u{26a0} NOT_FOUND (code 404): Requested entity was not found.\n",
            );
            actor.prompt_replied(&cx, request, Ok(end_turn())).unwrap();

            let pending = actor
                .pending_retry
                .as_ref()
                .expect("should keep retrying until MIN_RETRIES");
            assert_eq!(pending.retry.attempts, attempt);
            actor.retry_due(&cx);
        }

        let last = actor.sent;
        agy_notice(
            &mut actor,
            "\n\u{26a0} NOT_FOUND (code 404): Requested entity was not found.\n",
        );
        actor.prompt_replied(&cx, last, Ok(end_turn())).unwrap();

        assert!(actor.pending_retry.is_none());
        assert!(actor.turn.is_none());
        assert_eq!(watched::read_sent(&actor.live, Live::status), Status::Idle);
        assert_eq!(watched::read_sent(&actor.live, |live| live.info.turns), 1);
    })
    .await;
}

#[tokio::test]
async fn agy_does_not_retry_throttling_or_retrigger_on_empty_retry() {
    with_actor(async |mut actor, cx| {
        actor.agent = "agy".into();
        actor
            .backlog
            .push(Prompt::from("review it".to_owned()), false);
        actor.next_prompt(&cx);
        let first = actor.sent;

        agy_notice(
            &mut actor,
            "\n\u{26a0} RESOURCE_EXHAUSTED (code 429): Quota exceeded\n",
        );
        actor.prompt_replied(&cx, first, Ok(end_turn())).unwrap();

        assert!(actor.pending_retry.is_none());
        assert_eq!(watched::read_sent(&actor.live, Live::status), Status::Idle);

        // Next turn hits a retryable 404, but the retry finishes without new chunks.
        actor
            .backlog
            .push(Prompt::from("try again".to_owned()), false);
        actor.next_prompt(&cx);
        let second = actor.sent;
        agy_notice(
            &mut actor,
            "\n\u{26a0} NOT_FOUND (code 404): Requested entity was not found.\n",
        );
        actor.prompt_replied(&cx, second, Ok(end_turn())).unwrap();
        assert!(actor.pending_retry.is_some());

        actor.retry_due(&cx);
        let retry_request = actor.sent;
        actor
            .prompt_replied(&cx, retry_request, Ok(end_turn()))
            .unwrap();

        assert!(actor.pending_retry.is_none());
        assert_eq!(watched::read_sent(&actor.live, Live::status), Status::Idle);
    })
    .await;
}

#[tokio::test]
async fn cancel_and_new_prompt_each_clear_a_pending_retry() {
    with_actor(async |mut actor, cx| {
        actor.agent = "agy".into();
        actor.backlog.push(Prompt::from("first".to_owned()), false);
        actor.next_prompt(&cx);
        let first = actor.sent;
        agy_notice(
            &mut actor,
            "\n\u{26a0} NOT_FOUND (code 404): Requested entity was not found.\n",
        );
        actor.prompt_replied(&cx, first, Ok(end_turn())).unwrap();
        assert!(actor.pending_retry.is_some());

        actor
            .command(&cx, Command::Cancel { by_user: true })
            .unwrap()
            .unwrap();
        assert!(actor.pending_retry.is_none());
        assert_eq!(last_turn(&actor).0, Some(StopReason::Cancelled));
        assert!(actor.can_prompt());

        // Sending a new prompt while waiting to retry drops the retry and runs immediately.
        actor.backlog.push(Prompt::from("second".to_owned()), false);
        actor.next_prompt(&cx);
        let second = actor.sent;
        agy_notice(
            &mut actor,
            "\n\u{26a0} NOT_FOUND (code 404): Requested entity was not found.\n",
        );
        actor.prompt_replied(&cx, second, Ok(end_turn())).unwrap();
        assert!(actor.pending_retry.is_some());

        actor
            .command(&cx, Command::Prompt(Prompt::from("override".to_owned())))
            .unwrap()
            .unwrap();
        assert!(actor.pending_retry.is_none());
        assert!(actor.turn.is_some());
        assert_eq!(actor.sent, second + 1);
    })
    .await;
}
