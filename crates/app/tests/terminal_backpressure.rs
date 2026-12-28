//! A terminal whose reader falls behind, on the node of this computer.
//!
//! A test binary of its own: the node's terminals are one per process, and they stop with
//! the runtime that first used them.

#![cfg(all(unix, desktop))]

mod terminal_node;

use beep_app::{Body, Call, Channel, Ran, Sink, run};
use serde_json::json;
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use terminal_node::{LIMIT, call, in_a_scratch_home, start};
use tokio::{
    sync::{mpsc, watch},
    time::{sleep, timeout},
};

/// A reader that takes no more until the gate opens stops the reading of its terminal, not
/// the typing into it.
#[test]
fn a_reader_behind_holds_output_back_and_not_input() {
    in_a_scratch_home(async {
        let (app, fleet, dir) = start().await;
        let view = app.open_view(
            "a",
            Sink {
                emit: Box::new(|_, _| true),
                visible: Box::new(|| true),
                connected: Box::new(|| true),
            },
        );
        let (sent, mut heard) = mpsc::unbounded_channel();
        let row = call(
            &app,
            &view,
            &sent,
            "terminal_open",
            json!({ "terminal": {
                "project": "", "machineId": fleet.me.to_string(), "name": "", "command": "",
                "cwd": dir.path(), "cols": 80, "rows": 24,
            }}),
        )
        .await;
        let id = row["id"].clone();
        let viewer = uuid::Uuid::new_v4();
        let (gate, open) = watch::channel(true);
        let delivered = Arc::new(AtomicUsize::new(0));
        let attached = tokio::spawn({
            let (app, view, sent, delivered) = (app.clone(), view.clone(), sent, delivered.clone());
            let args = json!({
                "id": id, "view": viewer, "from": 0, "cols": 80, "rows": 24,
                "onEvent": "__CHANNEL__:1",
            });
            async move {
                let call = Call {
                    app: app.clone(),
                    view: view.clone(),
                    args: args.as_object().cloned().expect("arguments"),
                    channels: Arc::new(move |_| {
                        let (sent, delivered, open) =
                            (sent.clone(), delivered.clone(), open.clone());
                        let channel = Channel::new(move |body| {
                            if let Body::Raw(bytes) = &body {
                                delivered.fetch_add(bytes.len(), Ordering::SeqCst);
                            }
                            let _ = sent.send(body);
                            Ok(())
                        });
                        Some(channel.ready_when(move || {
                            let mut open = open.clone();
                            Box::pin(async move {
                                let _ =
                                    beep_proto::watched::wait_for(&mut open, |open| *open).await;
                            })
                        }))
                    }),
                };
                if let Ran::Later(running) = run("terminal_attach", call) {
                    let _ = running.await;
                }
            }
        });
        timeout(LIMIT, heard.recv())
            .await
            .expect("attached in time");
        let typed = async |data: &str| {
            let quiet = mpsc::unbounded_channel().0;
            let args = json!({ "id": id, "view": viewer, "data": data });
            call(&app, &view, &quiet, "terminal_input", args).await;
        };

        typed("yes\n").await;
        timeout(LIMIT, async {
            while delivered.load(Ordering::SeqCst) < 1024 * 1024 {
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("output flows");
        gate.send_replace(false);
        sleep(Duration::from_millis(500)).await;
        let held = delivered.load(Ordering::SeqCst);
        sleep(Duration::from_millis(500)).await;
        assert_eq!(delivered.load(Ordering::SeqCst), held, "nothing is read");

        // Ctrl+C, and then a line only the output spells.
        typed("\u{3}").await;
        typed("printf 'a''fter\\n'\n").await;
        gate.send_replace(true);

        timeout(LIMIT, async {
            let mut tail = Vec::new();
            while let Some(body) = heard.recv().await {
                if let Body::Raw(bytes) = body {
                    tail.extend_from_slice(&bytes[8..]);
                    tail.drain(..tail.len().saturating_sub(64 * 1024));
                }
                if tail.windows(5).any(|part| part == b"after") {
                    return;
                }
            }
            panic!("the channel closed before the line");
        })
        .await
        .expect("the last screen arrives");

        call(
            &app,
            &view,
            &mpsc::unbounded_channel().0,
            "terminal_close",
            json!({ "id": id }),
        )
        .await;
        attached.abort();
    });
}
