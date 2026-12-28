use anyhow::{Result, bail};
use beep_proto::logging;
use beep_web::Config;
use secrecy::ExposeSecret;
use std::{env, time::Duration};

/// rmcp says at each request who asks.
const LOG_FILTER: &str = "info,iroh=warn,rmcp=warn";

/// `beep-web` serves Beep to a browser. `beep-web reset-login` clears the password and every
/// session. `beep-web restored` says its data was put back from a backup.
fn main() -> Result<()> {
    // An agent running this program as its Beep MCP server.
    if let Some(status) = beep_app::machines::mcp_command::run(env::args_os().skip(1)) {
        std::process::exit(status);
    }

    let arguments: Vec<String> = env::args().skip(1).collect();
    // With beep-node's `cli` feature, which this crate turns on so that no build differs from
    // another, the node keeps its terminals in a process of their own: this program again.
    #[cfg(unix)]
    if let [command, flag, dir] = arguments.as_slice()
        && command == "pty-host"
        && flag == "--dir"
    {
        logging::start(LOG_FILTER, true, None)?;
        return tokio::runtime::Runtime::new()?
            .block_on(beep_node::run_terminal_host(dir.as_ref()));
    }
    let config = Config::from_env()?;
    // The other commands say what they did to who ran them.
    let file = match arguments
        .is_empty()
        .then(|| beep_web::log_file(&config.data))
    {
        Some(Ok(file)) => Some(file),
        Some(Err(e)) => {
            eprintln!("no log file: {e:#}");
            None
        }
        None => None,
    };
    logging::start(LOG_FILTER, true, file)?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    let done = match arguments.as_slice() {
        [] => runtime.block_on(beep_web::serve(config)),
        [command] if command == "reset-login" => runtime.block_on(async {
            match beep_web::reset_login(&config.data).await? {
                Some(code) => println!("The login is reset. Setup code: {}", code.expose_secret()),
                None => println!("The login is reset. The next start prints a setup code."),
            }
            Ok(())
        }),
        [command] if command == "restored" => beep_web::restored(&config.data).map(|()| {
            println!("Marked. The next start takes it as restored.");
        }),
        _ => bail!("use `beep-web`, `beep-web reset-login` or `beep-web restored`"),
    };
    // What the backend left running does not hold the exit.
    runtime.shutdown_timeout(Duration::from_secs(1));

    done
}
