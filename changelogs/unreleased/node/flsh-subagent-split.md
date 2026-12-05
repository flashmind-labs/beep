### Fixed
- In flsh sessions, a background subagent's card no longer arrives mid-reply as a second entry that cuts a streaming message or table in two. It reuses the `delegate` call that started it and keeps the subagent's chosen name.
