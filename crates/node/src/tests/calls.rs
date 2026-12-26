use super::*;
use serde_json::json;

#[test]
fn calls_are_found_however_the_agent_names_them() {
    assert_eq!(Tool::of_name("mcp__beep__remote_run"), Some(Tool::RunOn));
    assert_eq!(Tool::of_name("mcp_beep_remote_run"), Some(Tool::RunOn));
    assert_eq!(Tool::of_name("mcp__beeper__remote_run"), None);
    assert_eq!(Tool::of_name("mcp_beeper_remote_run"), None);
    assert_eq!(Tool::of_name("mcp__other__remote_run"), None);
    assert_eq!(Tool::of_name("mcp_other_remote_run"), None);
    assert_eq!(Tool::of_name("mcp__beep_remote_run"), None);
    assert_eq!(Tool::of_name("mcp_beep__remote_run"), None);
    let meta = json!({"claudeCode": {"toolName": "mcp__beep__send_files"}});
    assert_eq!(
        Tool::of_call(None, "Other", meta.as_object(), None),
        Some(Tool::SendFiles)
    );
    assert_eq!(
        Tool::of_call(Some("mcp__beep__remote_run"), "Other", None, None),
        Some(Tool::RunOn)
    );
    assert_eq!(
        Tool::of_call(
            Some("mcp_beep_start_agent"),
            "Run mcp_beep_start_agent",
            None,
            None,
        ),
        Some(Tool::StartAgent)
    );
    assert_eq!(
        Tool::of_call(None, "Run mcp_beep_start_agent", None, None),
        Some(Tool::StartAgent)
    );
    assert_eq!(
        Tool::of_call(None, "Run mcp_beep_start_agent: Start worker", None, None),
        Some(Tool::StartAgent)
    );
    assert_eq!(
        Tool::of_call(None, "mcp__beep__list_machines", None, None),
        Some(Tool::ListMachines)
    );
    assert_eq!(
        Tool::of_call(
            None,
            "mcp__beep__start_agent: background, cwd, harness, machine, prompt, title",
            None,
            None,
        ),
        Some(Tool::StartAgent)
    );
    assert_eq!(
        Tool::of_call(None, "Tool: beep/job_status", None, None),
        Some(Tool::JobStatus)
    );
    assert_eq!(
        Tool::of_call(None, "Tool: beep/job_status: id", None, None),
        Some(Tool::JobStatus)
    );
    let codex = json!({"server": "beep", "tool": "ask_user", "arguments": {"question": "Go?"}});
    assert_eq!(
        Tool::of_call(None, "Working", None, Some(&codex)),
        Some(Tool::AskUser)
    );
    assert_eq!(Tool::of_call(None, "Run cargo test", None, None), None);
    assert_eq!(Tool::of_call(None, "Run beep/review", None, None), None);
    assert_eq!(Tool::of_call(None, "beep/unknown", None, None), None);
    assert_eq!(Tool::of_name("mcp__beep__remember"), None);
    assert_eq!(Tool::of_name("mcp_beep_remember"), None);
}

#[test]
fn renamed_tools_read_by_either_name() {
    assert_eq!(
        Tool::of_name("mcp__beep__remote_run_status"),
        Some(Tool::JobStatus)
    );
    assert_eq!(
        Tool::of_name("mcp__beep__job_status"),
        Some(Tool::JobStatus)
    );
    assert_eq!(
        Tool::of_name("mcp__beep__remote_run_cancel"),
        Some(Tool::Cancel)
    );
    assert_eq!(
        Tool::of_name("mcp__beep__beep_report"),
        Some(Tool::FileReport)
    );
}

#[test]
fn agy_call_mcp_tool_unwraps_server_tool_and_arguments() {
    let remote = json!({
        "ServerName": "beep",
        "ToolName": "remote_run",
        "Arguments": {"machine": "build-box", "command": "cargo test"}
    });
    let tool = Tool::of_call(
        Some("call_mcp_tool"),
        "MCP Tool remote_run",
        None,
        Some(&remote),
    )
    .expect("remote_run via call_mcp_tool");
    assert_eq!(tool, Tool::RunOn);
    assert_eq!(
        tool.title(Some(&remote)),
        "Beep: Run on build-box: cargo test"
    );

    let settings = json!({
        "ServerName": "beep",
        "ToolName": "beep_settings",
        "Arguments": {"action": "set", "key": "flsh.zdr"}
    });
    let settings_tool = Tool::of_call(
        Some("call_mcp_tool"),
        "MCP Tool beep_settings",
        None,
        Some(&settings),
    )
    .expect("beep_settings via call_mcp_tool");
    assert_eq!(settings_tool, Tool::BeepSettings);
    assert_eq!(
        settings_tool.title(Some(&settings)),
        "Beep: Change settings: flsh.zdr"
    );

    let other_server = json!({
        "ServerName": "linear",
        "ToolName": "remote_run",
        "Arguments": {"machine": "build-box", "command": "cargo test"}
    });
    assert_eq!(
        Tool::of_call(
            Some("call_mcp_tool"),
            "MCP Tool remote_run",
            None,
            Some(&other_server),
        ),
        None
    );
    assert_eq!(
        mcp_title(&other_server).as_deref(),
        Some("mcp__linear__remote_run")
    );

    let plugin = json!({
        "ServerName": "beep",
        "ToolName": "generate_image",
        "Arguments": {"prompt": "a boat"}
    });
    assert_eq!(
        Tool::of_call(
            Some("call_mcp_tool"),
            "MCP Tool generate_image",
            None,
            Some(&plugin),
        ),
        None
    );
    assert_eq!(
        mcp_title(&plugin).as_deref(),
        Some("mcp__beep__generate_image")
    );
}
