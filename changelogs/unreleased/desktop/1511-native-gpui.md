### Added

- Desktop: The bell also tells sync conflicts, failed session moves, skill conflicts and machines removed after a day offline. Beep removes a temporary machine, such as a container, after that day.
- Desktop: A project page has Routines, which lists the routines of its chats, opens a chat and cancels a routine.
- Desktop: A project page has Skills, where you pick which library skills its checkouts get and whether Git sees them.
- Desktop: Settings has a Credentials page that lists your git host tokens and API keys, where you can replace a token or key.
- Desktop: The Machines page shows the beep-node version of each machine, marks older ones and updates them with one button. Settings, General has Update machines automatically and Developer mode, with what you chose before.
- Desktop: The Machines page shows the coding agents installed on each machine, with their versions and whether each is signed in.
- Desktop: Search all of a project's sessions across machines from its Sessions tab, which now loads 20 past sessions at a time, and Review opens an earlier review from any machine.
- Desktop: The bell keeps a list of finished turns, questions, builds, review requests, assignments and machines that went offline. Reading or dismissing one marks it read in Beep on your other computers. Answer a permission with Allow or Deny there, and turn off pull request notifications in Settings, General.
- Desktop (macOS, Windows, and Linux): `.xlsx`, `.csv` and `.tsv` files open in a spreadsheet grid where you can edit, search and save them.

### Changed

- Desktop (macOS, Windows, and Linux): rebuilt the desktop app as a native GPUI application with GPU-rendered views, native Ghostty VT and Alacritty terminal emulation, and on-demand HTML previews for lower memory use and faster startup (#1511).
- Desktop users can create and clone projects on connected machines, attach remote terminals, comment on diffs, stream devices and dictate text.
- Desktop users can search Git history and view patches, open conversations side by side, move sessions to another host and track file upload progress.
- Desktop users can review redacted diagnostic reports before sending them. Panels fade in when motion is enabled.
- Desktop users can list, add and remove MCP servers on connected machines and choose where uploads are saved.
- Desktop users can click line numbers to add review comments without repeated plus signs.
- Desktop users can create a mesh or join one with a desktop invitation on first launch.
- Desktop users can right-click project sessions to copy links or move them, or drag them into chat to open alongside it.
- Desktop users can sign in to agents on connected machines in Settings. Saved accounts are listed separately from sign-in status.
- Desktop users can view historical spend when daily totals are unavailable.
- Desktop: Home has separate PRs and Issues tabs. Each shows one list, the latest first, with the project beside each title. By repository in the sort menu groups it. Search, a date filter and Needs you narrow it.
- Desktop: A pull request that an agent reviewed shows Open review. Review again is in the menu at the end of the row.
- Desktop users can manage skill libraries across machines, edit default agent models and set OpenRouter sorting and precisions.
- Desktop users can preview artifacts in the list, copy their paths and open project files directly.
- Desktop users can review, install and manage local plugins and open their views from Settings.
- Desktop: Manage Git remotes, choose a dictation language, and toggle the sidebar.
- Desktop: Resize the artifact list, copy or save agent images, and keep typing focus in plugins.
- Desktop: Open projects in separate windows and restore them when Beep relaunches.
- Desktop: Show idle sessions separately from past sessions in the project sidebar.
- Desktop: Removed the duplicate sidebar button and estimated context meter, and moved the macOS reopen icon beside the chat window controls.
- Desktop: Drag file and chat tabs below the conversation or between right panes, and right-click tabs for placement options.
- Desktop: Keep stashed project drafts between sessions and filter the Needs you list.
- Desktop: Choose another agent, model and reasoning level to continue a conversation.
- Desktop: A conversation has the whole window. The button beside its title, or Shift+Cmd+E, brings back the left column with that project's sessions, and Back returns to the page you came from. Turn it off in Settings, General.
- Desktop: The new default look is Calm. The previous look is Linear in Settings, General.
- Desktop: New conversations open on a centered field with one button for the agent, model and machine. Pick another project under the heading.
- Desktop: Files and Changes start folded to a strip at the right edge. The header shows the lines the agent changed, and its menu has the tabs, tokens, spend and shortcuts.
- Desktop: The Projects page shows each project as a card with its open conversations, sorted into pinned projects, your groups and recent use.
- Desktop: A project page has the same message field as a conversation: attach images, pick the agent, model and machine, and stash drafts. New conversations no longer ask for Agent or Manager.
- Desktop: Review on a pull request starts the reviewer at once, and Open review takes you back to it.

### Fixed

- Desktop windows return to their previous macOS Space after quitting and reopening outside fullscreen mode.
- Desktop: Restore each window’s last chat even when it’s missing from the startup session list.
- Desktop: Keep closed chats out of Home Idle, group chats by local day, cache recently viewed messages in memory, and show newest messages first while loading.
- Desktop: Import Tauri window positions and macOS Spaces, and show agent-reported context in the chat header.
- Desktop: Replace the right panel close button with a collapse chevron and reopen the selected tab.
- Desktop: Restore thinking levels and give each transcript page its own loading deadline.
- Desktop: Fix the button that docks terminals below the conversation, including the last terminal tab.
- Desktop: Close exited terminals, hide the arrow for an empty right dock, and remember dismissed PR notifications.
- Desktop: Click the project name in the chat header to open the project.
- Desktop: Show idle chats in the project overview and keep detached windows in their project.
- Desktop: Use Cmd+J, then Right or Down, to show or hide a pane. Use + Terminal to open more shell tabs.
- Desktop: Show the full changed file count for projects with more than 1,000 changed files.
- Desktop: Sessions show as working, waiting or idle as it happens, also when the turn starts or ends on another device.
- Desktop: An open conversation streams replies and tool steps while the agent works, and reconnects by itself after a network change.
- Desktop: A message or answer that a machine refuses no longer leaves its session showing as working.
- Desktop: Files open in a session come back in their places after a restart.
- Desktop: Links to localhost from a session on another machine open that machine's server through a forwarded port.
- Desktop: Escape while dragging a tab cancels the drag and keeps the conversation open.
- Desktop: Closing a conversation opens the next one that is open in its project, else the project. Ctrl+Tab and Option+Tab no longer stop at conversations that ended.
- Desktop: A pull request that waits for your review on Home's board, and that an agent has reviewed, offers Review again beside Open review.
- Desktop: Conversations in a subfolder on a Windows machine count as part of their project.
- Desktop: A message that a machine does not take goes back to the message field of its conversation, with its images, so you can send it again.
- Desktop: The Terminals page stops a terminal on any machine, after a question, and takes an ended one off the list.
- Desktop: Closing a window or quitting asks first when a file has edits you did not save.
- Desktop: Arrow Up in an empty message field edits your newest queued message. Taking a queued message back keeps the other ones in order, with their pictures.
- Desktop: A conversation opened in a side tab follows its session as it happens, without a Refresh button.
- Desktop: The model picker takes a model name that is not in the list, for agents that accept one.
- Desktop: Settings, General has Session panel, to open files, changes and terminals on the right or at the bottom.
- Desktop: The + button in the message field opens a menu with Files and Draw.
- Desktop: Draw opens white paper with five colors, three sizes, an eraser, undo, redo and clear. Send the drawing at once with your message, or add it to the message for later.
- Desktop: The sidebar slides in and out. It does not move with Reduce Motion.
