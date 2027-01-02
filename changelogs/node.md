# Node changelog

Earlier releases predate this changelog.

## [0.9.31] - 2027-01-02

### Added

- Runs Grok (Grok Build) sessions, and installs, updates and signs in to it.
- Lists, moves and prices Grok sessions, and reads its custom agents. A community `grok` CLI is ignored.
- On nodes, discover and control native sessions and see cached Codex models when the model probe fails.
- On macOS and Linux nodes, beep-companion can list Codex chats started outside Beep and message the idle ones.

### Changed

- An agent started by another agent now closes one minute after its answer reaches the parent, if it has nothing left to do. A message from the parent opens it again with its conversation. Agents that cannot resume a conversation stay open.
- Closing a working child agent from an app now marks it "Stopped by you" and tells the parent.

### Fixed

- Fixed ACP turn and session error messages to omit raw JSON metadata and drop duplicate synthetic error replies (#1943).

### Security

- Fixed a machine that had just joined your mesh being able to treat a companion as a full machine, from what it got when joining. The desktop that adds the machine needs this update.

## [0.9.30] - 2027-01-01

### Added

- Node: keeps the turns of agent-started sessions for the Agents view.
- Beep has a `swarm` skill: ask a chat for a team of agents and it leads them in roles, then gives you one report.

### Fixed

- omp chats no longer show Beep's instructions as your message, and long first messages keep your words. omp now gets the instructions in its system prompt.
- Node: agents started by another agent no longer show as separate chats in project history.
- Node: an agent started in another project keeps running after the chat that started it closes, then lists as a normal chat in that project.
- Node: finished subagents are kept under the chat that started them.

## [0.9.29] - 2026-12-31

### Added

- Node: Let paired companions and assistants answer agent questions, option forms and plan prompts, and expose `open_question` options in `agent_status` while keeping permission approvals user-only.
- Node: Run oh-my-pi (`omp`) sessions over ACP, read external sessions and spend, move conversations across machines, and sync OpenRouter routing, ZDR and skills (#1932).
- Node: The coding agent chat brief guides agents to structure multi-item breakdowns with `###` item switchers and long explanations with `##` paginated sections (#1933).

## [0.9.28] - 2026-12-30

### Changed

- Node: Coding agents recognize `beep://model/<harness>/<model>` mentions from the `@` menu so they pass exact harness and model IDs directly to `review` and `start_agent` without calling `harness_info`, and session auto-titles strip `beep://` mention URLs (#1927).

### Fixed

- Node: finished turns keep all agent messages outside step folds (#1926).
- Node: Coding sessions on macOS, Linux, and Windows use the saved GitHub account for their repository when available and receive all saved GitHub account tokens (#1929).
- Node: Antigravity, Codex and pi chats read from their own files keep the pictures sent with each message.

## [0.9.27] - 2026-12-30

### Added

- Continuing a conversation from another agent into Antigravity (`agy`) now writes a native Antigravity session database instead of pasting quoted history into the first prompt, with automatic fallback to quoted history if Antigravity rejects the database.
- beep-node: remote sign-out for Claude Code, Codex, Antigravity and OpenCode over `sign-in/1` (#1920).

### Changed

- Node: tool names in agent events are classified from snake_case identifiers such as read_file and run_command across node and apps.

### Fixed

- beep-node: remote Antigravity sign-in now runs `agy login --no-browser` so it works with Antigravity CLI 1.6.6 (#1919).

## [0.9.26] - 2026-12-30

### Added

- A machine keeps a record of what every agent session spent, also after the agent deletes its log.

### Fixed

- Usage no longer leaves out older sessions. A machine reported only its 500 newest ones, so the first weeks of a busy month looked almost empty.
- Costs include Claude Opus 5.6, Sonnet 5.6 and Fable 5.2, GPT-6.3 Astra, GPT-6.2 Astra and Sol, and the Gemini 4 models. Before, their use counted as free. The prices of Claude Sonnet 5.5 cache reads and GPT-5.6 Sol are current again.
- Historical spend no longer lists flsh sessions with $0.00 and no tokens.

## [0.9.25] - 2026-12-30

### Changed

- Agents in Rust projects are told how to build with kache: how to keep builds in new worktrees fast, and how to find out why one is slow.

### Fixed

- Node: Saving a folder that holds a link to a place outside it, or a broken link, no longer stops with an error. The link is left out.
- Node: direct connections no longer use the address Tailscale or Rayfish gives a machine. Before, Beep could open and close a direct path and a VPN path to the same machine several times a second. Update your other machines too: one on an older version still offers its VPN address.
- Node: when you continue a long chat that had ended, its older messages load again. Before, the start of the chat could go missing while the agent loaded.
- A project inside a Syncthing folder now syncs with Beep when Beep cannot reach Syncthing, such as after its config is lost or when its page takes HTTPS only. It stayed on "waiting for Syncthing" before.
- A Claude Code session keeps showing as working while its background subagents run, also after you send it another message. It showed as idle before.

### Performance

- Rust builds in a new Git worktree reuse the largest crates of another worktree instead of compiling them again. The node now installs kache 2.6.1, which also fixes cases where the cache restored a wrong or old object. A kache you installed yourself stays yours to update.

## [0.9.24] - 2026-12-29

### Added

- `beep-node restored`: run it after you put a machine back from a backup, before the node starts. Its new file changes then reach your other machines again, and their newer changes win.
- Paired companions can now read the files and changes of projects and sessions on this machine, while it is shared with other devices.

### Changed

- An agent splits a request with separate pieces into one agent per piece, each in its own worktree, and reports what is ready.
- "Delete the folder" deletes only when another online machine surely has all of its files. An older desktop app can no longer delete a folder on an updated machine: update the app.

### Fixed

- A project that did not run when it was removed now syncs again when you add it again.
- A project whose name is written in two ways (accounts from the old server) keeps its sync.
- When you take a project off this machine with "delete the folder", the folder is now deleted and does not come back after a restart.
- A project removed from this machine does not start to sync again from an old change of another device.
- A first Git copy that was interrupted now continues, and it never writes over a repository that is already complete.
- On Linux, macOS and Windows, `beep-node mesh join` now works when the desktop that made the ticket has only just started. Before, it could fail with "No addressing information available".
- On Linux, macOS and Windows, `beep-node mesh join` no longer ends in "timed out" after the ticket is used up when the desktop that made it was slow to be found.
- On Linux, macOS and Windows, running `beep-node mesh join` again while the first run is still at work now waits for it and says the node already belongs to a mesh, instead of "ticket not valid".
- `beep-node mesh leave` run while a join is still under way now waits for it and leaves. Before, it answered "left" and the node then joined.
- Beep on your desktop or phone can now read the files and changes of a project on a Linux, macOS or Windows machine, even before an agent has worked in its folder.
- A new machine now starts to sync its projects at once. Before, it waited until Beep had downloaded its tools, which took minutes on a slow connection.
- Ctrl+C and other keys reach a terminal on a slow connection while it prints without a stop.
- A new terminal on Windows now shows in the list at once, not only after the next terminal change.
- On Linux and macOS, terminals now open when the path of the node's folder is too long for a Unix socket.
- Android phones: Beep no longer leaves background `adb` processes running after it is force-quit or crashes, on macOS, Linux and Windows.
- Node: chats of Codex sessions read from their saved file show each command of a grouped run with its own output.
- A deleted session no longer comes back in the saved sessions when the machine crashes or loses power right after.
- Beep Node now detects newly installed coding agents when starting an agent or review, or checking harness information.

### Performance

- Node: an updated Beep app gets only what a chat shows. The node sends steps and command output when you open them.
- On Linux, a node with synced projects no longer reads every open file on the machine each time a folder is added or removed.

## [0.9.23] - 2026-12-23

### Fixed

- The node recovers by itself after a network change. If it could not reopen its network port at once, it stayed on a slow relay and kept losing the connection until restart. It now keeps retrying until the connection is back.
- A long Codex session no longer shows as working after its node restarts when a subagent it reused has finished.

## [0.9.22] - 2026-12-22

### Added

- Node: `SessionsRequest::Search` now accepts optional project folder filters so remote searches scope to a project before applying the result limit.
- Agents can send files from any of your machines to another, also to their own, without starting an agent on the machine that has the files. Update both machines.

### Fixed

- Node: Removing or editing a waiting message now takes it back from Pi, and from flsh versions that support it. Before, the agent could still receive it. Otherwise Beep says that the agent already has the message.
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
- Git activity in one worktree no longer rereads the diff of a session in another worktree.
- Writes to files Git ignores, such as build output, no longer reread the diff. This needs the matching desktop update.

## [0.9.21] - 2026-12-22

### Fixed

- Beep node: the model picker no longer falls back to an older model list after an agent adapter update.

## [0.9.20] - 2026-12-22

### Fixed

- beep-node no longer freezes and goes offline when two sessions of the same agent start while its adapter is being updated.

## [0.9.19] - 2026-12-22

### Changed

- Beep node: the Claude Code, Codex and other agent adapters the node installs now update themselves in the background when a session starts, so new models show up in the model picker without reinstalling.

## [0.9.18] - 2026-12-22

### Added

- Node: Added `SessionsRequest::Csv` with a streaming disk-backed sparse row index, seek-based row paging, and grep-style streaming search so large `.csv` and `.tsv` files can be browsed and searched without loading the whole file into memory.

### Changed

- Node: the Claude Code and Codex model lists update every time a session starts, and desktops are told when a list changes.

### Fixed

- Node: Recognize Antigravity CLI 1.6+ lazy `call_mcp_tool` invocations (`ServerName`, `ToolName`, `Arguments`) for Beep MCP tools like `remote_run`, `start_agent`, and `send_files`, showing the target machine and command in live sessions and replayed history, and format other `call_mcp_tool` calls as `mcp__<server>__<tool>`.

## [0.9.17] - 2026-12-20

### Added

- `beep-node` now supports saving binary file edits (`FileAction::WriteBytes`) and serving `.xlsx` workbooks as media and made files.

### Changed

- Beep Node now leaves Docker containers running when an agent session closes. Add the `beep.temp=true` label to a container or Compose service to stop it automatically on close.

### Fixed

- Node: Retries web page port probes when a starting server or Docker port proxy closes the connection before responding, so container web ports are detected automatically.

## [0.9.16] - 2026-12-20

### Added

- `beep-node`: allowed paired companions to run Desktop project management (`projects_hosts`, `projects_create`, `projects_clone`, `projects_found`, `projects_import`, keeping `join_team` and team tools restricted), approved user settings updates, read-only diff reviews (`review`), and session Device tab attachment over `tools/1`.

### Changed

- `beep-node`: standalone agent sessions started by a paired companion now resolve custom agent `persona` definitions and pick the machine's default coding harness when `harness` is omitted.
- Beep Node now carries conversation history into supported agents when continuing a session.
- Beep Node no longer detects or sets up Hermes.

### Fixed

- Beep Node agents can access shared Forgejo servers with the original `teacli` even when the shell resets `PATH`.
- Beep Node reuses teacli from the user’s local bin directory and removes its duplicate copy.

## [0.9.15] - 2026-12-17

### Fixed

- Node: Long agent sessions with many large tool outputs keep their earlier entries in the retained follow window instead of shrinking to the short live tail (#1519).
- Node: Agent transcripts longer than 32 MiB are streamed from the start of the file with incremental append caching instead of being truncated (#1519).

## [0.9.14] - 2026-12-17

### Performance

- Node checks running agents faster.
- Node: Sessions started in the home folder or outside a Git repository no longer watch or scan the home folder recursively or run repeated Git checks.

## [0.9.13] - 2026-12-16

### Added

- Node: Replay saved project Git remote additions, moves, and removals when an offline machine reconnects (#1510).

## [0.9.12] - 2026-12-15

### Added

- Node: Agents can now pass optional `model` and `harness` arguments to `routine` (`action: "create"`) so scheduled subagent routines run on a chosen model or harness.

### Changed

- Nodes: paired companions can now send follow-up messages to and stop any visible coding agent session, not only sessions started by that companion.

### Fixed

- Node: Antigravity (`agy`) turns that end with a transient or unrecognized API error code (such as `NOT_FOUND (code 404)`) now retry automatically every 5 seconds for up to 30 seconds (at least 3 attempts), skipping throttling, quota, auth, and invalid-request errors.
- Node: Android phone screen capture now delivers static screens cleanly without stalling on an unterminated frame and selects the active or Always-On display ID on foldable devices with multiple physical screens.

### Performance

- Cut `beep-node` memory, thread, open-file, and startup CPU usage by opening Git repositories on demand, evicting idle project sync state to disk, capping concurrent sync scans and model catalog probes, storing digest-only snapshot baselines, tightening transcript and image caches, bounding Tokio thread pools, and running `beep-node mcp` on a single-threaded runtime.

## [0.9.11] - 2026-12-14

### Added

- Standalone `beep-sdk` Rust crate and `beep-companion` CLI / stdio MCP server binary for joining a Beep mesh directly over iroh from anywhere without mesh-admin or team rights.
- Node support for paired companions to start standalone top-level sessions (`start_agent`), inspect visible sessions (`agent_status`), send follow-ups (`send_to_agent`), and stop sessions they started (`stop_agent`), while refusing controller-admin/team tools and user permission prompt answers.

### Changed

- Node: saved OpenRouter routing, quantization, provider filter, and compaction settings now reach the `flsh` and `pi` config files on online machines right away, instead of waiting for the next session start.

### Performance

- Node: sync scanning exits early before walking or hashing files when `.beep-sync` and previously synced files are missing, and waits on filesystem events instead of polling retries while a folder is watched.

## [0.9.10] - 2026-12-14

### Added

- Node: a running session with no parent can be given to a project manager on another machine too. The node refuses a session that has a parent, runs agents of its own or has ended, and a manager with eight children or at the deepest level. A node from before it cannot take part, and says to update it (#1426).

### Changed

- Node: Removed built-in assistant conversation folders, assistant thread tool aliases, and assistant chat moves while keeping project managers and wire compatibility with older peers.
- Node: moving a session and waiting on an agent on another machine no longer work with nodes older than 0.9.0. Update those nodes (#1436).

### Fixed

- Node: new sessions no longer fail to start the Beep MCP server when 64 sessions or subagent threads are open, and local sockets, peer streams and topic readers no longer drop connections at fixed counts (#1435).
- Node: terminals and background `remote_run` jobs start even when 16 terminals or 32 jobs are already running (evicting only finished entries), `remote_run` no longer clamps `timeout_secs` to 30 minutes, `sync_project` and file transfers wait for a free slot instead of failing right away, and fixed count caps on `start_agent` children, queued prompts, routines, prompt images, session moves, `send_files` paths and queried folders are removed (#1435).
- The flsh model list leaves out OpenRouter models that make images, video or audio, such as Gemini Nano Banana, and models that cannot call tools.
- A session's card no longer names another repository after its agent edits a file there; it keeps the project the session runs in, and still follows the session into its own worktrees.

## [0.9.9] - 2026-12-09

### Added

- Node: pi and OpenCode API-key sign-ins are offered to your desktop, which shares them with your other machines. pi, OpenCode and flsh use a shared key when the machine has no sign-in of its own. OAuth sign-ins are never copied, and Claude Code and Codex keep their own sign-ins (#1419).
- Node: The Sign-ins row says when a shared key covers an agent (#1419).
- Node: pi's `settings.json` follows the settings shared in Beep (default model, thinking level, tools, theme, hiding thinking blocks and packages). Other keys in the file are left alone, and an edit made in the file is offered to a desktop so every machine gets it (#1422).
- beep-node: an assistant started in a project folder is briefed as that project's manager. It splits a goal into one agent per piece, does not do the work itself or wait for the agents, and reports in one line when an agent's note arrives.
- beep-node: `start_agent` takes a `worktree` branch name, so a project manager can start each agent in its own new worktree. A machine whose node is too old to do it refuses before starting anything.

### Changed

- Node: agents are told to read a session with `read_session_transcript` when the message links one.

### Fixed

- Pi on nodes: updating Pi from Beep now updates its extensions too, so extensions such as pi-subagents keep working after Pi moves to a new release.
- beep-node: a pi subagent that runs in the foreground now counts its steps and opens while it works, not only after it finishes.
- Pi sessions: a message sent while Pi was working, followed by Stop, now runs as the next turn instead of being left unanswered until you send another one.

## [0.9.8] - 2026-12-08

### Added

- Coding agents on a node get a `beep_settings` tool and a `beep_settings` skill. An agent can read your Beep settings, such as OpenRouter routing (zero data retention, quantizations, provider sort), agent options, instructions and theme. It can change one only after you approve it on your desktop or phone, and the change applies from the next session start.
- Beep node: OpenCode now follows your OpenRouter routing settings (zero data retention, sort, quantizations and fallbacks), like flsh and pi.
- beep-node installs patch releases of gh, teacli, flsh and npm coding agents by itself once no agent is running a turn. Minor and major releases stay on Machines for you to install. Turn it off with "Update tools automatically" in Settings.

### Changed

- A routine that runs in its own thread now closes that thread once the run finishes and its chat has the result, so finished routines no longer stay under Running. The next run opens the same thread again.

### Fixed

- Beep node: a flsh subagent's card in the chat shows as running again as soon as the parent wakes it, instead of staying marked as stopped.
- Beep node: `list_agents` now says it lists only agents started with `start_agent`, so an agent no longer reads an empty list as proof that a flsh subagent is running elsewhere.

## [0.9.7] - 2026-12-07

### Fixed

- Agents started by another agent no longer take on their parent's mode, so a pi session (or any session outside full access) can start agents of other harnesses. Review agents still start read-only.
- beep-node: a sign-in code shown while signing in to Codex, Claude or Antigravity no longer loses its first letter when the terminal output carries certain escape codes.
- The Changes pane shows the rest of the diff when a project has an untracked file the node cannot read, such as a root-owned core dump, instead of failing the whole diff.

## [0.9.6] - 2026-12-07

### Added

- Routines run in a subagent of their chat by default and the chat hears when it is done (#1399). Ask for `subagent: false` to run one in the chat itself.

### Fixed

- In long-running coding agent sessions on Linux and macOS nodes, prompts and recent transcript entries are no longer shown twice when the live tail shrinks below the requested window or realigns on tool-heavy history (#1398).
- Linux and macOS nodes: in long Antigravity sessions, scrolling back through the chat no longer shows entries twice or replaces earlier prompts after the transcript is lined up again with the agent's log (#1400).
- On all nodes, chats on agents that cannot take a system prompt, such as Hermes, are named after your first message instead of your saved instructions. Beep now sends its notes to the agent in `<system-reminder>` tags, which such agents skip when naming a chat (#1401).

## [0.9.5] - 2026-12-06

### Changed

- Increase live session transcript retention from 50 entries (64 KB) to 500 entries (1 MB), while still falling back to on-disk history when scrolling further back.

### Fixed

- Keep flsh subagents tracked across follow-up `communicate` turns past the live tail, link running flsh subagent conversations on disk before completion, and read their steps instead of showing `done · 0 steps`.
- Keep `start_agent` child subagent cards visible across all harnesses (Antigravity, Claude Code, Codex, pi, and flsh) after their calls scroll past the live tail into disk history.
- In flsh and Claude Code sessions on Linux and macOS nodes, subagent tool calls whose parent card is no longer kept no longer leak into the parent transcript, history alignment recovers older messages when extra live entries are interleaved, and shifted history pages report when they reach entry 0 (#1389).

## [0.9.4] - 2026-12-05

### Added

- Sync per-model and vendor OpenRouter provider whitelists (`only`) to `flsh` (`config.toml`) and `pi` (`models.json`) on Linux and macOS nodes.

### Fixed

- In flsh sessions on Linux and macOS nodes, stopping the main turn no longer marks running background subagents as failed or drops their running count.

## [0.9.3] - 2026-12-05

### Added

- Node: OpenRouter vendor wildcard quantization rules (`openrouter:vendor/*`) write to `flsh` config and expand across matching OpenRouter models in `pi` (`models.json`) (#1385).

### Fixed

- In flsh sessions, a background subagent's card no longer arrives mid-reply as a second entry that cuts a streaming message or table in two. It reuses the `delegate` call that started it and keeps the subagent's chosen name.

### Performance

- Linux node: watch only write and structural inotify events instead of `IN_OPEN`, stopping read-driven inotify queue overflows, repeated full sync scans, and excessive sync snapshot traffic to desktop clients.

## [0.9.2] - 2026-12-05

### Added

- The node can list every routine on it at once, and a routine keeps the folder its chat worked in, so Beep shows all routines by project.
- Subagents started by pi and flsh sessions can be opened as conversations of their own, both in sessions Beep runs and in sessions found on the machine. A running pi subagent can be opened once its session file exists. A pi call that starts several subagents (tasks, chain or workflow) opens only the first. flsh subagents open only with a flsh version that saves them.

### Changed

- Agents spawned with `start_agent` or `review` now default to the caller's harness and model when omitted, and sessions include their running harness in the Beep environment prompt.

### Fixed

- Older messages now load in Antigravity (agy) sessions instead of stopping with "The agent no longer keeps the entries before this one." This also covers other agents when they send several replies in a row.
- Older entries in a session's log no longer disappear from Beep in flsh sessions after back-to-back model calls, or in Claude Code sessions that used the advisor or web search. Back-to-back flsh replies now show as separate entries.

## [0.9.1] - 2026-12-05

### Added

- Routines can run once: give a time with `at`, or add `once` to an interval or cron, and the routine is removed after it runs.

### Fixed

- A subagent card for an agent running on another machine now updates as that agent works, instead of staying as it was when the parent last changed.

### Performance

- Agent Rust builds use kache, which reuses compiled crates across worktrees, instead of sccache. The node sets it as Cargo's wrapper in your Cargo config unless you already chose one, and uses a kache you installed yourself.

## [0.9.0] - 2026-12-04

### Added

- Node: A chat can schedule prompts for itself with the `routine` tool, every few hours or at set times, and `beep-node` runs them while the chat lives on that machine.
- `UpdateHarness` now supports installing and updating `flsh` directly from its verified release channel into `~/.local/bin`.
- Shipped a built-in `openui` skill and compact chat brief pointer so coding agents can load the OpenUI component catalog on demand.
- Antigravity conversations move between machines and keep their history and working folder. A conversation that is still running moves once it ends.
- Machines with the vork CLI now show a vork badge, and Auto picks one of them when a prompt mentions vork.
- Recorded top-level agent session turns, tool calls, permission waits, and steers in a persistent turn log on `beep-node` to power the desktop Timeline across restarts.
- Node: Reports native Antigravity subagents and their transcripts to Beep.
- Antigravity chats found on a machine now open with their prompts, replies, thinking and tool calls instead of an error.
- Beep Node supports live in-turn steering for `pi` sessions through ACP `_session/steering`.
- Node: Document `beep://session/<id>` session links in the Beep chat prompt brief so agents can link directly to other sessions.
- Node: a folder's update now says which paths changed, so desktops read only what a change concerns.
- Node: A session can carry on an earlier one on another harness. It reads the earlier transcript before its first answer, and the earlier session closes.
- Node: on Linux and macOS, sessions give their agent a Docker socket of
  their own, so the containers it starts with `docker run` or
  `docker compose up` show in the session with their published ports.
  Closing the session stops them, and nothing is removed. It applies to
  sessions started after the setting changes.
- Node: Beep ships a `report` skill in its skills folder, next to GitHub and Forgejo, and tells agent sessions to use it to generate their final response. Delete the installed skill file to turn this off; edit it to change what agents follow.
- Node: Added the `team_join` MCP tool (with user confirmation) and the built-in `beep_join_team` skill so coding agents can help users join teams and troubleshoot team setup.
- Antigravity sessions started outside Beep now show in a project's sessions and in the folders suggested when adding a project, and can be continued in Beep.
- Subagents started through pi's `subagent` tool now show as subagents, with their agent, task and model, in live and saved pi chats.
- Node: accept thinking levels for Antigravity sessions and report per-model thinking levels from Antigravity's model catalog.
- Node: Lazily runs installed language servers (such as `rust-analyzer`,
  `vtsls`, `typescript-language-server`, `basedpyright`/`pyright`, `gopls`, and
  `clangd`) per workspace with an idle timeout to answer editor go-to-definition
  requests.
- Node: metrics for how long each internal worker's messages wait and take
  to handle, and how long its background jobs take (process scans, git
  reads, sync changes). `beep_metrics` shows them as `beep_actor_wait_seconds`,
  `beep_actor_handle_seconds` and `beep_actor_job_seconds`.
- Node: a log line when one of those messages waits or runs long, naming the
  worker and the kind of message.
- Node: beep-node serves a team's board to teammates over a new peer-to-peer
  link, with no server in between.
- Node: agents get `team` and `team_ask` tools. `team` shows the
  team's work. `team_ask` messages a teammate's agent, at most 10
  messages an hour per session.
- Node: beep-node starts an agent on each issue newly assigned to you on
  GitHub or Forgejo, once per issue. An optional limit caps how many
  of these agents run at once.
- Node: everyone on a team must be able to push to the repository, when
  they join and after. A teammate is taken on only when GitHub or Forgejo
  confirms they can push (on Forgejo, where only admins see others'
  access, their push proof counts). Once a day beep-node checks you can
  still push, and leaves the team for you when you can't.
- Node: apply the synced flsh OpenRouter stream idle timeout. The default is 300 seconds.
- Node: discover and install root and nested skills independently from the same repository.
- Node: reports whether Antigravity is signed in on its machine and runs
  its sign-in for a desktop.
- Node: the node reads and edits the MCP server list that Antigravity
  keeps for the desktop.
- Node: counts what Antigravity sessions spend, read from Antigravity's
  own conversation history on this machine. Antigravity shows in the
  Usage view's "By harness" and in per-session spend, as a subscription.
  Requests from Antigravity's subagents count toward the session
  that started them.
- beep-node: an assistant chat can start a thread as a custom agent, such as
  a `.claude/agents/researcher.md` file or a Codex, OpenCode, pi or flsh agent
  file, from the chat's folder or the user's agents on that machine. The
  thread follows that agent's instructions, runs on its harness unless the
  chat names another, and keeps the agent across restarts and moves; an
  unknown name is refused with the names that exist.
- Node: library skills picked for an assistant chat are installed in the
  chat's folder and in each of its threads' folders, including threads started
  later. They follow the chat when it moves to another machine.
- Node: a machine that takes a chat says how much of its files have come,
  so the moving machine can show the copy's progress.
- Node: agents can name the agents they start. The assistant starts each
  thread of a chat with a summary of the conversation so far.
- Node: when you write to a session, its agent first hears what the agents
  it started came to since its last turn. An agent started by another hears
  what that one last said.
- Node: each new assistant conversation gets its own folder under
  `~/.beep/assistant/`, and each of its threads a subfolder named after it,
  for notes and findings. Deleting the conversation removes its folder.
- Node: a moved chat arrives with its threads and its folder's files.
- Node: running threads resume on the new machine, still linked to their
  chat.
- Node: ended threads arrive ended and are listed under their chat. They are
  not started again.
- Node: a chat that moves away does not stop the threads that move with it.
- Node: the assistant has its own tools for a chat's threads:
  `start_thread`, `thread_status`, `send_to_thread`, `stop_thread` and
  `list_threads`. A thread starts on the chat's machine, in a subfolder of
  the chat's folder, on the chat's harness unless another is named.
- Node: Google's Antigravity CLI (`agy`), a coding agent harness, is
  supported. The node finds it on the machine and starts it over ACP
  with every tool approved. When it is missing, the node installs it
  with Google's install script, and Antigravity updates itself.
- Node: a session's running commands report which of their ports
  answer as a web page, so the desktop can offer the right one.
- Node: the node reads how much of Antigravity's weekly limits is left
  for each model group: Gemini models, and Claude and GPT models. It
  reads this from the Antigravity CLI, so checking uses none of your
  quota.
- beep-node: a session cannot start or resume with a harness that its project
  does not allow. This applies when you start it, when another agent starts it
  with start_agent or review, and when a session moves in. The error names the
  allowed harnesses.
- Node: flsh's config now carries each model's own quantizations.
- Node: before pi starts, the OpenRouter routing settings are written into
  pi's models.json, and the user's other entries are kept. A models.json
  with comments is left alone, and pi does not start. The error says so.
- Node: beep-node runs a session signed in as the named account it was
  started with, and keeps that account when the session resumes or the
  node restarts. Agents and reviewers that a session starts use the
  account of the same name.
- Node: beep-node refuses a start on an account it does not have yet.
- Node: beep-node reads the plan limits of each named account it holds,
  apart from the default account's.
- beep-node: refuses a start_agent or review child agent whose harness the
  parent's harness may not start. The error names the harnesses the parent
  may start.
- Node: Codex can run on a Direct driver. beep-node now drives
  `codex app-server` itself instead of the npm ACP adapter, so Codex
  sessions no longer need the adapter or Node.js. Modes, model, reasoning
  effort, fast mode, approvals, questions, steering, compaction,
  proposed plans and history, images included, work as before. Codex
  inside WSL keeps using its adapter.
- Node: on the Direct driver, a Codex command's output shows in its tool
  entry.
- Node: a machine with the Codex CLI but no Codex ACP adapter or npx
  runs Codex on the Direct driver instead of leaving it out, as Claude
  Code already does.
- beep-node: release archives include an Intel Mac build
  (x86_64-apple-darwin). The install script and the node's self-update
  pick it on Intel Macs instead of refusing.
- Node: Manage user MCP servers in Codex and Claude Code’s native configuration through Beep settings.
- Node: applies a project's sync rules from the mesh after its
  .beepignore, and rescans the project when those rules change.

### Changed

- Coding agents now prefer a short mermaid diagram over long text when explaining flows, plans or status.
- Files attached to an agent chat are fetched by the node from the app in one transfer, so large files no longer go through the 2 MB part limit. Older apps keep working.
- Node: ACP v2 support is removed; BEEP_ACP_VERSION=2 no longer has an effect and agents use ACP v1.
- Node: beep-node notices sooner when the parent session stops keeping one of its agents. It follows the parent's agent list as the parent sends it, which means less network traffic.
- Node: the machine that watches CI runs is picked from live reachability updates, and picked again when it stops reporting.
- The desktop on this machine hears of a team invite the moment it arrives or is dropped, instead of asking again on a timer.
- A terminal's state reaches a window that follows that one terminal alone, instead of the whole terminal list.
- A machine that acts for no team no longer wakes every 10 seconds to elect a team's gateway: it elects when the mesh, a roster or a host's reach changes.
- Agent spend figures update when an agent's log changes, instead of on a 60 second timer.
- Asking a node to sync a project returns as soon as the project settles, with no half-second wait loop.
- Syncthing coming back, or changing a folder, is noticed from its event stream instead of a 5 minute recheck.
- Node: agent sessions now receive structured Beep ADE framing, runtime context, explicit precedence for Beep links and artifacts, and clean MCP initialize instructions.
- Node: the log of a failed request now says whether the node refused it,
  with the reason, or could not send the answer. A stream that ends is no
  longer logged as a slow or cancelled request.
- Node: dated usage and historical session totals are reported separately.
- Node: Gemini CLI is no longer detected, installed or run as a harness. Use
  Antigravity instead.
- Node: An assistant chat ends each thread once it has its answer, and reuses
  a thread that is already working on the same thing instead of starting
  another.
- Node: assistant chats now hand off work only as threads the user can
  see and open. The coding agent's own hidden subagent tools are
  switched off in those chats for Claude Code, Codex and OpenCode, and
  for flsh once it supports it.
- Node: an agent that another agent started no longer makes its idle parent
  run a turn when you wrote to it or stopped it. The parent hears of it at
  its next turn instead.
- beep-node: the harness "Can start" limit no longer applies to agents that
  a session starts. Limit harnesses per project instead.
- beep-node: a node tries to reach another machine, and syncs files with
  it, again every 5 seconds instead of waiting up to a minute. Each try
  gives up after 10 seconds.
- Node: Claude Code and Codex on the Direct driver, and coding agents
  inside WSL, now run inside the node itself. beep-node no longer starts
  a second copy of itself for each session.
- Node: Beep's bundled GitHub and Forgejo agent skills now live in Beep's
  own skills folder, `~/.config/beep/skills` (or
  `$XDG_CONFIG_HOME/beep/skills`; the config folder on Windows), instead of
  the folders Claude Code, Codex and Hermes use. Agents Beep starts learn
  about every skill in that folder, so skills you add there reach only
  Beep's agents.
- Node: downloads are available from GitHub Releases, and container images are published to GitHub Container Registry.
- Node: deleting a session that is open in a terminal or IDE first ends the process holding it, asking it to exit and stopping it after 5 seconds. A session with no known process still refuses to delete.
- Node: read-only PR reviews inspect the PR head by ref and keep the current checkout intact.

### Fixed

- Claude Code sessions in Beep recover on their own when the agent loses the session ("Resource not found"): beep-node resumes it and resends the message instead of failing until the session is reopened.
- Node: Agent sessions now show each model retry, such as a provider 502, as its own line instead of a "Thinking" spinner that runs for minutes (#1368).
- beep-node memory no longer grows with long agent sessions; older chat history is read from the agent's own log.
- Node: Agent exit errors now name the signal or exit code, such as `SIGTERM` or `code 143, SIGTERM`, instead of only saying the agent exited (#1365).
- Node: On Linux, the systemd service now lowers its out-of-memory kill score (`OOMScoreAdjust=0`), so running coding agents are less likely to be killed before larger processes (#1365).
- Node: on machines with many tools (seen on macOS), another machine's
  details (OS, tools, sign-ins) now appear in the machine list. Before,
  its status check was cancelled after 5 seconds and never finished.
- Node: agents that ask to run a command on their own machine by its id
  are refused again with the "run it here" message instead of "No machine
  called".
- Node: When an automatic `/compact` is stopped, fails, or leaves the conversation above the compaction limit, `beep-node` waits for 10% more tokens before retrying instead of compacting after every turn. It shows "Stopping" while a cancelled compaction ends.
- Node: allows read-only access to Antigravity's `brain` artifacts folder so the Artifacts tab can preview them, and instructs agents to save previews and deliverables as local files inside the session folder linked by relative path.
- Re-run coding agent detection on `beep-node` when the desktop refreshes or installs harnesses, so newly installed harnesses appear without restarting the node.
- Git LFS files in commits made after a machine joins a project now come from the other machines, so they no longer need an LFS server that has them.
- Adding a machine to a project that uses Git LFS now finishes: LFS files are copied from the other machine instead of fetched from a server that may not have them.
- Immediately detects newly installed coding agents, installs their ACP adapters, and refreshes the machine environment report after harness installation or Node.js and Git setup.
- Finds newly installed coding agent CLIs in standard home install directories even when omitted from the service PATH.
- Nodes now forward live Claude Code and Codex rate-limit updates during turns and wake the plan reader after tool completions, turns and log spend changes.
- Node: Idle sessions now report active native Antigravity (`agy`) subagents, and child agents stay `working` while their nested subagents run.
- Plan usage (5-hour and weekly limits) now refreshes right after an agent turn ends instead of up to 5 minutes later.
- Node: Antigravity calls to Beep tools are now recognized, so they show as Beep actions and their linked child agents are reported to the desktop.
- Node: Steering an Antigravity session or delivering child agent updates now sends a follow-up prompt immediately instead of waiting for a tool call to finish and canceling running background commands and subagents.
- Node: Resuming an ended Antigravity (`agy`) or Beep-owned session no longer reports a false terminal or IDE lock after a recent write (#1321).
- An agent that starts a child on a Mac now hears it finish instead of waiting 45 seconds.
- Agents on a Mac can start and follow children on other machines.
- Long agent questions are no longer cut off; click one to show all of it.
- Linux, macOS and Windows: a project opened through a symlinked folder now lists its worktree sessions, and Git sync no longer stashes under a session running in one.
- Node: Send messages and steers queued while an agent works on a background task update instead of leaving them stuck after the session returns to idle.
- Beep Node finishes stopping `pi` turns as soon as the model stream aborts instead of timing out on slow extension `agent_settled` hooks, and preserves queued steers if an unstoppable session is later resumed.
- Beep Node inherits the earlier session's title when starting a continued session across harnesses.
- Node: Format `flsh` and `pi` Beep MCP tool calls in live turns and saved transcripts, and show subagent cards for `flsh` `start_agent` calls.
- Node: Opening a tool-heavy conversation now includes enough folded turns in the initial snapshot to fill the view without extra history reads.
- Node: Agent sessions that Beep is starting or running no longer appear a second time as untitled external sessions.
- Node: Antigravity sessions treat their starting default mode as full access, ordering Full access then Plan first for mode switching and allowing child agents on other harnesses.
- Node: one slow stream open to another machine no longer closes the whole connection while it is still delivering data.
- Antigravity sessions now compact at the auto-compact percent or token count set in Beep.
- Node: Android phones appear in the device list when adb is installed after the node started, without restarting it.
- Node: Issue pickup no longer starts a second agent on an issue you assigned to yourself, or on one a session already works on when its first prompt names the issue by its link or as "issue #N".
- Linux, macOS and Windows: a team invite or card that is a day old goes at once, not at the next read.
- Linux, macOS and Windows: a team keeps a machine acting for it after the acting machine steps down.
- Linux, macOS and Windows: the spend report ends with an error, not silently, when the agents' logs cannot be watched.
- Linux, macOS and Windows: one background task's output and exit reach a desktop that follows only that task.
- Linux, macOS and Windows nodes: a parent agent waiting on an agent on another machine now hears when it finishes even if the first message was lost on a dropped link.
- Linux, macOS and Windows nodes: a deleted conversation no longer comes back in the list for up to a minute.
- Linux, macOS and Windows nodes: background agents that finish are removed at once, not up to a minute later.
- Linux, macOS and Windows: a slow or stuck disk no longer delays a machine's other status reports.
- Linux, macOS and Windows: one unreachable peer no longer holds up the other file fetches of a synced project.
- Linux, macOS and Windows: a team change or a project import reaches the team board without waiting for a slow desktop.
- A wait on an agent running on another machine now ends the moment that agent settles, with no 5 second lag, when both machines run this version.
- A call or ping sent right after switching watched topics is answered without waiting for the topic lookup.
- A project's file view no longer stays on an old folder when two devices watch it at once.
- A team's board and your teammates' cards keep updating while a machine of the mesh or the forge is slow to answer.
- A team gateway acts on a changed team or project as soon as the mesh reports it, not at its next ten-second round.
- Node: Pi sessions now register Beep's MCP server directly through Beep's Pi extension so Pi can call `start_agent`, `list_machines`, `list_projects`, and other Beep tools even though `pi-acp` drops `mcpServers`.
- Node: Pi sessions now recover from provider `content_filter` stops by informing the agent within the same turn, and surface unrecovered provider errors instead of ending with blank output.
- Opening a file in a folder known only from the agents' logs no longer waits behind a session listing.
- CI pass and fail notices no longer wait for a machine that does not answer.
- If the agent refused a queued message you had taken back to edit, Beep no longer sends the old version as your next prompt.
- Node: When Claude Code starts working on its own, such as after a
  background command finishes, the chat now shows it as working instead of
  idle.
- Antigravity multiple-choice questions no longer appear twice in Beep, and typing your own answer fills the free-form field.
- Node: With two desktops or phones open, each now gets every usage and spend update.
- Node: A session moved to another folder resumes in that folder after a node restart.
- Pi's compaction summary now shows as the compaction note instead of being appended to the agent's last reply.
- Taking back a waiting message while the agent is still receiving it now removes it, and it is no longer sent again with its old text.
- Node: short metrics queries work even when older retained logs exceed the scan limit. Summaries show the observed times in UTC.
- Node: if the desktop or phone disconnected while a project's file sync was
  starting over, the project stayed off until the node restarted. The start
  over now finishes.
- Node: a project no longer disappears from the sync status for a moment
  while its sync is stopped and started again.
- Node: a terminal that exits stays in the list for 30 seconds, so every
  connected desktop and phone sees that it ended. Before, only the first
  one to look saw it, and it vanished for the others.
- Node: a background command that was still starting when the desktop app
  quit is now stopped with the others instead of running on.
- Node: a port that a session's command opens after one desktop or phone
  already looked is now shown to the others too.
- Node: Pi model lists include provider metadata for model pickers.
- Node: saved instructions now work with Pi and agents without system-prompt support.
- Node: report each model group's five-hour quota when Antigravity provides it.
- Node: Antigravity sessions start and resume with saved instructions.
- Node: replacing a move rolls back the earlier uncommitted attempt first.
- Node: stopping a terminal after its process exits preserves the actual exit result.
- Node: agents receive saved instructions in the system prompt. An adapter that cannot apply them reports an error before the chat starts.
- Node: assistant usage includes billed OpenRouter costs across models and keeps each machine's share when a chat moves.
- Node: resuming an older flsh conversation no longer counts its lifetime cost as spending today.
- Node: watched folders report nested file edits, including changes that keep the same file size.
- Node: recognize a library with a top-level `SKILL.md` as one installable skill.
- Node: Claude conversations retain their scrollback after compaction and restart.
- Node: when a chat's files cannot be read yet, both machines log why at
  warning level instead of retrying silently.
- Node: the assistant no longer uses its harness's hidden subagents in place
  of threads, so the threads it says it started show under the chat.
- Node: flsh is installed and updated in `~/.local/bin`, where flsh's own
  installer puts it, instead of beep-node's own folder. A copy left in
  beep-node's folder moves there, or is removed when `~/.local/bin` already
  has flsh. Before, sessions kept running the node's older copy after flsh
  was updated with its own installer, so assistant chats on flsh could not
  reach Beep's tools and started no threads.
- Node: a resumed session keeps its title. Before, flsh could rename it
  after the resume from Beep's context text, such as the user's standing
  rules.
- Node: after a Claude Code session resumes, for example after the
  node restarts, its Files and Changes tabs stay on the linked
  worktree the session works in instead of jumping back to the main
  checkout.
- Node: a Claude Code session resumes in the folder it was started in,
  even after it worked in a worktree that was later removed. If that
  folder is gone too, it resumes in the home folder. Resuming no longer
  fails with "Recreate that folder to resume it."
- Node: a server that a coding agent starts shows its port in the
  Running tab within about a second of it listening, instead of up to
  a minute later.
- Node: in a Claude Code session, when the agent keeps working on its
  own after a background task finishes, without a new prompt from you,
  each of its messages now shows as a separate message with its own
  time. Before, they ran together into the previous message with no
  space between them.
- Node: usage and cost views counted all of a flsh session's spend in
  the hour of its last message, so a resumed session showed its whole
  cost as today's. Each flsh turn's spend now counts in the hour it
  happened, for sessions written by a flsh version that logs turns.
  Older sessions keep their earlier spend in one lump.
- beep-node: A subagent started with start_agent and then stopped, whose
  session is no longer on its machine, now shows as ended in its parent's
  Subagents list instead of working forever.
- Node: a pi session's header shows what it has cost so far, updated as
  it works.
- Node: a finished agent review no longer sends a notification that opens a session that is already gone.
- Node: resumed Codex sessions use the selected model from the start, avoiding a misleading model mismatch warning.
- Node: skill libraries added from the desktop install on every machine,
  even one that cannot reach the library's Git repo. Only the machine that
  added the library clones it; the others copy the skills from a peer.
- Node: a pi session no longer opens with the adapter's startup message
  listing its version, context files and skills.
- Node: the agents list shows when a newer pi version is out. It checks the
  current pi package instead of the deprecated one.
- Node: a pi session no longer shows a separate thinking mode pill beside
  the model pill, which already shows the thinking level.
- Node: Flashmind session usage continues reporting known costs when some calls have no price.
- Node: sends the actual question with Codex answer choices.
- beep-node: on networks that block DNS over TLS, lookups now use encrypted
  DNS over HTTPS instead of the network's own DNS. A name that public DNS
  says does not exist is no longer answered by the network's DNS, which some
  hotel and filtering networks rewrite.
- Node: ended assistant chats are remembered across restarts and
  reported as assistant chats, so they stay listed on the Assistant
  page after they end or the node restarts. Before, only chats still
  running showed there.
- Node: Conversation search includes supported agent histories outside imported projects.
- Node: file sync no longer misses changes after abrupt restarts.

### Performance

- Node: Reduced CPU and battery use on macOS during session process monitoring by reading the process table in-process instead of spawning `ps` (#1361).
- Node: Scoped 1-second process polling to the watched session instead of waking every idle session on the machine (#1363).
- Node: Ran simple `gh`, `teacli` and `git` commands directly without spawning a `bash` wrapper (#1364).
- Back off failed file-sync scans instead of retrying every 5 seconds and cache agent harness probes on nodes when refresh is not requested.
- Node: Syncs projects only when mesh peers are connected, sharing single connections across projects and backing off reconnect attempts to offline peers.
- Node: Compresses large network messages with zstd when supported by peers to reduce bandwidth usage.
- Node: Sends incremental updates for session queries and live transcripts instead of retransmitting full snapshots on every change, with slower update cadence for background sessions.
- Stop short-lived usage streams and timestamp-only plan updates from repeatedly spawning agent CLIs on every background spend refresh on macOS and Linux nodes.
- Filter noisy non-session files (logs, SQLite `-shm` sidecars, empty `-wal` files, and hidden skill directories) and debounce `agent` change notifications so idle nodes avoid filesystem watcher storms and redundant session snapshot reads.
- Node: the session list sent to a desktop or phone no longer carries token counts, context use, touched files or the rest of the last message, and a desktop that understands it gets only the sessions that changed. A node with several running sessions sent about 75 KB every second before, which slowed Stop, queued messages and session views on remote machines.
- Linux, macOS and Windows nodes: several open usage views share one read of the agents' logs instead of one each.
- Linux, macOS and Windows: the device list is read once per change, and only polled while a simulator is listed or a device boots.
- Linux, macOS and Windows: terminal output no longer makes every listener read the terminal list again.
- The list of tools with a newer release is ready sooner after the node starts, because the releases are looked up together.
- Sessions started outside Beep are read from disk once per change instead of twice, so lists and search catch up sooner.
- A desktop or phone watching files on a machine with many projects gets its first data sooner, because the machine looks up the folders together.
- Node: A wait on a sub-agent or review returns as soon as it finishes.
- Node: Reopening many sessions after a restart now happens at the same time for sessions that do not depend on each other.
- Node: Resuming, deleting or moving one session no longer waits on another session.
- Node: Moving several sessions to one machine places their worktrees at the same time.
- Node: Files and Changes views open without waiting for file watching to finish starting.
- Node: Work on one synced project no longer waits behind work on another project.
- Node: Credentials and agent settings from the mesh apply without waiting for projects to load.
- Node: CI checks for one project no longer wait behind slow forge calls for other projects.
- Node: Installing a tool from the desktop no longer waits for pinned tools to install.
- Node: when one agent starts several agents at once, they now start side
  by side instead of one after another. The limit of 8 agents under one
  session still applies.
- Node: session lists, project session pages, search and file previews no
  longer each read every coding agent's session files from disk. The node
  reads them once and shares the result, which cuts its disk work when many
  sessions are stored.
- Node: listing sessions no longer looks through every Claude Code project
  folder for each running session.
- Node: sessions in one folder and every connected desktop or phone now
  share a single git read of its changes, instead of each running git for
  the same diff. Opening Changes again answers without running git until
  the folder changes.
- Node: refreshing a conversation's Files tree no longer runs git once per
  open folder for each connected desktop or phone. Git's status is read once
  per change of the checkout and shared.
- Node: a change in one session's running commands no longer makes the
  other sessions' Running lists read again.

## [0.8.44] - 2026-12-04

### Fixed

- Node: Agent exit errors now name the signal or exit code, such as `SIGTERM` or `code 143, SIGTERM`, instead of only saying the agent exited (#1365).
- Node: On Linux, the systemd service now lowers its out-of-memory kill score (`OOMScoreAdjust=0`), so running coding agents are less likely to be killed before larger processes (#1365).
- Node: on machines with many tools (seen on macOS), another machine's
  details (OS, tools, sign-ins) now appear in the machine list. Before,
  its status check was cancelled after 5 seconds and never finished.
- Node: agents that ask to run a command on their own machine by its id
  are refused again with the "run it here" message instead of "No machine
  called".

### Performance

- Node: Reduced CPU and battery use on macOS during session process monitoring by reading the process table in-process instead of spawning `ps` (#1361).
- Node: Scoped 1-second process polling to the watched session instead of waking every idle session on the machine (#1363).
- Node: Ran simple `gh`, `teacli` and `git` commands directly without spawning a `bash` wrapper (#1364).

## [0.8.43] - 2026-12-03

### Added

- Node: A chat can schedule prompts for itself with the `routine` tool, every few hours or at set times, and `beep-node` runs them while the chat lives on that machine.

### Fixed

- Node: When an automatic `/compact` is stopped, fails, or leaves the conversation above the compaction limit, `beep-node` waits for 10% more tokens before retrying instead of compacting after every turn. It shows "Stopping" while a cancelled compaction ends.

## [0.8.42] - 2026-12-03

### Fixed

- Node: allows read-only access to Antigravity's `brain` artifacts folder so the Artifacts tab can preview them, and instructs agents to save previews and deliverables as local files inside the session folder linked by relative path.

## [0.8.41] - 2026-12-02

### Added

- `UpdateHarness` now supports installing and updating `flsh` directly from its verified release channel into `~/.local/bin`.
- Shipped a built-in `openui` skill and compact chat brief pointer so coding agents can load the OpenUI component catalog on demand.

### Fixed

- Re-run coding agent detection on `beep-node` when the desktop refreshes or installs harnesses, so newly installed harnesses appear without restarting the node.

## [0.8.40] - 2026-12-01

### Added

- Antigravity conversations move between machines and keep their history and working folder. A conversation that is still running moves once it ends.
- Machines with the vork CLI now show a vork badge, and Auto picks one of them when a prompt mentions vork.

### Changed

- Coding agents now prefer a short mermaid diagram over long text when explaining flows, plans or status.

### Fixed

- Git LFS files in commits made after a machine joins a project now come from the other machines, so they no longer need an LFS server that has them.
- Adding a machine to a project that uses Git LFS now finishes: LFS files are copied from the other machine instead of fetched from a server that may not have them.

## [0.8.39] - 2026-12-01

### Fixed

- Immediately detects newly installed coding agents, installs their ACP adapters, and refreshes the machine environment report after harness installation or Node.js and Git setup.
- Finds newly installed coding agent CLIs in standard home install directories even when omitted from the service PATH.

## [0.8.38] - 2026-12-01

### Fixed

- Nodes now forward live Claude Code and Codex rate-limit updates during turns and wake the plan reader after tool completions, turns and log spend changes.

## [0.8.37] - 2026-11-30

### Added

- Recorded top-level agent session turns, tool calls, permission waits, and steers in a persistent turn log on `beep-node` to power the desktop Timeline across restarts.

### Changed

- Files attached to an agent chat are fetched by the node from the app in one transfer, so large files no longer go through the 2 MB part limit. Older apps keep working.

### Fixed

- Node: Idle sessions now report active native Antigravity (`agy`) subagents, and child agents stay `working` while their nested subagents run.

## [0.8.36] - 2026-11-30

### Fixed

- Plan usage (5-hour and weekly limits) now refreshes right after an agent turn ends instead of up to 5 minutes later.

## [0.8.35] - 2026-11-29

### Changed

- Node: ACP v2 support is removed; BEEP_ACP_VERSION=2 no longer has an effect and agents use ACP v1.

### Fixed

- Node: Antigravity calls to Beep tools are now recognized, so they show as Beep actions and their linked child agents are reported to the desktop.
- Node: Steering an Antigravity session or delivering child agent updates now sends a follow-up prompt immediately instead of waiting for a tool call to finish and canceling running background commands and subagents.
- Node: Resuming an ended Antigravity (`agy`) or Beep-owned session no longer reports a false terminal or IDE lock after a recent write (#1321).

## [0.8.34] - 2026-11-28

### Added

- Node: Reports native Antigravity subagents and their transcripts to Beep.

## [0.8.33] - 2026-11-28

### Added

- Antigravity chats found on a machine now open with their prompts, replies, thinking and tool calls instead of an error.

### Fixed

- An agent that starts a child on a Mac now hears it finish instead of waiting 45 seconds.
- Agents on a Mac can start and follow children on other machines.
- Long agent questions are no longer cut off; click one to show all of it.
- Linux, macOS and Windows: a project opened through a symlinked folder now lists its worktree sessions, and Git sync no longer stashes under a session running in one.

### Performance

- Back off failed file-sync scans instead of retrying every 5 seconds and cache agent harness probes on nodes when refresh is not requested.

## [0.8.32] - 2026-11-27

### Added

- Beep Node supports live in-turn steering for `pi` sessions through ACP `_session/steering`.

### Fixed

- Node: Send messages and steers queued while an agent works on a background task update instead of leaving them stuck after the session returns to idle.
- Beep Node finishes stopping `pi` turns as soon as the model stream aborts instead of timing out on slow extension `agent_settled` hooks, and preserves queued steers if an unstoppable session is later resumed.
- Beep Node inherits the earlier session's title when starting a continued session across harnesses.
- Node: Format `flsh` and `pi` Beep MCP tool calls in live turns and saved transcripts, and show subagent cards for `flsh` `start_agent` calls.
- Node: Opening a tool-heavy conversation now includes enough folded turns in the initial snapshot to fill the view without extra history reads.
- Node: Agent sessions that Beep is starting or running no longer appear a second time as untitled external sessions.

### Performance

- Node: Syncs projects only when mesh peers are connected, sharing single connections across projects and backing off reconnect attempts to offline peers.
- Node: Compresses large network messages with zstd when supported by peers to reduce bandwidth usage.
- Node: Sends incremental updates for session queries and live transcripts instead of retransmitting full snapshots on every change, with slower update cadence for background sessions.

## [0.8.31] - 2026-11-27

### Added

- Node: Document `beep://session/<id>` session links in the Beep chat prompt brief so agents can link directly to other sessions.

### Fixed

- Node: Antigravity sessions treat their starting default mode as full access, ordering Full access then Plan first for mode switching and allowing child agents on other harnesses.
- Node: one slow stream open to another machine no longer closes the whole connection while it is still delivering data.

### Performance

- Stop short-lived usage streams and timestamp-only plan updates from repeatedly spawning agent CLIs on every background spend refresh on macOS and Linux nodes.
- Filter noisy non-session files (logs, SQLite `-shm` sidecars, empty `-wal` files, and hidden skill directories) and debounce `agent` change notifications so idle nodes avoid filesystem watcher storms and redundant session snapshot reads.

## [0.8.30] - 2026-11-26

### Changed

- Node: beep-node notices sooner when the parent session stops keeping one of its agents. It follows the parent's agent list as the parent sends it, which means less network traffic.
- Node: the machine that watches CI runs is picked from live reachability updates, and picked again when it stops reporting.

## [0.8.29] - 2026-11-26

### Fixed

- Antigravity sessions now compact at the auto-compact percent or token count set in Beep.

## [0.8.28] - 2026-11-25

### Added

- Node: a folder's update now says which paths changed, so desktops read only what a change concerns.

## [0.8.27] - 2026-11-25

### Added

- Node: A session can carry on an earlier one on another harness. It reads the earlier transcript before its first answer, and the earlier session closes.

### Fixed

- Node: Android phones appear in the device list when adb is installed after the node started, without restarting it.
- Node: Issue pickup no longer starts a second agent on an issue you assigned to yourself, or on one a session already works on when its first prompt names the issue by its link or as "issue #N".

## [0.8.26] - 2026-11-25

### Added

- Node: on Linux and macOS, sessions give their agent a Docker socket of
  their own, so the containers it starts with `docker run` or
  `docker compose up` show in the session with their published ports.
  Closing the session stops them, and nothing is removed. It applies to
  sessions started after the setting changes.
- Node: Beep ships a `report` skill in its skills folder, next to GitHub and Forgejo, and tells agent sessions to use it to generate their final response. Delete the installed skill file to turn this off; edit it to change what agents follow.

### Changed

- The desktop on this machine hears of a team invite the moment it arrives or is dropped, instead of asking again on a timer.
- A terminal's state reaches a window that follows that one terminal alone, instead of the whole terminal list.
- A machine that acts for no team no longer wakes every 10 seconds to elect a team's gateway: it elects when the mesh, a roster or a host's reach changes.
- Agent spend figures update when an agent's log changes, instead of on a 60 second timer.
- Asking a node to sync a project returns as soon as the project settles, with no half-second wait loop.
- Syncthing coming back, or changing a folder, is noticed from its event stream instead of a 5 minute recheck.

### Fixed

- Linux, macOS and Windows: a team invite or card that is a day old goes at once, not at the next read.
- Linux, macOS and Windows: a team keeps a machine acting for it after the acting machine steps down.
- Linux, macOS and Windows: the spend report ends with an error, not silently, when the agents' logs cannot be watched.
- Linux, macOS and Windows: one background task's output and exit reach a desktop that follows only that task.
- Linux, macOS and Windows nodes: a parent agent waiting on an agent on another machine now hears when it finishes even if the first message was lost on a dropped link.
- Linux, macOS and Windows nodes: a deleted conversation no longer comes back in the list for up to a minute.
- Linux, macOS and Windows nodes: background agents that finish are removed at once, not up to a minute later.
- Linux, macOS and Windows: a slow or stuck disk no longer delays a machine's other status reports.
- Linux, macOS and Windows: one unreachable peer no longer holds up the other file fetches of a synced project.
- Linux, macOS and Windows: a team change or a project import reaches the team board without waiting for a slow desktop.

### Performance

- Node: the session list sent to a desktop or phone no longer carries token counts, context use, touched files or the rest of the last message, and a desktop that understands it gets only the sessions that changed. A node with several running sessions sent about 75 KB every second before, which slowed Stop, queued messages and session views on remote machines.
- Linux, macOS and Windows nodes: several open usage views share one read of the agents' logs instead of one each.
- Linux, macOS and Windows: the device list is read once per change, and only polled while a simulator is listed or a device boots.
- Linux, macOS and Windows: terminal output no longer makes every listener read the terminal list again.

## [0.8.25] - 2026-11-24

### Added

- Node: Added the `team_join` MCP tool (with user confirmation) and the built-in `beep_join_team` skill so coding agents can help users join teams and troubleshoot team setup.

### Fixed

- A wait on an agent running on another machine now ends the moment that agent settles, with no 5 second lag, when both machines run this version.
- A call or ping sent right after switching watched topics is answered without waiting for the topic lookup.
- A project's file view no longer stays on an old folder when two devices watch it at once.
- A team's board and your teammates' cards keep updating while a machine of the mesh or the forge is slow to answer.
- A team gateway acts on a changed team or project as soon as the mesh reports it, not at its next ten-second round.

### Performance

- The list of tools with a newer release is ready sooner after the node starts, because the releases are looked up together.

## [0.8.24] - 2026-11-24

### Fixed

- Node: Pi sessions now register Beep's MCP server directly through Beep's Pi extension so Pi can call `start_agent`, `list_machines`, `list_projects`, and other Beep tools even though `pi-acp` drops `mcpServers`.

## [0.8.23] - 2026-11-24

### Fixed

- Node: Pi sessions now recover from provider `content_filter` stops by informing the agent within the same turn, and surface unrecovered provider errors instead of ending with blank output.

## [0.8.22] - 2026-11-24

### Added

- Antigravity sessions started outside Beep now show in a project's sessions and in the folders suggested when adding a project, and can be continued in Beep.

### Fixed

- Opening a file in a folder known only from the agents' logs no longer waits behind a session listing.
- CI pass and fail notices no longer wait for a machine that does not answer.
- If the agent refused a queued message you had taken back to edit, Beep no longer sends the old version as your next prompt.
- Node: When Claude Code starts working on its own, such as after a
  background command finishes, the chat now shows it as working instead of
  idle.
- Antigravity multiple-choice questions no longer appear twice in Beep, and typing your own answer fills the free-form field.

### Performance

- Sessions started outside Beep are read from disk once per change instead of twice, so lists and search catch up sooner.
- A desktop or phone watching files on a machine with many projects gets its first data sooner, because the machine looks up the folders together.

## [0.8.21] - 2026-11-24

### Added

- Subagents started through pi's `subagent` tool now show as subagents, with their agent, task and model, in live and saved pi chats.

### Fixed

- Node: With two desktops or phones open, each now gets every usage and spend update.
- Node: A session moved to another folder resumes in that folder after a node restart.
- Pi's compaction summary now shows as the compaction note instead of being appended to the agent's last reply.
- Taking back a waiting message while the agent is still receiving it now removes it, and it is no longer sent again with its old text.

### Performance

- Node: A wait on a sub-agent or review returns as soon as it finishes.
- Node: Reopening many sessions after a restart now happens at the same time for sessions that do not depend on each other.
- Node: Resuming, deleting or moving one session no longer waits on another session.
- Node: Moving several sessions to one machine places their worktrees at the same time.
- Node: Files and Changes views open without waiting for file watching to finish starting.
- Node: Work on one synced project no longer waits behind work on another project.
- Node: Credentials and agent settings from the mesh apply without waiting for projects to load.
- Node: CI checks for one project no longer wait behind slow forge calls for other projects.
- Node: Installing a tool from the desktop no longer waits for pinned tools to install.

## [0.8.20] - 2026-11-24

### Added

- Node: accept thinking levels for Antigravity sessions and report per-model thinking levels from Antigravity's model catalog.
- Node: Lazily runs installed language servers (such as `rust-analyzer`,
  `vtsls`, `typescript-language-server`, `basedpyright`/`pyright`, `gopls`, and
  `clangd`) per workspace with an idle timeout to answer editor go-to-definition
  requests.

### Changed

- Node: agent sessions now receive structured Beep ADE framing, runtime context, explicit precedence for Beep links and artifacts, and clean MCP initialize instructions.

### Fixed

- Node: short metrics queries work even when older retained logs exceed the scan limit. Summaries show the observed times in UTC.

### Performance

- Node: when one agent starts several agents at once, they now start side
  by side instead of one after another. The limit of 8 agents under one
  session still applies.
- Node: session lists, project session pages, search and file previews no
  longer each read every coding agent's session files from disk. The node
  reads them once and shares the result, which cuts its disk work when many
  sessions are stored.
- Node: listing sessions no longer looks through every Claude Code project
  folder for each running session.

## [0.8.19] - 2026-11-24

### Added

- Node: metrics for how long each internal worker's messages wait and take
  to handle, and how long its background jobs take (process scans, git
  reads, sync changes). `beep_metrics` shows them as `beep_actor_wait_seconds`,
  `beep_actor_handle_seconds` and `beep_actor_job_seconds`.
- Node: a log line when one of those messages waits or runs long, naming the
  worker and the kind of message.

### Changed

- Node: the log of a failed request now says whether the node refused it,
  with the reason, or could not send the answer. A stream that ends is no
  longer logged as a slow or cancelled request.

## [0.8.18] - 2026-11-23

### Fixed

- Node: if the desktop or phone disconnected while a project's file sync was
  starting over, the project stayed off until the node restarted. The start
  over now finishes.
- Node: a project no longer disappears from the sync status for a moment
  while its sync is stopped and started again.
- Node: a terminal that exits stays in the list for 30 seconds, so every
  connected desktop and phone sees that it ended. Before, only the first
  one to look saw it, and it vanished for the others.
- Node: a background command that was still starting when the desktop app
  quit is now stopped with the others instead of running on.
- Node: a port that a session's command opens after one desktop or phone
  already looked is now shown to the others too.

### Performance

- Node: sessions in one folder and every connected desktop or phone now
  share a single git read of its changes, instead of each running git for
  the same diff. Opening Changes again answers without running git until
  the folder changes.
- Node: refreshing a conversation's Files tree no longer runs git once per
  open folder for each connected desktop or phone. Git's status is read once
  per change of the checkout and shared.
- Node: a change in one session's running commands no longer makes the
  other sessions' Running lists read again.

## [0.8.17] - 2026-11-23

### Fixed

- Node: Pi model lists include provider metadata for model pickers.
- Node: saved instructions now work with Pi and agents without system-prompt support.

## [0.8.16] - 2026-11-23

### Added

- Node: beep-node serves a team's board to teammates over a new peer-to-peer
  link, with no server in between.
- Node: agents get `team` and `team_ask` tools. `team` shows the
  team's work. `team_ask` messages a teammate's agent, at most 10
  messages an hour per session.
- Node: beep-node starts an agent on each issue newly assigned to you on
  GitHub or Forgejo, once per issue. An optional limit caps how many
  of these agents run at once.
- Node: everyone on a team must be able to push to the repository, when
  they join and after. A teammate is taken on only when GitHub or Forgejo
  confirms they can push (on Forgejo, where only admins see others'
  access, their push proof counts). Once a day beep-node checks you can
  still push, and leaves the team for you when you can't.

### Fixed

- Node: report each model group's five-hour quota when Antigravity provides it.
- Node: Antigravity sessions start and resume with saved instructions.
- Node: replacing a move rolls back the earlier uncommitted attempt first.
- Node: stopping a terminal after its process exits preserves the actual exit result.

## [0.8.15] - 2026-11-23

### Added

- Node: apply the synced flsh OpenRouter stream idle timeout. The default is 300 seconds.

### Fixed

- Node: agents receive saved instructions in the system prompt. An adapter that cannot apply them reports an error before the chat starts.

## [0.8.14] - 2026-11-23

### Added

- Node: discover and install root and nested skills independently from the same repository.
- Node: reports whether Antigravity is signed in on its machine and runs
  its sign-in for a desktop.
- Node: the node reads and edits the MCP server list that Antigravity
  keeps for the desktop.
- Node: counts what Antigravity sessions spend, read from Antigravity's
  own conversation history on this machine. Antigravity shows in the
  Usage view's "By harness" and in per-session spend, as a subscription.
  Requests from Antigravity's subagents count toward the session
  that started them.

### Changed

- Node: dated usage and historical session totals are reported separately.
- Node: Gemini CLI is no longer detected, installed or run as a harness. Use
  Antigravity instead.

### Fixed

- Node: assistant usage includes billed OpenRouter costs across models and keeps each machine's share when a chat moves.
- Node: resuming an older flsh conversation no longer counts its lifetime cost as spending today.
- Node: watched folders report nested file edits, including changes that keep the same file size.

## [0.8.13] - 2026-11-22

### Added

- beep-node: an assistant chat can start a thread as a custom agent, such as
  a `.claude/agents/researcher.md` file or a Codex, OpenCode, pi or flsh agent
  file, from the chat's folder or the user's agents on that machine. The
  thread follows that agent's instructions, runs on its harness unless the
  chat names another, and keeps the agent across restarts and moves; an
  unknown name is refused with the names that exist.

### Fixed

- Node: recognize a library with a top-level `SKILL.md` as one installable skill.

## [0.8.12] - 2026-11-22

### Added

- Node: library skills picked for an assistant chat are installed in the
  chat's folder and in each of its threads' folders, including threads started
  later. They follow the chat when it moves to another machine.

### Changed

- Node: An assistant chat ends each thread once it has its answer, and reuses
  a thread that is already working on the same thing instead of starting
  another.

### Fixed

- Node: Claude conversations retain their scrollback after compaction and restart.

## [0.8.11] - 2026-11-22

### Changed

- Node: assistant chats now hand off work only as threads the user can
  see and open. The coding agent's own hidden subagent tools are
  switched off in those chats for Claude Code, Codex and OpenCode, and
  for flsh once it supports it.

## [0.8.10] - 2026-11-22

### Added

- Node: a machine that takes a chat says how much of its files have come,
  so the moving machine can show the copy's progress.

### Fixed

- Node: when a chat's files cannot be read yet, both machines log why at
  warning level instead of retrying silently.

## [0.8.9] - 2026-11-22

### Added

- Node: agents can name the agents they start. The assistant starts each
  thread of a chat with a summary of the conversation so far.
- Node: when you write to a session, its agent first hears what the agents
  it started came to since its last turn. An agent started by another hears
  what that one last said.
- Node: each new assistant conversation gets its own folder under
  `~/.beep/assistant/`, and each of its threads a subfolder named after it,
  for notes and findings. Deleting the conversation removes its folder.
- Node: a moved chat arrives with its threads and its folder's files.
- Node: running threads resume on the new machine, still linked to their
  chat.
- Node: ended threads arrive ended and are listed under their chat. They are
  not started again.
- Node: a chat that moves away does not stop the threads that move with it.
- Node: the assistant has its own tools for a chat's threads:
  `start_thread`, `thread_status`, `send_to_thread`, `stop_thread` and
  `list_threads`. A thread starts on the chat's machine, in a subfolder of
  the chat's folder, on the chat's harness unless another is named.

### Changed

- Node: an agent that another agent started no longer makes its idle parent
  run a turn when you wrote to it or stopped it. The parent hears of it at
  its next turn instead.

### Fixed

- Node: the assistant no longer uses its harness's hidden subagents in place
  of threads, so the threads it says it started show under the chat.
- Node: flsh is installed and updated in `~/.local/bin`, where flsh's own
  installer puts it, instead of beep-node's own folder. A copy left in
  beep-node's folder moves there, or is removed when `~/.local/bin` already
  has flsh. Before, sessions kept running the node's older copy after flsh
  was updated with its own installer, so assistant chats on flsh could not
  reach Beep's tools and started no threads.
- Node: a resumed session keeps its title. Before, flsh could rename it
  after the resume from Beep's context text, such as the user's standing
  rules.

## [0.8.8] - 2026-11-22

### Added

- Node: Google's Antigravity CLI (`agy`), a coding agent harness, is
  supported. The node finds it on the machine and starts it over ACP
  with every tool approved. When it is missing, the node installs it
  with Google's install script, and Antigravity updates itself.
- Node: a session's running commands report which of their ports
  answer as a web page, so the desktop can offer the right one.
- Node: the node reads how much of Antigravity's weekly limits is left
  for each model group: Gemini models, and Claude and GPT models. It
  reads this from the Antigravity CLI, so checking uses none of your
  quota.

### Fixed

- Node: after a Claude Code session resumes, for example after the
  node restarts, its Files and Changes tabs stay on the linked
  worktree the session works in instead of jumping back to the main
  checkout.
- Node: a Claude Code session resumes in the folder it was started in,
  even after it worked in a worktree that was later removed. If that
  folder is gone too, it resumes in the home folder. Resuming no longer
  fails with "Recreate that folder to resume it."
- Node: a server that a coding agent starts shows its port in the
  Running tab within about a second of it listening, instead of up to
  a minute later.
- Node: in a Claude Code session, when the agent keeps working on its
  own after a background task finishes, without a new prompt from you,
  each of its messages now shows as a separate message with its own
  time. Before, they ran together into the previous message with no
  space between them.

## [0.8.7] - 2026-11-21

### Added

- beep-node: a session cannot start or resume with a harness that its project
  does not allow. This applies when you start it, when another agent starts it
  with start_agent or review, and when a session moves in. The error names the
  allowed harnesses.

### Changed

- beep-node: the harness "Can start" limit no longer applies to agents that
  a session starts. Limit harnesses per project instead.

### Fixed

- Node: usage and cost views counted all of a flsh session's spend in
  the hour of its last message, so a resumed session showed its whole
  cost as today's. Each flsh turn's spend now counts in the hour it
  happened, for sessions written by a flsh version that logs turns.
  Older sessions keep their earlier spend in one lump.

## [0.8.6] - 2026-11-21

### Added

- Node: flsh's config now carries each model's own quantizations.
- Node: before pi starts, the OpenRouter routing settings are written into
  pi's models.json, and the user's other entries are kept. A models.json
  with comments is left alone, and pi does not start. The error says so.

### Fixed

- beep-node: A subagent started with start_agent and then stopped, whose
  session is no longer on its machine, now shows as ended in its parent's
  Subagents list instead of working forever.

## [0.8.5] - 2026-11-20

### Added

- Node: beep-node runs a session signed in as the named account it was
  started with, and keeps that account when the session resumes or the
  node restarts. Agents and reviewers that a session starts use the
  account of the same name.
- Node: beep-node refuses a start on an account it does not have yet.
- Node: beep-node reads the plan limits of each named account it holds,
  apart from the default account's.
- beep-node: refuses a start_agent or review child agent whose harness the
  parent's harness may not start. The error names the harnesses the parent
  may start.

### Changed

- beep-node: a node tries to reach another machine, and syncs files with
  it, again every 5 seconds instead of waiting up to a minute. Each try
  gives up after 10 seconds.

## [0.8.4] - 2026-11-20

### Added

- Node: Codex can run on a Direct driver. beep-node now drives
  `codex app-server` itself instead of the npm ACP adapter, so Codex
  sessions no longer need the adapter or Node.js. Modes, model, reasoning
  effort, fast mode, approvals, questions, steering, compaction,
  proposed plans and history, images included, work as before. Codex
  inside WSL keeps using its adapter.
- Node: on the Direct driver, a Codex command's output shows in its tool
  entry.
- Node: a machine with the Codex CLI but no Codex ACP adapter or npx
  runs Codex on the Direct driver instead of leaving it out, as Claude
  Code already does.
- beep-node: release archives include an Intel Mac build
  (x86_64-apple-darwin). The install script and the node's self-update
  pick it on Intel Macs instead of refusing.

### Changed

- Node: Claude Code and Codex on the Direct driver, and coding agents
  inside WSL, now run inside the node itself. beep-node no longer starts
  a second copy of itself for each session.

### Fixed

- Node: a pi session's header shows what it has cost so far, updated as
  it works.
- Node: a finished agent review no longer sends a notification that opens a session that is already gone.

## [0.8.3] - 2026-11-19

### Fixed

- Node: resumed Codex sessions use the selected model from the start, avoiding a misleading model mismatch warning.
- Node: skill libraries added from the desktop install on every machine,
  even one that cannot reach the library's Git repo. Only the machine that
  added the library clones it; the others copy the skills from a peer.
- Node: a pi session no longer opens with the adapter's startup message
  listing its version, context files and skills.
- Node: the agents list shows when a newer pi version is out. It checks the
  current pi package instead of the deprecated one.
- Node: a pi session no longer shows a separate thinking mode pill beside
  the model pill, which already shows the thinking level.

## [0.8.2] - 2026-11-19

### Added

- Node: Manage user MCP servers in Codex and Claude Code’s native configuration through Beep settings.

### Changed

- Node: Beep's bundled GitHub and Forgejo agent skills now live in Beep's
  own skills folder, `~/.config/beep/skills` (or
  `$XDG_CONFIG_HOME/beep/skills`; the config folder on Windows), instead of
  the folders Claude Code, Codex and Hermes use. Agents Beep starts learn
  about every skill in that folder, so skills you add there reach only
  Beep's agents.

### Fixed

- Node: Flashmind session usage continues reporting known costs when some calls have no price.
- Node: sends the actual question with Codex answer choices.
- beep-node: on networks that block DNS over TLS, lookups now use encrypted
  DNS over HTTPS instead of the network's own DNS. A name that public DNS
  says does not exist is no longer answered by the network's DNS, which some
  hotel and filtering networks rewrite.

## [0.8.1] - 2026-11-18

### Added

- Node: applies a project's sync rules from the mesh after its
  .beepignore, and rescans the project when those rules change.

### Changed

- Node: downloads are available from GitHub Releases, and container images are published to GitHub Container Registry.
- Node: deleting a session that is open in a terminal or IDE first ends the process holding it, asking it to exit and stopping it after 5 seconds. A session with no known process still refuses to delete.
- Node: read-only PR reviews inspect the PR head by ref and keep the current checkout intact.

### Fixed

- Node: ended assistant chats are remembered across restarts and
  reported as assistant chats, so they stay listed on the Assistant
  page after they end or the node restarts. Before, only chats still
  running showed there.
- Node: Conversation search includes supported agent histories outside imported projects.
- Node: file sync no longer misses changes after abrupt restarts.

## [0.8.0] - 2026-11-17

### Added

- Node: on a Windows machine, Codex, Gemini CLI, pi, flsh, Hermes and
  OpenCode installed in a WSL distribution now run as that machine's
  agents when Windows lacks them, as Claude Code already did. They need
  their ACP adapter or npx installed inside WSL.
- Node: sessions that coding agents ran inside WSL now show in Beep's
  session lists and transcripts, under their Windows folders.
- Node: keeps a search index of the prompts and agent replies in the
  sessions of its project folders. It reads the agents' own files on that
  machine.
- Node: stream supported device video using native H.264 capture, with JPEG fallback.
- Node: serves port forwards to the user's desktops. A desktop can reach
  only ports on the node's own loopback, and only while the machine is
  shared with other devices.
- Node: a server that a session's command starts on a port after the
  session launched now appears in the desktop's Running tab within about a
  minute, because the node checks its sessions' ports once a minute.
- Node: reports which large file a sync waits on and how much of it has
  arrived, so desktops can show it.
- Node: When a coding session's turn ends, the node counts the lines
  added and removed in its checkout, as the Changes tab does, and sends
  them with the session so the desktop can show them beside it.
- Node: Codex fast mode and all available thinking levels.
- Node: beep-node can replace a text file in a working folder when the
  desktop's editor saves it, keeping the file's permissions. Older nodes
  refuse this, so update the node to save edits.
- Node: assistant chats get instructions for being the Beep assistant and
  project tools: `projects_hosts` lists Git hosts, `projects_create` creates
  a project (private repository unless asked), `projects_clone` clones a URL,
  `projects_found` lists the projects found on your machines and
  `projects_import` imports them.
- Node: the project tools need a desktop to be online. Agents that the
  assistant starts do not get them.
- Node: an assistant chat stays one after beep-node restarts. A chat moved
  to another machine keeps its title, model and thinking level.
- Node: on a Windows machine without Claude Code installed on Windows,
  the node now runs the Claude Code installed in a WSL distribution as
  that machine's Claude Code. Sessions work on the project's Windows
  folder, seen from WSL under `/mnt/`. The machine's Claude Code sign-in
  is passed into WSL, and Beep tools work there. The WSL distribution no
  longer needs to be added as a separate machine.
- Node: with a Meshy API key saved, coding agents can animate, retexture,
  remesh, convert, resize, UV unwrap, split and prepare 3D models for
  printing, and make reliefs and Meshy images.
- Node: moving a session reports to the desktop when the project folder on
  the source machine has uncommitted edits. Those edits stay on the source
  machine. Only the session and the worktrees it made move.
- Node: a session's plan steps carry when they started and ended, so the
  apps can show each step's subagents.
- Node: Claude Code can run directly on the `claude` CLI instead of the npm
  ACP adapter, when its harness is set to Direct. Prompts, streamed text and
  thinking, tool calls, tool permission prompts, plan approval, Claude's
  questions (shown as forms when the app supports them), model and mode
  changes, stopping a turn, and resuming a session with its history all work.
  Claude Code also runs on a machine that has its CLI but neither its ACP
  adapter nor Node.js/npx, through the node's own Direct driver.
- Node: coding agents can rig a textured humanoid 3D model so it can be animated, optionally remeshing it and setting its height. The `model_3d` tool's new `rig` action needs a saved Meshy API key, takes a GLB from the session folder or an HTTP(S) URL, and saves the rigged GLB in the session's working folder.
- Node: a Mac node lists the iPhones and iPads plugged into it, so they
  appear in the Device tab and to agents. The screen, app installs and
  app launches work as on the desktop. Taps, typing and buttons are not
  available yet.
- Windows: the node runs the WSL machines it added only while Beep may use
  the computer. It leaves one alone when another Beep on the PC already
  runs it. If you stop WSL, for example with `wsl --shutdown`, the node
  waits until the machine is turned on again or the node restarts. A
  distribution removed from WSL is forgotten.
- WSL: a node running in WSL is named after its distribution and the
  Windows PC, such as Ubuntu on gpu-box.
- Node: when an agent sends files to another machine, the sending node reports
  how many bytes the receiving machine has fetched. The agent session shows
  this as progress on the running `files` tool call, updated about once a
  second.
- Node: agents read a device's newest log lines with the `device` tool's
  `logs` action: logcat for Android phones and emulators, the last five
  minutes of an iOS simulator's log, with an optional filter and line count.
- Node: the `device` tool's `ui` action lists what the screen shows, each
  element's label, id and where to tap it, for Android devices and iOS
  simulators.
- Node: the `device` tool installs an APK or `.app` already on the device's
  machine (`install`), starts an app or opens a link (`launch`), and stops an
  Android app and clears its data (`reset`).
- Node: desktops can follow the machine's phones and hear when one connects.
- Node: when a coding agent sends a Beep problem report, the approval
  offers "Send and open issue". It also opens a public GitHub issue
  with your signed-in `gh` account. The issue carries the description,
  the report reference and the versions, but no logs. The agent gets
  the issue link back.
- Node: coding agents read Beep's status and logs first, and offer a
  problem report when Beep itself fails.
- Node: an Android phone connected to the machine over adb, by USB or
  wireless debugging once debugging is allowed on the phone, is listed with
  the machine's devices. The Device tab and agents' `device` tool show its
  screen and tap, swipe, type and press keys on it. A phone cannot be booted
  or shut down from Beep.
- Node: the machine tells desktops when adb sees a phone or emulator connect
  or disconnect, so the device list updates without waiting for a refresh.

### Changed

- Node: updates initiated from Beep follow Developer mode.
- Node: desktop controllers without hosting remain mesh controllers and no longer appear as coding agent or file hosts, or as phones.
- Node: agents share Cargo build artifacts across linked worktrees.
- Node: a Windows node no longer installs or runs beep-node inside WSL.
  WSL machines added earlier stop running and can be removed from Machines.
- Node: Agents are instructed to use image content and the request when titling sessions, while preserving explicit titles.
- Node: when a coding agent session moves to another machine, the note the
  agent gets now names the machine it came from and the machine it runs on
  now. Before, it only named the old and new folders.
- Node: an agent on a node can now read every machine's status, logs and
  metrics and include them in a problem report, as an agent on a desktop
  can. Before, a node refused these requests from another node, so the
  beep_logs, beep_status, beep_metrics and report tools only covered that
  node. Machines still on an older node release keep refusing until they
  update.
- Node: when a coding agent session moves to another machine, the note the
  agent gets now names the machine it came from and the machine it runs on
  now. Before, it only named the old and new folders.
- Node: `beep-node mesh join` accepts the short `beepjoin3` ticket. The
  older `beepjoin2` ticket still works, but desktops no longer make it.
- Node: Beep now keeps every project it excludes from Syncthing in one `// Beep project files` block in the shared folder's ignore file, not one block per project. Old blocks merge on the next change.
- Node: session history metadata is available in pages.
- Node: `beep-node mesh join` with a fresh ticket brings a removed node
  back into the mesh.
- Node: moving a session no longer waits for every file of the project.
  The target waits until its checkout is at the same commit as the
  source's.
- Node: the worktrees a session created move with it, including their
  branch, commits and uncommitted changes. Other worktrees stay where
  they are. The source keeps its copy of a moved worktree, detached from
  the branch.
- Node: a Claude Code session shows its task list as the session's plan
  again. Claude Code had its task tools off on recent models.
- Node: with Project sync on, adds the Syncthing ignore rule for each
  project in one of its shares unless the project chose Syncthing.
- Node: a node gives a problem report its whole log for the chosen period,
  instead of the newest 1 MiB.
- Node: a problem report can be up to 95 MiB, up from 5 MiB, and a large
  one gets more time to upload.
- Node: the Beep tools for coding agents now have one tool per action, such as `list_machines`, `remote_run`, `remote_run_status`, `send_files`, `start_agent`, `device_tap`, `beep_logs`, `generate_image`, `generate_3d`, `rig_3d` and `list_models`. Each tool takes only its own arguments, so agents mix up arguments less often.
- Node: the `plugins` tool is removed, so coding agents can no longer list, create or call Beep plugins.
- beep-node: the log says where a failed incoming connection came from:
  its address, or its endpoint id when it came through a relay. Warnings
  for an incoming connection name its protocol and machine.

### Fixed

- Node: minor release notes now include changes from preceding patch releases, even without pending entries.
- Node: resumed Claude sessions recover available earlier messages from native history.
- Node: an interrupted Git transfer no longer leaves half-written pack files
  in `.git`. A stalled transfer gives up after 30 seconds of silence instead
  of waiting five minutes. Git packs its objects together once many have
  arrived.
- Node: a machine with a very long system journal answers status checks
  at once, so beep_status no longer shows it as not answering.
- Node: a resumed session shows its added and removed line counts
  right away after a restart, not after its next turn ends.
- Node: file paths in a WSL session's tool calls and diffs now read as
  Windows paths, so they open.
- Node: setting up a call to a disconnected machine times out after one
  15-second wait and explains that the request was not sent.
- Node: Linux and Windows packages build successfully for releases.
- Node: delegated agents and their status appear in flsh sessions when the harness reports them.
- Node: an agent that starts a helper agent is now told to stop the helper
  with `stop_agent` once it no longer needs it. Finished helpers used to stay
  open and listed as running until the agent that started them ended.
- Node: device streaming paces frames consistently and keeps touch input responsive when video writes are blocked.
- Node: Codex sessions show the questions Codex asks while it keeps
  working, and send your answer back to it. The node updates the Codex
  adapter it installed to a version that forwards them, and reinstalls an
  installed adapter that is too old.
- Node: a Codex question that takes your own words no longer asks for them
  again as a separate "Additional answer or note" question.
- Node: a coding agent session started in a terminal outside Beep now
  shows as ended as soon as its process exits, so you can continue it in
  Beep right away. Before, it showed as running outside Beep for up to
  three minutes.
- Node: on Wi-Fi networks that rewrite DNS answers, such as some hotel
  content filters, the node could not reach any machine. Names now resolve
  through encrypted DNS first, then the network's DNS if that fails.
- Node: changes made by a session working in a linked worktree inside a
  project's .worktrees folder now reach views that follow all session
  folders. Before, those changes were dropped.
- Node: Codex sessions show the questions Codex asks while it keeps
  working, and send your answer back to it. The node updates the Codex
  adapter it installed to a version that forwards them, and reinstalls an
  installed adapter that is too old.
- Node: a Codex question that takes your own words no longer asks for them
  again as a separate "Additional answer or note" question.
- Node: a coding agent session started in a terminal outside Beep now
  shows as ended as soon as its process exits, so you can continue it in
  Beep right away. Before, it showed as running outside Beep for up to
  three minutes.
- Node: coding agent updates grant Homebrew trust only to the installed formula when required, then retry the upgrade instead of hiding the failure behind the agent updater.
- Node: image attachments no longer become conversation titles when a session has no name.
- Node: a Claude Code turn that finished normally no longer ends with
  "The turn did not finish" when the same step asked for the advisor
  next to a local command. The advisor request never ran, so that turn
  now ends normally.
- Node: "Stop all" now ends a session's subagents even after the turn was interrupted first, instead of only cancelling the turn.
- Node: detect when an agent moves into a linked Git worktree.
- Node: A newly started assistant session says it is the assistant from the
  start, so desktops and phones show it on the Assistant page.
- Node: a message one agent session sends another with `send_to_agent`
  reaches a working session at its next step, as a steer, instead of
  waiting for the turn to end. Pressing Stop on that session no longer
  deletes these messages. They go out as the next prompt.
- Node: after a refused join on a removed node, running `beep-node mesh
  join` again no longer fails with "this directory already belongs to a
  mesh".
- Node: a session past its compaction limit compacts as soon as its turn
  ends, so the next message no longer waits behind a compaction that starts
  only when the message is sent.
- Node: a message sent to a session that has ended opens the session
  again and goes to it, instead of failing with "session is no longer on
  the machine". This covers messages held while offline and sent later.
- Node: a skill library whose skills sit in an agent's folder, such as
  `.claude/skills` or `.cursor/skills`, now lists those skills and they can
  be installed. Before, the library showed 0 skills.
- Node: in a Claude Code session run by a node, clicking the card of a
  subagent started with the default agent opens that subagent's
  conversation. Before, the click only expanded the card's result.
- Node: cancelling a session move after the source machine had already
  stopped the session now starts it again there, instead of leaving it
  ended.
- Node: a temporary code reviewer, started by the review tool or by
  Review with agent, no longer appears in the Sessions list or in
  Home's Done today lane. Its session is removed when the review ends.
- Node: an agent that offers more than 500 models, such as flsh with several
  providers set up, shows all of them in the model picker instead of
  dropping the providers listed last.
- Node: the first Git copy of a project into a folder that already has
  files no longer fails forever with "rebuilding the git index failed" when
  a file differs from the commit. The differing file stays as a local
  change.
- Node: Claude Code sessions run through a node can ask you questions now.
  Claude Code's questions and forms from MCP servers appear in the session
  one at a time, each with its options and a Skip option.
- Node: while a question waits, words typed in the message box become the
  answer. In a multiple choice question, pick several options by typing
  their numbers, such as 1, 3.
- Linux (including WSL 1): installing Node.js for a coding agent's adapter,
  and the gh, teacli and flsh tools, no longer depends on the system `tar`.
  That `tar` fails on Ubuntu 24.04 under WSL 1, so these installs failed
  there.
- Node: Claude Code can be installed from Settings > Coding agents on a machine
  without Node.js, Windows included. Beep uses Claude Code's own installer when
  npm is missing.
- Node: on Windows, installs and updates find the npm that Beep set up in its
  own folder.
- Node: when a desktop does not run commands, the message names the "Let Beep use this computer" setting by its current name.
- Node: after you stop a turn and send a message, the message goes once the
  turn has stopped. Before, it went into the stopping turn, so the agent kept
  working and the session stayed on Stopping.
- Node: a foldable's view switches screens on the next frame after it opens
  or closes.
- Node: an Android phone with two screens, such as a foldable, shows the screen that is on in the Device tab instead of a blank view, and follows the phone as it opens or closes.

### Performance

- Node: builds compile fewer dependencies.
- Node: session lists load faster by reading known checkout folders directly.
- Node: Git sync between machines sends only the commits the other machine
  is missing, instead of the whole history for each new branch. A repository
  that grew to tens of gigabytes from repeated copies stays its normal size.
- Node: only the default branch and the branch checked out on each machine
  sync. Agent worktree branches stay on the machine that made them. A branch
  that both machines have fast-forwards while it is checked out on the
  machine that made the commits.
- Node: desktops and phones search that index, so they no longer download
  transcripts to build their own.
- Node: desktop source builds leave out unused port mapping while standalone node connectivity stays unchanged.
- Node: on Linux, the file watch skips build output and caches
  (target, node_modules, .venv, __pycache__, .next and similar) and
  linked worktrees under .worktrees. Opening the Files tab on a large
  checkout starts watching much faster and uses far fewer inotify
  watches, so the desktop no longer reports that the session
  subscription did not answer in time.
- Node: a folder is watched once however many views follow it, and
  stays watched for five minutes after the last one closes, so
  reopening a project does not set up its file watch again.
- Node: source builds compile fewer dependencies while retaining device control and Git sync.
- Node: Git sync and the branch views keep each repository open between
  reads instead of loading its pack indexes again on every scan, which uses
  less CPU and battery.

## [0.7.22] - 2026-11-17

### Performance

- Node: builds compile fewer dependencies.

## [0.7.21] - 2026-11-17

### Fixed

- Node: resumed Claude sessions recover available earlier messages from native history.

### Performance

- Node: session lists load faster by reading known checkout folders directly.

## [0.7.20] - 2026-11-17

### Added

- Node: on a Windows machine, Codex, Gemini CLI, pi, flsh, Hermes and
  OpenCode installed in a WSL distribution now run as that machine's
  agents when Windows lacks them, as Claude Code already did. They need
  their ACP adapter or npx installed inside WSL.
- Node: sessions that coding agents ran inside WSL now show in Beep's
  session lists and transcripts, under their Windows folders.
- Node: keeps a search index of the prompts and agent replies in the
  sessions of its project folders. It reads the agents' own files on that
  machine.

### Changed

- Node: desktop controllers without hosting remain mesh controllers and no longer appear as coding agent or file hosts, or as phones.
- Node: agents share Cargo build artifacts across linked worktrees.
- Node: a Windows node no longer installs or runs beep-node inside WSL.
  WSL machines added earlier stop running and can be removed from Machines.

### Fixed

- Node: an interrupted Git transfer no longer leaves half-written pack files
  in `.git`. A stalled transfer gives up after 30 seconds of silence instead
  of waiting five minutes. Git packs its objects together once many have
  arrived.
- Node: a machine with a very long system journal answers status checks
  at once, so beep_status no longer shows it as not answering.
- Node: a resumed session shows its added and removed line counts
  right away after a restart, not after its next turn ends.
- Node: file paths in a WSL session's tool calls and diffs now read as
  Windows paths, so they open.
- Node: setting up a call to a disconnected machine times out after one
  15-second wait and explains that the request was not sent.

### Performance

- Node: Git sync between machines sends only the commits the other machine
  is missing, instead of the whole history for each new branch. A repository
  that grew to tens of gigabytes from repeated copies stays its normal size.
- Node: only the default branch and the branch checked out on each machine
  sync. Agent worktree branches stay on the machine that made them. A branch
  that both machines have fast-forwards while it is checked out on the
  machine that made the commits.
- Node: desktops and phones search that index, so they no longer download
  transcripts to build their own.
- Node: desktop source builds leave out unused port mapping while standalone node connectivity stays unchanged.

## [0.7.19] - 2026-11-17

### Fixed

- Node: Linux and Windows packages build successfully for releases.

## [0.7.18] - 2026-11-17

### Added

- Node: stream supported device video using native H.264 capture, with JPEG fallback.

### Changed

- Node: Agents are instructed to use image content and the request when titling sessions, while preserving explicit titles.
- Node: when a coding agent session moves to another machine, the note the
  agent gets now names the machine it came from and the machine it runs on
  now. Before, it only named the old and new folders.
- Node: an agent on a node can now read every machine's status, logs and
  metrics and include them in a problem report, as an agent on a desktop
  can. Before, a node refused these requests from another node, so the
  beep_logs, beep_status, beep_metrics and report tools only covered that
  node. Machines still on an older node release keep refusing until they
  update.

### Fixed

- Node: delegated agents and their status appear in flsh sessions when the harness reports them.
- Node: an agent that starts a helper agent is now told to stop the helper
  with `stop_agent` once it no longer needs it. Finished helpers used to stay
  open and listed as running until the agent that started them ended.
- Node: device streaming paces frames consistently and keeps touch input responsive when video writes are blocked.
- Node: Codex sessions show the questions Codex asks while it keeps
  working, and send your answer back to it. The node updates the Codex
  adapter it installed to a version that forwards them, and reinstalls an
  installed adapter that is too old.
- Node: a Codex question that takes your own words no longer asks for them
  again as a separate "Additional answer or note" question.
- Node: a coding agent session started in a terminal outside Beep now
  shows as ended as soon as its process exits, so you can continue it in
  Beep right away. Before, it showed as running outside Beep for up to
  three minutes.

## [0.7.17] - 2026-11-17

### Added

- Node: serves port forwards to the user's desktops. A desktop can reach
  only ports on the node's own loopback, and only while the machine is
  shared with other devices.
- Node: a server that a session's command starts on a port after the
  session launched now appears in the desktop's Running tab within about a
  minute, because the node checks its sessions' ports once a minute.
- Node: reports which large file a sync waits on and how much of it has
  arrived, so desktops can show it.
- Node: When a coding session's turn ends, the node counts the lines
  added and removed in its checkout, as the Changes tab does, and sends
  them with the session so the desktop can show them beside it.

### Changed

- Node: when a coding agent session moves to another machine, the note the
  agent gets now names the machine it came from and the machine it runs on
  now. Before, it only named the old and new folders.

### Fixed

- Node: on Wi-Fi networks that rewrite DNS answers, such as some hotel
  content filters, the node could not reach any machine. Names now resolve
  through encrypted DNS first, then the network's DNS if that fails.
- Node: changes made by a session working in a linked worktree inside a
  project's .worktrees folder now reach views that follow all session
  folders. Before, those changes were dropped.
- Node: Codex sessions show the questions Codex asks while it keeps
  working, and send your answer back to it. The node updates the Codex
  adapter it installed to a version that forwards them, and reinstalls an
  installed adapter that is too old.
- Node: a Codex question that takes your own words no longer asks for them
  again as a separate "Additional answer or note" question.
- Node: a coding agent session started in a terminal outside Beep now
  shows as ended as soon as its process exits, so you can continue it in
  Beep right away. Before, it showed as running outside Beep for up to
  three minutes.
- Node: coding agent updates grant Homebrew trust only to the installed formula when required, then retry the upgrade instead of hiding the failure behind the agent updater.
- Node: image attachments no longer become conversation titles when a session has no name.

### Performance

- Node: on Linux, the file watch skips build output and caches
  (target, node_modules, .venv, __pycache__, .next and similar) and
  linked worktrees under .worktrees. Opening the Files tab on a large
  checkout starts watching much faster and uses far fewer inotify
  watches, so the desktop no longer reports that the session
  subscription did not answer in time.
- Node: a folder is watched once however many views follow it, and
  stays watched for five minutes after the last one closes, so
  reopening a project does not set up its file watch again.
- Node: source builds compile fewer dependencies while retaining device control and Git sync.
- Node: Git sync and the branch views keep each repository open between
  reads instead of loading its pack indexes again on every scan, which uses
  less CPU and battery.

## [0.7.16] - 2026-11-16

### Added

- Node: Codex fast mode and all available thinking levels.

### Changed

- Node: `beep-node mesh join` accepts the short `beepjoin3` ticket. The
  older `beepjoin2` ticket still works, but desktops no longer make it.
- Node: Beep now keeps every project it excludes from Syncthing in one `// Beep project files` block in the shared folder's ignore file, not one block per project. Old blocks merge on the next change.
- Node: session history metadata is available in pages.

### Fixed

- Node: a Claude Code turn that finished normally no longer ends with
  "The turn did not finish" when the same step asked for the advisor
  next to a local command. The advisor request never ran, so that turn
  now ends normally.
- Node: "Stop all" now ends a session's subagents even after the turn was interrupted first, instead of only cancelling the turn.
- Node: detect when an agent moves into a linked Git worktree.

## [0.7.15] - 2026-11-16

### Changed

- Node: `beep-node mesh join` with a fresh ticket brings a removed node
  back into the mesh.

### Fixed

- Node: A newly started assistant session says it is the assistant from the
  start, so desktops and phones show it on the Assistant page.
- Node: a message one agent session sends another with `send_to_agent`
  reaches a working session at its next step, as a steer, instead of
  waiting for the turn to end. Pressing Stop on that session no longer
  deletes these messages. They go out as the next prompt.
- Node: after a refused join on a removed node, running `beep-node mesh
  join` again no longer fails with "this directory already belongs to a
  mesh".
- Node: a session past its compaction limit compacts as soon as its turn
  ends, so the next message no longer waits behind a compaction that starts
  only when the message is sent.

## [0.7.14] - 2026-11-16

### Added

- Node: beep-node can replace a text file in a working folder when the
  desktop's editor saves it, keeping the file's permissions. Older nodes
  refuse this, so update the node to save edits.

### Fixed

- Node: a message sent to a session that has ended opens the session
  again and goes to it, instead of failing with "session is no longer on
  the machine". This covers messages held while offline and sent later.

## [0.7.13] - 2026-11-16

### Added

- Node: assistant chats get instructions for being the Beep assistant and
  project tools: `projects_hosts` lists Git hosts, `projects_create` creates
  a project (private repository unless asked), `projects_clone` clones a URL,
  `projects_found` lists the projects found on your machines and
  `projects_import` imports them.
- Node: the project tools need a desktop to be online. Agents that the
  assistant starts do not get them.
- Node: an assistant chat stays one after beep-node restarts. A chat moved
  to another machine keeps its title, model and thinking level.
- Node: on a Windows machine without Claude Code installed on Windows,
  the node now runs the Claude Code installed in a WSL distribution as
  that machine's Claude Code. Sessions work on the project's Windows
  folder, seen from WSL under `/mnt/`. The machine's Claude Code sign-in
  is passed into WSL, and Beep tools work there. The WSL distribution no
  longer needs to be added as a separate machine.
- Node: with a Meshy API key saved, coding agents can animate, retexture,
  remesh, convert, resize, UV unwrap, split and prepare 3D models for
  printing, and make reliefs and Meshy images.

### Fixed

- Node: a skill library whose skills sit in an agent's folder, such as
  `.claude/skills` or `.cursor/skills`, now lists those skills and they can
  be installed. Before, the library showed 0 skills.
- Node: in a Claude Code session run by a node, clicking the card of a
  subagent started with the default agent opens that subagent's
  conversation. Before, the click only expanded the card's result.

## [0.7.12] - 2026-11-15

### Added

- Node: moving a session reports to the desktop when the project folder on
  the source machine has uncommitted edits. Those edits stay on the source
  machine. Only the session and the worktrees it made move.

### Changed

- Node: moving a session no longer waits for every file of the project.
  The target waits until its checkout is at the same commit as the
  source's.
- Node: the worktrees a session created move with it, including their
  branch, commits and uncommitted changes. Other worktrees stay where
  they are. The source keeps its copy of a moved worktree, detached from
  the branch.

### Fixed

- Node: cancelling a session move after the source machine had already
  stopped the session now starts it again there, instead of leaving it
  ended.

## [0.7.11] - 2026-11-15

### Added

- Node: a session's plan steps carry when they started and ended, so the
  apps can show each step's subagents.

### Changed

- Node: a Claude Code session shows its task list as the session's plan
  again. Claude Code had its task tools off on recent models.

### Fixed

- Node: a temporary code reviewer, started by the review tool or by
  Review with agent, no longer appears in the Sessions list or in
  Home's Done today lane. Its session is removed when the review ends.
- Node: an agent that offers more than 500 models, such as flsh with several
  providers set up, shows all of them in the model picker instead of
  dropping the providers listed last.

## [0.7.10] - 2026-11-15

### Changed

- Node: with Project sync on, adds the Syncthing ignore rule for each
  project in one of its shares unless the project chose Syncthing.
- Node: a node gives a problem report its whole log for the chosen period,
  instead of the newest 1 MiB.
- Node: a problem report can be up to 95 MiB, up from 5 MiB, and a large
  one gets more time to upload.

### Fixed

- Node: the first Git copy of a project into a folder that already has
  files no longer fails forever with "rebuilding the git index failed" when
  a file differs from the commit. The differing file stays as a local
  change.

## [0.7.9] - 2026-11-15

### Added

- Node: Claude Code can run directly on the `claude` CLI instead of the npm
  ACP adapter, when its harness is set to Direct. Prompts, streamed text and
  thinking, tool calls, tool permission prompts, plan approval, Claude's
  questions (shown as forms when the app supports them), model and mode
  changes, stopping a turn, and resuming a session with its history all work.
  Claude Code also runs on a machine that has its CLI but neither its ACP
  adapter nor Node.js/npx, through the node's own Direct driver.

## [0.7.8] - 2026-11-15

### Added

- Node: coding agents can rig a textured humanoid 3D model so it can be animated, optionally remeshing it and setting its height. The `model_3d` tool's new `rig` action needs a saved Meshy API key, takes a GLB from the session folder or an HTTP(S) URL, and saves the rigged GLB in the session's working folder.
- Node: a Mac node lists the iPhones and iPads plugged into it, so they
  appear in the Device tab and to agents. The screen, app installs and
  app launches work as on the desktop. Taps, typing and buttons are not
  available yet.

### Changed

- Node: the Beep tools for coding agents now have one tool per action, such as `list_machines`, `remote_run`, `remote_run_status`, `send_files`, `start_agent`, `device_tap`, `beep_logs`, `generate_image`, `generate_3d`, `rig_3d` and `list_models`. Each tool takes only its own arguments, so agents mix up arguments less often.
- Node: the `plugins` tool is removed, so coding agents can no longer list, create or call Beep plugins.

### Fixed

- Node: Claude Code sessions run through a node can ask you questions now.
  Claude Code's questions and forms from MCP servers appear in the session
  one at a time, each with its options and a Skip option.
- Node: while a question waits, words typed in the message box become the
  answer. In a multiple choice question, pick several options by typing
  their numbers, such as 1, 3.

## [0.7.7] - 2026-11-15

### Changed

- beep-node: the log says where a failed incoming connection came from:
  its address, or its endpoint id when it came through a relay. Warnings
  for an incoming connection name its protocol and machine.

## [0.7.6] - 2026-11-15

### Added

- Windows: the node runs the WSL machines it added only while Beep may use
  the computer. It leaves one alone when another Beep on the PC already
  runs it. If you stop WSL, for example with `wsl --shutdown`, the node
  waits until the machine is turned on again or the node restarts. A
  distribution removed from WSL is forgotten.
- WSL: a node running in WSL is named after its distribution and the
  Windows PC, such as Ubuntu on gpu-box.

### Fixed

- Linux (including WSL 1): installing Node.js for a coding agent's adapter,
  and the gh, teacli and flsh tools, no longer depends on the system `tar`.
  That `tar` fails on Ubuntu 24.04 under WSL 1, so these installs failed
  there.
- Node: Claude Code can be installed from Settings > Coding agents on a machine
  without Node.js, Windows included. Beep uses Claude Code's own installer when
  npm is missing.
- Node: on Windows, installs and updates find the npm that Beep set up in its
  own folder.
- Node: when a desktop does not run commands, the message names the "Let Beep use this computer" setting by its current name.

## [0.7.5] - 2026-11-14

### Added

- Node: when an agent sends files to another machine, the sending node reports
  how many bytes the receiving machine has fetched. The agent session shows
  this as progress on the running `files` tool call, updated about once a
  second.

### Fixed

- Node: after you stop a turn and send a message, the message goes once the
  turn has stopped. Before, it went into the stopping turn, so the agent kept
  working and the session stayed on Stopping.

## [0.7.4] - 2026-11-14

### Added

- Node: agents read a device's newest log lines with the `device` tool's
  `logs` action: logcat for Android phones and emulators, the last five
  minutes of an iOS simulator's log, with an optional filter and line count.
- Node: the `device` tool's `ui` action lists what the screen shows, each
  element's label, id and where to tap it, for Android devices and iOS
  simulators.
- Node: the `device` tool installs an APK or `.app` already on the device's
  machine (`install`), starts an app or opens a link (`launch`), and stops an
  Android app and clears its data (`reset`).

## [0.7.3] - 2026-11-14

### Added

- Node: desktops can follow the machine's phones and hear when one connects.

### Fixed

- Node: a foldable's view switches screens on the next frame after it opens
  or closes.

## [0.7.2] - 2026-11-14

### Fixed

- Node: an Android phone with two screens, such as a foldable, shows the screen that is on in the Device tab instead of a blank view, and follows the phone as it opens or closes.

## [0.7.1] - 2026-11-14

### Added

- Node: when a coding agent sends a Beep problem report, the approval
  offers "Send and open issue". It also opens a public GitHub issue
  with your signed-in `gh` account. The issue carries the description,
  the report reference and the versions, but no logs. The agent gets
  the issue link back.
- Node: coding agents read Beep's status and logs first, and offer a
  problem report when Beep itself fails.
- Node: an Android phone connected to the machine over adb, by USB or
  wireless debugging once debugging is allowed on the phone, is listed with
  the machine's devices. The Device tab and agents' `device` tool show its
  screen and tap, swipe, type and press keys on it. A phone cannot be booted
  or shut down from Beep.
- Node: the machine tells desktops when adb sees a phone or emulator connect
  or disconnect, so the device list updates without waiting for a refresh.

## [0.7.0] - 2026-11-14

### Added

- Node: agents on every machine get a `plugins` tool. On a machine without
  the Beep desktop, the call goes to an online desktop in the mesh. It fails
  with a clear message when no desktop is online.

### Changed

- Node: running session processes report the process that started them and a longer command line, so the desktop can group them and show the command inside an agent's shell wrapper.

## [0.6.33] - 2026-11-14

### Changed

- beep-node: A session's temporary attachments are deleted one day after
  the session ends, unless the session runs again.
- beep-node: Any attachment, including files dropped on a new agent's
  prompt into a project's `.beep/uploads` folder, is deleted after three
  days without being read or written.

## [0.6.32] - 2026-11-14

### Added

- Node: a session remembers the worktrees it created, both the one Beep
  made when it started and the ones the agent added with
  `git worktree add`. The list survives node restarts and goes with the
  session when it moves to another machine.

## [0.6.31] - 2026-11-14

### Added

- Node: an agent can start another agent in the background. The
  background agent is deleted when the agent that started it closes. It
  does not show on the project page.

### Changed

- Node: a session moved to this machine resumes in the project folder,
  and the node no longer makes a worktree for it. Committed branches
  arrive through Git. Uncommitted work in a worktree stays on the
  machine it was on.
- Node: a coding agent sign-in started from another machine now writes a
  line to the node's log at each step: started, link offered, code
  received, and how it ended. The log never holds the link, the code or
  the agent's output.

### Fixed

- Node: agents working in a worktree name files by their full path from the session folder, so links in their replies open in the file pane.

### Performance

- Node: a project's branch list and each branch's upstream, ahead and
  behind counts are read directly from Git instead of starting a Git process
  for every branch whenever refs change. Branches refresh faster and use less
  battery.

## [0.6.30] - 2026-11-14

### Changed

- beep-node: agent sessions always run in the project folder, which is
  the repository's main checkout. A session asked to work in a worktree
  runs in the project and is told to work in that worktree. A session
  may use several worktrees and branches. Once its work merges, the
  session is told to remove every worktree it created.

### Fixed

- beep-node: a session whose worktree was removed resumes in its project
  folder after beep-node restarts, instead of failing to resume.
- Node: a session goes on with the model it last ran on when it is
  taken over again after the node restarted, or after the node stopped
  without a clean shutdown, instead of the agent's default model.

## [0.6.29] - 2026-11-14

### Added

- Node: a session keeps the emulator or simulator its agent last used with the `device` tool, also across a node restart.
- Node: `agent list` takes a project name or `all` and shows every running
  agent on every machine, not only the ones you started. Agents in the same
  project can find each other whatever harness they run.
- Node: `agent send` messages any agent from that list. The receiver gets the
  message as a new turn and can reply with `agent send`. An agent takes at
  most five messages from other agents between two messages from you, so
  agents cannot keep each other talking.

### Changed

- Node: agents are told how to install and start an app on an emulator or
  simulator, to reuse a device that is already on, and not to shut down one
  the user may be using.

### Performance

- Node: a synced Git project checks only the branches that moved
  when another machine announces its branches, instead of running Git
  for every branch.
- Node: a file or Git view whose read keeps failing retries less
  often instead of up to four times a second.
- Node: checking whether a path lies in a session's worktrees runs
  Git again only after worktrees are added or removed.
- Node: idle agent sessions share one process list read about once
  a minute instead of each reading its own.
- Node: Git sync and the project and session views read branches,
  commits and repository folders directly instead of starting a Git
  process for each question, which uses less battery.

## [0.6.28] - 2026-11-14

### Added

- Node: tells the desktops when a review agent has handed in its review.

### Fixed

- Node: Claude sign-in detection on macOS now follows Claude's auth status instead of treating leftover Keychain entries as a sign-in.

## [0.6.27] - 2026-11-14

### Added

- Node: ACP v2 support is back but off by default; set BEEP_ACP_VERSION=2 in
  an agent's environment to try it (it falls back to v1 when the agent only
  speaks v1). Agents with v2 now accept the Beep MCP server instead of failing
  to start.

### Fixed

- Node: an agent's message is no longer cut in two when a background
  subagent calls a tool while the message is being written.

## [0.6.26] - 2026-11-13

### Fixed

- Node: Claude Code and Codex chats start again. The ACP v2 support added
  in the previous release made them fail with "data did not match any
  variant of untagged enum McpServer", so it was rolled back to ACP v1.

### Performance

- Node: reduced background work when agent sessions update.

## [0.6.25] - 2026-11-13

### Added

- Node: prefer ACP v2 for agents, fall back to v1 when an agent selects it, and allow `BEEP_ACP_VERSION=1` in the harness environment to select v1.

### Fixed

- Node: avoid duplicate ACP v2 subagent steps, keep idle sessions inactive after failed compaction, and retain model, effort and mode controls after incomplete configuration replies.
- Node: interruption notices appear as status instead of becoming part of the next user prompt.

## [0.6.24] - 2026-11-13

### Changed

- Node: child agent completions no longer send notifications; results still reach the parent agent.

### Fixed

- Node: recovery instructions appear as Beep context, and session titles survive a node restart.
- Node: image prompts sent while a resumed agent starts no longer need to be retried.
- Node: When an API key is saved or removed while a coding agent runs, the agent now sees the image, video, speech, model_3d and decision tools appear or go away without starting a new session.
- Node: a folder that becomes a Git repository while it is being watched shows
  its Git state and later commits.
- Node: a project whose handover to Syncthing fails is retried instead of
  disappearing from sync.
- Node: after a project is handed to Syncthing, files Syncthing changed are
  not treated as local edits or deletions when Beep sync resumes.
- Node: with four devices attached, a fifth detaches the least recently used
  one, and shutting a device down by name or id detaches its viewer.
- Node: prompts sent while answering an agent's question count against the
  queue limit.
- Node: an alert is no longer skipped when many arrive at once.
- Node: a change in flsh credits is announced to connected apps.
- Node: worktrees are listed correctly when Git runs in another language.
- Node: the flsh update notice names version 0.2.9.
- Node: on Windows, the machine reports its real memory.
- Node: a host name longer than 64 bytes is shortened instead of shown as
  "Machine".
- Node: watching many folders no longer interrupts the connection to the
  desktop.

## [0.6.23] - 2026-11-13

### Added

- Node: The `model_3d` generate action takes `polycount`, the most faces the model may have, for Meshy and Tripo. A lower count gives a smaller file that loads faster. Credits charged stay the same. Other provider options pass through to Meshy or Tripo.

### Fixed

- Node: The media tools (image, video, speech, model_3d, decision) now send every argument they accept to the provider. An unknown argument, a wrong type, or an argument that belongs to another action is refused with a message naming it. Before, asking Meshy for a low-poly model returned a full-detail one.
- Node: Background commands honor their timeout, file sync rejects unsupported paths and destinations, and MCP tools reject invalid or irrelevant arguments.

## [0.6.22] - 2026-11-13

### Fixed

- Node: automatic session titles are shorter and no longer show internal tags.
- Node: attachments no longer have per-file or total size quotas.

## [0.6.21] - 2026-11-13

### Added

- Node: skill libraries. A node clones each library at the commit the desktop
  picked, then installs the chosen skills into the agents' skills folders and
  into project checkouts. Project skills kept out of Git are listed in
  .git/info/exclude. Unpicked skills are removed. A skill you edited, or one of
  the same name you made, is never overwritten or deleted, and skill sync
  leaves library skills out.
- Node: update matching Git fetch and push URLs after a repository is renamed, including when reconnecting.
- Node: subagent lists show the model when it is known.

### Changed

- Node: Agents see the media tools grouped by kind (`image`, `video`, `speech`, `model_3d`) instead of one tool per operation. Each group has a `models` action that lists the models your providers offer right now, optionally filtered by provider or name. `decision` is unchanged.

### Fixed

- Node: `beep-node update` and `update --now` restart the node on the installed version when it is already the newest release but the running node is older, instead of reporting it as up to date. `--now` restarts at once; otherwise the restart waits until agent sessions finish their turns. `update --check` reports that the node still runs the older version.
- Node: uploaded attachments in project folders no longer appear as files made by the agent.
- Node: listing sessions while a session updated could stop the node, so desktops and phones could no longer reach it.
- Node: flsh installs and updates on Windows x86_64 using the published Windows executable and checksum.

## [0.6.20] - 2026-11-13

### Added

- Node: tells the desktop whether a session's checkout is an Android or iOS
  app, from its project files, so the Device tab shows only for those.
- Node: with an API key saved in Settings, every coding agent (Claude Code,
  Codex, flsh) gets Beep MCP tools for images, video, speech, transcription,
  3D models and decisions. The node runs them with the key, which never
  reaches the agent, and saves what they make in the session's folder.
- Node: coding agents get a `device` tool to list Android emulators and iOS
  simulators on every machine, boot, show or shut one down, take
  screenshots, and tap, swipe, type and press keys and buttons on it, so
  they can test the apps they build. Another machine's devices are reached
  only while that machine is lent to other devices.

### Changed

- Node: coding agents get the Beep tools as a few grouped tools (machines,
  run, files, device, agent, review, ask_user, beep) that take an action,
  using about half the context. Run and files only appear when there is
  another machine.

### Fixed

- beep-node: sync progress counts bytes as a file arrives, so a large file
  no longer sits at 0% until it is done.

## [0.6.19] - 2026-11-13

### Changed

- Node: an agent that takes no images gets a message's text without them, rather
  than the message being refused.

## [0.6.18] - 2026-11-13

### Fixed

- beep-node: sync can start over in a project folder that was replaced, scanning
  it from nothing so nothing is deleted on other machines.

## [0.6.17] - 2026-11-13

### Added

- Node: API keys saved in Settings reach flsh and other processes as env
  vars, such as `MESHY_API_KEY` and `ELEVENLABS_API_KEY`.
- Node: serves its Android emulators and iOS simulators to desktops, live,
  with touch, typing, buttons and rotation. iOS simulators need
  idb-companion (`brew install meta/fb/idb-companion`).

## [0.6.16] - 2026-11-13

### Fixed

- beep-node: problem reports from builds without a configured server go to the
  report receiver instead of the product website.

## [0.6.15] - 2026-11-12

### Added

- Node: installs Node.js into its own folder without an admin password, and
  Git with Homebrew or the Xcode tools on macOS or winget on Windows, when a
  desktop asks during setup.

### Changed

- Node: resuming a Claude Code session whose folder was deleted names that
  folder and says to recreate it.

## [0.6.14] - 2026-11-12

### Added

- Node: serves audio files to the desktop's agent pane, so they play there.

### Fixed

- Node: images a Claude Code subagent took load in its parent session's log
  after the node restarts, instead of staying empty tiles.

## [0.6.13] - 2026-11-12

### Changed

- Node: agents learn that file paths relative to their folder open in the
  desktop's file pane at the line given, and that videos, 3D models and the
  files they write show there too.

### Performance

- Node: desktops and phones fetch media files from chats over iroh-blobs, so
  an unchanged file is not sent again.

## [0.6.12] - 2026-11-12

### Changed

- Desktop: an agent on another machine can send files to a desktop instead of
  being refused.

### Performance

- Node: runs git less often while agents work: a git command no longer makes
  it rewatch every folder and read them all again, file sync reads the
  checked-out commit once per change, and a folder's file list waits longer
  between reads while it stays the same.

## [0.6.11] - 2026-11-12

### Changed

- Node: coding agent skills sync only after a desktop turns skill sync on.

## [0.6.10] - 2026-11-12

### Fixed

- macOS: beep-node starts again after updating itself, instead of staying
  stopped because launchd refused the replaced binary.
- Plan usage shows the weekly limits of single models, such as the Fable only week, next to Opus and Sonnet.
- beep-node: a session resumed after the node restarts goes back to the model
  it ran on, not the agent's default.

### Performance

- Node: an idle node starts far fewer background processes. The machine's
  tool and sign-in check runs once for every status connection and for
  `list_machines`, path checks no longer run `git` for each removed
  worktree, and idle session process and open-file checks run less often.
- The search for checkouts skips media, app and cache folders such as Pictures, Music, Movies and Library, so it is quicker and macOS does not ask for photo or music access.

## [0.6.9] - 2026-11-12

### Changed

- Node: sessions from other machines are no longer copied in the
  background. A session is copied when you continue it on another machine,
  and both machines must be online. Copies left from earlier versions are
  deleted on start. Versions of a session that lost to another machine's
  are kept on disk.

## [0.6.8] - 2026-11-12

### Performance

- Node: background session copying reads its cache once per pass, stops
  trying sessions once the cache is full, and skips passes while nothing
  changed, instead of rescanning the cache for every session it skips.

## [0.6.7] - 2026-11-12

### Changed

- Node: a Claude Code turn that was cut off reads as an "Interrupted" note instead of a message from you.
- Node: an update from Beep waits up to 30 minutes, instead of 2, for running agent turns to finish before it restarts the node.

### Fixed

- Node: a subagent's Beep tool calls read by their title, such as "Run on <machine>: <command>", instead of the raw tool name.

## [0.6.6] - 2026-11-12

### Fixed

- Node: on a flaky network the node no longer climbs to several cores of CPU and gigabytes of memory; the networking library kept retrying the same connection paths in a queue that never stopped growing.

### Performance

- Node: a project that cannot sync on a machine (uncommitted changes, or
  ahead of the others) no longer keeps machines busy retrying; they wait
  until it changes.
- Node: synced files under 16 KB are no longer copied into the sync database, which kept it large and held much of it in memory.

## [0.6.5] - 2026-11-12

### Changed

- Node: agents name machines without apostrophes or symbols, so
  "Alex's Mac Studio" is `alexs-mac-studio` instead of `alex's-mac-studio`.

### Fixed

- Node: a connection to a machine that stops answering is dropped and dialed again after about 15 seconds instead of 30.
- Node: on a laptop that sleeps, the node reconnects to the other machines within seconds of waking instead of up to a minute later.

### Performance

- Node: looking up one session started outside Beep reads only that session's file instead of every Claude Code transcript on the machine, and several are answered in one request.
- Node: lookups that older desktops keep live wait longer between reads when nothing changed, so an older desktop no longer keeps a node busy.
- Node: a request that ends well within a second no longer writes four lines to the log; only slow, failed or dropped requests are logged.

## [0.6.4] - 2026-11-11

### Performance

- Node: listing the checkouts sessions worked in reads each checkout with git
  only after a commit, branch switch or remote change in it, skips git for
  folders outside any checkout, and shares one listing between requests that
  arrive together. A desktop up to 0.8.3 that keeps this list open gets it at
  most once a minute instead of after every session update.

## [0.6.3] - 2026-11-11

### Added

- Node: a desktop can close a session running in a terminal so it continues
  in Beep. The node ends only the process it found running that session,
  with SIGTERM on Linux and macOS; on Windows the process is ended at once.

### Performance

- Node: checks of which process holds a Codex or flsh session's file are
  shared by every list and open session view, kept until the file is written
  or its process exits, and run for many files at once. Finding Claude Code
  sessions reuses the node's process list and reads each process's folder
  once. This cuts the `lsof` and `ps` processes started on macOS.

## [0.6.2] - 2026-11-11

### Fixed

- Node: Codex installed with its own installer shows its updates and
  updates with `codex update`.

## [0.6.1] - 2026-11-11

### Performance

- Node: while a Claude Code, Codex or flsh session runs outside Beep,
  the lists of such sessions are read again at most every 2 seconds instead
  of 4 times a second each, so the machine scans its agents' files far less.

## [0.6.0] - 2026-11-11

### Added

- Release pages include versioned release notes.
- The node metrics log counts started programs, file watch events, sync scans, topic changes, snapshot reads and state file writes.

### Changed

- Node: flsh models get readable names, such as "DeepSeek V4.1 Flash 1017"
  for `openrouter:deepseek/deepseek-v4.1-flash-1017`, with the provider
  reported apart from the name.

### Fixed

- Node: listing one agent's models no longer waits for another agent's
  slow listing, so Hermes and flsh answer the start form promptly.
- Node: Stop ends only the main agent's turn. Its subagents, background
  commands and the agents it started keep running, and the session shows
  as working until they finish.
- Node: a steering message reaches the agent at its next step while
  background commands and subagents run, instead of waiting for them.
- Node: a Claude Code skill that runs in its own subagent shows as
  "Skill: <name> (subagent)" in the session log, so its steps no longer
  look like a plain skill load. Loading an ordinary skill stays a normal step.
- A session whose turn ended while its subagents still run reports them, so
  apps show it as working; node restarts and session moves wait for them.
- The "turn finished" notification waits until the session's subagents end
  too, or until they send nothing for 30 minutes. Questions still notify at once.
- Node: a session's log keeps Beep's whole agent brief as context instead of cutting off its last sentences.
- Node: a project waiting on Git keeps its warning instead of flickering between scanning, synced and failed on every scan.
- Node: the worktree menu leaves out worktrees of other machines listed in a synced `.git` folder, and sessions keep their folder when an agent runs a command on another machine.
- Node: a session whose background subagent finished, or whose turn was stopped mid-subagent, stops showing as working and sends its "turn finished" notification right away.
- Node: more session views can stay open across desktop windows and phones at once (128 instead of 32); idle views drop their cached transcript when memory runs short.
- Node: closing a session stops dev servers its commands left running, even when a wrapper started them and exited at once.
- Node: Git branch and history views refresh for a folder that became a repository, or whose Git lookup failed once, after its next file change.
- Node: a node started with its own `--dir` keeps its session presence file in that folder, so it no longer replaces or removes the installed node's.
- Node: an action from a newer desktop or phone that this node cannot read
  yet gets an error back, instead of dropping every live view on that link.
- Node: Stop all also stops the background commands and subagents of agents
  the session started on other machines, not only their turns.
- Node: a Claude Code transcript replaced by a new file is always read again
  in full, even when its size and time match the old one.
- Node: after a sleep or a Wi-Fi drop, mesh links to other machines are
  dialed again at once.

### Performance

- The node uses less CPU while agents work: live views of sessions, processes, terminals and folders refresh at most a few times a second, and one session's view no longer lists every session.
- On macOS, idle agent sessions no longer run `ps` every second when no app shows their processes.
- Git branch, history and upstream views refresh only when Git refs, the index or settings change, not on every file save or Git object write.
- Builds and checkouts in synced projects no longer flood listings with one change signal per file.
- Streaming agent sessions open in an app cost the node less CPU: each update encodes only new or changed transcript entries.
- Node: an idle machine wakes far less often. Mesh links ping every 5
  seconds instead of 3, the health check runs every 15 seconds instead of 5,
  the timer lag probe runs with the minute's metrics instead of every second,
  and machine reports, the CI watch, skill checks, session copies and mesh
  settings run only when something changed or much less often.
- Node: a mesh link rides out a network drop of up to 30 seconds instead of
  reconnecting after 10, and a machine that stays offline is dialed about twice
  a minute instead of every 12 seconds. One that comes back is reached at once.
- Node: conversations open faster. A newly opened session sends its newest
  page first, a Claude Code transcript parses only the lines added since the
  last read, its subagents' files are read again only when they change, and a
  followed session looks up its file once and its processes only when they
  may have changed.
- Node: following a Claude Code session started outside Beep takes far less
  CPU: about 1% of a core instead of 17 to 50% for a session writing 20 lines
  a second. Each update parses only the newly written lines
  for the session's title and last prompt, reads only the entries the app
  does not already hold, reads the process list at most every 10 seconds
  when no process runs the session, and waits 200 ms to batch writes. Chats
  Beep runs still update at once.
- Node: following a Claude Code session lists its project folder only when a
  file comes or goes there, not on every update.

