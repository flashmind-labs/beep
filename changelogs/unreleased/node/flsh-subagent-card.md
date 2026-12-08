### Fixed

- Beep node: a flsh subagent's card in the chat shows as running again as soon as the parent wakes it, instead of staying marked as stopped.
- Beep node: `list_agents` now says it lists only agents started with `start_agent`, so an agent no longer reads an empty list as proof that a flsh subagent is running elsewhere.
