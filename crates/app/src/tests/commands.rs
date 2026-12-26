use super::*;
use crate::host::{App, Dirs, Sink};
use serde_json::{Map, json};
use std::{path::PathBuf, sync::Arc};
use tokio::sync::mpsc;

mod later {
    pub async fn double(number: u32) -> u32 {
        number * 2
    }
}

commands! {
    later::double(number) async,
}

#[tokio::test]
async fn an_async_command_answers_when_awaited() {
    let (events, _) = mpsc::unbounded_channel();
    let dirs = Dirs {
        data: PathBuf::new(),
        cache: PathBuf::new(),
        home: PathBuf::new(),
        downloads: PathBuf::new(),
    };
    let app = App::new(dirs, events);
    let view = app.open_view(
        "a",
        Sink {
            emit: Box::new(|_, _| true),
            visible: Box::new(|| true),
        },
    );
    let call = Call {
        app,
        view,
        args: Map::from_iter([("number".to_owned(), json!(21))]),
        channels: Arc::new(|_| None),
    };

    assert!(known("double"));
    let Ran::Later(answer) = run("double", call) else {
        panic!("it runs later");
    };

    assert!(matches!(answer.await, Ok(Reply::Json(value)) if value == json!(42)));
}
