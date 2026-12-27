use super::super::{pty::pty_size, screen::Screen};
use super::*;
use beep_proto::node::process::TaskState;
#[cfg(unix)]
use beep_proto::watched;
use portable_pty::ChildKiller;
use std::sync::Mutex;
use tokio::sync::mpsc;
#[cfg(unix)]
use tokio::time::timeout;

#[cfg(unix)]
fn started(reply: Reply) -> TaskId {
    match reply {
        Reply::Started { task } => task.id,
        other => panic!("not started: {other:?}"),
    }
}

/// Waits until the terminal's output so far holds `needle`.
#[cfg(unix)]
async fn wait_for_output(live: &Live, needle: &str) -> String {
    let mut changed = live.changed.subscribe();
    timeout(Duration::from_secs(20), async {
        loop {
            watched::read_and_update(&mut changed, |_| ());
            let bytes: Vec<u8> = lock(&live.screen).lines.iter().flatten().copied().collect();
            let text = String::from_utf8_lossy(&bytes).into_owned();

            if text.contains(needle) {
                return text;
            }

            changed.changed().await.expect("the terminal is kept");
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no {needle:?} in the terminal"))
}

// Output says which terminal printed, so a follower of one terminal is not
// woken by the others, and a follower of all of them still is.
#[cfg(unix)]
#[tokio::test]
async fn output_pings_the_topic_of_its_terminal() {
    let mut changes = crate::events::system().subscribe();
    let terminals = Terminals::default();
    let id = started(
        terminals
            .answer(Request::Start {
                command: Some("echo printed; read wait".into()),
                cwd: None,
                size: Size { cols: 80, rows: 24 },
            })
            .await,
    );
    let ours = crate::run::terminal::pty::output_topic(id);

    timeout(Duration::from_secs(20), async {
        loop {
            let change = changes.recv().await.expect("the hub runs");

            if change.topic == ours {
                return;
            }
        }
    })
    .await
    .expect("the terminal's output pinged its own topic");

    assert!(beep_proto::node::events::Topic::new("terminal-output").matches(&ours));
    assert!(!beep_proto::node::events::Topic::keyed("terminal-output", "another").matches(&ours));
    terminals.answer(Request::Stop { id }).await;
}

// A pseudo-terminal round trip: keys typed reach the shell, and what it
// prints comes back.
#[cfg(unix)]
#[tokio::test]
async fn typed_keys_reach_the_shell_and_its_output_comes_back() {
    let terminals = Terminals::default();
    let id = started(
        terminals
            .answer(Request::Start {
                command: Some("read line; echo \"got:$line\"; read wait".into()),
                cwd: None,
                size: Size {
                    cols: 100,
                    rows: 30,
                },
            })
            .await,
    );
    let live = terminals.live(id).expect("the terminal is kept");
    live.type_keys(b"hello\r".to_vec());
    wait_for_output(&live, "got:hello").await;
    assert!(
        live.resize(Size { cols: 50, rows: 10 }),
        "a new size applies"
    );
    assert!(
        !live.resize(Size { cols: 50, rows: 10 }),
        "the same size again is left alone, so the shell does not redraw"
    );
    let size = lock(&live.master).get_size().expect("a size");
    assert_eq!((size.cols, size.rows), (50, 10));
    let Reply::Stopped { task } = terminals.answer(Request::Stop { id }).await else {
        panic!("not stopped");
    };
    assert_eq!(task.state, TaskState::Stopped);
}

#[cfg(unix)]
#[tokio::test]
async fn a_terminal_ends_with_its_command() {
    let terminals = Terminals::default();
    let id = started(
        terminals
            .answer(Request::Start {
                command: Some("echo done; exit 3".into()),
                cwd: None,
                size: Size::DEFAULT,
            })
            .await,
    );
    let live = terminals.live(id).expect("the terminal is kept");
    assert!(live.wait_ended(Duration::from_secs(20)).await);
    assert_eq!(live.task().state, TaskState::Exited { code: Some(3) });
    wait_for_output(&live, "done").await;
    let listed = terminals.list();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].command, "echo done; exit 3");
    assert_eq!(listed[0].state, TaskState::Exited { code: Some(3) });
}

// Every reader sees how a terminal ended, however many look and when.
#[cfg(unix)]
#[tokio::test]
async fn every_reader_sees_a_terminals_exit() {
    let terminals = Terminals::default();
    let id = started(
        terminals
            .answer(Request::Start {
                command: Some("exit 4".into()),
                cwd: None,
                size: Size::DEFAULT,
            })
            .await,
    );
    let live = terminals.live(id).expect("the terminal is kept");
    assert!(live.wait_ended(Duration::from_secs(20)).await);
    let exit = TaskState::Exited { code: Some(4) };

    for _ in 0..2 {
        let Reply::Terminals { terminals: listed } = terminals.answer(Request::List {}).await
        else {
            panic!("no list");
        };
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].state, exit);
    }

    let reader = terminals.subscribe();
    assert_eq!(watched::read(&reader, |list| list[0].task().state), exit);
    assert!(terminals.live(id).is_some(), "an attach still finds it");
}

#[tokio::test]
async fn stop_waits_for_output_from_a_terminal_that_already_exited() {
    use portable_pty::native_pty_system;
    use std::{
        io,
        sync::atomic::{AtomicUsize, Ordering},
    };

    #[derive(Clone, Debug, Default)]
    struct Killer(Arc<AtomicUsize>);

    impl ChildKiller for Killer {
        fn kill(&mut self) -> io::Result<()> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }

        fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
            Box::new(self.clone())
        }
    }

    let terminals = Terminals::default();
    let id = TaskId(1);
    let exit = TaskState::Exited { code: Some(7) };
    let mut screen = Screen::new();
    screen.phase = Phase::Draining(exit);
    let pty = native_pty_system()
        .openpty(pty_size(Size::DEFAULT))
        .expect("a pty");
    let killer = Killer::default();
    let live = Arc::new(Live {
        id,
        command: "shell".into(),
        screen: Mutex::new(screen),
        changed: watch::channel(0).0,
        input: mpsc::channel(1).0,
        master: Mutex::new(pty.master),
        #[cfg(windows)]
        process: None,
        started_or_ended: terminals.opener.changed.clone(),
        killer: Mutex::new(Box::new(killer.clone())),
        #[cfg(unix)]
        group: None,
        pid: None,
        cwd: None,
    });
    // The actor never started here, so the test is the list's writer.
    terminals.list.send_modify(|list| {
        list.push(live.clone());
    });

    let stop = terminals.answer(Request::Stop { id });
    tokio::pin!(stop);
    assert!(futures::poll!(stop.as_mut()).is_pending());
    assert_eq!(killer.0.load(Ordering::Relaxed), 0);
    assert!(
        terminals.running().is_empty(),
        "an exited child cannot be reopened"
    );

    lock(&live.screen).phase = Phase::Ended(exit);
    live.changed.send_replace(1);
    let Reply::Stopped { task } = stop.await else {
        panic!("the terminal did not report its end");
    };
    assert_eq!(task.state, exit);
}

#[cfg(unix)]
#[tokio::test]
async fn running_terminals_are_not_capped_at_sixteen() {
    let terminals = Terminals::default();
    let mut ids = Vec::new();

    for _ in 0..MAX_TERMINALS + 2 {
        ids.push(started(
            terminals
                .answer(Request::Start {
                    command: Some("read wait".into()),
                    cwd: None,
                    size: Size::DEFAULT,
                })
                .await,
        ));
    }

    assert_eq!(terminals.list().len(), MAX_TERMINALS + 2);
    for id in ids {
        terminals.answer(Request::Stop { id }).await;
    }
}

// A reader takes the list when the topic rings, and nothing rings again for a
// start: the ring of a new terminal has to follow the publish that lists it.
#[cfg(unix)]
#[tokio::test]
async fn a_new_terminal_rings_once_the_list_holds_it() {
    let terminals = Terminals::default();
    // The actor driven by hand, to stop between the open and the publish.
    let mut actor = Actor {
        last: 0,
        slots: Vec::new(),
        opening: JoinSet::new(),
        list: terminals.list.clone(),
        opener: terminals.opener.clone(),
    };
    let (reply, _answer) = oneshot::channel();
    actor.command(Command::Start {
        command: Some("sleep 30".to_owned()),
        cwd: None,
        size: Size::DEFAULT,
        reply,
    });
    let opened = actor.opening.join_next().await.expect("a terminal opening");
    assert!(terminals.list().is_empty());

    // Rings from here on: the open is done, so none of them is its own.
    let mut changes = crate::events::system().subscribe();
    actor.opened(opened);

    let rang = std::iter::from_fn(|| changes.try_recv().ok())
        .any(|change| change.topic.name() == "terminals");
    assert!(rang, "no ring after the list was published");
    assert_eq!(terminals.list().len(), 1);
    actor.slots[0].term.signal(Signal::Shutdown);
}

/// A caller on a slow link: it takes a while for each reply.
#[cfg(unix)]
struct SlowPeer {
    typed: mpsc::UnboundedReceiver<Request>,
    heard: mpsc::UnboundedSender<Reply>,
}

#[cfg(unix)]
impl super::super::serve::Peer for SlowPeer {
    async fn send(&mut self, reply: &Reply) -> anyhow::Result<()> {
        tokio::time::sleep(Duration::from_millis(20)).await;
        let sent = rmp_serde::to_vec(reply)?;
        self.heard.send(rmp_serde::from_slice(&sent)?)?;
        Ok(())
    }

    async fn recv(&mut self) -> anyhow::Result<Option<Request>> {
        Ok(self.typed.recv().await)
    }
}

// Output that never ends must not keep a key press waiting: Ctrl+C is what ends it.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn input_gets_through_while_output_waits_for_a_slow_peer() {
    let terminals = std::sync::Arc::new(Terminals::default());
    let id = started(
        terminals
            .answer(Request::Start {
                command: Some("yes".into()),
                cwd: None,
                size: beep_proto::node::terminal::Size::DEFAULT,
            })
            .await,
    );
    let (typed, keys) = mpsc::unbounded_channel();
    let (heard, mut replies) = mpsc::unbounded_channel();
    let serving = tokio::spawn({
        let terminals = terminals.clone();
        async move {
            let mut peer = SlowPeer { typed: keys, heard };
            super::super::serve::serve_with(&terminals, &mut peer).await
        }
    });
    typed
        .send(Request::Attach { id, from: 0 })
        .expect("attached");
    timeout(Duration::from_secs(20), async {
        for _ in 0..10 {
            replies.recv().await.expect("output");
        }
    })
    .await
    .expect("output flows");

    typed
        .send(Request::Input {
            data: serde_bytes::ByteBuf::from(vec![3]),
        })
        .expect("typed");

    timeout(Duration::from_secs(5), async {
        while let Some(reply) = replies.recv().await {
            if matches!(reply, Reply::Ended { .. }) {
                return;
            }
        }
        panic!("the stream closed before the terminal ended");
    })
    .await
    .expect("Ctrl+C arrives while the output runs");
    serving.abort();
}

// A line typed while a send waits arrives as keys that queue up: none may be lost.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn keys_that_queued_behind_output_all_reach_the_program() {
    let terminals = std::sync::Arc::new(Terminals::default());
    // Output that goes on, and then a line read from the keys.
    let command = "yes & read line; kill $!; echo \"read ${#line} keys\"";
    let id = started(
        terminals
            .answer(Request::Start {
                command: Some(command.into()),
                cwd: None,
                size: beep_proto::node::terminal::Size::DEFAULT,
            })
            .await,
    );
    let (typed, keys) = mpsc::unbounded_channel();
    let (heard, mut replies) = mpsc::unbounded_channel();
    let serving = tokio::spawn({
        let terminals = terminals.clone();
        async move {
            let mut peer = SlowPeer { typed: keys, heard };
            super::super::serve::serve_with(&terminals, &mut peer).await
        }
    });
    typed
        .send(Request::Attach { id, from: 0 })
        .expect("attached");
    timeout(Duration::from_secs(20), replies.recv())
        .await
        .expect("output flows");

    for key in std::iter::repeat_n(b'a', 1000).chain(*b"\r") {
        typed
            .send(Request::Input {
                data: serde_bytes::ByteBuf::from(vec![key]),
            })
            .expect("typed");
    }

    let live = terminals.live(id).expect("kept");
    wait_for_output(&live, "read 1000 keys").await;
    serving.abort();
}
