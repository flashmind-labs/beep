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
        claude: claude::Store::default(),
        node_stopping: Arc::default(),
        occupied: None,
        moving: false,
        agent: "test-agent".into(),
        models: None,
        acp_session: Some(SessionId::new("session-test")),
        banner: None,
        replays: false,
        resumable: false,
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
        continuation_context: None,
        stale_imports: Vec::new(),
        asked: VecDeque::new(),
        next_question: 1,
        stderr: VecDeque::new(),
        replies: FuturesUnordered::new(),
    }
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
