//! Standalone Beep companion CLI and stdio MCP server binary.

use anyhow::{Context, Result};
use beep_sdk::{Companion, CompanionPaths, DeviceAction, RemoteRun, StartAgent, mcp};
use clap::{Parser, Subcommand};
use std::{path::PathBuf, time::Duration};
use tracing_subscriber::EnvFilter;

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
    Mcp,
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
        #[arg(long)]
        dest: Option<String>,
    },
    /// List Android emulators/phones and iOS simulators on a machine.
    Devices { machine: String },
    /// Stream live JSONL mesh, project, session, and alert events until interrupted.
    Watch,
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
            // Wait briefly for initial PEER_ALPN state replication so Key::Observer(me)
            // and projects are persisted before exiting.
            let _ = tokio::time::timeout(CONNECT_WAIT, async {
                let mut updates = companion.mesh().updates();
                while !companion.mesh().is_companion(me) {
                    if updates.changed().await.is_err() {
                        break;
                    }
                }
            })
            .await;
            let _ = companion.wait_online(CONNECT_WAIT).await;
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
        Command::Mcp => {
            let companion = Companion::open(&dir).await?;
            let result = mcp::serve_stdio(companion.clone()).await;
            let _ = companion.close().await;
            return result;
        }
        Command::Watch => {
            let companion = Companion::open(&dir).await?;
            let mut events = companion.subscribe();
            loop {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => break,
                    event = events.next() => match event {
                        Some(event) => println!("{}", serde_json::to_string(&event)?),
                        None => break,
                    }
                }
            }
            drop(events);
            let _ = companion.close().await;
            return Ok(());
        }
        other => run_one_shot(&dir, cli.json, other).await,
    }
}

async fn run_one_shot(dir: &PathBuf, json_out: bool, command: Command) -> Result<()> {
    let companion = Companion::open(dir).await?;
    let _ = companion.wait_online(CONNECT_WAIT).await;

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
                    let settled = companion
                        .wait_for_session(&machine, &view.id, Duration::from_secs(secs.max(1)))
                        .await?;
                    print_json(&settled)?;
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
                        command,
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
            Command::Join { .. } | Command::Leave | Command::Mcp | Command::Watch => unreachable!(),
        }
        Ok(())
    }
    .await;

    let _ = companion.close().await;
    outcome
}

fn print_json<T: serde::Serialize>(value: &T) -> Result<()> {
    println!(
        "{}",
        serde_json::to_string_pretty(value).context("failed to encode JSON output")?
    );
    Ok(())
}
