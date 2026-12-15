### Added

- Companion: emitted `session_settled` push events when a running agent session becomes idle or ends.
- Companion MCP: added `read_events` and `wait_for_event` tools, `logging/setLevel` + `notifications/message` push notifications (and `beep-companion mcp --notify`), and subscribable MCP resources (`beep://events`, `beep://machines`, `beep://projects`).
- Companion CLI: added `beep-companion wait-event`, filter flags (`--machine`, `--session`, `--event`) on `beep-companion watch`, and `beep-companion skill [--install]` to print or install the `beep-companion` Agent Skill.
