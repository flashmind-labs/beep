use super::*;
use tempfile::TempDir;

mod agy_conversations {
    use super::*;
    use prost::Message;
    use rusqlite::Connection;

    #[derive(Clone, PartialEq, Message)]
    struct Blob {
        #[prost(message, optional, tag = "1")]
        space: Option<Space>,
        #[prost(string, tag = "7")]
        top: String,
        #[prost(bytes = "vec", tag = "9")]
        unknown: Vec<u8>,
        #[prost(string, tag = "12")]
        note: String,
    }

    #[derive(Clone, PartialEq, Message)]
    struct Space {
        #[prost(string, tag = "1")]
        uri: String,
        #[prost(string, tag = "2")]
        root: String,
        #[prost(string, tag = "3")]
        other: String,
        #[prost(fixed64, tag = "4")]
        stamp: u64,
    }

    const OLD: &str = "file:///srv/laptop/app";
    const NEW: &str = "file:///work/app";

    fn blob(folder: &str) -> Blob {
        Blob {
            space: Some(Space {
                uri: folder.to_owned(),
                root: folder.to_owned(),
                other: format!("{folder}/sub"),
                stamp: 99,
            }),
            top: folder.to_owned(),
            unknown: b"\x00keep\xff".to_vec(),
            note: format!("{folder}/not-a-folder-field"),
        }
    }

    fn folders() -> Folders {
        Folders {
            old: PathBuf::from("/srv/laptop/app"),
            new: PathBuf::from("/work/app"),
        }
    }

    fn conversation(path: &Path) {
        let conn = Connection::open(path).expect("a database");
        conn.execute_batch(
            "CREATE TABLE trajectory_metadata_blob (id TEXT DEFAULT 'main' PRIMARY KEY, data BLOB);
             CREATE TABLE executor_metadata (idx INTEGER PRIMARY KEY, data BLOB);
             CREATE TABLE steps (idx INTEGER PRIMARY KEY, step_type INTEGER, step_payload BLOB);",
        )
        .expect("the schema");
        conn.execute(
            "INSERT INTO trajectory_metadata_blob (data) VALUES (?1)",
            [blob(OLD).encode_to_vec()],
        )
        .expect("the blob");
        conn.execute(
            "INSERT INTO steps VALUES (0, 15, ?1), (1, 14, ?2)",
            rusqlite::params![blob(OLD).encode_to_vec(), blob_in_step(OLD).encode_to_vec()],
        )
        .expect("steps");
    }

    #[derive(Clone, PartialEq, Message)]
    struct Step {
        #[prost(message, optional, tag = "19")]
        user: Option<Wrapper>,
    }

    #[derive(Clone, PartialEq, Message)]
    struct Wrapper {
        #[prost(message, optional, tag = "12")]
        state: Option<Folder>,
    }

    #[derive(Clone, PartialEq, Message)]
    struct Folder {
        #[prost(string, tag = "12")]
        uri: String,
        #[prost(string, tag = "13")]
        text: String,
    }

    fn blob_in_step(folder: &str) -> Step {
        Step {
            user: Some(Wrapper {
                state: Some(Folder {
                    uri: folder.to_owned(),
                    text: format!("cd {folder}"),
                }),
            }),
        }
    }

    fn column(path: &Path, sql: &str) -> Vec<u8> {
        Connection::open(path)
            .expect("opened")
            .query_row(sql, [], |row| row.get(0))
            .expect("a row")
    }

    #[test]
    fn a_conversation_set_aside_keeps_its_log_and_comes_back_when_the_new_one_fails() {
        let dir = TempDir::new().expect("a temp folder");
        let db = dir.path().join("conversations/c1.db");
        fs::create_dir_all(db.parent().unwrap()).expect("folders");
        fs::write(&db, b"old").expect("an old conversation");
        fs::write(dir.path().join("conversations/c1.db-wal"), b"old log").expect("a log");
        let copy = dir.path().join("copy.db");
        conversation(&copy);

        agy::arrive(&copy, &db, &folders()).expect("arrived");

        let aside: Vec<_> = fs::read_dir(db.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|f| f.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".replaced-"))
            .collect();
        assert_eq!(aside.len(), 2, "{aside:?}");
        assert!(aside.iter().any(|name| name.ends_with("-wal")));
        assert!(!dir.path().join("conversations/c1.db-wal").exists());
        assert!(!dir.path().join("conversations/c1.db.partial").exists());
        let data = column(&db, "SELECT data FROM trajectory_metadata_blob");
        assert_eq!(
            Blob::decode(data.as_slice()).unwrap().top,
            NEW,
            "refiled before it was placed"
        );

        // A copy that cannot be refiled leaves what is there alone.
        fs::write(&copy, b"not a database").expect("a broken copy");
        let before = fs::read(&db).expect("the conversation");
        fs::write(dir.path().join("conversations/c1.db-wal"), b"live log").expect("a log");
        assert!(agy::arrive(&copy, &db, &folders()).is_err());
        assert_eq!(fs::read(&db).unwrap(), before);
        assert_eq!(
            fs::read(dir.path().join("conversations/c1.db-wal")).unwrap(),
            b"live log"
        );
        assert!(!dir.path().join("conversations/c1.db.partial").exists());
    }
}

/// A Grok session is a folder: it moves as one file, is filed whole under the
/// folder it arrives in, and is listed, read, priced and deleted there.
#[test]
fn a_grok_session_moves_whole_and_is_read_where_it_lands() {
    use crate::logs::found::{self, Agent, Stores};

    let temp = TempDir::new().unwrap();
    let id = SessionId::from("01a00000-0000-7000-8000-000000000001");
    let folders = Folders {
        old: temp.path().join("old"),
        new: temp.path().join("new"),
    };
    let summary = |id: &str, kind: Option<&str>| {
        serde_json::json!({
            "info": {"id": id, "cwd": folders.old},
            "generated_title": "Count the files",
            "created_at": "2026-01-02T03:04:05Z",
            "session_kind": kind,
        })
        .to_string()
    };
    let update = |update: serde_json::Value| {
        serde_json::json!({"timestamp": 1767323045, "params": {"update": update}}).to_string()
    };
    let said = |kind: &str, text: &str| {
        update(serde_json::json!({
            "sessionUpdate": kind,
            "content": {"type": "text", "text": text},
        }))
    };
    let updates = [
        said("user_message_chunk", "count them"),
        said("agent_message_chunk", "Two "),
        said("agent_message_chunk", "files."),
        update(serde_json::json!({
            "sessionUpdate": "turn_completed",
            "prompt_id": "p1",
            "usage": {"modelUsage": {"grok-4.6": {
                "inputTokens": 100, "cachedReadTokens": 60, "outputTokens": 5,
                "costUsdTicks": 20_000_000_000_i64,
            }}},
        })),
    ];
    let source = temp.path().join("source").join(id.as_ref());
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("summary.json"), summary(id.as_ref(), None)).unwrap();
    std::fs::write(source.join("chat_history.jsonl"), "{\"type\":\"user\"}\n").unwrap();
    std::fs::write(source.join("updates.jsonl"), updates.join("\n") + "\n").unwrap();

    let sent = temp.path().join("sent.jsonl");
    grok::snapshot(&source.join("updates.jsonl"), &sent).unwrap();
    let root = temp.path().join("sessions");
    let arrived = grok::arrive(&sent, &root, &id, &folders).unwrap();

    let group = root.join(found::grok::group_name(&folders.new));
    assert_eq!(arrived, group.join(id.as_ref()).join("updates.jsonl"));
    assert_eq!(
        std::fs::read_to_string(arrived.with_file_name("chat_history.jsonl")).unwrap(),
        "{\"type\":\"user\"}\n"
    );

    // A subagent beside it is part of it, not a session of its own.
    let child = "01a00000-0000-7000-8000-000000000002";
    std::fs::create_dir_all(group.join(id.as_ref()).join("subagents").join(child)).unwrap();
    std::fs::create_dir_all(group.join(child)).unwrap();
    std::fs::write(
        group.join(child).join("summary.json"),
        summary(child, Some("subagent")),
    )
    .unwrap();
    std::fs::write(group.join(child).join("updates.jsonl"), "").unwrap();

    let stores = Stores::at(None, None, None).with_grok(Some(&root));
    let seen = stores.sessions(Some(Agent::Grok));
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].cwd, folders.new);
    assert_eq!(seen[0].title.as_deref(), Some("Count the files"));

    let read = stores.transcript(&id, 10, None).unwrap().unwrap();
    let texts: Vec<&str> = read
        .entries
        .iter()
        .map(|entry| entry.text.as_str())
        .collect();
    assert_eq!(texts, ["count them", "Two files."]);

    let spent: Vec<_> = updates
        .iter()
        .flat_map(|line| crate::logs::spend::grok::lines(line))
        .collect();
    let [crate::logs::spend::Line::Request(request)] = spent.as_slice() else {
        panic!("one request, not {spent:?}");
    };
    let shown = format!("{request:?}");
    assert!(
        shown.contains("input: 40") && shown.contains("cache_read: 60"),
        "{shown}"
    );
    assert!(shown.contains("cost_usd: Some(2.0)"), "{shown}");

    // Arriving again sets the old copy aside, which is not listed.
    grok::arrive(&sent, &root, &id, &folders).unwrap();
    std::fs::create_dir_all(group.join(id.as_ref()).join("subagents").join(child)).unwrap();
    assert_eq!(stores.sessions(Some(Agent::Grok)).len(), 1);

    // Refiled in another folder, its subagents go with it.
    let moved = Folders {
        old: folders.new.clone(),
        new: temp.path().join("moved"),
    };
    grok::relocate(&arrived, &moved).unwrap();
    let there = root.join(found::grok::group_name(&moved.new));
    assert_eq!(stores.sessions(Some(Agent::Grok))[0].cwd, moved.new);
    assert!(there.join(child).is_dir() && !group.join(child).exists());

    assert!(stores.delete(Agent::Grok, &id).unwrap());
    assert!(!there.join(id.as_ref()).exists());
    assert!(!there.join(child).exists());
}
