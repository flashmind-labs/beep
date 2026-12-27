//! The `beep-node` command line.

use beep_node::{
    agents::{Agents, Parts, claude::hooks},
    link::{self, peers, state},
    machine::{env, host, service},
    tools,
    upkeep::update,
};
use beep_proto::SessionId;

use anyhow::{Context, Result};
use beep_proto::logging::{self, RollingFile};
use beep_report::Period;
use clap::{FromArgMatches, Parser, Subcommand};
use std::{
    path::{Path, PathBuf},
    process,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{runtime::Builder, sync::oneshot};
use tokio_util::task::AbortOnDropHandle;

mod cli;

#[derive(Parser)]
#[command(version, about = "Lets Beep run work on this machine")]
struct Cli {
    /// Where the key and settings live; the user's config folder by default.
    #[arg(long, global = true)]
    dir: Option<PathBuf>,
    /// Shares this folder through `files/1`, for `run`, before the folders
    /// in `node.toml`.
    #[arg(long, global = true, env = "BEEP_NODE_WORKSPACE")]
    workspace: Option<PathBuf>,
    /// Logs to this file, a new one each day, instead of stderr. The
    /// Windows service uses it, having no console.
    #[arg(long, global = true, hide = true)]
    log_file: Option<PathBuf>,
    /// Stops when the process that started this one exits, or elsewhere
    /// when its stdin closes. The Windows service uses it, as ending a
    /// scheduled task ends only that process, and so does a Windows node for
    /// the node it runs in WSL.
    #[arg(long, global = true, hide = true)]
    with_parent: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Retired: machines join a mesh with `beep-node mesh join <ticket>`.
    #[command(hide = true)]
    Setup {
        /// Whatever an older script passes, read only to say it is retired.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Serves Beep in this terminal until stopped.
    ///
    /// Serves Beep to the devices of this machine's mesh until stopped.
    /// Makes this machine's key on the first run. Installs Claude Code hooks
    /// while running and removes them when it stops.
    Run,
    /// This machine's mesh of devices.
    ///
    /// A desktop starts a mesh and brings machines in; a node can only join.
    Mesh {
        #[command(subcommand)]
        action: MeshAction,
    },
    /// Prints what this machine reports to Beep.
    Env,
    /// Prints this machine's id in the mesh, once it made its key.
    Id,
    /// Installs or removes the background service.
    ///
    /// Runs the node in the background as a service: a systemd user unit on
    /// Linux, a LaunchAgent on macOS, a scheduled task on Windows.
    Service {
        #[command(subcommand)]
        action: ServiceAction,
    },
    /// Installs the newest beep-node and restarts the service.
    ///
    /// Installs the newest beep-node over this one and restarts the
    /// service running it, as rerunning the installer does.
    Update {
        /// Only says whether a newer version is out.
        #[arg(long)]
        check: bool,
        /// Restarts at once, without waiting for agent turns to finish.
        #[arg(long)]
        now: bool,
        /// The most minutes to wait for agent turns to finish.
        #[arg(long, default_value_t = update::WAIT_MINUTES)]
        wait: u64,
    },
    /// Installs or removes the Claude Code hooks.
    ///
    /// Claude Code hooks that tell the node when a session started outside
    /// Beep ends a turn or waits for the user. Run manages the user's hooks
    /// automatically; these commands also work with project settings.
    Hooks {
        #[command(subcommand)]
        action: HooksAction,
        /// The settings file to change, such as a project's
        /// `.claude/settings.local.json`. Defaults to the user's.
        #[arg(long, global = true)]
        settings: Option<PathBuf>,
    },
    /// Run by a Claude Code hook: hands the event on stdin to the node.
    #[command(hide = true)]
    Hook {
        /// The hook's event; the input on stdin names it too.
        event: Option<String>,
    },
    /// Run by a coding agent the node started: the Beep MCP server on
    /// stdio, served by the running node.
    #[command(hide = true)]
    Mcp {
        /// The node's id of the agent's session.
        #[arg(long)]
        session: SessionId,
    },
    /// Started by the node: keeps its terminals running while it restarts.
    #[cfg(unix)]
    #[command(hide = true)]
    PtyHost,
    /// Lists the Claude Code sessions started outside Beep.
    Sessions {
        #[arg(long, default_value_t = 20)]
        limit: u32,
    },
    /// Shows the service's log.
    ///
    /// Shows the service's log, without the info lines of iroh and the
    /// networking crates under it (warnings and errors still show).
    Logs {
        /// How far back to start, such as 45s, 30m, 1h or 2d.
        #[arg(long, default_value = "1h", value_parser = service::logs::parse_since)]
        since: Duration,
        /// Keeps printing new lines as they are written.
        #[arg(short, long)]
        follow: bool,
        /// Shows only the last N lines, after leaving out the noise.
        #[arg(short = 'n', long, value_name = "N")]
        lines: Option<usize>,
        /// Shows every line, the networking crates' too.
        #[arg(long)]
        all: bool,
    },
    /// Shows the node, its peers and project sync.
    ///
    /// Asks the node running from `--dir`: its version and how long it has
    /// run, this machine's name and id, the mesh and its devices (online, or
    /// when last seen), and for each project whether it is in sync, syncing,
    /// waiting for Syncthing, missing its folder, or not syncing and why.
    /// Says so when no node is running.
    #[command(visible_aliases = ["s", "st"])]
    Status {
        /// Prints nothing, and fails when no node runs from `--dir`.
        #[arg(short, long)]
        quiet: bool,
    },
    /// Sends a problem report with every machine's log to Beep.
    ///
    /// Collects the log, status, version and OS of every machine of the
    /// mesh through the node running from `--dir` (this machine alone when
    /// none runs), shows what it will send, and sends it once you agree.
    /// Afterwards it can open a GitHub issue with your own `gh`, without
    /// logs or machine names.
    Report {
        /// How far back the logs reach: hour, today or day.
        #[arg(long, default_value = "today")]
        period: Period,
        /// Sends without asking, and opens no GitHub issue.
        #[arg(long)]
        yes: bool,
        /// What happened; asked for when not given.
        #[arg(long, value_name = "TEXT")]
        message: Option<String>,
    },
    /// Says that this machine was put back from a backup. Run it after the restore
    /// and before the node starts: it then takes what the other machines did since
    /// the backup, and sends them what it does from now on.
    Restored,
    /// Prints the version.
    Version,
}

#[derive(Subcommand)]
enum MeshAction {
    /// Joins the mesh a desktop's ticket names.
    ///
    /// Joins in the node running from this folder, and starts it as a
    /// service first when none runs.
    Join {
        /// The ticket, or `-` to read it from stdin, which keeps it out of
        /// process listings and shell history.
        ticket: String,
        /// The folder to look for git checkouts in, as for `setup`.
        #[arg(long)]
        search: Option<String>,
    },
    /// Lists the mesh's devices and which are online.
    #[command(visible_alias = "peers")]
    Devices,
    /// Leaves the mesh and deletes what this machine kept of it.
    ///
    /// Afterwards it can join another. The node keeps running.
    Leave,
}

#[derive(Subcommand)]
enum HooksAction {
    /// Adds the hooks to Claude Code's settings.
    Install,
    /// Removes them.
    Uninstall,
    /// Says whether they are installed and the node takes them.
    Status,
}

#[derive(Subcommand)]
enum ServiceAction {
    /// Writes the unit, init script, LaunchAgent or scheduled task, enables it and
    /// starts it.
    Install,
    /// Stops the service and removes it.
    Uninstall,
}

/// Installs and starts the node's service, saying where it runs; the error
/// says why it could not.
fn in_background(dir: &Path, workspace: Option<&Path>) -> Result<String> {
    let manager = service::manager()?;
    let launch = service::Launch::new(dir, workspace)?;
    let installed = manager
        .install(&launch)
        .context("could not start the service")?;
    installed.describe()
}

/// How long the node has to stop once told to, before it exits anyway. A
/// service manager kills it after its own limit (the systemd unit's is 20 s).
const STOP_LIMIT: Duration = Duration::from_secs(10);
/// How long the exit waits for blocking work still running, such as the
/// `systemctl restart` an update started, which itself waits on this exit.
const EXIT_LIMIT: Duration = Duration::from_secs(1);

/// Finishes once the node is told to stop. The signal is watched on a task
/// of its own, so it is logged the moment it arrives even while the node is
/// busy, and it starts the `STOP_LIMIT` deadline.
fn stopped() -> Result<impl Future<Output = ()>> {
    let signal = signal()?;
    let (told, stop) = oneshot::channel();
    let watch = AbortOnDropHandle::new(tokio::spawn(async move {
        let name = tokio::select! {
            name = signal => name,
            () = update::reexec::asked() => "restarting on the new binary",
        };
        log::info!("stopping: {name}");
        exit_after(STOP_LIMIT);
        // Nobody listens once the node stopped another way.
        let _ = told.send(());
    }));
    Ok(async move {
        let _watch = watch;
        // An error means the watch is gone, which only the runtime stopping
        // does: stop too.
        let _ = stop.await;
    })
}

/// Exits the process `limit` from now, unless it ended before. Only the
/// first call counts. A plain thread, so neither a stop step that hangs nor
/// async workers that do can hold it.
fn exit_after(limit: Duration) {
    static ARMED: AtomicBool = AtomicBool::new(false);

    if ARMED.swap(true, Ordering::SeqCst) {
        return;
    }

    let spawned = thread::Builder::new()
        .name("stop-deadline".to_owned())
        .spawn(move || {
            thread::sleep(limit);
            log::warn!("stopping took over {} s: exiting now", limit.as_secs());
            reexec();
            process::exit(1);
        });
    if let Err(e) = spawned {
        log::warn!("stopping has no deadline: {e}");
    }
}

/// Finishes on Ctrl-C or SIGTERM, which a service manager sends to stop,
/// with the signal's name.
#[cfg(unix)]
fn signal() -> Result<impl Future<Output = &'static str>> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate())?;
    Ok(async move {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => "Ctrl-C",
            _ = term.recv() => "SIGTERM",
        }
    })
}

/// Finishes on Ctrl-C, or when the console closes or Windows shuts down,
/// saying which.
#[cfg(windows)]
fn signal() -> Result<impl Future<Output = &'static str>> {
    use tokio::signal::windows::{ctrl_close, ctrl_shutdown};
    let mut close = ctrl_close()?;
    let mut shutdown = ctrl_shutdown()?;
    Ok(async move {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => "Ctrl-C",
            _ = close.recv() => "the console closed",
            _ = shutdown.recv() => "Windows shuts down",
        }
    })
}

/// The log filter unless `RUST_LOG` says otherwise: the node at info, the
/// networking crates under it (iroh, its QUIC and port mapping) only when
/// something goes wrong, since they log every packet path at info. iroh's
/// router logs nothing at info but opens its `router.accept` span there, which
/// names the remote and protocol of an incoming connection's warnings.
const LOG_FILTER: &str = "info,iroh=warn,iroh::protocol=info,noq=error,n0=warn,netwatch=error,netdev=warn,portmapper=warn,igd_next=warn,notify::inotify=warn";

/// Logs to stderr, or to `log_file` when given, a new one each day.
fn start_logging(log_file: Option<&Path>) -> Result<()> {
    let file = log_file
        .map(|path| RollingFile::new(path, LOG_FILES))
        .transpose()?;
    logging::start(LOG_FILTER, file.is_none(), file)
}

/// The daily log files kept.
const LOG_FILES: usize = 7;

/// Async workers for the node daemon: capped so high-core hosts do not keep
/// dozens of per-thread allocator arenas warm.
const MAX_NODE_WORKERS: usize = 8;
/// Blocking pool threads for the node daemon (Tokio's default is 512).
const MAX_NODE_BLOCKING: usize = 32;
/// Idle blocking threads exit quickly so their stacks and allocator caches
/// return to the OS.
const BLOCKING_KEEP_ALIVE: Duration = Duration::from_secs(5);

fn build_runtime(daemon: bool) -> Result<tokio::runtime::Runtime> {
    if daemon {
        let workers = std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(4)
            .clamp(2, MAX_NODE_WORKERS);
        Ok(Builder::new_multi_thread()
            .worker_threads(workers)
            .max_blocking_threads(MAX_NODE_BLOCKING)
            .thread_keep_alive(BLOCKING_KEEP_ALIVE)
            .enable_all()
            .build()?)
    } else {
        Ok(Builder::new_current_thread()
            .max_blocking_threads(8)
            .thread_keep_alive(BLOCKING_KEEP_ALIVE)
            .enable_all()
            .build()?)
    }
}

fn main() -> Result<()> {
    let cli =
        Cli::from_arg_matches(&cli::help::command().get_matches()).unwrap_or_else(|e| e.exit());
    let runtime = build_runtime(matches!(cli.command, Command::Run))?;
    let done = runtime.block_on(run(cli));
    // Dropped as is, the runtime would wait for every blocking task still
    // running, however long.
    runtime.shutdown_timeout(EXIT_LIMIT);
    reexec();
    done
}

/// Runs the new binary in place of this process when an update asked for
/// it, having no service to restart the node. Returns only when it could
/// not, which is logged.
fn reexec() {
    #[cfg(unix)]
    if let Some(exe) = update::reexec::next() {
        let e = update::reexec::exec(exe);
        log::error!("could not start {}: {e}", exe.display());
    }
}

async fn run(cli: Cli) -> Result<()> {
    start_logging(cli.log_file.as_deref())?;
    #[cfg(unix)]
    beep_node::machine::raise_open_files();
    let dir = match cli.dir {
        Some(dir) => dir,
        None => state::default_dir()?,
    };

    match cli.command {
        Command::Setup { args: _ } => anyhow::bail!(
            "`beep-node setup` is retired: machines no longer link to a server. Join this \
             machine to your mesh with `beep-node mesh join <ticket>`, with a ticket from \
             Add a machine in the Beep desktop app."
        ),
        Command::Mesh { action } => match action {
            MeshAction::Join { ticket, search } => {
                // Refused before the ticket is spent.
                let search = search.as_deref().map(state::Search::from);

                if let Some(search) = &search {
                    search.existing_root().context("--search")?;
                }

                let ticket = if ticket == "-" {
                    let mut text = String::new();
                    tokio::io::AsyncReadExt::read_to_string(&mut tokio::io::stdin(), &mut text)
                        .await?;
                    text
                } else {
                    ticket
                };
                // A fresh machine has no node yet: start it in the background
                // before the ticket is sent.
                if !peers::is_running(&dir) {
                    // A service for another folder is not replaced.
                    let action = service::join_action(&dir)?;
                    // The service needs the folder and the key to exist.
                    state::State::load_or_start(&dir, &host::host_name().await)?;
                    let failed = "no node is running and the service could not be started; run \
                         `beep-node run` in another terminal, then join again";
                    match action {
                        service::Action::Install => {
                            let described =
                                in_background(&dir, cli.workspace.as_deref()).context(failed)?;
                            println!("{described}");
                        }
                        // Its unit stays as it is, with its own workspace.
                        service::Action::Start => {
                            let manager = service::start().context(failed)?;
                            println!("Started the stopped {manager} service.");
                        }
                    }
                }

                peers::join_when_up(&dir, &ticket, peers::START_LIMIT).await?;

                if let Some(search) = &search {
                    state::save_search(&dir, search)?;
                }

                println!("Joined. The node picked it up.");
                Ok(())
            }
            MeshAction::Devices => {
                for line in peers::devices(&dir).await? {
                    println!("{line}");
                }

                Ok(())
            }
            MeshAction::Leave => peers::leave(&dir).await,
        },
        Command::Run => {
            let state = state::State::load_or_start(&dir, &host::host_name().await)?;
            let stop = stopped()?;
            let _hooks = match hooks::Installation::for_node(&dir) {
                Ok(hooks) => Some(hooks),
                Err(e) => {
                    log::warn!("could not install Claude Code hooks: {e:#}");
                    None
                }
            };

            if !cli.with_parent {
                return link::serve(state, cli.workspace.as_deref(), stop).await;
            }

            let parent = service::parent_exited();
            let stop = async move {
                tokio::pin!(stop);
                tokio::select! {
                    () = &mut stop => {}
                    exited = parent => match exited {
                        Ok(()) => {
                            log::info!("stopping: the service stopped");
                            exit_after(STOP_LIMIT);
                        }
                        Err(e) => {
                            log::warn!("not following the service: {e:#}");
                            stop.await;
                        }
                    },
                }
            };
            link::serve(state, cli.workspace.as_deref(), stop).await
        }
        Command::Service {
            action: ServiceAction::Install,
        } => service::install(&dir, cli.workspace.as_deref()),
        Command::Service {
            action: ServiceAction::Uninstall,
        } => service::uninstall(),
        Command::Update { check, now, wait } => {
            let wait = (!now).then(|| Duration::from_secs(wait.saturating_mul(60)));
            Ok(update::update(check, wait, dir).await?)
        }
        Command::Hooks { action, settings } => {
            let settings = match settings {
                Some(path) => path,
                None => hooks::user_settings()?,
            };
            let text = match action {
                HooksAction::Install => {
                    let exe = std::env::current_exe()?;
                    let dir = std::path::absolute(&dir)?;
                    hooks::install(&settings, &hooks::hook_command(&exe, &dir))?
                }
                HooksAction::Uninstall => hooks::uninstall(&settings)?,
                HooksAction::Status => hooks::status(&settings, &dir)?,
            };
            println!("{text}");
            Ok(())
        }
        Command::Mcp { session } => tools::pipe(&dir, &session).await,
        #[cfg(unix)]
        Command::PtyHost => beep_node::run_terminal_host(&dir).await,
        Command::Hook { event: _ } => {
            hooks::forward(&dir).await;
            Ok(())
        }
        Command::Sessions { limit } => {
            for session in Agents::new(Parts {
                occupancy: beep_node::occupancy::Occupancy::new(),
                ..Parts::default()
            })
            .listings
            .external_sessions(limit)
            .await?
            {
                let title = session.title.as_deref().unwrap_or("untitled");
                println!(
                    "{} {} in {}: {}{}",
                    session.id,
                    title,
                    session.cwd,
                    session.presence,
                    session
                        .pid
                        .map(|pid| format!(" (pid {pid})"))
                        .unwrap_or_default()
                );
            }

            Ok(())
        }
        Command::Logs {
            since,
            follow,
            lines,
            all,
        } => {
            let options = service::logs::LogOptions {
                since,
                follow,
                lines,
                all,
            };
            tokio::task::spawn_blocking(move || service::logs::show(&options)).await?
        }
        Command::Env => {
            println!("{:#?}", env::probe().await);
            Ok(())
        }
        Command::Id => {
            println!("{}", state::State::load(&dir)?.key.public());
            Ok(())
        }
        Command::Status { quiet: true } => {
            if peers::is_running(&dir) {
                Ok(())
            } else {
                process::exit(1)
            }
        }
        Command::Status { quiet: false } => {
            let text = match beep_node::upkeep::local_status(&dir).await? {
                Some(status) => {
                    let now = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|since| since.as_secs())
                        .unwrap_or(0);
                    cli::status::render(&status, now)
                }
                None => cli::status::not_running(),
            };
            print!("{text}");
            Ok(())
        }
        Command::Report {
            period,
            yes,
            message,
        } => cli::report::run(&dir, period, yes, message).await,
        Command::Restored => {
            // A node that ran since the restore may hold edits the others' older files replace.
            anyhow::ensure!(
                !peers::is_running(&dir),
                "A node runs from {}. Stop the node first.",
                dir.display()
            );
            beep_node::files::sync::mark_restored(&dir.join("blobs"), "`--dir`")?;
            println!("Marked. The next start of the node takes it as restored.");
            Ok(())
        }
        Command::Version => {
            println!("beep-node {}", cli::status::VERSION);
            Ok(())
        }
    }
}
