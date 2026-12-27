use super::*;

#[test]
fn a_failed_swap_puts_the_old_binary_back() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let exe = dir.path().join("beep-node.exe");
    let old = aside(&exe);
    fs::write(&exe, b"running").expect("writing the old binary");
    // No staged copy, so the second rename fails.
    let missing = staged(&exe);
    assert!(swap_aside(&exe, &missing, &old).is_err());
    assert_eq!(fs::read(&exe).expect("reading exe"), b"running");
    assert!(!old.exists(), "the old binary went back");
}
