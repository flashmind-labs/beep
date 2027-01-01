use super::*;

fn user_step(text: &str, pictures: &[&str]) -> Vec<u8> {
    UserStep {
        user: Some(UserInput {
            text: text.to_owned(),
            media: pictures
                .iter()
                .map(|path| Media {
                    mime: "image/png".into(),
                    path: (*path).to_owned(),
                })
                .collect(),
        }),
    }
    .encode_to_vec()
}

#[test]
fn a_pasted_picture_is_named_once_by_its_copy() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let database = dir.path().join("conversation.db");
    let conn = rusqlite::Connection::open(&database).expect("a database");
    conn.execute(
        "CREATE TABLE steps (idx INTEGER, step_type INTEGER, status INTEGER, step_payload BLOB)",
        [],
    )
    .expect("a table");
    let copy = "/srv/agy/brain/one/.user_uploaded/media 0.png";
    let steps = [
        // Pasted: only Antigravity's copy holds it.
        user_step("Look", &[copy]),
        // Uploaded: the text names the upload, and the copy is the same picture.
        user_step("Again\n\n@/srv/uploads/image.png", &[copy]),
    ];
    for (idx, payload) in (0_i64..).zip(&steps) {
        conn.execute(
            "INSERT INTO steps VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![idx, USER, SUCCEEDED, payload],
        )
        .expect("a step");
    }
    drop(conn);

    let memos = Memos::default();
    let log = transcript(&database, &memos).expect("read");
    let said: Vec<&str> = log
        .entries
        .iter()
        .map(|entry| entry.text.as_str())
        .collect();
    assert_eq!(
        said,
        [
            format!("Look\n\n@\"{copy}\""),
            "Again\n\n@/srv/uploads/image.png".to_owned()
        ]
    );

    let conn = rusqlite::Connection::open(&database).unwrap();
    conn.execute(
        "INSERT INTO steps VALUES (2, ?1, ?2, ?3)",
        rusqlite::params![USER, SUCCEEDED, user_step("Next", &[])],
    )
    .unwrap();
    let appended = transcript(&database, &memos).unwrap();
    assert_eq!(appended.entries.len(), 3);
    assert_eq!(appended.entries[2].text, "Next");
    conn.execute("DELETE FROM steps WHERE idx >= 1", [])
        .unwrap();
    assert_eq!(transcript(&database, &memos).unwrap().entries.len(), 1);
}
