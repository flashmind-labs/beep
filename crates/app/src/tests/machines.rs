use super::*;
use beep_proto::node::{Login, ToolInfo};

#[test]
fn reads_bare_versions_from_version_output() {
    assert_eq!(bare_version("codex", Some("codex-cli 0.162.1")), "0.162.1");
    assert_eq!(
        bare_version("opencode", Some("opencode opencode v2.2.5")),
        "2.2.5"
    );
    assert_eq!(bare_version("claude", Some("2.1.0 (Claude Code)")), "2.1.0");
    assert_eq!(bare_version("pi", Some("dev build")), "dev build");
    assert_eq!(bare_version("pi", None), "");
}

#[test]
fn lists_coding_agents_in_column_order_with_their_sign_in() {
    let tool = |name: &str| ToolInfo {
        name: name.to_owned(),
        version: Some("1.0.0".to_owned()),
    };
    let env = EnvReport {
        tools: vec![tool("gh"), tool("codex"), tool("claude")],
        logins: vec![Login {
            tool: "claude".to_owned(),
            signed_in: false,
            account: None,
            shared: false,
        }],
        ..EnvReport::default()
    };

    let agents = installed_agents(&env);

    assert_eq!(
        agents.iter().map(InstalledAgent::title).collect::<Vec<_>>(),
        ["claude 1.0.0, not signed in", "codex 1.0.0"]
    );
}

#[test]
fn offers_the_newest_release_or_fleet_version() {
    let offered = offered_node(Some("0.9.0"), ["0.10.1", "dev"].into_iter());

    assert_eq!(offered, Some("0.10.1"));
    assert!(node_behind("0.9.0", offered));
    assert!(!node_behind("0.10.1", offered));
    assert!(!node_behind("dev", offered));
    assert!(!node_behind("0.9.0", None));
}

#[test]
fn says_where_an_update_ended() {
    let node = BeepNode {
        version: "0.9.0".to_owned(),
        ..BeepNode::default()
    };

    assert_eq!(node.label(), "beep-node 0.9.0");
    assert_eq!(
        NodeUpdate::installed("1.0.0", "1.0.0", false, ""),
        NodeUpdate::Note("beep-node 1.0.0 is the newest release.".to_owned())
    );
    assert_eq!(
        NodeUpdate::installed("0.9.0", "1.0.0", false, "Restart it."),
        NodeUpdate::Note("Installed beep-node 1.0.0. Restart it.".to_owned())
    );
    assert!(NodeUpdate::installed("0.9.0", "1.0.0", true, "").running());
}

#[test]
fn asks_a_machine_once_per_release_and_again_after_it_went_offline() {
    let mut asked = Asked::default();
    assert!(asked.claim(1, "1.0.0"));
    assert!(!asked.claim(1, "1.1.0"));
    asked.finish(1, "1.0.0", false);
    assert!(!asked.claim(1, "1.0.0"));

    asked.seen(&HashSet::new());
    assert!(asked.claim(1, "1.0.0"));
    asked.finish(1, "1.0.0", true);
    asked.seen(&HashSet::new());
    assert!(!asked.claim(1, "1.0.0"));
    assert!(asked.claim(1, "1.1.0"));
}
