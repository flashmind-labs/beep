use super::*;
use crate::{
    commands::{Ran, known, run},
    error::Result,
    platform::{save_folder, saves_dir},
    store::{
        on_screen::{OnScreen, emit_latest, flush_held},
        ui_storage::UiStorage,
    },
};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::mpsc;
use uuid::Uuid;

type Heard = Arc<Mutex<Vec<(&'static str, Value)>>>;

/// An app in a fresh folder, holding UI storage, removed when dropped.
struct Host {
    app: App,
    dir: PathBuf,
}

impl Host {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("beep-host-{}", Uuid::new_v4()));
        let dirs = Dirs {
            data: dir.clone(),
            cache: dir.join("cache"),
            home: dir.join("home"),
        };
        let (events, _) = mpsc::unbounded_channel();
        let app = App::new(dirs, crate::test_mac::facts(), events);
        app.manage(Arc::new(UiStorage::load(dir.join("ui-storage.json"))));
        Self { app, dir }
    }

    /// A view that keeps what it hears and shows while `shown` is set.
    fn view(&self, label: &str, shown: Arc<AtomicBool>) -> (View, Heard) {
        let heard = Heard::default();
        let kept = heard.clone();
        let view = self.app.open_view(
            label,
            Sink {
                emit: Box::new(move |event, payload| {
                    kept.lock()
                        .expect("heard")
                        .push((event, payload.as_ref().clone()));
                    true
                }),
                visible: Box::new(move || shown.load(Ordering::Relaxed)),
            },
        );
        (view, heard)
    }

    fn call(&self, view: &View, args: Value) -> Call {
        let Value::Object(args) = args else {
            panic!("arguments are an object");
        };

        Call {
            app: self.app.clone(),
            view: view.clone(),
            args,
            channels: Arc::new(|_| None),
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn shown() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(true))
}

fn taken(heard: &Heard) -> Vec<(&'static str, Value)> {
    heard.lock().expect("heard").clone()
}

/// What `name` answered, for a command that runs inline.
fn answer(name: &str, call: Call) -> std::result::Result<Value, Value> {
    match run(name, call) {
        Ran::Now(Ok(Reply::Json(json))) => Ok(serde_json::from_str(json.get()).expect("JSON")),
        Ran::Now(Ok(Reply::Raw(_))) => panic!("{name} answered bytes"),
        Ran::Now(Err(error)) => Err(error),
        Ran::Later(_) => panic!("{name} did not run inline"),
    }
}

#[tokio::test]
async fn a_command_reads_camel_case_arguments_and_state() {
    let host = Host::new();
    let (a, heard_a) = host.view("a", shown());
    let (_, heard_b) = host.view("b", shown());

    let args = json!({"key": "skin", "value": "calm"});
    assert_eq!(
        answer("ui_storage_set", host.call(&a, args)),
        Ok(Value::Null)
    );

    assert_eq!(
        host.app.state::<Arc<UiStorage>>().all().get("skin"),
        Some(&"calm".to_owned())
    );
    assert_eq!(
        taken(&heard_b),
        [(
            "ui-storage-changed",
            json!({"key": "skin", "value": "calm"})
        )]
    );
    assert!(taken(&heard_a).is_empty());
    assert_eq!(
        answer("ui_storage_all", host.call(&a, json!({}))),
        Ok(json!({"skin": "calm"}))
    );
}

#[tokio::test]
async fn a_missing_optional_argument_is_none_and_a_wrong_one_names_itself() {
    let host = Host::new();
    let (a, _) = host.view("a", shown());
    let call = host.call(&a, json!({"sessionId": "s1", "count": null}));

    let missing: Result<Option<String>> = FromCall::from_call(&call, "no_such");
    assert_eq!(missing.expect("none"), None);
    let null: Result<Option<u32>> = FromCall::from_call(&call, "count");
    assert_eq!(null.expect("none"), None);
    let camel: Result<String> = FromCall::from_call(&call, "session_id");
    assert_eq!(camel.expect("read"), "s1");

    let args = json!({"key": "skin", "value": 7});
    let error = answer("ui_storage_set", host.call(&a, args)).expect_err("refused");
    let text = error.as_str().expect("text");
    assert!(text.contains("`value`"), "{text}");
    assert!(text.contains("`ui_storage_set`"), "{text}");
}

#[tokio::test]
async fn a_command_error_is_what_it_serializes_to() {
    let host = Host::new();
    let (a, _) = host.view("a", shown());

    let args = json!({"key": "", "value": "x"});

    assert_eq!(
        answer("ui_storage_set", host.call(&a, args)),
        Err(json!("UI storage key length 0 is out of bounds"))
    );
}

#[tokio::test]
async fn commands_without_async_run_in_the_order_sent() {
    let host = Host::new();
    let (a, _) = host.view("a", shown());

    for i in 0..1000 {
        let args = json!({"key": "n", "value": i.to_string()});
        answer("ui_storage_set", host.call(&a, args)).expect("set");
    }

    assert_eq!(
        host.app.state::<Arc<UiStorage>>().all().get("n"),
        Some(&"999".to_owned())
    );
}

#[test]
fn the_moved_commands_are_known_and_no_others() {
    for name in [
        "center_cached",
        "center_keep_pages",
        "ui_storage_all",
        "ui_storage_set",
        "ui_storage_remove",
        "ui_storage_import",
        "view_memory_all",
        "view_memory_set",
        "view_memory_import",
        "view_memory_forget",
        "project_git_diff",
    ] {
        assert!(known(name), "{name}");
    }

    assert!(!known("no_such_command"));
}

#[test]
#[should_panic(expected = "UiStorage")]
fn state_that_is_absent_says_which() {
    let (events, _) = mpsc::unbounded_channel();
    let dirs = Dirs {
        data: PathBuf::new(),
        cache: PathBuf::new(),
        home: PathBuf::new(),
    };

    let _ = App::new(dirs, crate::test_mac::facts(), events).state::<UiStorage>();
}

#[test]
fn a_hidden_view_gets_only_the_latest_value_once_shown() {
    let host = Host::new();
    host.app.manage(OnScreen::default());
    let visible = Arc::new(AtomicBool::new(false));
    let (_, heard) = host.view("a", visible.clone());

    emit_latest(&host.app, "notes", 1).expect("held");
    emit_latest(&host.app, "notes", 2).expect("held");
    assert!(taken(&heard).is_empty());

    visible.store(true, Ordering::Relaxed);
    flush_held(&host.app, "a");

    assert_eq!(taken(&heard), [("notes", json!(2))]);
}

#[test]
fn listeners_hear_what_the_app_and_its_views_send() {
    let host = Host::new();
    let (_, heard_a) = host.view("a", shown());
    let (_, heard_b) = host.view("b", shown());
    let heard = Heard::default();
    let kept = heard.clone();
    host.app.listen("reconnected", move |payload| {
        kept.lock()
            .expect("heard")
            .push(("reconnected", payload.clone()));
    });

    host.app.emit("reconnected", 1).expect("sent");
    host.app.emit_others("b", "reconnected", 2);
    host.app.close_view("b");
    host.app.emit("other", 3).expect("sent");

    assert_eq!(
        taken(&heard),
        [("reconnected", json!(1)), ("reconnected", json!(2))]
    );
    assert_eq!(taken(&heard_a).len(), 3);
    assert_eq!(taken(&heard_b), [("reconnected", json!(1))]);
    assert_eq!(host.app.views().len(), 1);
    assert!(host.app.view("b").is_none());
}

#[test]
fn a_channel_argument_sends_on_the_channel_it_names() {
    let host = Host::new();
    let (a, _) = host.view("a", shown());
    let sent = Arc::new(Mutex::new(Vec::new()));
    let kept = sent.clone();
    let mut call = host.call(&a, json!({"onData": "__CHANNEL__:7"}));
    call.channels = Arc::new(move |id| {
        let (kept, id) = (kept.clone(), id.to_owned());
        Some(Channel::new(move |body| {
            kept.lock().expect("sent").push((id.clone(), body));
            Ok(())
        }))
    });

    let channel: Channel<Value> = FromCall::from_call(&call, "on_data").expect("a channel");
    channel.send(json!(1)).expect("sent");

    let sent = sent.lock().expect("sent");
    assert!(
        matches!(&sent[..], [(id, Body::Json(value))] if id == "__CHANNEL__:7" && value.get() == "1")
    );
}

#[test]
fn managing_a_state_twice_keeps_the_first() {
    let host = Host::new();
    host.app.manage(1_u32);

    let second = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| host.app.manage(2_u32)));

    assert!(second.is_err());
    assert_eq!(*host.app.state::<u32>(), 1);
}

#[test]
fn an_ask_nobody_answers_fails() {
    let (events, mut asked) = mpsc::unbounded_channel();
    let dirs = Dirs {
        data: Default::default(),
        cache: Default::default(),
        home: Default::default(),
    };
    let app = App::new(dirs, crate::test_mac::facts(), events);
    let open = |answer| HostEvent::Open {
        view: None,
        target: OpenTarget::File("report.md".into()),
        answer,
    };

    // A host that drops the event, its sender with it.
    std::thread::scope(|scope| {
        scope.spawn(|| drop(asked.blocking_recv()));
        assert!(app.ask(open).is_err());
    });
    // A host that stopped following.
    drop(asked);
    assert!(app.ask(open).is_err());
}

#[test]
fn saves_go_to_the_downloads_folder_as_it_is_at_each_save() {
    let root = tempfile::tempdir().expect("a folder");
    let (old, new) = (root.path().join("old"), root.path().join("new"));
    let downloads = Arc::new(std::sync::Mutex::new(Some(old.clone())));
    let read = downloads.clone();
    let dirs = Dirs {
        data: Default::default(),
        cache: Default::default(),
        home: Default::default(),
    };
    let facts = HostFacts {
        downloads: Box::new(move || read.lock().expect("the folder").clone()),
        ..crate::test_mac::facts()
    };
    let app = App::new(dirs, facts, mpsc::unbounded_channel().0);

    // Asking where saves go makes nothing; a save does.
    assert_eq!(save_folder(&app).expect("a folder"), old);
    assert!(!old.exists());
    assert_eq!(saves_dir(&app).expect("a folder"), old);
    assert!(old.is_dir());
    *downloads.lock().expect("the folder") = Some(new.clone());
    assert_eq!(saves_dir(&app).expect("a folder"), new);
    *downloads.lock().expect("the folder") = None;
    assert!(saves_dir(&app).is_err());
}
