### Fixed

- Node: new sessions no longer fail to start the Beep MCP server when 64 sessions or subagent threads are open, and local sockets, peer streams and topic readers no longer drop connections at fixed counts (#1435).
- Node: terminals and background `remote_run` jobs start even when 16 terminals or 32 jobs are already running (evicting only finished entries), `remote_run` no longer clamps `timeout_secs` to 30 minutes, `sync_project` and file transfers wait for a free slot instead of failing right away, and fixed count caps on `start_agent` children, queued prompts, routines, prompt images, session moves, `send_files` paths and queried folders are removed (#1435).
