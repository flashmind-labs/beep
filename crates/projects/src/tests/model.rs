use super::*;

#[test]
fn branch_names_git_refuses_are_refused() {
    assert_eq!(branch_name(" beep/login "), Some("beep/login"));
    for bad in [
        "", "-x", "a b", "a..b", "a:b", "a~1", "/a", "a/", "x.lock", "a\nb",
    ] {
        assert_eq!(branch_name(bad), None, "{bad:?}");
    }
}
