use super::*;

#[test]
fn folder_tests_quote_the_path_and_keep_home() {
    assert_eq!(
        folder_test("/srv/my project").as_deref(),
        Some("test -d '/srv/my project'")
    );
    assert_eq!(
        folder_test("~/code/app").as_deref(),
        Some("test -d \"$HOME\"/code/app")
    );
    assert_eq!(folder_test("~").as_deref(), Some("test -d \"$HOME\""));
}
