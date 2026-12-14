### Added

- Standalone `beep-sdk` Rust crate and `beep-companion` CLI / stdio MCP server binary for joining a Beep mesh directly over iroh from anywhere without mesh-admin or team rights.
- Node support for paired companions to start standalone top-level sessions (`start_agent`), inspect visible sessions (`agent_status`), send follow-ups (`send_to_agent`), and stop sessions they started (`stop_agent`), while refusing controller-admin/team tools and user permission prompt answers.
