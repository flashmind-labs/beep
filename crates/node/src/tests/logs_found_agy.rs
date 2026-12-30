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

    let log = read_transcript(&database).expect("read");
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
}
