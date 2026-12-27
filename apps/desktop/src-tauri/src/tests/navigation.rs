use super::*;

#[test]
fn links_cannot_replace_the_ui() {
    for link in [
        "https://example.com/",
        "http://localhost/center.html",
        "https://tauri.localhost/center.html",
        "tauri://example.com/center.html",
        "tauri://localhost.example.com/center.html",
        "tauri://localhost:8080/center.html",
        "tauri://user@localhost/center.html",
        "tauri://localhost/other.html",
        "tauri://localhost/diagrams/other.html",
        "file:///index.html",
        "data:text/html,hello",
        "javascript:alert(1)",
        "blob:tauri://localhost/example",
    ] {
        assert!(!allowed(&Url::parse(link).unwrap()), "{link}");
    }
}
