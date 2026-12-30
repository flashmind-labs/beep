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
