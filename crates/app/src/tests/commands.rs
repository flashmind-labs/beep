use super::*;
use crate::host::{App, Body, Channel, Dirs, Sink};
use serde_json::{Map, json};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::sync::mpsc;

mod later {
    pub async fn double(number: u32) -> u32 {
        number * 2
    }
}

mod held {
    pub fn read(_number: crate::State<u32>, _name: String) {}
}

mod tenth {
    pub fn plain_tenth() -> f32 {
        0.1
    }

    pub fn checked_tenth() -> Result<f32, String> {
        Ok(0.1)
    }
}

commands! {
    later::double(number) async,
    tenth::plain_tenth(),
    tenth::checked_tenth(),
    held::read(number, name),
}

/// A call from view `a` with `args`.
fn call(args: Map<String, Value>) -> Call {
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
    Call {
        app,
        view,
        args,
        channels: Arc::new(|_| None),
    }
}

#[tokio::test]
async fn an_async_command_answers_when_awaited() {
    let call = call(Map::from_iter([("number".to_owned(), json!(21))]));

    assert!(known("double"));
    let Ran::Later(answer) = run("double", call) else {
        panic!("it runs later");
    };

    assert!(matches!(answer.await, Ok(Reply::Json(value)) if value.get() == "42"));
}

/// A `f32` that passed through `Value` reads 0.10000000149011612.
#[test]
fn a_reply_is_written_from_the_commands_own_value() {
    for name in ["plain_tenth", "checked_tenth"] {
        let Ran::Now(Ok(Reply::Json(value))) = run(name, call(Map::new())) else {
            panic!("{name} answers JSON inline");
        };
        assert_eq!(value.to_string(), "0.1", "{name}");
    }
}

#[test]
fn a_channel_sends_the_values_own_text() {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let kept = sent.clone();
    let channel = Channel::<f32>::new(move |body| {
        let Body::Json(json) = body else {
            panic!("a value goes as JSON");
        };
        kept.lock().expect("sent").push(json.get().to_owned());
        Ok(())
    });

    channel.send(0.1).expect("sent");

    assert_eq!(*sent.lock().expect("sent"), ["0.1"]);
}

#[test]
fn a_state_no_one_manages_is_named_with_its_command() {
    let app = call(Map::new()).app;

    assert_eq!(unmanaged(&app), ["read: u32"]);
    app.manage(3_u32);
    assert!(unmanaged(&app).is_empty());
}
