use super::*;

/// The spellings the installers, the services and older docs use.
#[test]
fn the_spellings_in_use_still_parse() {
    for line in [
        vec!["beep-node", "setup", "bk1-abc", "--no-run"],
        vec!["beep-node", "--dir", "/srv/node", "run", "--with-parent"],
        vec!["beep-node", "--log-file", "/srv/node.log", "run"],
        vec!["beep-node", "mesh", "join", "-", "--search", "/srv"],
        vec!["beep-node", "mesh", "devices"],
        vec!["beep-node", "mesh", "peers"],
        vec!["beep-node", "mesh", "leave"],
        vec!["beep-node", "update", "--check"],
        vec!["beep-node", "service", "install"],
        vec!["beep-node", "status"],
        vec!["beep-node", "st"],
        vec!["beep-node", "s"],
        vec!["beep-node", "version"],
        vec!["beep-node", "hook", "Stop"],
        vec!["beep-node", "mcp", "--session", "abc"],
    ] {
        assert!(
            command().try_get_matches_from(line.clone()).is_ok(),
            "`{}` should parse",
            line.join(" ")
        );
    }
}
