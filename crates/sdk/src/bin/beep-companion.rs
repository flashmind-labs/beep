//! Standalone Beep companion CLI and stdio MCP server binary.

use anyhow::{Context, Result};
use beep_sdk::{
    Companion, CompanionEvent, CompanionPaths, DeviceAction, EventFilter, RemoteRun, StartAgent,
    mcp::{self, LogLevel, McpOptions},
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
    Projects,
    /// Inspect available models for a coding harness on a machine.
    Harnesses { machine: String, harness: String },
    /// List active coding agent sessions across one or all online machines.
    Sessions {
        #[arg(long)]
        machine: Option<String>,
        #[arg(long)]
        project: Option<String>,
    },
    /// Start a standalone coding agent session on a machine.
    Start {
        machine: String,
        #[arg(long)]
        harness: String,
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
        /// Wait up to this many seconds for the turn to settle.
        #[arg(long)]
        wait: Option<u64>,
    },
    /// Show status of an agent session.
    AgentStatus { machine: String, session: String },
    /// Send a follow-up message to a session.
    Send {
        machine: String,
        session: String,
        text: String,
    },
    /// Stop an agent session or cancel its running turn.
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
    },
    /// Read a page of transcript entries from a session.
    Transcript {
        machine: String,
        session: String,
        #[arg(long, default_value_t = 20)]
        last: u32,
        #[arg(long)]
        before: Option<u64>,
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
    /// Sync a project on a machine.
    Sync { machine: String, project: String },
    /// Send local files to a machine over iroh-blobs.
    SendFiles {
        machine: String,
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// Destination folder on the target machine (defaults to the node's receive folder).
        #[arg(long)]
        dest: Option<String>,
    },
    /// List Android emulators/phones and iOS simulators on a machine.
    Devices { machine: String },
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
    /// Print or install the beep-companion Agent Skill (SKILL.md).
    Skill {
        /// Install SKILL.md into `<dir>/beep-companion/SKILL.md` (defaults to `~/.agents/skills`).
        #[arg(long, num_args = 0..=1, default_missing_value = "")]
        install: Option<String>,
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
    let _ = companion.wait_online(CONNECT_WAIT).await;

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
            Command::Projects => {
                let projects = companion.projects();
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
            Command::Harnesses { machine, harness } => {
                let info = companion.harness_info(&machine, &harness).await?;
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
            } => {
                let reply = companion.send_to_agent(&machine, &session, &text).await?;
                if json_out {
                    print_json(&serde_json::json!({ "reply": reply }))?;
                } else {
                    println!("{reply}");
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
                if json_out {
                    print_json(&serde_json::json!({ "reply": reply }))?;
                } else {
                    println!("{reply}");
                }
            }
            Command::Wait {
                machine,
                session,
                timeout,
            } => {
                let settled = companion
                    .wait_for_session(&machine, &session, Duration::from_secs(timeout.max(1)))
                    .await?;
                print_json(&settled)?;
            }
            Command::Transcript {
                machine,
                session,
                last,
                before,
            } => {
                let page = companion
                    .read_transcript(&machine, &session, last, before)
                    .await?;
                print_json(&page)?;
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
                if json_out {
                    print_json(&serde_json::json!({ "output": output }))?;
                } else {
                    println!("{output}");
                }
                if !background {
                    exit_code = remote_run_exit_code(&command, &output);
                }
            }
            Command::RunStatus { machine, id } => {
                let output = companion.remote_run_status(&machine, &id).await?;
                if json_out {
                    print_json(&serde_json::json!({ "output": output }))?;
                } else {
                    println!("{output}");
                }
            }
            Command::RunCancel { machine, id } => {
                let output = companion.remote_run_cancel(&machine, &id).await?;
                if json_out {
                    print_json(&serde_json::json!({ "output": output }))?;
                } else {
                    println!("{output}");
                }
            }
            Command::Sync { machine, project } => {
                let output = companion.sync_project(&machine, &project).await?;
                if json_out {
                    print_json(&serde_json::json!({ "output": output }))?;
                } else {
                    println!("{output}");
                }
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
                let result = companion.device(&machine, DeviceAction::List).await?;
                print_json(&result)?;
            }
            Command::Join { .. }
            | Command::Leave
            | Command::Mcp { .. }
            | Command::Watch { .. }
            | Command::WaitEvent { .. }
            | Command::Skill { .. } => unreachable!(),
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
    let first_line = output.lines().next()?;
    let state = first_line.strip_prefix(&prefix)?;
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
    if let Some(remaining) = connect_deadline.checked_duration_since(tokio::time::Instant::now()) {
        let _ = companion.wait_online(remaining).await;
    }

    let wanted = machine
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            session
                .and_then(|s| s.trim().split_once('@'))
                .map(|(_, host)| host.trim())
                .filter(|s| !s.is_empty())
        });

    if let Some(target) = wanted
        && let Ok(host) = companion.resolve_machine(target)
        && !host.online
        && let Some(remaining) =
            connect_deadline.checked_duration_since(tokio::time::Instant::now())
    {
        let _ = companion.wait_machine_online(host.id, remaining).await;
    }
}
