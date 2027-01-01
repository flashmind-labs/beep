use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::json;

#[test]
fn a_saved_prompt_keeps_the_pictures_sent_with_it() {
    let png = [0x89, b'P', b'N', b'G', 1, 2, 3];
    let data = STANDARD.encode(png);
    let line = image_line(&png);

    // Codex: a pasted picture as a data URL, and one it read from disk.
    let saved = json!({"type": "event_msg", "payload": {"type": "item_completed", "item": {
        "type": "UserMessage",
        "content": [
            {"type": "text", "text": "Read these"},
            {"type": "image", "image_url": format!("data:image/png;base64,{data}")},
            {"type": "local_image", "path": "/srv/project/shots/a b.png"},
        ],
    }}});
    let mut entries = Vec::new();
    codex_line(&saved, true, &mut entries, &mut HashMap::new());
    assert_eq!(
        entries[0].text,
        format!("Read these\n{line}\n\n@\"/srv/project/shots/a b.png\"")
    );

    // pi: an ACP image block.
    let content = json!([
        {"type": "text", "text": "And this"},
        {"type": "image", "data": data, "mimeType": "image/png"},
    ]);
    assert_eq!(prompt_of(&content), format!("And this\n{line}"));
    assert!(crate::logs::picture::has_base64(
        content.to_string().as_bytes()
    ));
}

#[test]
fn a_long_brief_is_cut_without_losing_its_tag_or_the_users_words() {
    let content = json!([
        {"type": "text", "text": crate::tags::context(&"brief ".repeat(2000))},
        {"type": "text", "text": "Tidy the README"},
    ]);
    let cut = entry(EntryKind::User, &prompt_of(&content)).expect("an entry");

    assert!(cut.text.len() <= MAX_ENTRY);
    assert!(matches!(
        tags::parts(&cut.text)[..],
        [tags::Part::Context(_), tags::Part::User("Tidy the README")]
    ));
}
