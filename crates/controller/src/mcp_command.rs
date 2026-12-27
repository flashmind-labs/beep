//! Embedded Beep MCP server entrypoint for the desktop executable (`--dir <node folder> mcp --session <id>`).
//!
//! When an agent starts the desktop binary with MCP arguments, `run` pipes stdin and stdout
//! to the local node's MCP socket on a dedicated single-thread Tokio runtime and returns its exit
//! code so the caller exits immediately without opening a GUI window.

use beep_node::tools::Invocation;
use std::ffi::OsString;
use std::future::Future;
use tokio::runtime::Builder;

/// Serves the MCP command named by `args` (the arguments after the executable), returning its
/// process exit code, or `None` when `args` do not name an MCP invocation.
pub fn run<I>(args: I) -> Option<i32>
where
    I: IntoIterator<Item = OsString>,
{
    let invocation = Invocation::parse(args)?;
    // Stdout carries the MCP JSON-RPC stream; diagnostics go to stderr.
    Some(serve("beep mcp", invocation.run()))
}

fn serve(name: &str, work: impl Future<Output = anyhow::Result<()>>) -> i32 {
    let outcome = Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(anyhow::Error::from)
        .and_then(|runtime| runtime.block_on(work));

    match outcome {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("{name}: {err:#}");
            1
        }
    }
}

#[cfg(test)]
#[path = "tests/mcp_command.rs"]
mod tests;
