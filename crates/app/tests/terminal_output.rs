//! A window's terminal through the commands, on the node of this computer.
//!
//! A test binary of its own: the node's terminals are one per process, and they stop with
//! the runtime that first used them.

#![cfg(all(unix, desktop))]

mod terminal_node;

use beep_app::{Body, Sink};
use serde_json::json;
use terminal_node::{LIMIT, call, in_a_scratch_home, start};
use tokio::{sync::mpsc, time::timeout};

#[test]
fn terminal_output_reaches_a_channel_as_bytes() {
    in_a_scratch_home(async {
        let (app, fleet, dir) = start().await;
        let view = app.open_view(
            "a",
            Sink {
                emit: Box::new(|_, _| true),
                visible: Box::new(|| true),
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

        let attached = tokio::spawn({
            let (app, view, sent, id) = (app.clone(), view.clone(), sent.clone(), id.clone());
            let args = json!({
                "id": id, "view": viewer, "from": 0, "cols": 80, "rows": 24,
                "onEvent": "__CHANNEL__:1",
            });
            async move { call(&app, &view, &sent, "terminal_attach", args).await }
        });
        let first = timeout(LIMIT, heard.recv())
            .await
            .expect("attached in time");
        assert!(
            matches!(first, Some(Body::Json(_))),
            "a notice goes as JSON"
        );

        // The shell echoes what is typed, which does not spell `hi`; only the output does.
        call(
            &app,
            &view,
            &sent,
            "terminal_input",
            json!({ "id": id, "view": viewer, "data": "printf 'h''i\\n'\n" }),
        )
        .await;
        timeout(LIMIT, async {
            let mut text = Vec::new();

            while let Some(body) = heard.recv().await {
                if let Body::Raw(bytes) = body {
                    // The offset, then the output.
                    text.extend_from_slice(&bytes[8..]);
                }

                if text.windows(2).any(|pair| pair == b"hi") {
                    return;
                }
            }

            panic!("the channel closed before the output");
        })
        .await
        .expect("the output arrives");

        call(&app, &view, &sent, "terminal_close", json!({ "id": id })).await;
        attached.abort();
    });
}
