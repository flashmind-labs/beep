//! Standalone Beep companion CLI and stdio MCP server binary.

use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use beep_sdk::{
    CloneProjectArgs, Companion, CompanionEvent, CompanionPaths, CreateProjectArgs, DeviceAction,
    DeviceButton, DeviceId, DeviceKey, DeviceResult, EventFilter, LogsQuery, MULTI_HOST_SETTLE,
    MetricsQueryArgs, NewRepoArgs, RemoteRun, ReviewArgs, StartAgent,
    mcp::{self, LogLevel, McpOptions},
    update::{self, UpdateOutcome},
};
use clap::{Parser, Subcommand};
use std::{fs, path::PathBuf, str::FromStr, time::Duration};
use tracing_subscriber::EnvFilter;

/// Embedded Agent Skill for external assistants driving `beep-companion`.
const COMPANION_SKILL: &str = include_str!("../../skills/beep-companion/SKILL.md");

/// How long one-shot CLI commands wait for an online peer after opening the mesh.
const CONNECT_WAIT: Duration = Duration::from_secs(10);

#[derive(Parser)]
#[command(
    name = "beep-companion",
    version,
    about = "Join a Beep mesh as a companion CLI or stdio MCP server"
)]
struct Cli {
    /// Directory storing the companion identity key and mesh state.
    #[arg(long, global = true)]
    dir: Option<PathBuf>,

    /// Print structured JSON output.
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum SettingsCommand {
    /// Read Beep settings and their key descriptions (optionally filtered by prefix).
    Get {
        /// Optional dotted key or prefix filter (e.g. `flsh.` or `harness.claude.`).
        key: Option<String>,
    },
    /// Update a Beep setting via an online Beep Desktop (`value` is parsed as JSON; use `null` for default).
    Set {
        /// Dotted setting key (e.g. `flsh.zdr`, `harness.claude.default_model`, `theme`).
        key: String,
        /// New JSON value (e.g. `true`, `null`, `"tokyo"`, `'["--flag"]'`). Plain unquoted strings are accepted when not valid JSON literals.
        value: String,
        /// Target desktop name for desktop-local settings (`theme`, `theme.system`, `layout.project`, `layout.pane`).
        #[arg(long)]
        desktop: Option<String>,
    },
}

#[derive(Subcommand)]
enum Command {
    /// Pair with a Beep mesh using a one-use companion ticket from Beep Desktop.
    Join {
        /// One-use companion ticket minted by Beep Desktop, or `-` to read from stdin.
        ticket: Option<String>,
        /// Read the one-use companion ticket from stdin instead of passing it on the command line.
        #[arg(long)]
        ticket_stdin: bool,
        /// Display name shown in Settings -> Machines.
        #[arg(long, default_value = "companion")]
        name: String,
    },
    /// Show pairing status and known mesh peers.
    Status,
    /// Forget the saved mesh membership locally.
    Leave,
    /// Run a stdio JSON-RPC MCP server connected to the Beep mesh.
    Mcp {
        /// Push live mesh and session events over MCP `notifications/message` after initialize.
        #[arg(long)]
        notify: bool,
        /// Minimum MCP log severity for pushed notifications (implies `--notify`; default: notice).
        #[arg(long)]
        notify_level: Option<String>,
    },
    /// List machines in the mesh.
    Machines,
    /// Fetch live hardware/tool status for one machine.
    MachineStatus { machine: String },
    /// List projects and checkout folders across the mesh.
    Projects {
        #[arg(long)]
        machine: Option<String>,
        #[arg(long)]
        project: Option<String>,
    },
    /// List Git hosts and owners configured in Beep Desktop (`projects_hosts`).
    ProjectsHosts,
    /// Create a project on one or more machines in Beep Desktop (`projects_create`).
    ProjectsCreate {
        name: String,
        #[arg(long = "machine")]
        machines: Vec<String>,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        repo_host: Option<String>,
        #[arg(long)]
        repo_owner: Option<String>,
        /// Create a public repository instead of private when `--repo-host` and `--repo-owner` are set.
        #[arg(long)]
        public: bool,
    },
    /// Clone a repository URL as a Beep project on one or more machines (`projects_clone`).
    ProjectsClone {
        url: String,
        #[arg(long = "machine")]
        machines: Vec<String>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        folder: Option<String>,
    },
    /// Find unimported repository checkouts on online machines (`projects_found`).
    ProjectsFound {
        #[arg(long = "machine")]
        machines: Vec<String>,
    },
    /// Import checkouts discovered by `projects-found` into Beep (`projects_import`).
    ProjectsImport {
        #[arg(required = true)]
        projects: Vec<String>,
        #[arg(long = "machine")]
        machines: Vec<String>,
    },
    /// Inspect available models for a coding harness (`harnesses <machine> <harness>` or `harnesses <harness> [--machine <m>]`).
    Harnesses {
        first: String,
        second: Option<String>,
        #[arg(long)]
        machine: Option<String>,
    },
    /// List active Beep chats and coding agent sessions across one or all online machines.
    #[command(visible_alias = "agents")]
    Sessions {
        #[arg(long)]
        machine: Option<String>,
        #[arg(long)]
        project: Option<String>,
    },
    /// Start a new Beep chat or coding agent session on a machine.
    Start {
        machine: String,
        /// Coding harness name (defaults to persona's or target machine's default harness).
        #[arg(long)]
        harness: Option<String>,
        #[arg(long)]
        prompt: String,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        cwd: Option<String>,
        #[arg(long)]
        worktree: Option<String>,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        persona: Option<String>,
        #[arg(long)]
        account: Option<String>,
        /// Wait up to this many seconds for the turn to settle (default 45s when flag is passed without value).
        #[arg(long, num_args = 0..=1, default_missing_value = "45")]
        wait: Option<u64>,
    },
    /// Show status of a Beep chat or coding agent session.
    AgentStatus { machine: String, session: String },
    /// Send a follow-up prompt to any live session.
    Send {
        machine: String,
        session: String,
        text: String,
        /// Wait via push updates for the new turn to settle and print the session summary with `last_message`.
        #[arg(long)]
        wait: bool,
        /// Maximum seconds to wait when `--wait` is set.
        #[arg(long, default_value_t = 300)]
        timeout: u64,
    },
    /// Stop a session or cancel its running turn.
    Stop {
        machine: String,
        session: String,
        #[arg(long)]
        turn_only: bool,
        #[arg(long)]
        stop_all: bool,
    },
    /// Wait via push updates until a session is no longer working.
    Wait {
        machine: String,
        session: String,
        #[arg(long, default_value_t = 300)]
        timeout: u64,
        /// Wait for a new turn past this turn count instead of returning an already-idle prior turn.
        #[arg(long)]
        after_turn: Option<u32>,
    },
    /// Read a page of transcript entries from a session.
    Transcript {
        machine: String,
        session: String,
        #[arg(long, default_value_t = 20)]
        last: u32,
        #[arg(long)]
        before: Option<u64>,
        /// Keep only assistant outputs (`agent` entries), omitting prompts and tool calls.
        #[arg(long)]
        assistant_only: bool,
    },
    /// Start or poll a read-only diff review on a machine (`review`).
    Review {
        machine: String,
        /// Existing review id to poll instead of starting a new review.
        #[arg(long)]
        id: Option<String>,
        /// Session id whose checkout and default harness to review.
        #[arg(long)]
        session: Option<String>,
        /// Mesh project name to review (mutually exclusive with `--cwd`).
        #[arg(long)]
        project: Option<String>,
        /// Working directory on target machine to review.
        #[arg(long)]
        cwd: Option<String>,
        /// Base branch or commit (`HEAD` for uncommitted changes only).
        #[arg(long)]
        base: Option<String>,
        /// Reviewer focus instructions.
        #[arg(long)]
        focus: Option<String>,
        #[arg(long)]
        harness: Option<String>,
        #[arg(long)]
        model: Option<String>,
    },
    /// Run a shell command on a machine.
    Run {
        machine: String,
        command: String,
        #[arg(long)]
        cwd: Option<String>,
        #[arg(long)]
        background: bool,
        #[arg(long)]
        timeout: Option<u64>,
    },
    /// Check status of a background command.
    RunStatus { machine: String, id: String },
    /// Cancel a background command.
    RunCancel { machine: String, id: String },
    /// Sync a project (`sync <machine> <project>` or `sync <project> [--machine <m>]`).
    Sync {
        first: String,
        second: Option<String>,
        #[arg(long)]
        machine: Option<String>,
    },
    /// Send local files to a machine over iroh-blobs.
    SendFiles {
        machine: String,
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// Destination folder on the target machine (defaults to the node's receive folder).
        #[arg(long)]
        dest: Option<String>,
    },
    /// List Android emulators/phones and iOS simulators on one machine or all online machines.
    Devices { machine: Option<String> },
    /// Boot an Android emulator or iOS simulator (`device_boot`).
    DeviceBoot { machine: String, device: String },
    /// Shut down an Android emulator or iOS simulator (`device_shutdown`).
    DeviceShutdown { machine: String, device: String },
    /// Verify a device is on and optionally attach it to a session's Device tab (`device_show`).
    DeviceShow {
        machine: String,
        device: String,
        #[arg(long)]
        session: Option<String>,
    },
    /// Capture a JPEG screenshot from a booted device (`device_screenshot`).
    DeviceScreenshot {
        machine: String,
        device: String,
        /// Optional local file path to write the JPEG bytes to.
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long)]
        max_side: Option<u32>,
    },
    /// Tap a coordinate on a booted device (`device_tap`; normalized 0..1 unless `--pixels` is set).
    DeviceTap {
        machine: String,
        device: String,
        #[arg(allow_hyphen_values = true)]
        x: f32,
        #[arg(allow_hyphen_values = true)]
        y: f32,
        #[arg(long)]
        pixels: bool,
    },
    /// Swipe on a booted device (`device_swipe`; normalized 0..1 unless `--pixels` is set).
    DeviceSwipe {
        machine: String,
        device: String,
        #[arg(allow_hyphen_values = true)]
        x1: f32,
        #[arg(allow_hyphen_values = true)]
        y1: f32,
        #[arg(allow_hyphen_values = true)]
        x2: f32,
        #[arg(allow_hyphen_values = true)]
        y2: f32,
        #[arg(long)]
        duration_ms: Option<u64>,
        #[arg(long)]
        pixels: bool,
    },
    /// Type text on a booted device (`device_type`).
    DeviceType {
        machine: String,
        device: String,
        text: String,
    },
    /// Press a key or hardware button on a booted device (`device_press`).
    DevicePress {
        machine: String,
        device: String,
        key: String,
    },
    /// Read recent log lines from a booted device (`device_logs`).
    DeviceLogs {
        machine: String,
        device: String,
        #[arg(long)]
        lines: Option<u32>,
        #[arg(long)]
        filter: Option<String>,
    },
    /// Read labelled UI elements from a booted device (`device_ui`).
    DeviceUi { machine: String, device: String },
    /// Install an APK or .app bundle path located on the device's machine (`device_install`).
    DeviceInstall {
        machine: String,
        device: String,
        path: String,
    },
    /// Launch an app package, bundle id, or URL on a booted device (`device_launch`).
    DeviceLaunch {
        machine: String,
        device: String,
        target: String,
    },
    /// Stop an Android app and clear its data (`device_reset`).
    DeviceReset {
        machine: String,
        device: String,
        app: String,
    },
    /// Read a non-blocking snapshot of buffered mesh and session push events (`read_events`).
    ReadEvents {
        #[arg(long)]
        since: Option<u64>,
        #[arg(long)]
        machine: Option<String>,
        #[arg(long)]
        session: Option<String>,
        #[arg(long = "event")]
        events: Vec<String>,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Stream live JSONL mesh, project, session, and alert events until interrupted.
    Watch {
        /// Filter events to one machine (name or endpoint id).
        #[arg(long)]
        machine: Option<String>,
        /// Filter events to one session id.
        #[arg(long)]
        session: Option<String>,
        /// Filter to one or more event types (repeatable, e.g. --event session_settled --event alert_waiting).
        #[arg(long = "event")]
        events: Vec<String>,
    },
    /// Wait via push updates for the next matching mesh or session event, then print it as JSON.
    WaitEvent {
        /// Filter events to one machine (name or endpoint id).
        #[arg(long)]
        machine: Option<String>,
        /// Filter events to one session id.
        #[arg(long)]
        session: Option<String>,
        /// Event types to wait for (repeatable, e.g. --event session_settled --event alert_waiting).
        #[arg(long = "event")]
        events: Vec<String>,
        /// Maximum seconds to wait before timing out.
        #[arg(long, default_value_t = 300)]
        timeout: u64,
    },
    /// Show redacted Beep status across all paired machines (`beep_status`).
    BeepStatus,
    /// Read redacted Beep logs from a machine (`beep_logs`).
    BeepLogs {
        #[arg(long)]
        machine: Option<String>,
        #[arg(long)]
        minutes: Option<u32>,
        #[arg(long)]
        lines: Option<usize>,
        #[arg(long)]
        offset: Option<u32>,
        #[arg(long)]
        search: Option<String>,
        #[arg(long)]
        regex: bool,
        #[arg(long)]
        start: Option<String>,
        #[arg(long)]
        end: Option<String>,
    },
    /// Read redacted Beep metrics from a machine (`beep_metrics`).
    BeepMetrics {
        #[arg(long)]
        machine: Option<String>,
        #[arg(long)]
        period: Option<String>,
        #[arg(long)]
        limit: Option<u32>,
        #[arg(long)]
        offset: Option<u32>,
        #[arg(long)]
        search: Option<String>,
        #[arg(long)]
        regex: bool,
        #[arg(long)]
        start: Option<String>,
        #[arg(long)]
        end: Option<String>,
    },
    /// Submit a signed, redacted Beep problem report (`beep_report`), after user confirmation.
    BeepReport {
        description: String,
        /// `hour`, `today`, or `day` (default: `today`).
        #[arg(long)]
        period: Option<String>,
    },
    /// Read or update Beep user settings (`beep_settings`).
    Settings {
        #[command(subcommand)]
        action: SettingsCommand,
    },
    /// Print or install the beep-companion Agent Skill (SKILL.md).
    Skill {
        /// Install SKILL.md into `<dir>/beep-companion/SKILL.md` (defaults to `~/.agents/skills`).
        #[arg(long, num_args = 0..=1, default_missing_value = "")]
        install: Option<String>,
    },
    /// Check for or install the newest beep-companion release.
    Update {
        /// Check whether a newer release is available without installing it.
        #[arg(long)]
        check: bool,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    // Log to stderr so stdout stays clean for JSON and MCP stdio framing.
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    let dir = cli.dir.unwrap_or_else(CompanionPaths::default_dir);

    match cli.command {
        Command::Join {
            ticket,
            ticket_stdin,
            name,
        } => {
            let ticket = match (ticket.as_deref(), ticket_stdin) {
                (Some("-"), _) | (None, true) => {
                    use std::io::Read;
                    let mut buf = String::new();
                    std::io::stdin()
                        .read_to_string(&mut buf)
                        .context("failed to read ticket from stdin")?;
                    buf
                }
                (Some(raw), false) => raw.to_owned(),
                (None, false) => anyhow::bail!("provide <ticket> or pass --ticket-stdin"),
                (Some(_), true) => {
                    anyhow::bail!("pass either <ticket> or --ticket-stdin, not both")
                }
            };
            let companion = Companion::join(&dir, ticket.trim(), &name).await?;
            let me = companion.me();
            // Share a single CONNECT_WAIT deadline for initial PEER_ALPN state replication
            // so Key::Observer(me) and projects are persisted before exiting.
            let deadline = tokio::time::Instant::now() + CONNECT_WAIT;
            let _ = tokio::time::timeout_at(deadline, async {
                let mut updates = companion.mesh().updates();
                while !companion.mesh().is_companion(me) {
                    if updates.changed().await.is_err() {
                        break;
                    }
                }
            })
            .await;
            if let Some(remaining) = deadline.checked_duration_since(tokio::time::Instant::now()) {
                let _ = companion.wait_online(remaining).await;
            }
            let machines = companion.machines();
            companion.close().await?;
            if cli.json {
                print_json(&serde_json::json!({
                    "id": me,
                    "name": name,
                    "dir": dir,
                    "machines": machines,
                }))?;
            } else {
                println!(
                    "Joined mesh as {name} ({me}). Saved state in {}.",
                    dir.display()
                );
            }
            return Ok(());
        }
        Command::Leave => {
            Companion::leave(&dir).await?;
            if cli.json {
                print_json(&serde_json::json!({ "left": true, "dir": dir }))?;
            } else {
                println!("Removed mesh membership from {}.", dir.display());
            }
            return Ok(());
        }
        Command::Skill { install } => {
            if let Some(target_dir) = install {
                let base = if target_dir.trim().is_empty() {
                    dirs::home_dir()
                        .context("could not determine home directory")?
                        .join(".agents")
                        .join("skills")
                } else {
                    PathBuf::from(target_dir)
                };
                let dest = base.join("beep-companion").join("SKILL.md");
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent)
                        .with_context(|| format!("failed to create {}", parent.display()))?;
                }
                fs::write(&dest, COMPANION_SKILL)
                    .with_context(|| format!("failed to write {}", dest.display()))?;
                if cli.json {
                    print_json(&serde_json::json!({ "installed": dest }))?;
                } else {
                    println!("Installed beep-companion skill to {}", dest.display());
                }
            } else if cli.json {
                print_json(
                    &serde_json::json!({ "name": "beep-companion", "skill": COMPANION_SKILL }),
                )?;
            } else {
                print!("{COMPANION_SKILL}");
            }
            return Ok(());
        }
        Command::Update { check } => {
            let outcome = update::run(check).await?;
            if cli.json {
                print_json(&outcome)?;
            } else {
                match outcome {
                    UpdateOutcome::UpToDate { current, .. } => {
                        println!("beep-companion {current} is the newest");
                    }
                    UpdateOutcome::Ahead { current, latest } => {
                        println!(
                            "beep-companion {current} is newer than the newest release ({latest})"
                        );
                    }
                    UpdateOutcome::Available { current, latest } => {
                        println!(
                            "beep-companion {latest} is available (installed: {current}). Run `beep-companion update` to install it."
                        );
                    }
                    UpdateOutcome::Updated {
                        current,
                        latest,
                        path,
                    } => {
                        println!(
                            "Updated beep-companion from {current} to {latest} ({}). Restart any running `beep-companion mcp` process to use it.",
                            path.display()
                        );
                    }
                }
            }
            return Ok(());
        }
        Command::Mcp {
            notify,
            notify_level,
        } => {
            let level = match (notify, notify_level.as_deref()) {
                (_, Some(raw)) => Some(LogLevel::from_str(raw).map_err(anyhow::Error::msg)?),
                (true, None) => Some(LogLevel::Notice),
                (false, None) => None,
            };
            let companion = Companion::open(&dir).await?;
            let result = tokio::select! {
                res = mcp::serve_stdio_with_options(
                    companion.clone(),
                    McpOptions { notify_level: level },
                ) => res,
                _ = shutdown_signal() => Ok(()),
            };
            let _ = companion.close().await;
            return result;
        }
        Command::Watch {
            machine,
            session,
            events: event_names,
        } => {
            use std::io::{ErrorKind, Write};
            let validated =
                EventFilter::validate_events((!event_names.is_empty()).then_some(event_names))
                    .map_err(anyhow::Error::msg)?;
            let companion = Companion::open(&dir).await?;
            if machine.is_some() || session.is_some() {
                let deadline = tokio::time::Instant::now() + CONNECT_WAIT;
                wait_for_target_host(&companion, machine.as_deref(), session.as_deref(), deadline)
                    .await;
            }
            let filter = companion
                .resolve_event_filter(machine.as_deref(), session.as_deref(), validated)
                .await?;
            let mut events = companion.subscribe();
            let mut out = std::io::stdout();
            let mut write_err: Option<anyhow::Error> = None;
            loop {
                tokio::select! {
                    _ = shutdown_signal() => break,
                    event = events.next() => match event {
                        Some(event) => {
                            if !filter.matches(&event) {
                                continue;
                            }
                            match serde_json::to_string(&event) {
                                Ok(line) => {
                                    if let Err(err) = writeln!(out, "{line}") {
                                        if err.kind() != ErrorKind::BrokenPipe {
                                            write_err = Some(err.into());
                                        }
                                        break;
                                    }
                                }
                                Err(err) => {
                                    write_err = Some(err.into());
                                    break;
                                }
                            }
                        }
                        None => break,
                    }
                }
            }
            drop(events);
            let _ = companion.close().await;
            if let Some(err) = write_err {
                return Err(err);
            }
            return Ok(());
        }
        Command::WaitEvent {
            machine,
            session,
            events: event_names,
            timeout: timeout_secs,
        } => {
            if timeout_secs == 0 {
                anyhow::bail!("--timeout must be at least 1 second");
            }
            let explicit_events = !event_names.is_empty();
            let validated = EventFilter::validate_events(explicit_events.then_some(event_names))
                .map_err(anyhow::Error::msg)?;
            let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs);
            let companion = Companion::open(&dir).await?;
            let outcome: Result<Option<CompanionEvent>> = tokio::select! {
                _ = shutdown_signal() => Ok(None),
                found = tokio::time::timeout_at(deadline, async {
                    wait_for_target_host(
                        &companion,
                        machine.as_deref(),
                        session.as_deref(),
                        deadline,
                    )
                    .await;
                    let filter = companion
                        .resolve_event_filter(machine.as_deref(), session.as_deref(), validated)
                        .await?;
                    let mut baseline_machines: std::collections::HashMap<_, _> = companion
                        .machines()
                        .into_iter()
                        .map(|m| (m.id, m))
                        .collect();
                    let mut events = companion.subscribe();
                    while let Some(event) = events.next().await {
                        if let CompanionEvent::MachineChanged { ref machine } = event {
                            let same = baseline_machines.get(&machine.id) == Some(machine);
                            baseline_machines.remove(&machine.id);
                            if same {
                                continue;
                            }
                        }
                        if !explicit_events
                            && matches!(event, CompanionEvent::SessionsSnapshot { .. })
                        {
                            continue;
                        }
                        if filter.matches(&event) {
                            return Ok(Some(event));
                        }
                    }
                    anyhow::bail!("event stream closed before a matching event arrived")
                }) => match found {
                    Ok(res) => res,
                    Err(_) => anyhow::bail!("timed out after {timeout_secs}s waiting for event"),
                },
            };
            let _ = companion.close().await;
            if let Some(event) = outcome? {
                print_json(&event)?;
            }
            return Ok(());
        }
        other => run_one_shot(&dir, cli.json, other).await,
    }
}

async fn run_one_shot(dir: &PathBuf, json_out: bool, command: Command) -> Result<()> {
    let companion = Companion::open(dir).await?;
    let settle_all = matches!(
        command,
        Command::Status
            | Command::Machines
            | Command::Projects { .. }
            | Command::BeepStatus
            | Command::BeepReport { .. }
    );
    if settle_all {
        let _ = companion
            .wait_hosts_settled(None, CONNECT_WAIT, MULTI_HOST_SETTLE)
            .await;
    } else {
        let _ = companion.wait_online(CONNECT_WAIT).await;
    }

    let mut exit_code: Option<i32> = None;
    let outcome: Result<()> = async {
        match command {
            Command::Status => {
                let machines = companion.machines();
                if json_out {
                    print_json(&serde_json::json!({
                        "id": companion.me(),
                        "dir": dir,
                        "machines": machines,
                    }))?;
                } else {
                    println!("Companion id: {}", companion.me());
                    for machine in machines {
                        let state = if machine.online { "online" } else { "offline" };
                        println!("  {} ({}, {})", machine.name, machine.kind, state);
                    }
                }
            }
            Command::Machines => {
                let machines = companion.machines();
                if json_out {
                    print_json(&machines)?;
                } else {
                    for machine in machines {
                        let state = if machine.online { "online" } else { "offline" };
                        println!(
                            "{}\t{}\t{}\t{}",
                            machine.name, machine.kind, state, machine.id
                        );
                    }
                }
            }
            Command::MachineStatus { machine } => {
                let detail = companion.machine_status(&machine).await?;
                print_json(&detail)?;
            }
            Command::Projects { machine, project } => {
                let mut projects = companion.projects();
                if let Some(wanted) = project.as_deref() {
                    let wanted = wanted.trim();
                    projects.retain(|item| {
                        item.name.eq_ignore_ascii_case(wanted)
                            || item
                                .display_name
                                .as_deref()
                                .is_some_and(|label| label.eq_ignore_ascii_case(wanted))
                    });
                }
                if let Some(machine) = machine.as_deref() {
                    let target = companion.resolve_machine(machine)?.id;
                    for item in &mut projects {
                        item.checkouts.retain(|c| c.machine_id == target);
                    }
                    projects.retain(|item| !item.checkouts.is_empty());
                }
                if json_out {
                    print_json(&projects)?;
                } else {
                    for project in projects {
                        let hosts: Vec<String> = project
                            .checkouts
                            .iter()
                            .map(|c| format!("{}:{}", c.machine_name, c.folder))
                            .collect();
                        println!("{}\t{}", project.name, hosts.join(", "));
                    }
                }
            }
            Command::ProjectsHosts => {
                let hosts = companion.projects_hosts().await?;
                print_json(&hosts)?;
            }
            Command::ProjectsCreate {
                name,
                machines,
                folder,
                repo_host,
                repo_owner,
                public,
            } => {
                let repository = match (repo_host, repo_owner) {
                    (Some(host), Some(owner)) => Some(NewRepoArgs {
                        host,
                        owner,
                        private: Some(!public),
                    }),
                    (None, None) => None,
                    _ => anyhow::bail!("pass both --repo-host and --repo-owner, or neither"),
                };
                let created = companion
                    .projects_create(CreateProjectArgs {
                        name,
                        machines,
                        folder,
                        repository,
                    })
                    .await?;
                print_json(&created)?;
            }
            Command::ProjectsClone {
                url,
                machines,
                name,
                folder,
            } => {
                let cloned = companion
                    .projects_clone(CloneProjectArgs {
                        url,
                        machines,
                        name,
                        folder,
                    })
                    .await?;
                print_json(&cloned)?;
            }
            Command::ProjectsFound { machines } => {
                let found = companion.projects_found(machines).await?;
                print_json(&found)?;
            }
            Command::ProjectsImport { projects, machines } => {
                let imported = companion.projects_import(projects, machines).await?;
                print_json(&imported)?;
            }
            Command::Harnesses {
                first,
                second,
                machine,
            } => {
                let (target_machine, harness) = match (second, machine) {
                    (Some(h), None) => (Some(first), h),
                    (None, m) => (m, first),
                    (Some(_), Some(_)) => {
                        anyhow::bail!("use either `harnesses <machine> <harness>` or `harnesses <harness> --machine <machine>`")
                    }
                };
                let info = companion
                    .harness_info_on(target_machine.as_deref(), &harness)
                    .await?;
                print_json(&info)?;
            }
            Command::Sessions { machine, project } => {
                let sessions = companion
                    .list_sessions(machine.as_deref(), project.as_deref())
                    .await?;
                if json_out {
                    print_json(&sessions)?;
                } else {
                    for session in sessions {
                        println!(
                            "{}\t{}\t{}\t{:?}\t{}",
                            session.machine_name,
                            session.id,
                            session.agent,
                            session.status,
                            session.title
                        );
                    }
                }
            }
            Command::Start {
                machine,
                harness,
                prompt,
                project,
                cwd,
                worktree,
                model,
                title,
                persona,
                account,
                wait,
            } => {
                let view = companion
                    .start_agent(StartAgent {
                        machine: machine.clone(),
                        harness,
                        prompt,
                        project,
                        cwd,
                        worktree,
                        model,
                        title,
                        persona,
                        account,
                        wait: false,
                    })
                    .await?;
                if let Some(secs) = wait {
                    if secs == 0 {
                        anyhow::bail!(
                            "--wait must be at least 1 second (session {} started on {machine})",
                            view.id
                        );
                    }
                    companion
                        .wait_for_session(&machine, &view.id, Duration::from_secs(secs))
                        .await
                        .with_context(|| {
                            format!("session {} is still running on {machine}", view.id)
                        })?;
                    let final_view = companion.agent_status(&machine, &view.id).await?;
                    print_json(&final_view)?;
                } else {
                    print_json(&view)?;
                }
            }
            Command::AgentStatus { machine, session } => {
                let view = companion.agent_status(&machine, &session).await?;
                print_json(&view)?;
            }
            Command::Send {
                machine,
                session,
                text,
                wait,
                timeout,
            } => {
                if wait {
                    let settled = companion
                        .send_to_agent_and_wait(
                            &machine,
                            &session,
                            &text,
                            Duration::from_secs(timeout.max(1)),
                        )
                        .await?;
                    print_json(&settled)?;
                } else {
                    let reply = companion.send_to_agent(&machine, &session, &text).await?;
                    print_text_or_json(json_out, "reply", &reply)?;
                }
            }
            Command::Stop {
                machine,
                session,
                turn_only,
                stop_all,
            } => {
                let reply = companion
                    .stop_agent(&machine, &session, turn_only, stop_all)
                    .await?;
                print_text_or_json(json_out, "reply", &reply)?;
            }
            Command::Wait {
                machine,
                session,
                timeout,
                after_turn,
            } => {
                let settled = companion
                    .wait_for_session_after(
                        &machine,
                        &session,
                        Duration::from_secs(timeout.max(1)),
                        after_turn,
                    )
                    .await?;
                print_json(&settled)?;
            }
            Command::Transcript {
                machine,
                session,
                last,
                before,
                assistant_only,
            } => {
                let page = companion
                    .read_transcript_filtered(&machine, &session, last, before, assistant_only)
                    .await?;
                print_json(&page)?;
            }
            Command::Review {
                machine,
                id,
                session,
                project,
                cwd,
                base,
                focus,
                harness,
                model,
            } => {
                let view = companion
                    .review(ReviewArgs {
                        machine,
                        id,
                        session,
                        project,
                        cwd,
                        base,
                        focus,
                        harness,
                        model,
                    })
                    .await?;
                print_json(&view)?;
                if view.state == "failed" {
                    exit_code = Some(1);
                }
            }
            Command::Run {
                machine,
                command,
                cwd,
                background,
                timeout,
            } => {
                let output = companion
                    .remote_run(RemoteRun {
                        machine,
                        command: command.clone(),
                        cwd,
                        background,
                        timeout_secs: timeout,
                    })
                    .await?;
                print_text_or_json(json_out, "output", &output)?;
                if !background {
                    exit_code = remote_run_exit_code(&command, &output);
                }
            }
            Command::RunStatus { machine, id } => {
                let output = companion.remote_run_status(&machine, &id).await?;
                print_text_or_json(json_out, "output", &output)?;
            }
            Command::RunCancel { machine, id } => {
                let output = companion.remote_run_cancel(&machine, &id).await?;
                print_text_or_json(json_out, "output", &output)?;
            }
            Command::Sync {
                first,
                second,
                machine,
            } => {
                let (target_machine, project) = match (second, machine) {
                    (Some(proj), None) => (Some(first), proj),
                    (None, m) => (m, first),
                    (Some(_), Some(_)) => {
                        anyhow::bail!("use either `sync <machine> <project>` or `sync <project> --machine <machine>`")
                    }
                };
                let output = companion
                    .sync_project_on(target_machine.as_deref(), &project)
                    .await?;
                print_text_or_json(json_out, "output", &output)?;
            }
            Command::SendFiles {
                machine,
                paths,
                dest,
            } => {
                let results = companion
                    .send_files(&machine, &paths, dest.as_deref())
                    .await?;
                if json_out {
                    print_json(&results)?;
                } else {
                    for line in results {
                        println!("{line}");
                    }
                }
            }
            Command::Devices { machine } => {
                if let Some(machine) = machine {
                    let result = companion.device(&machine, DeviceAction::List).await?;
                    print_json(&result)?;
                } else {
                    let all = companion.list_devices(None).await?;
                    print_json(&all)?;
                }
            }
            Command::DeviceBoot { machine, device } => {
                let res = companion
                    .device(
                        &machine,
                        DeviceAction::Boot {
                            id: DeviceId(device),
                        },
                    )
                    .await?;
                print_device_result(json_out, res, None)?;
            }
            Command::DeviceShutdown { machine, device } => {
                let res = companion
                    .device(
                        &machine,
                        DeviceAction::Shutdown {
                            id: DeviceId(device),
                        },
                    )
                    .await?;
                print_device_result(json_out, res, None)?;
            }
            Command::DeviceShow {
                machine,
                device,
                session,
            } => {
                let res = companion
                    .device(
                        &machine,
                        DeviceAction::Show {
                            id: DeviceId(device),
                            session,
                        },
                    )
                    .await?;
                print_device_result(json_out, res, None)?;
            }
            Command::DeviceScreenshot {
                machine,
                device,
                out,
                max_side,
            } => {
                let res = companion
                    .device(
                        &machine,
                        DeviceAction::Screenshot {
                            id: DeviceId(device),
                            max_side,
                        },
                    )
                    .await?;
                print_device_result(json_out, res, out.as_deref())?;
            }
            Command::DeviceTap {
                machine,
                device,
                x,
                y,
                pixels,
            } => {
                let res = companion
                    .device(
                        &machine,
                        DeviceAction::TapAt {
                            id: DeviceId(device),
                            x,
                            y,
                            pixels,
                        },
                    )
                    .await?;
                print_device_result(json_out, res, None)?;
            }
            Command::DeviceSwipe {
                machine,
                device,
                x1,
                y1,
                x2,
                y2,
                duration_ms,
                pixels,
            } => {
                let res = companion
                    .device(
                        &machine,
                        DeviceAction::SwipeAt {
                            id: DeviceId(device),
                            x1,
                            y1,
                            x2,
                            y2,
                            duration_ms,
                            pixels,
                        },
                    )
                    .await?;
                print_device_result(json_out, res, None)?;
            }
            Command::DeviceType {
                machine,
                device,
                text,
            } => {
                let res = companion
                    .device(
                        &machine,
                        DeviceAction::Type {
                            id: DeviceId(device),
                            text,
                        },
                    )
                    .await?;
                print_device_result(json_out, res, None)?;
            }
            Command::DevicePress {
                machine,
                device,
                key,
            } => {
                let (parsed_key, parsed_button) = parse_key_or_button(&key)?;
                let res = companion
                    .device(
                        &machine,
                        DeviceAction::Press {
                            id: DeviceId(device),
                            key: parsed_key,
                            button: parsed_button,
                        },
                    )
                    .await?;
                print_device_result(json_out, res, None)?;
            }
            Command::DeviceLogs {
                machine,
                device,
                lines,
                filter,
            } => {
                let res = companion
                    .device(
                        &machine,
                        DeviceAction::Logs {
                            id: DeviceId(device),
                            lines,
                            filter,
                        },
                    )
                    .await?;
                print_device_result(json_out, res, None)?;
            }
            Command::DeviceUi { machine, device } => {
                let res = companion
                    .device(
                        &machine,
                        DeviceAction::Ui {
                            id: DeviceId(device),
                        },
                    )
                    .await?;
                print_device_result(json_out, res, None)?;
            }
            Command::DeviceInstall {
                machine,
                device,
                path,
            } => {
                let res = companion
                    .device(
                        &machine,
                        DeviceAction::Install {
                            id: DeviceId(device),
                            path,
                        },
                    )
                    .await?;
                print_device_result(json_out, res, None)?;
            }
            Command::DeviceLaunch {
                machine,
                device,
                target,
            } => {
                let res = companion
                    .device(
                        &machine,
                        DeviceAction::Launch {
                            id: DeviceId(device),
                            target,
                        },
                    )
                    .await?;
                print_device_result(json_out, res, None)?;
            }
            Command::DeviceReset {
                machine,
                device,
                app,
            } => {
                let res = companion
                    .device(
                        &machine,
                        DeviceAction::Reset {
                            id: DeviceId(device),
                            app,
                        },
                    )
                    .await?;
                print_device_result(json_out, res, None)?;
            }
            Command::ReadEvents {
                since,
                machine,
                session,
                events,
                limit,
            } => {
                if limit == 0 {
                    anyhow::bail!("--limit must be at least 1");
                }
                let validated =
                    EventFilter::validate_events((!events.is_empty()).then_some(events))
                        .map_err(anyhow::Error::msg)?;
                let filter = companion
                    .resolve_event_filter(machine.as_deref(), session.as_deref(), validated)
                    .await?;
                let snapshot =
                    mcp::read_initial_events(&companion, since, &filter, limit, Duration::from_secs(2))
                        .await;
                print_json(&snapshot)?;
            }
            Command::BeepStatus => {
                let status = companion.beep_status().await?;
                print_text_or_json(json_out, "status", &status)?;
            }
            Command::BeepLogs {
                machine,
                minutes,
                lines,
                offset,
                search,
                regex,
                start,
                end,
            } => {
                let logs = companion
                    .beep_logs(LogsQuery {
                        machine,
                        minutes,
                        lines,
                        offset,
                        search,
                        regex: regex.then_some(true),
                        start,
                        end,
                    })
                    .await?;
                print_text_or_json(json_out, "logs", &logs)?;
            }
            Command::BeepMetrics {
                machine,
                period,
                limit,
                offset,
                search,
                regex,
                start,
                end,
            } => {
                let metrics = companion
                    .beep_metrics(MetricsQueryArgs {
                        machine,
                        period,
                        limit,
                        offset,
                        search,
                        regex: regex.then_some(true),
                        start,
                        end,
                    })
                    .await?;
                print_text_or_json(json_out, "metrics", &metrics)?;
            }
            Command::BeepReport {
                description,
                period,
            } => {
                let receipt = companion
                    .beep_report(&description, period.as_deref())
                    .await?;
                print_text_or_json(json_out, "report", &receipt)?;
            }
            Command::Settings { action } => match action {
                SettingsCommand::Get { key } => {
                    let settings = companion.settings_get(key.as_deref())?;
                    print_json(&settings)?;
                }
                SettingsCommand::Set {
                    key,
                    value,
                    desktop,
                } => {
                    let parsed_value = serde_json::from_str::<serde_json::Value>(&value)
                        .unwrap_or_else(|_| serde_json::Value::String(value));
                    let reply = companion
                        .settings_set(&key, parsed_value, desktop.as_deref())
                        .await?;
                    print_text_or_json(json_out, "reply", &reply)?;
                }
            },
            Command::Join { .. }
            | Command::Leave
            | Command::Mcp { .. }
            | Command::Watch { .. }
            | Command::WaitEvent { .. }
            | Command::Skill { .. }
            | Command::Update { .. } => unreachable!(),
        }
        Ok(())
    }
    .await;

    let _ = companion.close().await;
    outcome?;
    if let Some(code) = exit_code {
        std::process::exit(code);
    }
    Ok(())
}

fn print_text_or_json(json_out: bool, field: &str, text: &str) -> Result<()> {
    if json_out {
        let mut map = serde_json::Map::new();
        map.insert(field.to_owned(), serde_json::Value::String(text.to_owned()));
        print_json(&serde_json::Value::Object(map))
    } else {
        println!("{text}");
        Ok(())
    }
}

fn print_device_result(
    json_out: bool,
    result: DeviceResult,
    out_file: Option<&std::path::Path>,
) -> Result<()> {
    match result {
        DeviceResult::Screenshot {
            width,
            height,
            jpeg,
        } => {
            if let Some(path) = out_file {
                if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                    fs::create_dir_all(parent)
                        .with_context(|| format!("failed to create {}", parent.display()))?;
                }
                fs::write(path, &jpeg)
                    .with_context(|| format!("failed to write {}", path.display()))?;
                if json_out {
                    print_json(&serde_json::json!({
                        "width": width,
                        "height": height,
                        "bytes": jpeg.len(),
                        "path": path,
                    }))?;
                } else {
                    println!(
                        "Saved screenshot ({width}x{height}, {} bytes) to {}",
                        jpeg.len(),
                        path.display()
                    );
                }
            } else if json_out {
                print_json(&serde_json::json!({
                    "width": width,
                    "height": height,
                    "mime_type": "image/jpeg",
                    "data_base64": STANDARD.encode(&jpeg),
                }))?;
            } else {
                println!(
                    "Screenshot {width}x{height} ({} bytes JPEG; pass --out <file.jpg> to save or --json for base64)",
                    jpeg.len()
                );
            }
        }
        DeviceResult::Logs { text } => print_text_or_json(json_out, "logs", &text)?,
        DeviceResult::Done => print_text_or_json(json_out, "status", "Done.")?,
        other => print_json(&other)?,
    }
    Ok(())
}

fn parse_key_or_button(raw: &str) -> Result<(Option<DeviceKey>, Option<DeviceButton>)> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "return" | "enter" => Ok((Some(DeviceKey::Return), None)),
        "delete" | "backspace" => Ok((Some(DeviceKey::Delete), None)),
        "tab" => Ok((Some(DeviceKey::Tab), None)),
        "escape" | "esc" => Ok((Some(DeviceKey::Escape), None)),
        "left" => Ok((Some(DeviceKey::Left), None)),
        "right" => Ok((Some(DeviceKey::Right), None)),
        "up" => Ok((Some(DeviceKey::Up), None)),
        "down" => Ok((Some(DeviceKey::Down), None)),
        "home" => Ok((None, Some(DeviceButton::Home))),
        "back" => Ok((None, Some(DeviceButton::Back))),
        "app_switch" | "recents" => Ok((None, Some(DeviceButton::AppSwitch))),
        "power" => Ok((None, Some(DeviceButton::Power))),
        "volume_up" => Ok((None, Some(DeviceButton::VolumeUp))),
        "volume_down" => Ok((None, Some(DeviceButton::VolumeDown))),
        "rotate" => Ok((None, Some(DeviceButton::Rotate))),
        other => anyhow::bail!(
            "unknown key or button {other:?} (expected return, delete, tab, escape, left, right, up, down, home, back, app_switch, power, volume_up, volume_down, or rotate)"
        ),
    }
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async {
                if let Some(sig) = sigterm.as_mut() {
                    let _ = sig.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// Parses the status header returned by `peer_tools::status_text` (`"<command>: <state>"`)
/// and returns a non-zero exit code when a foreground command did not complete cleanly.
fn remote_run_exit_code(command: &str, output: &str) -> Option<i32> {
    let prefix = format!("{command}: ");
    // The command itself can span lines, so the state is found after all of it.
    let state = output.strip_prefix(&prefix)?.lines().next()?;
    if state == "completed" {
        return None;
    }
    if let Some(rest) = state.strip_prefix("failed (exit code ")
        && let Some(num) = rest.strip_suffix(')')
        && let Ok(code) = num.trim().parse::<i32>()
    {
        return Some(code.clamp(1, 255));
    }
    Some(1)
}

fn print_json<T: serde::Serialize>(value: &T) -> Result<()> {
    println!(
        "{}",
        serde_json::to_string_pretty(value).context("failed to encode JSON output")?
    );
    Ok(())
}

async fn wait_for_target_host(
    companion: &Companion,
    machine: Option<&str>,
    session: Option<&str>,
    deadline: tokio::time::Instant,
) {
    let connect_deadline = (tokio::time::Instant::now() + CONNECT_WAIT).min(deadline);
    let wanted = machine
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            session
                .and_then(|s| s.trim().split_once('@'))
                .map(|(_, host)| host.trim())
                .filter(|s| !s.is_empty())
        });

    if let Some(remaining) = connect_deadline.checked_duration_since(tokio::time::Instant::now()) {
        if wanted.is_some() {
            let _ = companion.wait_online(remaining).await;
        } else {
            let settle = MULTI_HOST_SETTLE.min(remaining);
            let _ = companion.wait_hosts_settled(None, remaining, settle).await;
        }
    }

    if let Some(target) = wanted
        && let Ok(host) = companion.resolve_machine(target)
        && !host.online
        && let Some(remaining) =
            connect_deadline.checked_duration_since(tokio::time::Instant::now())
    {
        let _ = companion.wait_machine_online(host.id, remaining).await;
    }
}

#[cfg(test)]
mod tests {
    use super::{Cli, Command, SettingsCommand, remote_run_exit_code};
    use clap::Parser;

    #[test]
    fn a_failed_command_of_several_lines_gives_its_exit_code() {
        let command = "cd /srv/project\nfalse";
        let output = format!("{command}: failed (exit code 3)\nsome output");

        assert_eq!(remote_run_exit_code(command, &output), Some(3));
        assert_eq!(
            remote_run_exit_code(command, &format!("{command}: completed")),
            None
        );
    }

    #[test]
    fn cli_parses_all_parity_subcommands_and_backwards_compatible_forms() {
        let clone = Cli::try_parse_from([
            "beep-companion",
            "projects-clone",
            "https://example.test/org/app.git",
            "--machine",
            "build-box",
            "--name",
            "org/app",
        ])
        .expect("projects-clone parses");
        assert!(matches!(clone.command, Command::ProjectsClone { .. }));

        let create = Cli::try_parse_from([
            "beep-companion",
            "projects-create",
            "org/new-app",
            "--machine",
            "build-box",
            "--repo-host",
            "github.com",
            "--repo-owner",
            "org",
        ])
        .expect("projects-create parses");
        assert!(matches!(create.command, Command::ProjectsCreate { .. }));

        let found =
            Cli::try_parse_from(["beep-companion", "projects-found", "--machine", "build-box"])
                .expect("projects-found parses");
        assert!(matches!(found.command, Command::ProjectsFound { .. }));

        let import = Cli::try_parse_from(["beep-companion", "projects-import", "org/app"])
            .expect("projects-import parses");
        assert!(matches!(import.command, Command::ProjectsImport { .. }));

        // `start` works without `--harness` and accepts `--persona`, `--account`, and bare `--wait`.
        let start = Cli::try_parse_from([
            "beep-companion",
            "start",
            "build-box",
            "--prompt",
            "run cargo test",
            "--persona",
            "reviewer",
            "--account",
            "work",
            "--wait",
        ])
        .expect("start without harness parses");
        match start.command {
            Command::Start {
                harness,
                persona,
                account,
                wait,
                ..
            } => {
                assert_eq!(harness, None);
                assert_eq!(persona.as_deref(), Some("reviewer"));
                assert_eq!(account.as_deref(), Some("work"));
                assert_eq!(wait, Some(45));
            }
            _ => panic!("expected Command::Start"),
        }

        // `harnesses` and `sync` accept both legacy two-arg and new single-arg forms.
        assert!(Cli::try_parse_from(["beep-companion", "harnesses", "build-box", "codex"]).is_ok());
        assert!(Cli::try_parse_from(["beep-companion", "harnesses", "codex"]).is_ok());
        assert!(Cli::try_parse_from(["beep-companion", "sync", "build-box", "org/app"]).is_ok());
        assert!(Cli::try_parse_from(["beep-companion", "sync", "org/app"]).is_ok());

        // `agents` alias, `review`, device subcommands, `read-events`, diagnostics, and `settings`.
        assert!(matches!(
            Cli::try_parse_from(["beep-companion", "agents"])
                .unwrap()
                .command,
            Command::Sessions { .. }
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "beep-companion",
                "review",
                "build-box",
                "--project",
                "org/app",
                "--base",
                "HEAD"
            ])
            .unwrap()
            .command,
            Command::Review { .. }
        ));
        assert!(matches!(
            Cli::try_parse_from(["beep-companion", "devices"])
                .unwrap()
                .command,
            Command::Devices { machine: None }
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "beep-companion",
                "device-show",
                "build-box",
                "emu-1",
                "--session",
                "s1"
            ])
            .unwrap()
            .command,
            Command::DeviceShow { .. }
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "beep-companion",
                "device-tap",
                "build-box",
                "emu-1",
                "540",
                "1200",
                "--pixels"
            ])
            .unwrap()
            .command,
            Command::DeviceTap { pixels: true, .. }
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "beep-companion",
                "device-swipe",
                "build-box",
                "emu-1",
                "0.5",
                "0.8",
                "0.5",
                "0.2",
                "--duration-ms",
                "400"
            ])
            .unwrap()
            .command,
            Command::DeviceSwipe {
                duration_ms: Some(400),
                ..
            }
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "beep-companion",
                "read-events",
                "--event",
                "session_settled"
            ])
            .unwrap()
            .command,
            Command::ReadEvents { .. }
        ));
        assert!(matches!(
            Cli::try_parse_from(["beep-companion", "beep-status"])
                .unwrap()
                .command,
            Command::BeepStatus
        ));
        assert!(matches!(
            Cli::try_parse_from(["beep-companion", "beep-logs", "--minutes", "15"])
                .unwrap()
                .command,
            Command::BeepLogs { .. }
        ));
        assert!(matches!(
            Cli::try_parse_from(["beep-companion", "beep-metrics", "--period", "1h"])
                .unwrap()
                .command,
            Command::BeepMetrics { .. }
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "beep-companion",
                "beep-report",
                "sync stalled",
                "--period",
                "hour"
            ])
            .unwrap()
            .command,
            Command::BeepReport { .. }
        ));
        let set_cmd = Cli::try_parse_from([
            "beep-companion",
            "settings",
            "set",
            "flsh.zdr",
            "true",
            "--desktop",
            "studio-mac",
        ])
        .expect("settings set parses");
        assert!(matches!(
            set_cmd.command,
            Command::Settings {
                action: SettingsCommand::Set { .. }
            }
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "beep-companion",
                "send",
                "build-box",
                "s1",
                "continue",
                "--wait",
                "--timeout",
                "90"
            ])
            .unwrap()
            .command,
            Command::Send {
                wait: true,
                timeout: 90,
                ..
            }
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "beep-companion",
                "wait",
                "build-box",
                "s1",
                "--after-turn",
                "4"
            ])
            .unwrap()
            .command,
            Command::Wait {
                after_turn: Some(4),
                ..
            }
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "beep-companion",
                "transcript",
                "build-box",
                "s1",
                "--last",
                "1",
                "--assistant-only"
            ])
            .unwrap()
            .command,
            Command::Transcript {
                last: 1,
                assistant_only: true,
                ..
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["beep-companion", "update"])
                .unwrap()
                .command,
            Command::Update { check: false }
        ));
        assert!(matches!(
            Cli::try_parse_from(["beep-companion", "update", "--check"])
                .unwrap()
                .command,
            Command::Update { check: true }
        ));
    }
}
