### Fixed

- Node: File sync sends an idle project's files to peers again after its file list is read back from disk.
- Node: File sync handles a folder that replaces a file, and a file that replaces a folder.
- Node: File sync no longer replaces a state file with an empty one when the file cannot be read for a moment.
- Node: On macOS, edits in a linked worktree or submodule of a non-Git folder stay on that machine.
- Node: Git sync recovery no longer gets stuck when Git has nothing to stash.
- Node: Git sync recovery waits while a Codex session sits at its prompt in the folder.
- Node: Updating a skill keeps its hidden files, such as .git and .env. Scripts in synced skills can run.
- Node: A session that could not resume after a restart is tried again at the next restart, with its waiting messages. A message sent during a turn is not lost when the node restarts.
- Node: Typing a number or "no" in an agent's form answers the field instead of skipping the form.
- Node: Stopping during a retry keeps the messages you queued for the next turn.
- Node: Spend counts pi subagents. A forked pi session or Codex subagent read from now on counts only its own requests, and an archived Codex session keeps its spend.
- Node: An update whose connection dropped no longer blocks the next update.
- Node: Installing the Claude Code hooks keeps a linked settings.json and its permissions.
- Node: One unreadable Claude Code transcript no longer hides all sessions.
- Node: On Windows, a command that prints to stderr but succeeds now reports success. pi also starts from paths with spaces.
- Node: Large tool calls to Beep's MCP server are no longer lost when another call ends.
- Node: Starting on a branch whose worktree folder was deleted creates the worktree again.
- Node: Turning team pickup off after a restart clears its queue.

### Security

- Node: File sync keeps a file's permissions on update, so a private .env stays private on macOS and Linux.
- Node: Turning off "Let Beep use this computer" also ends open shells, terminals, tasks, agent streams and port forwards of other devices.

### Performance

- Node: Idle language servers stop after 10 minutes.
