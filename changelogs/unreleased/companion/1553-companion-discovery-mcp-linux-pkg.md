### Added

- `beep-companion` (Linux): published `.deb` (`amd64`, `arm64`) and `.rpm` (`x86_64`, `aarch64`) packages alongside the tarballs on GitHub Releases and R2.

### Changed

- `beep-companion`: clarified MCP `initialize` instructions, session and agent tool descriptions (`list_sessions`, `list_agents`, `send_to_agent`, `stop_agent`, `start_agent`, `agent_status`, `read_session_transcript`), and the embedded skill instructions so assistants recognize Beep chats and threads as sessions they can list, read, prompt, and control.

### Fixed

- `beep-companion`: waited briefly for online code hosts to settle on startup before fanning out across machines, fixing a race where one-shot CLI commands and cold-start MCP calls (`list_sessions`, `list_devices`, `beep_status`) skipped slower online hosts.
