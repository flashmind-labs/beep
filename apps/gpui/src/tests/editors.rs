use super::*;

#[test]
fn a_failed_launch_gives_the_launchers_own_error() {
    let error = |script: &str| {
        run(Command::new("sh").args(["-c", script]))
            .unwrap_err()
            .to_string()
    };

    assert_eq!(error("printf 'Cannot launch' >&2; exit 1"), "Cannot launch");
    assert!(error("exit 7").contains("exit status: 7"));
}
