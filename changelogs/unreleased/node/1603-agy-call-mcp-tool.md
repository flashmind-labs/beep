### Fixed

- Node: Recognize Antigravity CLI 1.6+ lazy `call_mcp_tool` invocations (`ServerName`, `ToolName`, `Arguments`) for Beep MCP tools like `remote_run`, `start_agent`, and `send_files`, showing the target machine and command in live sessions and replayed history, and format other `call_mcp_tool` calls as `mcp__<server>__<tool>`.
