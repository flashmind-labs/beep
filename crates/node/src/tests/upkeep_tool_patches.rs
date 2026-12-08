use super::*;

fn release(tool: Tool, version: &str, latest: &str, own: bool) -> ToolRelease {
    ToolRelease {
        available: Available {
            tool,
            version: version.into(),
            latest: latest.into(),
        },
        own,
    }
}

fn agent(name: &str, version: &str, latest: &str, npm: bool) -> AgentVersion {
    AgentVersion {
        agent: name.into(),
        version: version.into(),
        latest: latest.into(),
        npm,
    }
}

fn next(tools: &[ToolRelease], agents: &[AgentVersion], remembered: &Remembered) -> Option<Due> {
    plan(
        &Stock {
            enabled: true,
            tools,
            agents,
            held: &HashSet::new(),
        },
        remembered,
    )
}

#[test]
fn only_patch_releases_are_planned() {
    let tools = [
        release(Tool::Teacli, "0.4.0", "0.5.0", true),
        release(Tool::Gh, "2.60.0", "2.60.3", true),
    ];
    let agents = [agent("codex", "0.166.0", "0.167.0", true)];

    assert_eq!(
        next(&tools, &agents, &Remembered::default()),
        Some(Due::Tool {
            tool: Tool::Gh,
            latest: "2.60.3".into()
        })
    );
    assert_eq!(next(&tools[..1], &agents, &Remembered::default()), None);
}

#[test]
fn a_tool_is_planned_only_from_the_nodes_own_copy() {
    let tools = [release(Tool::Gh, "2.60.0", "2.60.3", false)];

    assert_eq!(next(&tools, &[], &Remembered::default()), None);
}

#[test]
fn an_agent_is_planned_only_when_npm_installed_it() {
    let agents = [agent("claude", "2.1.1", "2.1.2", false)];

    assert_eq!(next(&[], &agents, &Remembered::default()), None);

    let agents = [agent("claude", "2.1.1", "2.1.2", true)];

    assert_eq!(
        next(&[], &agents, &Remembered::default()),
        Some(Due::Agent {
            agent: "claude".into(),
            latest: "2.1.2".into()
        })
    );
}

#[test]
fn one_install_is_planned_per_pass() {
    let tools = [
        release(Tool::Gh, "2.60.0", "2.60.3", true),
        release(Tool::Flsh, "1.2.3", "1.2.4", true),
    ];
    let agents = [agent("claude", "2.1.1", "2.1.2", true)];
    let mut remembered = Remembered::default();
    let mut order = Vec::new();

    while let Some(due) = next(&tools, &agents, &remembered) {
        remembered.done.insert(due.key());
        order.push(due.key().0);
    }

    assert_eq!(order, ["gh", "flsh", "claude"]);
}

#[test]
fn nothing_is_planned_when_off() {
    let tools = [release(Tool::Gh, "2.60.0", "2.60.3", true)];
    let stock = Stock {
        enabled: false,
        tools: &tools,
        agents: &[],
        held: &HashSet::new(),
    };

    assert_eq!(plan(&stock, &Remembered::default()), None);
}

#[test]
fn a_held_agent_waits() {
    let agents = [agent("claude", "2.1.1", "2.1.2", true)];
    let held = HashSet::from(["claude".to_owned()]);
    let stock = Stock {
        enabled: true,
        tools: &[],
        agents: &agents,
        held: &held,
    };

    assert_eq!(plan(&stock, &Remembered::default()), None);
}

#[test]
fn a_done_release_stays_and_a_failed_one_returns_after_a_check() {
    let tools = [release(Tool::Gh, "2.60.0", "2.60.3", true)];
    let key = ("gh".to_owned(), "2.60.3".to_owned());
    let mut remembered = Remembered::default();
    remembered.done.insert(key.clone());

    assert_eq!(next(&tools, &[], &remembered), None);

    let mut remembered = Remembered::default();
    remembered.failed.insert(key);

    assert_eq!(next(&tools, &[], &remembered), None);

    remembered.failed.clear();

    assert!(next(&tools, &[], &remembered).is_some());
}

#[test]
fn the_switch_is_on_without_a_mesh_or_a_value() {
    assert!(enabled(None));
}
