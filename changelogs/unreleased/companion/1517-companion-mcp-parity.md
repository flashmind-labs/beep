### Added

- `beep-companion`: added project management tools and CLI subcommands (`projects_hosts` / `projects-hosts`, `projects_create` / `projects-create`, `projects_clone` / `projects-clone`, `projects_found` / `projects-found`, `projects_import` / `projects-import`) backed by an online Beep Desktop.
- `beep-companion`: added mesh-wide diagnostics (`beep_status` / `beep-status`, `beep_logs` / `beep-logs`, `beep_metrics` / `beep-metrics`, `beep_report` / `beep-report`) with secret redaction, plus `beep_settings` (`settings get` and `settings set`).
- `beep-companion`: added read-only diff `review` (`beep-companion review`) and the `list_agents` MCP tool alias (`beep-companion agents`).
- `beep-companion`: added `device_show` (`device-show`) and CLI subcommands for all device and event tools (`device-boot`, `device-shutdown`, `device-show`, `device-screenshot`, `device-tap`, `device-swipe`, `device-type`, `device-press`, `device-logs`, `device-ui`, `device-install`, `device-launch`, `device-reset`, and `read-events`).

### Changed

- `beep-companion`: `sync_project` (`sync`) now syncs across all online checkouts when `machine` is omitted, `harness_info` (`harnesses`) accepts an optional `machine`, and `start_agent` (`start`) accepts optional `harness` (defaulting to the persona or target machine default), `persona`, `account`, and `wait`.
- `beep-companion`: `device_list` (`devices`) now lists devices across all online machines when `machine` is omitted, device controls match by device name or ID and support pixel coordinates (`--pixels`), and `device_swipe` supports `duration_ms`.
