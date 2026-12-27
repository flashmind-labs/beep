use super::*;

#[test]
fn non_mcp_arguments_return_none_so_gui_starts_normally() {
    let empty: [OsString; 0] = [];
    assert_eq!(run(empty), None);

    let preview_flags = ["--preview", "--apart"].map(OsString::from);
    assert_eq!(run(preview_flags), None);
}

#[test]
fn mcp_session_invocation_runs_pipe_and_returns_failure_without_node() {
    let args = ["--dir", "/srv/node", "mcp", "--session", "a3f9c1"].map(OsString::from);
    assert_eq!(run(args), Some(1));
}
