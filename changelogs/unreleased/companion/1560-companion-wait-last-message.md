### Added

- `beep-companion`: added `wait` and optional `timeout_secs` on `send_to_agent` (`beep-companion send --wait [--timeout]`) to send a prompt and wait via push updates for the new turn to finish without racing on the prior idle state.
- `beep-companion`: added `last_message` to `SessionSummary` results from `wait_for_session`, `send_to_agent(wait: true)`, and `list_sessions`, fetching the full final reply from `agent_status` once the turn settles.
- `beep-companion`: added optional `after_turn` on `wait_for_session` (`beep-companion wait --after-turn`) to avoid racing on an already-idle session after sending a prompt separately.
- `beep-companion`: added optional `assistant_only` on `read_session_transcript` (`beep-companion transcript --assistant-only`) to filter transcripts to assistant outputs only.

### Changed

- `beep-companion`: updated MCP `initialize` instructions, tool descriptions, and the embedded skill instructions so assistants use `send_to_agent(wait: true)` or `wait_for_session` when they need an agent's reply before responding to the user.
