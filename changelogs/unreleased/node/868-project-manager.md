### Added
- beep-node: an assistant started in a project folder is briefed as that project's manager. It splits a goal into one agent per piece, does not do the work itself or wait for the agents, and reports in one line when an agent's note arrives.
- beep-node: `start_agent` takes a `worktree` branch name, so a project manager can start each agent in its own new worktree. A machine whose node is too old to do it refuses, and the agent is stopped.
