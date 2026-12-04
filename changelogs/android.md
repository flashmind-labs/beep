# Android changelog

Earlier releases predate this changelog.

## [0.4.0] - 2026-12-04

### Added

- Android: View and edit user MCP entries in Codex and Claude Code settings, and copy them to the same harness on other machines.
- Android: Discuss with agent prefills an editable prompt about an issue or pull request.
- Android: a project's card on the Projects page lists its running
  sessions, up to three. Each shows its title, its state and what it
  does now: the current step while it works, or the first line of its
  last reply once it stops. Open a row to open its session.
- Android: Home's Board tab has a Lanes / Projects switch. Projects
  lists each project that has open sessions, with a row per session
  saying where it runs and what it does. The choice is remembered.
- Android: Home's PRs and issues tab can be kept to This week or to one day. The
  arrows step back and forward a day at a time.
- Android: when a coding agent's turn fails, its error card offers
  "Retry with another model". The model picker opens, and the model you
  pick runs the failed prompt again, without retyping it.
- Android: the Assistant's list shows each chat's threads under it, and an
  assistant chat's menu has "New thread" to start one.
- Android: the Assistant's list keeps a chat and its threads after they
  ended, also once their machine's Beep restarted. A chat's ended threads
  sit under an "Ended" fold of its own.
- Android: a thread started as a persona shows the persona's name, with its
  colour dot, on its row in the chat's thread list and in the thread's header.
- Android: Home's Review deck displays checkout line additions and deletions, a Close button, and an inline quick-reply field to message idle sessions.
- Android: selected skills from Git libraries update automatically each day.
- Android: choose the flsh OpenRouter stream idle timeout in coding-agent settings. The default is 300 seconds.
- Android: SVG and PDF downloads from HTML previews save on this device and open in a new Beep tab.
- Android: pick thinking levels (Low, Medium, High, Extra high, Max; filtered per model when reported) when starting or switching models on Antigravity sessions.
- Android: Switch to an existing local branch from the project Git panel.
- Android: Open linked Beep sessions directly from chat messages (`beep://session/<id>` or `beep://session/<id>@<machine>`, plus inline code spans matching known session IDs), with a Copy link item in the session menu.
- Android: Added a System theme switch in Settings, Appearance to switch between your dark and light skins with the system appearance.
- Android: Antigravity subagents appear in chat and in the Subagents panel with their status and transcript.
- Added native Android rendering for fenced openui blocks in agent chat replies with interactive components.
- Android: A chat lists its routines above the message field, with the next run time and a Cancel button.
- Android: select text in an agent reply and tap Quote to append it as a Markdown blockquote in the session message input.

### Changed

- Android: agent PR reviews run in the existing checkout without creating a worktree.
- Android: Continue opens the session that created a pull request when Beep can find it. Otherwise, Work on PR starts a new session.
- Android: Home's PRs and issues tab shows one card per repository in place of
  the two long columns: the repository's name, its counts and its button, then
  its pull requests and issues. A card with many items scrolls them. The sort
  menu orders the cards and the rows in them.
- Android: The Projects page lists the projects with open sessions on top, a row
  per session with where it runs and what it does. A project's own card no
  longer lists its sessions.
- Android: The rows of Home's Projects view no longer have a Close button, so
  each row's time stays in place.
- Android: Home's board opens on Review. It shows the idle session in hand
  with Open, Close, Back and Next, then the running sessions, then every
  idle session by time. A Review / Lanes switch brings the lanes back.
- Android: Home's machines strip no longer ends with "Add a machine". It
  stays on the Machines tab.
- Android: repository owner and visibility now appear in separate labeled groups when creating a project.
- Android: The agent chat scroll-to-bottom button is larger, easier to see, and clearly labeled.
- Android: Light skins (`Light`, `Solarized`, `macOS`, `Warm`) use crisp light card fills, subtle top-edge highlights, and softer shadows.
- Android: the usage pill now shows Antigravity's and OpenRouter's icons instead of text labels.
- Android: usage has separate date, project, spend and token columns. Session totals with an unknown daily split appear in a historical table.
- Android: Gemini CLI is no longer listed under agent accounts or in
  agent pickers. Antigravity replaces it.
- Android: assistant chats stay in creation order when chats or threads receive updates.
- Android: expand or collapse all Git panel sections with one control.
- Android: Moved coding agent configuration into tabs on the Agents settings page and updated account cards with semantic status dots.
- Android: Replaced circular progress spinners with a calm Neural Spark dot-matrix indicator and added an inline 7x7 dot-matrix next to live thinking and activity lines.
- Prompt fields on phones use the keyboard's autocorrect, capitals and spellcheck.
- Android issues and pull requests follow changes to the project's Git remote automatically.
- Android: The Agents tab no longer repeats the harness name beside the icon on each row, so repository, worktree and machine names fit on narrow screens.
- Android: Files attached to an agent chat upload as soon as you add them, in one transfer that resumes after a lost connection.
- Android: Edge swipe-back responds to quick flicks, can be caught mid-settle, and ignores extra fingers, while tapped buttons and rows no longer leave hover highlights behind (#1328).
- Rendered subagent inline summary outputs as formatted Markdown on Android.
- Android: project issue numbers appear beneath the title with the issue details.
- Settings > General on Android is grouped into Notifications, Sessions and Help sections.

### Fixed

- Phone: Agent accounts no longer offers a Claude Code sign-in the phone
  cannot run; it offers Paste a token instead.
- Android: Search finds conversations across your history.
- Android: copy each prompt's final reply without covering its timestamp.
- Android: session spend updates during a turn and includes known costs when some calls have no price.
- Android: shows the Codex question above its answer choices.
- Android: on networks that block DNS over TLS, lookups now use encrypted
  DNS over HTTPS instead of the network's own DNS. A name that public DNS
  says does not exist is no longer answered by the network's DNS, which some
  hotel and filtering networks rewrite.
- Android: resumed Codex sessions use the selected model from the start, avoiding a misleading model mismatch warning.
- Android: a file linked in an Assistant chat opens over the screen: pictures show, audio and video play, text files show their text.
- Android: reopening a conversation now shows the latest message.
- Android: Claude conversations retain their scrollback after compaction and restart. Expand a compaction summary to read it.
- Android: install a skill from a library with a top-level `SKILL.md`.
- Android: assistant usage includes billed OpenRouter costs across models and keeps each machine's share when a chat moves.
- Android: resuming an older flsh conversation no longer counts its lifetime cost as spending today.
- Android: Search ranks projects with more path matches higher.
- Android: external links in HTML previews open in the system browser.
- Android: drafts and placeholders display correctly when switching between projects' new conversations.
- Android: repeated taps on timestamps or between messages no longer select conversation text.
- Android: show Antigravity's five-hour quotas alongside its weekly quotas when reported.
- Android: Delivered messages no longer reappear as sending in the chat queue.
- Android: Antigravity sessions start and resume with saved instructions.
- Android: attachments in the first message of a new Assistant or project chat use the machine cache, leaving project folders untouched.
- Android: Pi models show their provider beside the model name.
- Android: saved instructions now work with Pi and agents without system-prompt support.
- Android: a question you answered leaves "Needs you" on Home at once,
  where it could stay for up to a minute.
- Android: after a restart, the sessions of a machine that is still
  connecting stay on Home until it answers, where they used to disappear.
- Android: a deleted session does not come back in Home or the session lists
  while its machine is being listed.
- Android: typing a folder path in Import a project's Clone into field now clones into that folder instead of appending `<org>/<repo>`, checks Syncthing for it, and offers Default to return to the machine's projects folder.
- The model picker on phones shows icons only in the harness rail instead of cut-off names.
- Machines on phones wrap their harness chips and details instead of running off the screen.
- Machine cards on Home, sync conflict buttons and the Start screen's All sessions button fit on phones instead of being cut off.
- The floating new-agent button no longer covers the last row of a list on phones.
- Long conversations open at the latest message at once on Android and read earlier messages as you scroll up, instead of loading the whole history first.
- Scrolling up while a conversation loads no longer snaps back to the end, and a conversation keeps its place when the window is hidden and shown.
- Android: Antigravity and Hermes sessions hide the composer mode pill while in their starting full-access mode, showing it only after switching to Plan, Accept edits or another mode.
- Opening Home's PRs and issues tab with many authored pull requests no longer freezes the Android app while looking up sessions.
- Android: clicking a child agent that is gone no longer shows "That agent's session is no longer on its machine." on another session you switched to.
- Android: one slow request to a machine no longer drops every open session and status stream to it while the connection is still delivering data.
- Android: a session view whose machine stopped sending updates now reconnects after 35 seconds.
- Android: sending a message to an ended agent session no longer leaves the conversation stuck on the previous error card and queued banner after the agent resumes.
- Android: New and short conversations now display at the top of the screen again instead of sitting at the bottom, while long conversations still stay anchored at the latest message while older history loads.
- Android: Tapping the terminal opens the soft keyboard without the key bar jumping under your finger, and dragging scrolls without opening the keyboard.
- Android: Reopening a session you had just resumed no longer gets stuck on "Starting the agent..." with an empty transcript (#1318).
- Android: Large sessions open from the local cache instead of reloading the full history each time (#1318).
- Android: A message that resumes an ended session after compaction no longer stays stuck in the queue bar (#1318).
- Android: Reopening a session evicted from memory now reloads its saved transcript and cursor so it shows current messages immediately and streams only new updates, and a failed stop no longer leaves the stop button stuck (#1320).
- Android: Pressing `continue` repeatedly on an ended session replaces the failed resume row in the queue bar instead of stacking duplicates (#1321).
- Android: Tapping a subagent row, the "Waiting for subagents" line, or a Subagents tab entry now opens its conversation instead of doing nothing or showing a blank view.
- Android: artifacts written by harnesses that emit `[diff]` output or `write_file`/`edit_file` calls (such as Antigravity) now show in the Artifacts tab, and tapping their chat links opens them there.
- Android: open HTML previews refresh after an agent edits the file, even when its size stays the same.
- Android: In coding agent sessions, the live status row below a reply no longer shows a finished thinking summary in place of the current session status, such as "Compacting the conversation" or "Stopping".
- Android: new agent launches keep their account and attachments when navigating.
- Android: Stop All restores queued messages to the correct session and finishes after navigation.
- Android: queued machine list refreshes run as requested.
- Android: detached terminals stay detached.
- Android: Open on GitHub and Open on Forgejo now open the pull request in your browser.
- Android: conversations load earlier messages automatically, including when recent messages fit on screen.
- Android: Files and Changes follow the active worktree and show the correct branch in the picker.
- Android: Files and Changes follow a Flashmind session’s worktree again after
  a node restart.
- Usage totals and plan limits now update automatically on Android as tools run, turns finish and plans refresh, instead of only when opening the usage popover.
- Android: Coding agent sessions stay Working while their subagents or linked child agents still run, instead of showing Idle early.
- Android: Queued steer messages with attached images can now be removed and edited.
- Android: Removing or editing a queued steer message updates the queue immediately on click.
- Android: Keep five-hour plan usage readings on one line inside the top usage pill and prevent the Home title from truncating on phones.
- Android: Show the highest longer-window usage in the header and label five-hour usage separately once it reaches 1%.

### Performance

- Android: Faster startup, smoother conversation scrolling, and GPU-accelerated living paintings.
- Android: Session actions, prompts, model switches, cleanup, terminal resizing, device power, and settings hand off in the background instead of stalling the UI on slow or unstable node connections.
- Android: Project sync, Git status, session lists, pickers, devices, reviews, usage, and tool updates serve cached state immediately and isolate slow nodes so healthy machines never wait on degraded links.
- Android: reduce repeated checks for finished session moves while keeping progress and later moves visible.
- Android: the Running tab of a conversation shows its last list of commands
  and ports as soon as you switch back to it, and then keeps up to date
  from changes the machine reports instead of reloading after every change.
- Android: Compresses network streams with zstd and requests incremental updates for session lists and live transcripts to reduce bandwidth.
- Android: Backs off mesh reconnect attempts to offline peers.

## [0.3.0] - 2026-11-17

### Added

- Android: rename any machine from its menu in the sidebar, on Home or in
  a project's machines, or with Rename on its settings page. Every desktop,
  phone and node in the mesh shows the new name.
- Android: New assistant on Home opens the Assistant page, which lists the
  assistant's chats. Tap one to open it, or New chat to start one.
- Android: a step of a session's plan shows how many subagents ran under it
  and opens to their rows; a row opens the subagent.
- Android: a problem report now says how the phone reaches each machine: its
  relay and addresses, whether each machine is linked, and the address it
  tried, so a phone that connects to nothing can be diagnosed.
- Android: an agent reply in a coding agent session has a Copy button
  that copies the reply's text. The button appears once the reply has
  finished.
- Android: Codex fast mode and all available thinking levels.
- Android: the search asks your online machines directly, and it finds
  agent replies too.
- Android: view supported device video using native H.264 capture, with JPEG fallback.
- Android: a board lane gives a light haptic tick each time it settles on the next card.
- Android: Settings, Credentials has API keys for OpenRouter, Meshy, ElevenLabs
  and other providers. Every desktop shares them, and each machine gives them
  to flsh as env vars for its image, video, 3D and speech tools.
- Android: Home and each project open on a board of what needs you, what is
  working, what is ready to review and what finished today.
- Android: choose Default, Recent activity or Last opened when sorting projects. The choice is remembered.
- Android: rename projects from the project menu, with an option to rename their hosted repository while keeping local folder paths.
- Android: select repository copies on GitHub and Forgejo separately when renaming a project, and retry failed hosts while keeping successful renames.
- Android: subagent lists show the full model name from the chat model picker when it is known.
- Android: sort Home projects by recent activity or last opened, with a separate preference from Projects.
- Android: prompts, agent responses, and tools show discreet timestamps when available.
- Android: open uploaded attachments from messages, and play video from the original local copy on the uploading device while that copy is available.
- Android: an unfolded foldable (such as a Galaxy Z Fold) or a tablet
  shows the desktop layout with the sidebar instead of the stretched phone
  layout. Folding it switches back to the phone layout. A long press opens
  an item's menu in this layout.
- Android: a machine's page shows its graphics cards with their video memory.
- Android: pages slide in from the right, Back slides them in from the left, and tabs fade. Reduce motion turns it off.
- Android: a message sent to a session whose machine cannot be reached waits on
  this device, in the session's queue marked "waiting for connection", and
  goes in the order typed once the machine is back, even after the app
  restarts. Edit or remove it like other queued messages; one the machine
  refuses stays with the reason.
- Android: how quickly screens open and respond to taps is kept in a
  metrics file in the app's data folder, by screen only and never with
  content.
- Android: slow taps and stalls are noted in the app's log, by screen only
  and never with content, so slow screens can be found afterwards.
- Android: Stop all, in a session's menu, ends its turn, subagents, background
  commands and the agents it started. It asks first while any of those
  run, and messages not yet delivered go back in the field.
- Android: search the Projects page by project name, folder or remote.
- Android: fold a group on the Projects page with a tap on its name. It
  stays folded on this phone; a search still shows its matches.

### Changed

- Android: desktop controllers without hosting remain mesh controllers and no longer appear as coding agent or file hosts, or as phones.
- Android: Agents are instructed to use image content and the request when titling sessions, while preserving explicit titles.
- Android: saving or opening remote media without a cached copy now streams it in bounded chunks and handles cancellation safely.
- Android: node updates select minor releases.
- Android: an agent reply's send time now sits at the top right of the
  reply instead of on its own line above it.
- Android: a session's plan is one line above the message field, with how
  many steps are done and the one that runs. It opens to the steps.
- Android: a problem report can be up to 95 MiB, up from 5 MiB, and a large
  one gets more time to upload.
- Phone: the board always shows Needs you, even when nothing is waiting
  for you.
- Android: in Add a project, tapping anywhere on a found project's row
  selects or deselects it, not only its checkbox.
- Android: the assistant's message field on Home, shown on first start,
  before any projects, works like the other agent message fields. A
  paste of more than 10 lines becomes one "Pasted text" pill that you
  can preview, expand or remove. Text after a blank line is outlined as
  code.
- Android: while Beep is open on screen, it no longer sends system
  notifications. Notices still appear in the app's bell. Notifications
  resume when the app is in the background.
- Android: starting a conversation from a project's empty agent view
  shows your message as the first message at once, with a line saying
  the agent is starting on its machine. If the start fails, the input
  comes back with what you typed and the reason.
- Android: a conversation started from the project bar, Home, the
  assistant, Review with agent or Work on it opens with your message
  already in it, not an empty log until the machine answers.
- Android: a new agent session opens at once when you send its first
  message from a project, Home, the assistant, Review with agent or
  Work on it. The app keeps the start on this device and starts the
  agent in the background. The session shows your message with what
  it is waiting for or doing under it.
- Android: if the machine is offline, the start waits and runs when
  the machine comes online, also after the app restarts. A waiting
  start is listed with your sessions and can be cancelled.
- Android: a start that fails shows the reason, with Retry and Cancel.
- Android: project session history now loads all available sessions.
- Android: Show the copy button only on the latest agent reply.
- Android: Home's board is now a Needs you queue across the top, above
  three lanes: Working, Ready to review and Done today. Project rows are
  gone from Home. Each card shows its project's coloured dot and name.
- Android: Working cards show what the agent is doing right now.
- Android: a Ready to review card has a Close button that ends the
  session. It is always shown.
- Android: answered agent questions disappear from notifications.
- Android: the pickers under Work on it, Continue, Review with agent, Fix this
  and Fix with an agent ask in steps: machine, harness, model, then
  thinking, with nothing picked for you. Picking the thinking level
  starts the agent. Other pickers keep their one-screen layout.
- Android: sessions on offline machines are not found by their text.
- Android: search by text only covers sessions that ran inside a project
  imported on that machine. Sessions in other folders are still listed,
  but they are not found by what was said in them.
- Android: terminals are drawn with Ghostty's engine on the GPU, so
  full-screen programs such as btop, neovim and yazi look and respond as in
  Ghostty, with Kitty images, Nerd Font icons, Powerline shapes and block
  graphics that meet across cells.
- Android: Agents and Home say "Connecting to your machines…" until a machine
  answers, and "No machine is online." when none does, instead of "No
  sessions running."
- Android: Settings shows Agent accounts, where you set the Claude Code token
  and the Codex API key your machines use.
- Android: in landscape the tabs move to a rail on the left and the top bar and
  session head are shorter, so pages keep the height instead of looking like a
  small desktop. A session's Files and Changes stay full-screen tabs beside
  Log instead of a panel on the right.
- Android: a coding agent notification names its project first, such as
  "org/web: Claude Code on build-box finished".
- Phone: a picture attached to a coding agent message uploads in full, like other files,
  and the agent gets a small preview with the message. It is no longer shrunk.
- Android: a smaller project rename dialog shows repository settings only when selected.
- Android: Home and Projects use a styled sort menu.
- Android: child conversations stay in the parent agent's Subagents section and no longer appear in conversation lists or completion notifications.
- Phone: the conversation tab of an agent session is named Chat instead of
  Log.
- Phone: the Machines tab and the lists under the projects use the same
  new layout, in one column, with the actions always visible.
- Phone: while you type in an agent conversation, the top bar, the session
  details and the tab strip step aside, so more of the chat stays visible
  above the keyboard.
- Phone: the project page has no bottom task bar, so it uses the full
  screen. A + button in the top bar opens a new agent for the project,
  showing the same sunrise as desktop, and Work on it, Fix this, Continue
  and Agent review open it with the task filled in.
- Phone: on the project page, the GitHub and Forgejo links moved from the
  top bar into the More menu, so the project name has more room.
- Android: pairs with the new short QR code from the desktop. Scanning
  uses a new camera screen that reads codes off a monitor.
- Android: Add a project and New agent are a round button floating at the
  bottom right of the page instead of a small button in the top bar.
- Android: the model picker search matches the thinking level by its start, as
  it matches models: `opus 5.5 h` or `deepseek v4 med` shows rows such as
  `Opus 5.5 · High`. A version typed as `5.5` also finds ids written `5-5`.
- Android: diagrams in chats use the chat's colors instead of a white card, show at full size, and say what kind of diagram they are. Copy image, PNG and SVG moved into an Export menu next to Source and Copy. Sequence diagrams show each participant once, at the top.
- Android: the project menu (⋯) groups its sync settings under "Sync on all machines" as checkmarks instead of "On/Off (all machines)" labels. Choose ignored folders shows only while ignored folders sync, the Syncthing switch reads "Use Beep sync instead of Syncthing" (or back), and Remove project comes last after a line. All projects left the menu; Back goes there.
- Phone: takes the desktop's new look. Labels, tabs, buttons and details
  use the monospaced face, cards have no outlines, section labels are
  small, and a faint painted dawn band runs across the top of Home and
  Projects. The "Add a project" row at the end of Projects is gone. The +
  button in the title still adds one.
- Phone: in an agent conversation, the model button shows the agent's
  mark next to the message field.
- Android: the model picker shows flsh models by name, with their provider
  and full id under each, so a name offered by several providers can be told
  apart. Search matches the name, the id or the provider.
- Android: a session's background commands fold into one line above the
  message field, such as "3 commands running"; tap it to open the Running
  tab, where each command has its Stop button. Queued messages fold into a
  line of their own, such as "4 queued"; tap it to edit or remove them.
- Android: the Home usage pill shows provider balances in whole dollars,
  such as "$622 left"; the popover shows them to the cent.
- Android: the Home usage pill shows each harness's icon and the share of
  its most used limit, without bars.
- Android: the Projects page lists the most recently active projects first
  within each group, after pinned ones.
- Android: a running agent session, or one waiting on a question, stays
  followed after you leave it, and shows what it did at once when opened
  again. Returning to the app catches each one up once.
- Android: each row on the Coding agents page shows its harness icon, and
  New sits in the page header instead of a second title under it.
- Android: a session's message field and its buttons sit in one rounded
  box, without a border around the field itself.

### Fixed

- Android: delegated agents and their status appear in flsh sessions when the harness reports them.
- Android: media viewers reject incomplete or changing remote downloads instead of displaying partial files.
- Android: paintings no longer crash on startup when visibility tracking is unavailable.
- Android: minor release notes now include changes from preceding patch releases, even without pending entries.
- Android: "Report a problem" now includes the phone's own log, so a report
  can be sent when no machine is connected. The app also keeps its log in
  a file now. Before, the log went only to the system log.
- Android: the model picker opened while typing stays whole on screen above the composer instead of being cut off at the top.
- Android: the top bar on the first page of each tab has a Settings button,
  so Settings and Report a problem open even when no machine is listed.
  Before, Settings opened only from a machine's row.
- Android: Settings has a Close button as well as the back button.
- Android: the Report a problem sheet fits the screen; its buttons are
  no longer cut off.
- Android: a problem report holds each machine's whole log for the chosen
  period, the phone's included, instead of the newest 1 MiB of each.
- Android: the phone no longer keeps asking itself for events, which
  filled its log with warnings.
- Android: the plan line above the message field shows its status as a dot again instead of a long blue streak.
- Android: terminals now use the colours of the picked skin: background,
  text, cursor, selection and the main ANSI colours. With a light skin the
  terminal is light too instead of staying dark, and open terminals change
  at once when the skin changes.
- Android: the Copy button under a quote at the end of an agent reply
  appears once the reply finishes, not while the quote is still
  streaming in.
- Android: the output of an opened tool call can be selected again.
- Android: a conversation just started no longer drops the message you
  sent and shows "Starting the agent" for a few seconds while its
  machine sets the model and thinking level.
- Android: the project board no longer loops while it measures its lanes.
  Before, the whole window could go blank after the phone woke up
  offline or after a session view closed.
- Android: when a part of the window fails to draw, only that part shows
  "This part failed to draw" with a Try again button. The rest of the
  window keeps working. Before, the whole window went blank until you
  restarted the app.
- Android: sent images retain their detail and reopen at full quality.
- Android: SVG files open in the image viewer and can be previewed from Files.
- Android: a Markdown file previewed in a file tab scrolls again instead of cutting off below the first screen.
- Android: image-only agent messages now include a clear default prompt instead of using filenames as the task.
- Android: on Wi-Fi networks that rewrite DNS answers, such as some hotel
  content filters, the phone now reaches machines. Names resolve through
  encrypted DNS first, then the network's DNS if that fails.
- Android: project card times count earlier agent sessions, and Recent
  activity now sorts to match. The order also refreshes after a tap.
- Android: the usage pill at the top no longer keeps Claude's plan percentages
  from an earlier run while Codex's numbers update. Claude's current numbers
  replace the old ones as soon as a machine reads them.
- Android: resumed Claude sessions recover available earlier messages from native history.
- Android: image attachments no longer become conversation titles when a session has no name.
- Phone: the notifications and usage panels fit the screen under the top bar instead of being cut off on the left.
- Android: the spinner on the "commands running" line is a small circle again instead of a stretched slash.
- Android: the spinner on the plan line above the composer is a small circle again instead of a stretched slash.
- Android: On tablets and unfolded foldable phones, which show the desktop
  layout, the board's columns scroll one card at a time when you drag them.
- Android: On tablets and unfolded foldable phones, which show the desktop
  layout, the new task composer shows its send button.
- Android: a single tap on Send or Start with the keyboard up sends, instead
  of only hiding the keyboard.
- Android: an offline machine shows when it was last connected, also after
  the app restarts, instead of when it joined.
- Android: after coming back from the background or moving to another network,
  the app dials every machine again instead of sometimes never
  reconnecting. A machine that does not answer keeps its sessions on the
  list, marked connecting, and is asked again.
- Phone: pinching a picture zooms the picture, and the app itself no longer
  zooms. Drag to pan a zoomed picture and double tap to fit it again.
- Android: each project remembers its selected coding agent, model and thinking level.
- Android: tapping a file in a session opens it on screen instead of only adding
  its tab beside Log.
- Android: opening a session no longer focuses the message field, so the first tap
  in the log is not lost to the keyboard layout.
- Android: time filters keep their labels on one line, and the Files pane drops
  the desktop keyboard hint.
- Android: session message headers show the source project and session title instead of raw session tags or IDs.
- Android: file and attachment uploads keep running while bytes transfer, and time out only after 30 seconds without progress.
- Android: blocked conversations show the provider reason alongside any partial reply, including in saved history.
- Android: Agent chat sends automatically after attachments and image previews finish uploading; failed uploads keep the draft for retry.
- Android: View and remove attachments in a compact composer window with image previews; long sent file lists fold.
- Android: automatic session titles are shorter and no longer show internal tags.
- Android: attachments and media can be uploaded, opened and downloaded without the previous per-file size limits.
- Android: submitted prompts remain visible and greyed out while attachments upload, then send automatically.
- Android: switching conversations no longer stops uploads or sends files to the wrong chat.
- Android: a submitted message sends to the conversation it was written in, even after its attachments finish uploading.
- Android: conversations already at the bottom stay there when sending images.
- Android: interruption notices appear as status instead of becoming part of the next user prompt.
- Android: image prompts sent while a resumed agent starts no longer need to be retried.
- Phone: in agent conversations, the model button always shows next to
  the message field. A first tap opens the model picker, including while
  typing. Before, the button showed only while typing, and a tap on it
  missed.
- Phone: an agent conversation with two or more pictures or files open
  now opens on its chat. Before, it opened on the last picture every
  time.
- Phone: with the keyboard up, the model menu in a session opened near the
  top of the screen, partly cut off. It now stays right above its button.
- Phone: the project page left a blank band above the tab bar. It now
  runs down to the tab bar.
- Phone: an attached image opened full screen had its Close button
  under the status bar, so it could not be closed. The header now sits
  below the status bar.
- Android: the app no longer opens to a blank white screen.
- Android: the app no longer closes when Scan QR code opens the camera
  to pair a phone.
- Android: Open on a pull request or issue, and other web links in the app, open the browser instead of doing nothing.
- Phone: Return in the new agent composer starts a new line instead of sending the task; the Send button sends.
- Android: the back button goes back a page, or closes an open menu or dialog, instead of closing the app.
- Android: the app could take very long to connect, or never connect, after the phone switched networks or woke up, because it could not see the phone's network state.
- Android: the app no longer waits on every machine for project sync details at start.
- Android: uploaded attachments in project folders no longer appear as files made by the agent.
- Android: a refused pause, resolve or start-over of file sync shows its
  error.
- Android: Send in a review works again after a failed send.
- Android: a failed command shows the same exit code in every row.
- Android: Home shows Gemini CLI, pi and flsh by name.
- Android: a session in a nested project is counted under the same project
  everywhere.
- Android: a node connection that goes silent is noticed and opened again.
- Android: closed sessions appear in history as soon as the machine reports they ended.
- Android: App labels and controls no longer select text accidentally; chat messages and editable fields remain selectable.
- Android: Claude API errors in conversations appear in yellow again.
- Android: the code block Copy button stays at the right edge while scrolling horizontally.
- Android: a connection to a machine that stops answering is dropped and dialed again after about 15 seconds instead of 30.
- Android: machines reconnect within seconds after the phone wakes instead of waiting out connections that died while it slept.
- Android: the project page's ⋯ menu no longer closes the moment it opens.
- Android: Projects no longer scrolls sideways when an open issue or pull request has many labels; the labels wrap under the title.
- Android: the project page has no blank band above its task field.
- Android: with more than 500 sessions in the lists, the app no longer asks every machine where each session works over and over.
- Phone: tapping + in a session's message field opens the file picker instead of
  hiding the field's buttons.
- Android: buttons are compact (Import, Reply, Review and the others) instead of full touch-target height; rows and menus keep their larger targets.
- Android: an open session no longer stays on "Lost the connection...
  Reconnecting..." until the app restarts. When a machine stops taking new
  reads while still connected, as after switching between mobile data and
  Wi-Fi or coming back from the background, the app connects to it again
  and the session catches up on its own.
- Android: the Agents list shows sessions that start, end or change while it is open, without leaving the page and coming back.

- Android: Stop all asks first when a session that is not open still has
  subagents running.
- Android: Stop ends only the main agent's turn. Its subagents, background
  commands and the agents it started keep running, and the session shows
  as working until they finish.
- Android: a Claude Code skill that runs in its own subagent shows as
  "Skill: <name> (subagent)" in the session log, so its steps no longer
  look like a plain skill load. Loading an ordinary skill stays a normal step.
- Android: a session whose turn ended while its subagents still run shows
  as working until they finish, not idle.
- Android: the message field and its Send and Stop buttons stay fully above
  the keyboard, and a log read to the end stays at the end.
- Android: the usage popover shows percentages, project and harness tokens,
  models and the total again.
- Android: the Projects page no longer runs off the side of the screen with
  long names, folders or group headings.
- Android: preserve composer drafts, focus and scroll during live updates.
- Android: reject stale approvals after their question or session changes.
- Android: notifications read, dismissed or opened on any desktop or phone
  are read here too, and opening the app no longer replays ones already read.
- Android: failed model lookups show Retry, preserve loaded models, and retry sooner.
- Android: the Projects and Coding agents pages no longer scroll
  sideways or stay shifted left after swiping back, and long session
  titles end in an ellipsis.
- Android: a session's branch chip no longer starts with a stray dot.

### Performance

- Android: builds compile fewer dependencies.
- Android: the phone no longer downloads transcripts to build a search
  index, which saves data, battery and storage.
- Android: opening a session loads only the newest entries that fit the
  window, plus a few more, instead of the last 200. It loads with less
  data. Older entries still load as you scroll up.
- Android: remote sessions appear faster.
- Android: opening a session from the board and going back start their move at
  once instead of stalling first on a long session.
- Android: a picture, video, 3D model or PDF opened from a chat downloads
  once and opens from the local copy after that while it is unchanged.
  Closing the session deletes the files only it opened, and files not opened
  for eight hours are removed.
- Android: reads asked for once no longer stay live on the machines, and live views no one reads again are dropped after half a minute.
- Android: a conversation opened after a restart or in a new window shows
  its last messages at once from disk, then catches up.
- Android: a session shows its messages as soon as they arrive, without
  waiting for its modes, tasks and processes, and is read again only when
  following it fails.
- Android: Home starts loading as the window opens.
- Android: the app loads less than half the code at start; the terminal
  view loads when a terminal first shows.
- Android: scrolling back in a conversation no longer lists every session
  on its machine for each page.
- Android: the app watches only the page's main area for new tooltips, and
  spinners stop turning while it is in the background.
- Android: update changed conversation rows independently during streaming.
- Android: returning to the app shows what changed while it was in the
  background instead of reloading every view, for up to a minute.
- Android: mesh links ping every 5 seconds instead of 3, so the radio
  sleeps more, and ride out a network drop of up to 30 seconds instead of
  reconnecting.
- Android: agent sessions followed in the background send nothing while
  the app is in the background and catch up once when it returns, and the
  palette and notifications check the mesh only when it changes.

## [0.2.5] - 2026-11-14

### Added

- Android: Settings, Credentials has API keys for OpenRouter, Meshy, ElevenLabs
  and other providers. Every desktop shares them, and each machine gives them
  to flsh as env vars for its image, video, 3D and speech tools.
- Android: Home and each project open on a board of what needs you, what is
  working, what is ready to review and what finished today.
- Android: choose Default, Recent activity or Last opened when sorting projects. The choice is remembered.
- Android: rename projects from the project menu, with an option to rename their hosted repository while keeping local folder paths.
- Android: select repository copies on GitHub and Forgejo separately when renaming a project, and retry failed hosts while keeping successful renames.
- Android: subagent lists show the full model name from the chat model picker when it is known.
- Android: sort Home projects by recent activity or last opened, with a separate preference from Projects.
- Android: prompts, agent responses, and tools show discreet timestamps when available.
- Android: open uploaded attachments from messages, and play video from the original local copy on the uploading device while that copy is available.
- Android: an unfolded foldable (such as a Galaxy Z Fold) or a tablet
  shows the desktop layout with the sidebar instead of the stretched phone
  layout. Folding it switches back to the phone layout. A long press opens
  an item's menu in this layout.
- Android: a machine's page shows its graphics cards with their video memory.
- Android: pages slide in from the right, Back slides them in from the left, and tabs fade. Reduce motion turns it off.

### Changed

- Android: terminals are drawn with Ghostty's engine on the GPU, so
  full-screen programs such as btop, neovim and yazi look and respond as in
  Ghostty, with Kitty images, Nerd Font icons, Powerline shapes and block
  graphics that meet across cells.
- Android: Agents and Home say "Connecting to your machines…" until a machine
  answers, and "No machine is online." when none does, instead of "No
  sessions running."
- Android: Settings shows Agent accounts, where you set the Claude Code token
  and the Codex API key your machines use.
- Android: in landscape the tabs move to a rail on the left and the top bar and
  session head are shorter, so pages keep the height instead of looking like a
  small desktop. A session's Files and Changes stay full-screen tabs beside
  Log instead of a panel on the right.
- Android: a coding agent notification names its project first, such as
  "org/web: Claude Code on build-box finished".
- Phone: a picture attached to a coding agent message uploads in full, like other files,
  and the agent gets a small preview with the message. It is no longer shrunk.
- Android: a smaller project rename dialog shows repository settings only when selected.
- Android: Home and Projects use a styled sort menu.
- Android: child conversations stay in the parent agent's Subagents section and no longer appear in conversation lists or completion notifications.
- Phone: the conversation tab of an agent session is named Chat instead of
  Log.
- Phone: the Machines tab and the lists under the projects use the same
  new layout, in one column, with the actions always visible.
- Phone: while you type in an agent conversation, the top bar, the session
  details and the tab strip step aside, so more of the chat stays visible
  above the keyboard.
- Phone: the project page has no bottom task bar, so it uses the full
  screen. A + button in the top bar opens a new agent for the project,
  showing the same sunrise as desktop, and Work on it, Fix this, Continue
  and Agent review open it with the task filled in.
- Phone: on the project page, the GitHub and Forgejo links moved from the
  top bar into the More menu, so the project name has more room.
- Android: pairs with the new short QR code from the desktop. Scanning
  uses a new camera screen that reads codes off a monitor.
- Android: Add a project and New agent are a round button floating at the
  bottom right of the page instead of a small button in the top bar.
- Android: the model picker search matches the thinking level by its start, as
  it matches models: `opus 5.5 h` or `deepseek v4 med` shows rows such as
  `Opus 5.5 · High`. A version typed as `5.5` also finds ids written `5-5`.
- Android: diagrams in chats use the chat's colors instead of a white card, show at full size, and say what kind of diagram they are. Copy image, PNG and SVG moved into an Export menu next to Source and Copy. Sequence diagrams show each participant once, at the top.
- Android: the project menu (⋯) groups its sync settings under "Sync on all machines" as checkmarks instead of "On/Off (all machines)" labels. Choose ignored folders shows only while ignored folders sync, the Syncthing switch reads "Use Beep sync instead of Syncthing" (or back), and Remove project comes last after a line. All projects left the menu; Back goes there.
- Phone: takes the desktop's new look. Labels, tabs, buttons and details
  use the monospaced face, cards have no outlines, section labels are
  small, and a faint painted dawn band runs across the top of Home and
  Projects. The "Add a project" row at the end of Projects is gone. The +
  button in the title still adds one.
- Phone: in an agent conversation, the model button shows the agent's
  mark next to the message field.

### Fixed

- Android: a single tap on Send or Start with the keyboard up sends, instead
  of only hiding the keyboard.
- Android: an offline machine shows when it was last connected, also after
  the app restarts, instead of when it joined.
- Android: after coming back from the background or moving to another network,
  the app dials every machine again instead of sometimes never
  reconnecting. A machine that does not answer keeps its sessions on the
  list, marked connecting, and is asked again.
- Phone: pinching a picture zooms the picture, and the app itself no longer
  zooms. Drag to pan a zoomed picture and double tap to fit it again.
- Android: each project remembers its selected coding agent, model and thinking level.
- Android: tapping a file in a session opens it on screen instead of only adding
  its tab beside Log.
- Android: opening a session no longer focuses the message field, so the first tap
  in the log is not lost to the keyboard layout.
- Android: time filters keep their labels on one line, and the Files pane drops
  the desktop keyboard hint.
- Android: session message headers show the source project and session title instead of raw session tags or IDs.
- Android: file and attachment uploads keep running while bytes transfer, and time out only after 30 seconds without progress.
- Android: blocked conversations show the provider reason alongside any partial reply, including in saved history.
- Android: Agent chat sends automatically after attachments and image previews finish uploading; failed uploads keep the draft for retry.
- Android: View and remove attachments in a compact composer window with image previews; long sent file lists fold.
- Android: automatic session titles are shorter and no longer show internal tags.
- Android: attachments and media can be uploaded, opened and downloaded without the previous per-file size limits.
- Android: submitted prompts remain visible and greyed out while attachments upload, then send automatically.
- Android: switching conversations no longer stops uploads or sends files to the wrong chat.
- Android: a submitted message sends to the conversation it was written in, even after its attachments finish uploading.
- Android: conversations already at the bottom stay there when sending images.
- Android: interruption notices appear as status instead of becoming part of the next user prompt.
- Android: image prompts sent while a resumed agent starts no longer need to be retried.
- Phone: in agent conversations, the model button always shows next to
  the message field. A first tap opens the model picker, including while
  typing. Before, the button showed only while typing, and a tap on it
  missed.
- Phone: an agent conversation with two or more pictures or files open
  now opens on its chat. Before, it opened on the last picture every
  time.
- Phone: with the keyboard up, the model menu in a session opened near the
  top of the screen, partly cut off. It now stays right above its button.
- Phone: the project page left a blank band above the tab bar. It now
  runs down to the tab bar.
- Phone: an attached image opened full screen had its Close button
  under the status bar, so it could not be closed. The header now sits
  below the status bar.
- Android: the app no longer opens to a blank white screen.
- Android: the app no longer closes when Scan QR code opens the camera
  to pair a phone.
- Android: Open on a pull request or issue, and other web links in the app, open the browser instead of doing nothing.
- Phone: Return in the new agent composer starts a new line instead of sending the task; the Send button sends.
- Android: the back button goes back a page, or closes an open menu or dialog, instead of closing the app.
- Android: the app could take very long to connect, or never connect, after the phone switched networks or woke up, because it could not see the phone's network state.
- Android: the app no longer waits on every machine for project sync details at start.
- Android: uploaded attachments in project folders no longer appear as files made by the agent.
- Android: a refused pause, resolve or start-over of file sync shows its
  error.
- Android: Send in a review works again after a failed send.
- Android: a failed command shows the same exit code in every row.
- Android: Home shows Gemini CLI, pi and flsh by name.
- Android: a session in a nested project is counted under the same project
  everywhere.
- Android: a node connection that goes silent is noticed and opened again.
- Android: closed sessions appear in history as soon as the machine reports they ended.
- Android: App labels and controls no longer select text accidentally; chat messages and editable fields remain selectable.
- Android: Claude API errors in conversations appear in yellow again.
- Android: the code block Copy button stays at the right edge while scrolling horizontally.
- Android: a connection to a machine that stops answering is dropped and dialed again after about 15 seconds instead of 30.
- Android: machines reconnect within seconds after the phone wakes instead of waiting out connections that died while it slept.
- Android: the project page's ⋯ menu no longer closes the moment it opens.
- Android: Projects no longer scrolls sideways when an open issue or pull request has many labels; the labels wrap under the title.
- Android: the project page has no blank band above its task field.
- Android: with more than 500 sessions in the lists, the app no longer asks every machine where each session works over and over.
- Phone: tapping + in a session's message field opens the file picker instead of
  hiding the field's buttons.

### Performance

- Android: opening a session from the board and going back start their move at
  once instead of stalling first on a long session.
- Android: a picture, video, 3D model or PDF opened from a chat downloads
  once and opens from the local copy after that while it is unchanged.
  Closing the session deletes the files only it opened, and files not opened
  for eight hours are removed.
- Android: reads asked for once no longer stay live on the machines, and live views no one reads again are dropped after half a minute.

## [0.2.4] - 2026-11-11

### Added

- Android: a message sent to a session whose machine cannot be reached waits on
  this device, in the session's queue marked "waiting for connection", and
  goes in the order typed once the machine is back, even after the app
  restarts. Edit or remove it like other queued messages; one the machine
  refuses stays with the reason.
- Android: how quickly screens open and respond to taps is kept in a
  metrics file in the app's data folder, by screen only and never with
  content.
- Android: slow taps and stalls are noted in the app's log, by screen only
  and never with content, so slow screens can be found afterwards.
- Android: Stop all, in a session's menu, ends its turn, subagents, background
  commands and the agents it started. It asks first while any of those
  run, and messages not yet delivered go back in the field.
- Android: search the Projects page by project name, folder or remote.
- Android: fold a group on the Projects page with a tap on its name. It
  stays folded on this phone; a search still shows its matches.

### Changed

- Android: the model picker shows flsh models by name, with their provider
  and full id under each, so a name offered by several providers can be told
  apart. Search matches the name, the id or the provider.
- Android: a session's background commands fold into one line above the
  message field, such as "3 commands running"; tap it to open the Running
  tab, where each command has its Stop button. Queued messages fold into a
  line of their own, such as "4 queued"; tap it to edit or remove them.
- Android: the Home usage pill shows provider balances in whole dollars,
  such as "$622 left"; the popover shows them to the cent.
- Android: the Home usage pill shows each harness's icon and the share of
  its most used limit, without bars.
- Android: the Projects page lists the most recently active projects first
  within each group, after pinned ones.
- Android: a running agent session, or one waiting on a question, stays
  followed after you leave it, and shows what it did at once when opened
  again. Returning to the app catches each one up once.
- Android: each row on the Coding agents page shows its harness icon, and
  New sits in the page header instead of a second title under it.
- Android: a session's message field and its buttons sit in one rounded
  box, without a border around the field itself.

### Fixed

- Android: buttons are compact (Import, Reply, Review and the others) instead of full touch-target height; rows and menus keep their larger targets.
- Android: an open session no longer stays on "Lost the connection...
  Reconnecting..." until the app restarts. When a machine stops taking new
  reads while still connected, as after switching between mobile data and
  Wi-Fi or coming back from the background, the app connects to it again
  and the session catches up on its own.
- Android: the Agents list shows sessions that start, end or change while it is open, without leaving the page and coming back.

- Android: Stop all asks first when a session that is not open still has
  subagents running.
- Android: Stop ends only the main agent's turn. Its subagents, background
  commands and the agents it started keep running, and the session shows
  as working until they finish.
- Android: a Claude Code skill that runs in its own subagent shows as
  "Skill: <name> (subagent)" in the session log, so its steps no longer
  look like a plain skill load. Loading an ordinary skill stays a normal step.
- Android: a session whose turn ended while its subagents still run shows
  as working until they finish, not idle.
- Android: the message field and its Send and Stop buttons stay fully above
  the keyboard, and a log read to the end stays at the end.
- Android: the usage popover shows percentages, project and harness tokens,
  models and the total again.
- Android: the Projects page no longer runs off the side of the screen with
  long names, folders or group headings.
- Android: preserve composer drafts, focus and scroll during live updates.
- Android: reject stale approvals after their question or session changes.
- Android: notifications read, dismissed or opened on any desktop or phone
  are read here too, and opening the app no longer replays ones already read.
- Android: failed model lookups show Retry, preserve loaded models, and retry sooner.
- Android: the Projects and Coding agents pages no longer scroll
  sideways or stay shifted left after swiping back, and long session
  titles end in an ellipsis.
- Android: a session's branch chip no longer starts with a stray dot.

### Performance

- Android: a conversation opened after a restart or in a new window shows
  its last messages at once from disk, then catches up.
- Android: a session shows its messages as soon as they arrive, without
  waiting for its modes, tasks and processes, and is read again only when
  following it fails.
- Android: Home starts loading as the window opens.
- Android: the app loads less than half the code at start; the terminal
  view loads when a terminal first shows.
- Android: scrolling back in a conversation no longer lists every session
  on its machine for each page.
- Android: the app watches only the page's main area for new tooltips, and
  spinners stop turning while it is in the background.
- Android: update changed conversation rows independently during streaming.
- Android: returning to the app shows what changed while it was in the
  background instead of reloading every view, for up to a minute.
- Android: mesh links ping every 5 seconds instead of 3, so the radio
  sleeps more, and ride out a network drop of up to 30 seconds instead of
  reconnecting.
- Android: agent sessions followed in the background send nothing while
  the app is in the background and catch up once when it returns, and the
  palette and notifications check the mesh only when it changes.

