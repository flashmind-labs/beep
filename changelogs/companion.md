# Companion changelog

## [0.3.3] - 2026-12-31

### Added

- Companion: `projects_remove` and `beep-companion projects-remove` remove a project from Beep. Beep stops syncing it, and the files on every machine and the Git repository stay. The desktop needs this version of Beep too.
- Companion: `answer_agent` and `beep-companion answer` select options or answer open agent questions, option forms and plan prompts, and `agent_status` includes `open_question` with option details.

### Changed

- Companion: `projects_create` and `projects_clone` now say where in `folder` the project goes, and which tools add a checkout that is already on a machine.

### Fixed

- Companion: direct connections no longer use the address Tailscale or Rayfish gives a machine. Update your other machines too: one on an older version still offers its VPN address.

## [0.3.2] - 2026-12-29

### Changed

- Companion: `start_agent` and `send_to_agent` now tell the assistant how to wait for the agent's answer, so it does not poll or stop too early.
- Companion: the instructions the MCP server gives an assistant are now short steps: find the project, pick the harness and model, start, wait, then review.

## [0.3.1] - 2026-12-29

### Added

- Companion: `machine_status` lists the coding agents a machine can start, in `harnesses`.
- Companion: `harness_info` and `beep-companion harnesses` take a `search`, to find one model among hundreds.

### Changed

- Companion: `start_agent` and `beep-companion start` now require `project`, `harness` and `model`. Pass `default` as the model to use the harness's own default. Agents start only in projects, so `cwd` is gone. When a project is missing, the error says how to add it.
- Companion: `review` of a project now requires `harness` and `model`, and no longer takes `cwd`. A review of a session is as before.
- Companion: `projects_create`, `projects_clone` and `projects_import` now require the machines to use, so Beep no longer picks one for you.
- Companion: `harness_info` now requires `machine`. The command is `beep-companion harnesses <machine> <harness>`.

## [0.3.0] - 2026-12-28

### Added

- Companions can now show a project's or a session's changes as a patch, list its files and read its text files. The new read-only tools `work_diff`, `list_files` and `read_file` have matching commands: `work-diff`, `list-files` and `read-file`. The machine needs this version of Beep too.
- `beep-companion`: added `beep-companion update` (with `--check` and `--json`) to check for and install verified Companion releases on macOS, Linux, and Windows.

### Fixed

- The companion now recovers by itself after a network change. If it could not reopen its network port at once, it stayed on a slow relay until restart.
- Joining a mesh with a ticket now works when the desktop that made the ticket has only just started. Before, it could fail with "No addressing information available".
- Joining no longer ends in "timed out" after the ticket is used up when the desktop that made it was slow to be found.
- Companion: `run` returns the exit code of a failed command that has several lines.
- Companion: `transcript --assistant-only` pages no longer skip replies.

## [0.2.1] - 2026-12-20

### Added

- `beep-companion`: added `beep-companion update` (with `--check` and `--json`) to check for and install verified Companion releases on macOS, Linux, and Windows.

## [0.2.0] - 2026-12-20

### Added

- Companion: emitted `session_settled` push events when a running agent session becomes idle or ends.
- Companion MCP: added `read_events` and `wait_for_event` tools, `logging/setLevel` + `notifications/message` push notifications (and `beep-companion mcp --notify`), and subscribable MCP resources (`beep://events`, `beep://machines`, `beep://projects`).
- Companion CLI: added `beep-companion wait-event`, filter flags (`--machine`, `--session`, `--event`) on `beep-companion watch`, and `beep-companion skill [--install]` to print or install the `beep-companion` Agent Skill.
- `beep-companion`: added project management tools and CLI subcommands (`projects_hosts` / `projects-hosts`, `projects_create` / `projects-create`, `projects_clone` / `projects-clone`, `projects_found` / `projects-found`, `projects_import` / `projects-import`) backed by an online Beep Desktop.
- `beep-companion`: added mesh-wide diagnostics (`beep_status` / `beep-status`, `beep_logs` / `beep-logs`, `beep_metrics` / `beep-metrics`, `beep_report` / `beep-report`) with secret redaction, plus `beep_settings` (`settings get` and `settings set`).
- `beep-companion`: added read-only diff `review` (`beep-companion review`) and the `list_agents` MCP tool alias (`beep-companion agents`).
- `beep-companion`: added `device_show` (`device-show`) and CLI subcommands for all device and event tools (`device-boot`, `device-shutdown`, `device-show`, `device-screenshot`, `device-tap`, `device-swipe`, `device-type`, `device-press`, `device-logs`, `device-ui`, `device-install`, `device-launch`, `device-reset`, and `read-events`).
- `beep-companion` (Linux): published `.deb` (`amd64`, `arm64`) and `.rpm` (`x86_64`, `aarch64`) packages alongside the tarballs on GitHub Releases and R2.
- `beep-companion`: added `wait` and optional `timeout_secs` on `send_to_agent` (`beep-companion send --wait [--timeout]`) to send a prompt and wait via push updates for the new turn to finish without racing on the prior idle state.
- `beep-companion`: added `last_message` to `SessionSummary` results from `wait_for_session`, `send_to_agent(wait: true)`, and `list_sessions`, fetching the full final reply from `agent_status` once the turn settles.
- `beep-companion`: added optional `after_turn` on `wait_for_session` (`beep-companion wait --after-turn`) to avoid racing on an already-idle session after sending a prompt separately.
- `beep-companion`: added optional `assistant_only` on `read_session_transcript` (`beep-companion transcript --assistant-only`) to filter transcripts to assistant outputs only.
- Companion: standalone `beep-companion` CLI and stdio MCP server release binaries for macOS, Linux, and Windows, with `install.sh` and `install.ps1` installers.

### Changed

- `beep-companion`: `sync_project` (`sync`) now syncs across all online checkouts when `machine` is omitted, `harness_info` (`harnesses`) accepts an optional `machine`, and `start_agent` (`start`) accepts optional `harness` (defaulting to the persona or target machine default), `persona`, `account`, and `wait`.
- `beep-companion`: `device_list` (`devices`) now lists devices across all online machines when `machine` is omitted, device controls match by device name or ID and support pixel coordinates (`--pixels`), and `device_swipe` supports `duration_ms`.
- `beep-companion`: clarified MCP `initialize` instructions, session and agent tool descriptions (`list_sessions`, `list_agents`, `send_to_agent`, `stop_agent`, `start_agent`, `agent_status`, `read_session_transcript`), and the embedded skill instructions so assistants recognize Beep chats and threads as sessions they can list, read, prompt, and control.
- `beep-companion`: updated MCP `initialize` instructions, tool descriptions, and the embedded skill instructions so assistants use `send_to_agent(wait: true)` or `wait_for_session` when they need an agent's reply before responding to the user.

### Fixed

- `beep-companion`: waited briefly for online code hosts to settle on startup before fanning out across machines, fixing a race where one-shot CLI commands and cold-start MCP calls (`list_sessions`, `list_devices`, `beep_status`) skipped slower online hosts.

## [0.1.1] - 2026-12-15

### Added

- Companion: standalone `beep-companion` CLI and stdio MCP server release binaries for macOS, Linux, and Windows, with `install.sh` and `install.ps1` installers.

