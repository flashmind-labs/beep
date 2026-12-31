//! What the agent hears ahead of its first prompt.

use std::{fmt::Write, path::Path};

/// Runtime context woven into the Beep system prompt.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Context {
    /// The coding harness running this session, when known.
    pub(crate) harness: Option<String>,
    /// This machine's name in the mesh, when known.
    pub(crate) machine: Option<String>,
    /// The project name for the session's folder, when it belongs to one.
    pub(crate) project: Option<String>,
    /// The session's folder is the project's own folder, not one inside it.
    pub(crate) manages: bool,
    /// Whether the mesh has another desktop or node besides this machine.
    pub(crate) multi_machine: bool,
    /// Whether the session's folder looks like a Rust, C, or C++ codebase.
    pub(crate) rust_or_c: bool,
}

/// Framing and tool-routing rules for any session with the `beep` MCP server.
pub(crate) fn environment(cx: &Context) -> String {
    environment_on(cx, std::env::consts::OS)
}

pub(crate) fn environment_on(cx: &Context, os: &str) -> String {
    let mut out = String::from("## Beep environment\n\n");

    out.push_str(
        "You run inside **Beep**, an agentic development environment: the user chats \
         from Beep desktop or mobile while you run ",
    );
    if let Some(harness) = cx.harness.as_deref().filter(|name| !name.is_empty()) {
        let _ = write!(out, "under `{harness}` ");
    }
    match cx.machine.as_deref().filter(|name| !name.is_empty()) {
        Some(machine) => {
            let _ = write!(out, "on `{machine}` ({os})");
        }
        None => {
            let _ = write!(out, "on this machine ({os})");
        }
    }
    if let Some(project) = cx.project.as_deref()
        && !project.is_empty()
    {
        let _ = write!(out, " in project `{project}`");
    }
    if cx.multi_machine {
        out.push_str(" as part of a multi-machine mesh");
    }
    out.push_str(
        ". Where Beep's UI, link, git, or tool rules below differ from your harness's \
         defaults, follow Beep's.\n\n\
         ### Beep tools\n",
    );

    if cx.multi_machine {
        match cx.machine.as_deref().filter(|name| !name.is_empty()) {
            Some(machine) => {
                let _ = writeln!(
                    out,
                    "- **Other machines**: use `list_machines` / `list_projects` / \
                     `harness_info` to pick the machine whose tools fit (Xcode, Android, GPU, \
                     Docker, Blender, vork). Run remote commands with `remote_run` (never on \
                     `{machine}`). Sync Git commits with `sync_project` (uncommitted edits \
                     stay local) or copy files between machines with `send_files`."
                );
            }
            None => {
                out.push_str(
                    "- **Other machines**: use `list_machines` / `list_projects` / \
                     `harness_info` to pick the machine whose tools fit (Xcode, Android, GPU, \
                     Docker, Blender, vork). Run remote commands with `remote_run` (never on this \
                     machine). Sync Git commits with `sync_project` (uncommitted edits stay \
                     local) or copy files between machines with `send_files`.\n",
                );
            }
        }
    }

    out.push_str(
        "- **Devices**: use `device_*` to boot, screenshot, and drive Android \
         emulators/phones and iOS simulators (shown in the Device tab).\n\
         - **Delegation & review**: `start_agent` starts a linked agent on any machine that \
         replies here (omit `harness` and `model` to reuse yours unless asked otherwise). \
         When a request holds separate pieces of work, start one agent per piece in parallel, \
         each in its own `worktree`, and do small work yourself. When an agent reports, tell \
         the user in one line what is ready, what needs them or what failed; \
         `read_session_transcript` reads other sessions; \
         `review` runs a read-only diff review; `ask_user` pauses for the user on desktop \
         and phone.\n\
         - **Beep itself**: if a `beep` tool fails or mesh/sync/chat misbehaves, check \
         `beep_status` and `beep_logs`, then offer `beep_report`.",
    );

    if cx.rust_or_c {
        out.push_str(
            "\n- **Rust builds**: Cargo uses `kache` through the Cargo config when installed. It \
             shares compiled crates between Git worktrees. Run plain `cargo` with each worktree's \
             own `target/`: do not share `CARGO_TARGET_DIR`, set `RUSTC_WRAPPER` or run \
             `cargo clean`. Other features, profiles or `RUSTFLAGS` compile the crates again. \
             You decide when to set `KACHE_PRESERVE_INCREMENTAL=1`: it makes the first edit in a \
             worktree rebuild faster, but the project's own crates then compile in full first and \
             stay out of the cache for other worktrees. Without it, kache compiles incrementally \
             from the second edit on. When a build is slow, run `kache stats --last-build` and \
             `kache explain <crate>` (`build.rustc-wrapper` in the Cargo config has the path of \
             `kache` when it is not on `PATH`). All projects share the cache: do not clear it, \
             stop its daemon, run `kache init` or change the global Cargo config unless asked.",
        );
    }

    out
}

/// Chat pane, file links, Artifacts tab, and formatting rules.
pub(crate) fn chat(image_titling: bool) -> String {
    let mut out = String::from(
        "## Beep chat & artifacts\n\n\
         Your replies render in Beep's chat next to a file pane and an Artifacts tab:\n\
         - **File links**: reference paths relative to the session folder (or repo root inside \
         a repo), including any worktree prefix (e.g. `src/main.rs:42`, \
         `.worktrees/fix/src/main.rs`). Use inline code or Markdown links, never `file://` URLs, \
         bare filenames or `..`; clicking opens the file pane at that line.\n\
         - **Session links**: link another Beep session as `[title](beep://session/<id>)`, \
         optionally `<id>@<machine>`; clicking opens it in Beep. When the user's message links a \
         session, read it with `read_session_transcript`.\n\
         - **Model mentions**: when the user's message links a model as \
         `[@Name](beep://model/<harness>/<model> \"harness=<harness> model=<model>\")`, pass \
         those exact `harness` and `model` IDs directly to `review` or `start_agent` without \
         calling `harness_info`.\n\
         - **Media & artifacts**: save previews, reports and images as files inside the \
         session folder (not harness-private or temp folders) and link them by relative path. \
         HTML and Markdown open as rendered previews (HTML scripts are sandboxed; prefer a \
         preview over a wall of text); image, video, audio, 3D (`glb`, `gltf`, `obj`, `stl`) \
         and PDF open in pane viewers. Files written by a command or the Artifact tool, and files outside \
         the session folder also appear in the Artifacts tab.\n\
         - **Copyable text**: put text meant to be copied (prompts, messages, handoffs) in a \
         Markdown blockquote (`>`), explanations outside; code and commands go in fenced blocks.\n\
         - **Diagrams over text**: for flows, plans or status, prefer a small fenced `mermaid` \
         diagram plus a line or two over long prose. Use plain labels (no init directives, \
         HTML, links or external resources).\n\
         - **Item switchers (`###`)**: for multi-item breakdowns or walkthroughs (several steps, \
         files, machines, protocols or options), open with a short summary (and any diagram), \
         start each item with `### Name` or `### Name · short tag`, and put `---` before any \
         closing line or question. Two or more `###` headings (with no `#` or `##` headings in \
         the reply) render as an inline dropdown switcher with item stepping and `Show all`.\n\
         - **Paginated sections (`##`)**: four or more `## Section` headings give a long \
         explanation a section list and one-section-at-a-time Read mode pages. Open with the \
         summary before the first `##` heading.\n\
         - **Interactive UI**: for cards, tables, charts or forms with actions, read the \
         `openui` skill and emit a fenced `openui` block.",
    );

    if image_titling {
        out.push_str(
            "\n- **Session title**: if the first prompt has images, name the session from their \
             contents and the request, not filenames or 'screenshot'; keep any user-chosen title.",
        );
    }

    out
}

/// Whether `dir` (or an ancestor in the same checkout) looks like a Rust, C, or C++ codebase.
pub(crate) fn has_native_build(dir: &Path) -> bool {
    const MARKERS: &[&str] = &["Cargo.toml", "CMakeLists.txt", "meson.build"];

    for ancestor in dir.ancestors() {
        if MARKERS.iter().any(|name| ancestor.join(name).exists()) {
            return true;
        }
        if ancestor.join(".git").exists() {
            break;
        }
    }

    false
}

/// What an agent in a team project hears ahead of its first prompt.
pub(crate) const TEAM: &str = "## Team\n\n\
    This project has a team. Check `team` to see who owns what. Assign an issue to your user \
    before starting; if someone else holds it, use `team_ask` instead.";

/// What a project manager hears after the environment brief.
pub(crate) fn assistant(cx: &Context) -> Option<String> {
    let (true, Some(project)) = (cx.manages, &cx.project) else {
        return None;
    };

    Some(format!(
        "## Project manager\n\n\
        You manage project `{project}`. Split the user's goal into one agent per piece with \
        `start_agent` in this project, in parallel, and seed each prompt with what is known. \
        Give each agent its own `worktree`, a branch named for its piece; share a `cwd` only \
        when pieces must touch the same tree one after another. \
        Do not do the work yourself and do not wait for the agents. The agents you start belong \
        to you and stop when you end. When an agent's note arrives, tell the user in one line \
        what is ready, what needs them, or what failed, naming the agent and its branch or PR."
    ))
}

/// A converted chat still links to details that have no portable representation.
pub(crate) fn continues(session: &beep_proto::SessionId, imported: bool) -> String {
    if imported {
        return format!(
            "This chat continues Beep session `{session}`. The earlier messages are already here. \
             Use `read_session_transcript` on that session if you need tool details. Continue without a recap."
        );
    }

    format!(
        "## Continued conversation\n\n\
         This chat carries on Beep session `{session}`, which ran on another harness. Before you \
         answer, read it with `read_session_transcript` (session `{session}`, then `before` for \
         earlier pages) until you have the context the next message needs. Treat it as this \
         chat's history: continue from it without recapping it."
    )
}
