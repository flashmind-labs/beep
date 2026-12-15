---
name: beep-companion
description: Use when connecting an external AI assistant, voice agent, or bot to a Beep mesh via beep-companion (MCP or CLI) to list machines and projects, run remote commands, start/message/stop coding agents, read session transcripts, drive mobile simulators, or watch live session and machine events.
---

# Beep Companion

`beep-companion` joins a Beep mesh as a paired companion peer so an external assistant can inspect and coordinate all online machines, coding agents, and mobile simulators.

## Pair once

1. In Beep Desktop, open **Add a machine -> Companion** to install `beep-companion` and mint a one-use, 5-minute ticket.
2. Pair on the host where your assistant runs (can be the same computer as Beep Desktop):
   ```sh
   beep-companion join <ticket> --name my-assistant
   beep-companion status
   ```
3. State is stored in `<config_dir>/beep-companion` (override with `--dir`). Revoke access anytime under **Machines** in Beep Desktop.

## Prefer MCP for assistants

Run `beep-companion mcp` as a stdio MCP server. One long-lived process keeps the mesh connection warm and serves both tools and live push events:

- **Discovery**: `list_machines`, `machine_status`, `list_projects`, `harness_info`, `list_sessions`
- **Agent control**: `start_agent`, `agent_status`, `send_to_agent`, `stop_agent`, `wait_for_session`, `read_session_transcript`
- **Multi-session events**: `read_events`, `wait_for_event`
- **Commands & files**: `remote_run`, `remote_run_status`, `remote_run_cancel`, `sync_project`, `send_files`
- **Mobile simulators**: `device_list`, `device_boot`, `device_shutdown`, `device_screenshot`, `device_tap`, `device_swipe`, `device_type`, `device_press`, `device_logs`, `device_ui`, `device_install`, `device_launch`, `device_reset`

### Push notifications in MCP

- Call `logging/setLevel` (e.g. `"notice"` or `"info"`) or start the server with `beep-companion mcp --notify` to receive real-time `notifications/message` events.
- Or call `resources/subscribe` on `beep://events` (plus `beep://machines` and `beep://projects`) for `notifications/resources/updated` notices, then `resources/read`.
- Event severities: `alert_waiting` is `warning`; `session_settled`, `machine_changed`, `machine_removed` are `notice`; `session_changed`, `session_removed`, `projects_changed`, `sessions_snapshot` are `info`.

## Coordinating a swarm of agents

1. Call `list_machines` and `list_projects` to pick the right host and repo checkout.
2. Call `list_sessions` to inspect existing sessions, or `start_agent` to launch new ones (pass `worktree` for an isolated Git branch).
3. Call `read_events` to note the current `cursor`, then call `wait_for_event` with:
   ```json
   { "since": 12, "events": ["session_settled", "alert_waiting"], "timeout_secs": 300 }
   ```
   This blocks on push updates across all machines and returns as soon as any agent finishes its turn, ends, or asks a question.
4. Call `read_session_transcript` to inspect what happened.
5. Call `send_to_agent` to steer or give follow-up work, or `stop_agent` (with `turn_only: true` to cancel just the active turn, or omit it to close the session).
6. Pass the returned `cursor` into the next `wait_for_event` call so no events are missed between turns.

## CLI workflow

Every subcommand accepts `--json` and `--dir <path>`:

```sh
beep-companion machines
beep-companion projects
beep-companion sessions
beep-companion start <machine> --harness codex --project org/repo --prompt "run tests"
beep-companion wait-event --event session_settled --event alert_waiting --timeout 300
beep-companion transcript <machine> <session> --last 20
beep-companion send <machine> <session> "fix the failing test"
beep-companion stop <machine> <session>
beep-companion run <machine> "git status" --cwd /path/to/repo
beep-companion watch --event session_settled --event alert_waiting
```

A companion state directory holds an exclusive lock (`companion.lock`). If you run a background `beep-companion watch` alongside one-shot CLI commands, pair a second directory with `--dir` (or use `beep-companion mcp`, which handles both tools and events in one process).

## Permissions and boundaries

- Companions can start, inspect, message, and stop coding agent sessions across all online nodes, read transcripts, run shell commands, sync projects, send files, and control devices.
- Companions cannot add or remove machines, read or change Beep settings or credentials, use team or skill tools, or approve agent permission prompts (when `alert_waiting` fires, notify the user to answer in Beep Desktop or mobile).
- A desktop only accepts remote commands and agent starts when "Let Beep use this computer" is enabled.
