### Changed
- Increase live session transcript retention from 50 entries (64 KB) to 500 entries (1 MB), while still falling back to on-disk history when scrolling further back.

### Fixed
- Keep `start_agent` child subagent cards visible across all harnesses (Antigravity, Claude Code, Codex, pi, and flsh) after their calls scroll past the live tail into disk history.
