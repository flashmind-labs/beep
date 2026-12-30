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
