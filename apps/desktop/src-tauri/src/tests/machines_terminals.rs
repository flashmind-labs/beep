use super::*;

#[test]
fn events_read_as_the_window_wants_them() {
    let output = TermEvent::from(TerminalEvent::Output {
        at: 7,
        data: ByteBuf::from(b"hi".to_vec()),
    });
    assert_eq!(
        output,
        TermEvent::Output {
            at: 7,
            data: b"hi".to_vec()
        }
    );
    // Output reaches the window as raw bytes: the offset, then the data.
    let InvokeResponseBody::Raw(raw) = output.body().unwrap() else {
        panic!("output went as JSON");
    };
    assert_eq!(raw, [&7u64.to_le_bytes()[..], b"hi"].concat());
    let InvokeResponseBody::Json(json) = TermEvent::Attached.body().unwrap() else {
        panic!("a notice went as bytes");
    };
    assert_eq!(json, r#"{"kind":"attached"}"#);
    let ended = TermEvent::from(TerminalEvent::Ended {
        state: TerminalState::Exited { code: Some(1) },
    });
    assert_eq!(
        ended,
        TermEvent::Ended {
            state: "exited",
            code: Some(1)
        }
    );
}

#[test]
fn long_input_goes_in_pieces() {
    let pieces = keys(&vec![b'x'; MAX_TERMINAL_INPUT * 2 + 1]);
    assert_eq!(pieces.len(), 3);
}

#[test]
fn an_older_attach_ending_leaves_a_newer_one() {
    let attached = Attached::default();
    let viewer = Viewer {
        terminal: Uuid::nil(),
        view: Uuid::nil(),
    };
    let (first, _) = mpsc::channel(1);
    let old = attached.follow(viewer, "center", first);
    let (second, _) = mpsc::channel(1);
    attached.follow(viewer, "center", second);
    attached.unfollow(&viewer, old);
    assert!(attached.get(&viewer, "terminal").is_ok());
}

// Two views of one terminal used to share one slot, so each attach
// finished the other's stream and they reattached in turn forever.
#[test]
fn two_views_of_a_terminal_keep_their_own_streams() {
    let attached = Attached::default();
    let terminal = Uuid::from_u128(1);
    let pane = Viewer {
        terminal,
        view: Uuid::from_u128(2),
    };
    let page = Viewer {
        terminal,
        view: Uuid::from_u128(3),
    };
    let (pane_tx, pane_rx) = mpsc::channel(1);
    attached.follow(pane, "center", pane_tx);
    let (page_tx, _page_rx) = mpsc::channel(1);
    attached.follow(page, "center", page_tx);
    assert!(
        !pane_rx.is_closed(),
        "the page attaching kept the pane's stream"
    );
    attached.detach(&page);
    assert!(
        attached.get(&pane, "terminal").is_ok(),
        "the page detaching kept the pane"
    );
    assert!(!pane_rx.is_closed());
}

#[test]
fn closing_a_window_ends_only_its_views() {
    let attached = Attached::default();
    let terminal = Uuid::from_u128(1);
    let here = Viewer {
        terminal,
        view: Uuid::from_u128(2),
    };
    let there = Viewer {
        terminal,
        view: Uuid::from_u128(3),
    };
    let (here_tx, here_rx) = mpsc::channel(1);
    attached.follow(here, "center", here_tx);
    let (there_tx, there_rx) = mpsc::channel(1);
    attached.follow(there, "project-61", there_tx);

    attached.clear("center");
    assert!(here_rx.is_closed(), "its stream finishes");
    assert!(!there_rx.is_closed());
    assert!(attached.get(&there, "terminal").is_ok());
}

fn output(event: Option<&TermEvent>) -> (u64, usize) {
    match event {
        Some(TermEvent::Output { at, data }) => (*at, data.len()),
        other => panic!("not output: {other:?}"),
    }
}

#[test]
fn output_after_a_quiet_spell_goes_at_once() {
    let mut batch = OutputBatch::default();
    let start = Instant::now();

    let sent = batch.add(0, b"$ ", start);
    assert_eq!(output(sent.first()), (0, 2));
    assert_eq!(batch.due(), None);

    // A keystroke's echo, well after.
    let sent = batch.add(2, b"l", start + BATCH_WAIT * 10);
    assert_eq!(output(sent.first()), (2, 1));
}

#[test]
fn a_flood_goes_in_few_large_messages() {
    let mut batch = OutputBatch::default();
    let start = Instant::now();
    let chunk = vec![b'x'; 8 * 1024];
    let mut messages = Vec::new();
    let mut at = 0;

    // 8 KB pieces as the node reads them, faster than a batch waits.
    for i in 0..256 {
        let now = start + Duration::from_micros(i * 10);
        messages.extend(batch.add(at, &chunk, now));
        at += chunk.len() as u64;
    }
    messages.extend(batch.take(start + BATCH_WAIT));

    // The first piece at once, then pieces of BATCH_BYTES, all of it in order.
    assert_eq!(output(messages.first()), (0, chunk.len()));
    assert!(messages.len() <= 2 + (256 * chunk.len()) / BATCH_BYTES);
    let mut next = 0;
    for message in &messages {
        let (from, len) = output(Some(message));
        assert_eq!(from, next);
        next += len as u64;
    }
    assert_eq!(next, at);
}

#[test]
fn output_that_does_not_follow_goes_apart() {
    let mut batch = OutputBatch::default();
    let start = Instant::now();
    batch.add(0, b"a", start);
    assert!(batch.add(1, b"b", start).is_empty());

    // Skipped ahead, as when the node kept less than was asked for.
    let sent = batch.add(100, b"c", start);
    assert_eq!(output(sent.first()), (1, 1));
    assert_eq!(output(batch.take(start).as_ref()), (100, 1));
}

#[test]
fn consecutive_resizes_coalesce_around_keystrokes() {
    let burst = vec![
        TerminalInput::Resize { cols: 80, rows: 24 },
        TerminalInput::Resize {
            cols: 100,
            rows: 30,
        },
        TerminalInput::Keys {
            data: ByteBuf::from(b"ls\n".to_vec()),
        },
        TerminalInput::Resize {
            cols: 110,
            rows: 32,
        },
        TerminalInput::Resize {
            cols: 120,
            rows: 40,
        },
    ];
    let requests = coalesce_pty_inputs(burst);
    assert_eq!(
        requests,
        vec![
            PtyRequest::Resize {
                size: Size::clamped(100, 30),
            },
            PtyRequest::Input {
                data: ByteBuf::from(b"ls\n".to_vec()),
            },
            PtyRequest::Resize {
                size: Size::clamped(120, 40),
            },
        ]
    );
}

/// A Mac that has started on loopback, with no relay and no discovery.
#[cfg(desktop)]
async fn start(name: &str) -> (Arc<Fleet>, tempfile::TempDir) {
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .secret_key(iroh::SecretKey::generate())
        .transport_config(beep_mesh::transport_config())
        .bind()
        .await
        .expect("the endpoint binds");
    let offers = beep_node::link::Offers::local(
        beep_node::agents::Parts::default(),
        beep_node::machine::provision::Provision::new(dir.path()),
    )
    .bound(&endpoint, dir.path(), name);
    let fleet = Arc::new(Fleet::new(endpoint, dir.path(), name, offers).await);
    fleet.run().await;
    (fleet, dir)
}

#[cfg(desktop)]
#[tokio::test]
async fn a_removed_terminal_ends_its_saved_tab_and_can_be_closed_again() {
    let (fleet, _dir) = start("build-box").await;
    let id = uuid::Uuid::new_v4();
    let opened = attach(&fleet, id, 0, 100, 30)
        .await
        .expect("a missing terminal reports its end");
    assert!(matches!(
        opened,
        Opened::Over(beep_proto::TerminalEvent::Ended {
            state: beep_proto::TerminalState::Gone {}
        })
    ));
    close(&fleet, id)
        .await
        .expect("closing a removed terminal is idempotent");
    close(&fleet, id).await.expect("closing it again succeeds");
}
