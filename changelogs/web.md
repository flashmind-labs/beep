# Beep web changelog

## [0.1.4] - 2027-01-02

### Changed

- Desktop and web: finished agents leave the left panel. It lists the ones that run or ask, and the one you have open. The Agents view keeps them all.

### Fixed

- Web: fixed turn error card alignment, readable foreground body text, duplicate error replies, and failed turn status when background subagents are running (#1943).

## [0.1.3] - 2027-01-01

### Added

- You can run Grok (Grok Build) as a coding agent, and install, update and sign in to it from Beep.
- See, continue, delete and move Grok sessions, including ones started outside Beep, with their spend and custom agents.
- Beep in the browser: In the left panel, sessions that a chat started appear indented under that chat. Running sessions and sessions that need input always show. Finished sessions show while the chat is open. Click one to open it.
- In the browser, Cmd+scroll on macOS, Ctrl+scroll on Windows and Linux, or a trackpad pinch zooms the Timeline and a session's Agents timeline around the pointer. Scroll sideways or drag to pan.

### Changed

- The Agents timeline looks and works like the Timeline: quiet stretches fold into marked breaks, and agents with no recorded turns fold into one row.

### Fixed

- Agents with unknown token use no longer show "0 tok".

## [0.1.2] - 2027-01-01

### Added

- Web: Let connected MCP assistants answer open agent questions, option forms and plan prompts with `answer_agent`.
- Web: Start and manage oh-my-pi (`omp`) sessions (#1932).
- Web: Agent replies with two or more `###` item headings show an inline dropdown switcher, and replies with four or more `#` or `##` headings show a section list and page-by-page Read mode (#1933).
- Web: a chat that started agents has an Agents view, with a lane for each agent, their messages to each other, tokens used and a box to message one.

### Fixed

- Web: moving an Antigravity session to another machine no longer fails with "agy sessions cannot move between machines yet".
- Web: collapsing a turn's step summary ("Worked for ...") keeps all agent messages in that turn visible and hides only tool calls and thoughts (#1926).
- Web: Pictures attached to a message show as images again in reopened and older chats, not as file names.
- Web: the composer `@` mention menu now shows only models from the project's allowed harnesses (#1934).
- Desktop and web: agents started by another agent no longer show as separate chats in project history, and show in the parent chat's Subagents tab.
- Desktop and web: a finished subagent stays in the parent chat's Subagents tab, also after its machine restarts.
- Desktop and web: a subagent that works in another project shows that project's name and stays as a normal chat when its parent chat is closed.
- The item list in agent replies no longer cuts off titles.
- The time and Copy button no longer cover the first line of a long reply that has a section list in the browser.

### Performance

- Web: Opening and leaving conversations no longer stalls on a card-to-header view transition or slides the sidebar across the page change.

## [0.1.1] - 2026-12-30

### Added

- Web: Beep in a browser. You host it on your own Linux server, on Intel or ARM.
- Web: Beep web is one of your machines. It syncs projects with your desktops and runs coding agents.
- Web: The desktop app's screens sit behind a login.
- Web: Assistants such as Claude can connect to it over MCP. Install with Docker (one compose file), or without Docker as a systemd service with one install command.

