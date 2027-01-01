---
name: beep-companion
description: Use when connecting an external AI assistant, voice agent, or bot to a Beep mesh via beep-companion (MCP or CLI) to list or control Beep chats and coding agent sessions (threads), read transcripts, send prompts, list or create/clone/import projects, inspect machines and settings, run remote commands, inspect Beep diagnostics, drive mobile simulators, or watch live session and machine events.
---

# Beep Companion

`beep-companion` joins a Beep mesh as a paired companion peer so an external assistant can inspect and control all online machines, projects, Beep chats/threads (sessions), and mobile simulators.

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

- **Discovery**: `list_machines`, `machine_status`, `list_projects`, `harness_info`, `list_sessions` (and `list_agents`)
- **Project management**: `projects_hosts`, `projects_create`, `projects_clone`, `projects_found`, `projects_import`, `projects_remove`, `sync_project`
- **Agent & review control**: `start_agent` (`project`, `harness` and `model` required; optional `persona`, `account`, `worktree`, `wait`), `agent_status`, `send_to_agent`, `answer_agent`, `stop_agent`, `wait_for_session`, `read_session_transcript`, `review`
- **Files & changes** (read-only, by `session` or `project`): `work_diff`, `list_files`, `read_file`
- **Multi-session events**: `read_events`, `wait_for_event`
- **Commands & files**: `remote_run`, `remote_run_status`, `remote_run_cancel`, `send_files`
- **Mobile simulators**: `device_list`, `device_boot`, `device_shutdown`, `device_show`, `device_screenshot`, `device_tap`, `device_swipe`, `device_type`, `device_press`, `device_logs`, `device_ui`, `device_install`, `device_launch`, `device_reset`
- **Diagnostics & settings**: `beep_status`, `beep_logs`, `beep_metrics`, `beep_report`, `beep_settings` (`get` and `set`)

### Push notifications in MCP

- Call `logging/setLevel` (e.g. `"notice"` or `"info"`) or start the server with `beep-companion mcp --notify` to receive real-time `notifications/message` events.
- Or call `resources/subscribe` on `beep://events` (plus `beep://machines` and `beep://projects`) for `notifications/resources/updated` notices, then `resources/read`.
- Event severities: `alert_waiting` is `warning`; `session_settled`, `machine_changed`, `machine_removed` are `notice`; `session_changed`, `session_removed`, `projects_changed`, `sessions_snapshot` are `info`.

## Coordinating threads, projects, and agents

Every Beep chat or coding agent thread is a session. Companions can list, read, prompt, and stop any live session on online machines, not only sessions started by the companion.

1. Call `list_machines` and `list_projects` to pick the right host and checkout. If a repository is not yet in Beep, or not on the machine you want, use `projects_clone` (or `projects_found` then `projects_import`, or `projects_create`) with the `machines` to have it on. Agents start only in projects, never in other folders.
2. Call `list_sessions` (or `list_agents`) with optional `project` or `machine` to find existing live chats/threads by title, project, or machine, or call `start_agent` to open a new thread (pick `harness` from `harnesses` in `machine_status` and `model` from `harness_info`, or `default` for the harness's default model; pass `worktree` for an isolated Git branch). It returns while the agent still works: call `wait_for_session` with the machine and the returned `id` for the answer.
3. Call `read_events` to note the current `cursor`, then call `wait_for_event` with:
   ```json
   { "since": 12, "events": ["session_settled", "alert_waiting"], "timeout_secs": 300 }
   ```
   This blocks on push updates across all machines and returns as soon as any agent finishes its turn, ends, or asks a question.
4. Call `read_session_transcript` (pass `assistant_only: true` and `last: 1` for only the latest assistant output) to inspect what happened, `work_diff` with the `session` to see what it changed (then `read_file` for a whole file), or `review` to run a read-only diff review on the session or checkout.
5. Call `send_to_agent` to steer or give follow-up work (pass `wait: true` when you need the agent's reply before answering the user; it waits via push updates and returns status plus `last_message`), `answer_agent` to select an option or answer an open agent question, option form, or plan prompt (by option id, 1-based number, option name, or text reply, with optional `question` id and `wait: true`), or `stop_agent` (with `turn_only: true` to cancel just the active turn, or omit it to close the session).
6. Call `wait_for_session` to wait on an already-running session (returns `last_message`), or pass the returned `cursor` into the next `wait_for_event` call so no events are missed between turns.

## Codex chats started outside Beep

`list_sessions` also returns the Codex chats started outside Beep, marked `outside`. `send_to_agent` reaches one only while it is idle and Codex's app server has it loaded. Do not set `wait`: read the answer with `read_session_transcript`. The other session tools do not work on them.

## CLI workflow

Every subcommand accepts `--json` and `--dir <path>`:

```sh
beep-companion machines
beep-companion projects
beep-companion projects-clone https://github.com/org/repo.git --machine build-box
beep-companion projects-found --machine build-box
beep-companion projects-import org/repo --machine build-box
beep-companion sessions
beep-companion start <machine> --harness codex --model default --project org/repo --prompt "run tests"
beep-companion review <machine> --project org/repo --harness codex --model default --base HEAD
beep-companion work-diff --session <session>
beep-companion work-diff --project org/repo --machine <machine> --uncommitted
beep-companion list-files --project org/repo src --depth 2
beep-companion read-file --project org/repo src/main.rs
beep-companion read-events --event session_settled
beep-companion wait-event --event session_settled --event alert_waiting --timeout 300
beep-companion transcript <machine> <session> --last 1 --assistant-only
beep-companion send <machine> <session> "fix the failing test" --wait
beep-companion answer <machine> <session> 1 --wait
beep-companion wait <machine> <session> --after-turn 4
beep-companion stop <machine> <session>
beep-companion run <machine> "git status" --cwd /srv/project
beep-companion devices
beep-companion device-boot <machine> <device>
beep-companion device-show <machine> <device> --session <session>
beep-companion device-screenshot <machine> <device> --out screen.jpg
beep-companion device-tap <machine> <device> 540 1200 --pixels
beep-companion device-swipe <machine> <device> 0.5 0.8 0.5 0.2 --duration-ms 300
beep-companion beep-status
beep-companion beep-logs --machine <machine> --minutes 30
beep-companion beep-metrics --machine <machine> --period 1h
beep-companion settings get flsh.
beep-companion settings set flsh.zdr true
beep-companion watch --event session_settled --event alert_waiting
```

A companion state directory holds an exclusive lock (`companion.lock`). If you run a background `beep-companion watch` alongside one-shot CLI commands, pair a second directory with `--dir` (or use `beep-companion mcp`, which handles both tools and events in one process).

## Permissions and boundaries

- Companions can manage projects through an online Beep Desktop, start/inspect/message/answer/review/stop coding agent sessions across all online nodes (answering questions, option forms, and plan prompts via `answer_agent` / `beep-companion answer`), read transcripts, files and changes, run shell commands, sync projects, send files, control devices, inspect redacted Beep diagnostics, and read or update Beep user settings (confirm with the user before `projects-remove`, `settings set` or `beep-report`, and when an agent question asks for the user's choice).
- Companions cannot add or remove machines, export saved API credentials, join or message teams, use skill sync protocols, or approve agent permission prompts (when `alert_waiting` fires for a permission prompt, notify the user to approve it in Beep Desktop or mobile).
- A desktop only accepts companion tool calls and agent starts when "Let Beep use this computer" is enabled.
