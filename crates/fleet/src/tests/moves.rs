use super::inside;

#[test]
fn a_session_below_the_project_keeps_its_folder_on_any_system() {
    for (cwd, base, expected) in [
        ("/srv/p", "/srv/p", Some("")),
        ("/srv/p/Sub/dir", "/srv/p/", Some("Sub/dir")),
        ("/srv/p/.worktrees/x", "/srv/p", Some("")),
        ("/srv/p/.claude/worktrees/x/src", "/srv/p", Some("")),
        ("/srv/pq", "/srv/p", None),
        ("/srv/p/../q", "/srv/p", None),
        (r"C:\p\Sub\dir", r"c:\P", Some("Sub/dir")),
        (r"C:\p\.worktrees\x", r"C:\p", Some("")),
        (r"C:\q", r"C:\p", None),
    ] {
        assert_eq!(inside(cwd, base).as_deref(), expected, "{cwd} in {base}");
    }
}
