### Fixed

- Node: Agent exit errors now name the signal or exit code, such as `SIGTERM` or `code 143, SIGTERM`, instead of only saying the agent exited (#1365).
- Node: On Linux, the systemd service now lowers its out-of-memory kill score (`OOMScoreAdjust=0`), so running coding agents are less likely to be killed before larger processes (#1365).
