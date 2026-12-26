use super::*;

#[test]
fn a_session_command_runs_the_pipe_and_fails_without_a_node() {
    // Without the token, or with it and no node at that folder, the
    // pipe fails rather than the app starting.
    let args = ["--dir", "/srv/node", "mcp", "--session", "a3f9c1"].map(OsString::from);
    assert_eq!(run(args), Some(1));
}
