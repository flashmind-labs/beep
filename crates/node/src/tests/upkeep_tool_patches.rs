use super::*;
use beep_proto::node::harness::HarnessInfo;

fn available(tool: Tool, version: &str, latest: &str) -> Available {
    Available {
        tool,
        version: version.into(),
        latest: latest.into(),
    }
}

fn info(agent: &str, version: &str, latest: &str) -> HarnessInfo {
    HarnessInfo {
        agent: agent.into(),
        installed: true,
        version: Some(version.into()),
        latest: Some(latest.into()),
        ..HarnessInfo::default()
    }
}

#[test]
fn only_patch_releases_are_planned() {
    let tools = [
        available(Tool::Gh, "2.60.0", "2.60.3"),
        available(Tool::Teacli, "0.4.0", "0.5.0"),
        available(Tool::Flsh, "1.2.3", "1.2.4"),
    ];
    let harnesses = [
        info("claude", "2.1.312", "2.1.320"),
        info("codex", "0.166.0", "0.167.0"),
    ];
    let due = plan(true, &tools, &harnesses, &HashSet::new());

    assert_eq!(
        due,
        [
            Due::Tool {
                tool: Tool::Gh,
                latest: "2.60.3".into()
            },
            Due::Tool {
                tool: Tool::Flsh,
                latest: "1.2.4".into()
            },
            Due::Agent {
                agent: "claude".into(),
                latest: "2.1.320".into()
            },
        ]
    );
}

#[test]
fn nothing_is_planned_when_off() {
    let tools = [available(Tool::Gh, "2.60.0", "2.60.3")];

    assert!(
        plan(
            false,
            &tools,
            &[info("claude", "2.1.1", "2.1.2")],
            &HashSet::new()
        )
        .is_empty()
    );
}

#[test]
fn a_failed_or_done_release_is_skipped_until_a_newer_one() {
    let tools = [available(Tool::Gh, "2.60.0", "2.60.3")];
    let tried = HashSet::from([("gh".to_owned(), "2.60.3".to_owned())]);

    assert!(plan(true, &tools, &[], &tried).is_empty());

    let newer = [available(Tool::Gh, "2.60.0", "2.60.4")];

    assert_eq!(plan(true, &newer, &[], &tried).len(), 1);
}

#[test]
fn agents_need_npm_an_install_and_both_versions() {
    let mut missing = info("claude", "2.1.1", "2.1.2");
    missing.installed = false;
    let mut no_latest = info("codex", "0.1.1", "0.1.2");
    no_latest.latest = None;
    // flsh's harness entry has no npm package: it updates as a tool.
    let flsh = info("flsh", "1.0.0", "1.0.1");

    assert!(plan(true, &[], &[missing, no_latest, flsh], &HashSet::new()).is_empty());
}

#[test]
fn the_switch_is_on_without_a_mesh_or_a_value() {
    assert!(enabled(None));
}
