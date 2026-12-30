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
fn a_tool_is_planned_only_from_the_nodes_own_copy() {
    let tools = [release(Tool::Gh, "2.60.0", "2.60.3", false)];

    assert_eq!(next(&tools, &[], &Remembered::default()), None);
}
