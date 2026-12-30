use super::*;

#[test]
fn typed_text_is_quoted_with_enter_between_lines() {
    assert_eq!(typed("it's here"), r"input text 'it'\''s%shere'");
    assert_eq!(
        typed("a\n\nb"),
        "input text 'a'; input keyevent KEYCODE_ENTER; input keyevent KEYCODE_ENTER; input text 'b'"
    );
    assert_eq!(typed("\n"), "input keyevent KEYCODE_ENTER");
}
