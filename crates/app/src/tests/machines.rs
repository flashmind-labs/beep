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
