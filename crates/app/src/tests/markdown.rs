#[test]
fn untrusted_markdown_shows_raw_html_as_text() {
    let html = super::untrusted_html(
        "**hi** <script>alert(1)</script>\n\n![x](https://example.com/t.png) <img src=x onerror=alert(1)>",
    );
    assert!(html.contains("<strong>hi</strong>"), "{html}");
    assert!(html.contains("&lt;script&gt;"), "{html}");
    assert!(!html.contains("<img"), "{html}");
}

use super::*;

#[test]
fn a_reply_cannot_add_a_button() {
    let html = to_html("x <button data-copy=\"https://x.example\">y</button>");
    assert!(!html.contains("<button"), "{html}");
    assert!(html.contains("&lt;button"), "{html}");
}

#[test]
fn renders_markdown_and_drops_scripts() {
    let html = to_html("**hi** <script>alert(1)</script> [x](javascript:alert(1))");
    assert!(html.contains("<strong>hi</strong>"));
    assert!(!html.contains("<script"), "{html}");
    assert!(!html.contains("javascript:"));
}
