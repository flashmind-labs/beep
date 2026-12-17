//! `shell/1` sessions: one bash per stream (PowerShell on Windows), kept
//! between commands so `cd` and `export` carry over.

use crate::{
    process::spawn_env::{self, Scope},
    process::{GroupLeader, STOP_GRACE, own_group},
    run::lines::read_piece,
};
use anyhow::{Context, Result};
use beep_proto::node::{
    LinkRx, LinkTx,
    shell::{Event, Request},
};
use std::{
    collections::VecDeque,
    process::Stdio,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout, Command},
    time::timeout,
};

pub use beep_proto::node::shell::PROTOCOL;

#[cfg(any(windows, test))]
#[cfg_attr(not(windows), allow(dead_code))]
mod powershell;

/// The most output one command sends; the rest is dropped.
const MAX_OUTPUT: usize = 1024 * 1024;
/// Output is sent in pieces of about this size...
const BATCH: usize = 8 * 1024;
/// ...or this often, whichever comes first.
const FLUSH: Duration = Duration::from_millis(200);
const MAX_TIMEOUT_SECS: u32 = 60 * 60;
/// The most requests kept while a command runs.
const MAX_WAITING: usize = 4;

/// Serves one session stream until the caller closes it.
pub async fn serve(mut tx: LinkTx, mut rx: LinkRx) -> Result<()> {
    let mut shell: Option<Shell> = None;
    let mut started = false;
    // Requests that came while a command ran.
    let mut waiting: VecDeque<Request> = VecDeque::new();

    loop {
        let request = match waiting.pop_front() {
            Some(request) => request,
            None => match rx.recv::<Request>().await? {
                Some(request) => request,
                None => {
                    stop(&mut shell).await;
                    return Ok(());
                }
            },
        };
        let Request::Run {
            command,
            timeout_secs,
        } = request
        else {
            continue;
        };
        let fresh = !started;
        let limit = Duration::from_secs(timeout_secs.clamp(1, MAX_TIMEOUT_SECS).into());
        let mut out = Output::new(&mut tx);
        #[cfg(unix)]
        let mut direct = if shell.is_none() {
            DirectRun::try_start(&command)
        } else {
            None
        };
        let end = {
            #[cfg(unix)]
            let run = async {
                match &mut direct {
                    Some(direct) => direct.run(&mut out).await,
                    None => {
                        let current = match &mut shell {
                            Some(current) => current,
                            None => shell.insert(Shell::start().await?),
                        };
                        current.run(&command, &mut out).await
                    }
                }
            };
            #[cfg(not(unix))]
            let run = async {
                let current = match &mut shell {
                    Some(current) => current,
                    None => shell.insert(Shell::start().await?),
                };
                current.run(&command, &mut out).await
            };
            let run = timeout(limit, run);
            tokio::pin!(run);

            loop {
                tokio::select! {
                    ended = &mut run => break Some(match ended {
                        Ok(end) => end?,
                        Err(_) => End::TimedOut,
                    }),
                    next = rx.recv::<Request>() => match next {
                        Ok(Some(request)) if waiting.len() < MAX_WAITING => waiting.push_back(request),
                        Ok(Some(_)) => log::debug!("dropped a request: {MAX_WAITING} already wait"),
                        // The caller closed the stream, which cancels the
                        // command and stops the shell's group.
                        Ok(None) | Err(_) => break None,
                    },
                }
            }
        };
        let Some(end) = end else {
            #[cfg(unix)]
            stop_direct(&mut direct).await;
            stop(&mut shell).await;
            return Ok(());
        };
        let truncated = out.finish().await?;
        // A shell that ended or timed out is stopped, with what it started.
        let (exit_code, timed_out, cwd, stop_shell) = match end {
            End::Finished { exit_code, cwd } => (Some(exit_code), false, Some(cwd), false),
            End::ShellEnded { exit_code } => (exit_code, false, None, true),
            End::TimedOut => (None, true, None, true),
        };

        #[cfg(unix)]
        if stop_shell {
            stop_direct(&mut direct).await;
        }
        if stop_shell {
            stop(&mut shell).await;
            started = false;
        } else {
            started = true;
        }

        let done = Event::Done {
            exit_code,
            timed_out,
            cwd,
            fresh,
            truncated,
        };
        tx.send(&done).await?;
    }
}

#[cfg(unix)]
async fn stop_direct(direct: &mut Option<DirectRun>) {
    if let Some(mut old) = direct.take() {
        old.child.stop(STOP_GRACE).await;
    }
}

/// Stops the shell, if one runs, and what it started: gently, then hard.
async fn stop(shell: &mut Option<Shell>) {
    if let Some(mut old) = shell.take() {
        old.child.stop(STOP_GRACE).await;
    }
}

enum End {
    Finished {
        exit_code: i32,
        cwd: String,
    },
    /// The command ended the shell, such as with `exit`.
    ShellEnded {
        exit_code: Option<i32>,
    },
    TimedOut,
}

/// How long a shell whose output ended gets to exit, for its exit code.
const SHELL_EXIT: Duration = Duration::from_secs(2);

struct Shell {
    /// Dropping it kills the shell's group; `stop` ends it gently first.
    child: GroupLeader,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    /// Ends each command's output. Unguessable, so output cannot fake it.
    mark: String,
}

impl Shell {
    async fn start() -> Result<Self> {
        let program = program();
        crate::process::counted(program.as_ref());
        let mut command = Command::new(program);
        #[cfg(windows)]
        command.args(powershell::session_args());
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        // Its own process group, so stopping it stops what it started.
        own_group(&mut command);

        if let Some(home) = dirs::home_dir() {
            command.current_dir(home);
        }

        spawn_env::apply(&mut command, Scope::Shell);
        let mut child = command
            .spawn()
            .with_context(|| format!("starting {program}"))?;
        let mut stdin = child.stdin.take().context("the shell has no stdin")?;
        let stdout = child.stdout.take().context("the shell has no stdout")?;
        stdin.write_all(setup().as_bytes()).await?;
        Ok(Self {
            child: GroupLeader::new(child),
            stdin,
            stdout: BufReader::new(stdout),
            mark: mark(),
        })
    }

    /// The shell's own exit code once its output ended, as `exit 2` in a
    /// command leaves it; `None` when it does not exit soon or a signal
    /// ended it.
    async fn exit_code(&mut self) -> Option<i32> {
        let status = timeout(SHELL_EXIT, self.child.child_mut().wait()).await;
        status.ok()?.ok()?.code()
    }

    async fn run<S: Sink>(&mut self, command: &str, out: &mut Output<'_, S>) -> Result<End> {
        self.stdin
            .write_all(script(command, &self.mark).as_bytes())
            .await?;
        self.stdin.flush().await?;
        // Each line is held back one step: the one before the mark ends with
        // the newline the mark's printf added, which is not output.
        let mut held = String::new();
        let mut line = Vec::new();

        loop {
            line.clear();

            if read_piece(&mut self.stdout, &mut line).await? == 0 {
                out.push(&held).await?;
                return Ok(End::ShellEnded {
                    exit_code: self.exit_code().await,
                });
            }

            let text = String::from_utf8_lossy(&line);
            // PowerShell ends its lines with CRLF.
            let text = match text.strip_suffix("\r\n") {
                Some(bare) if cfg!(windows) => format!("{bare}\n").into(),
                _ => text,
            };

            if let Some((exit_code, cwd)) = parse_mark(&text, &self.mark) {
                out.push(held.strip_suffix('\n').unwrap_or(&held)).await?;
                return Ok(End::Finished { exit_code, cwd });
            }

            out.push(&held).await?;
            held = text.into_owned();
        }
    }
}

/// Runs a single external binary directly without starting `bash` when no
/// persistent shell state exists yet and the command has no shell operators or
/// expansions (aside from Beep's `GH_TOKEN="${VAR:-$GH_TOKEN}" ` owner prefix).
#[cfg(unix)]
struct DirectRun {
    child: GroupLeader,
    stdout: BufReader<tokio::net::unix::pipe::Receiver>,
    cwd: String,
}

#[cfg(unix)]
#[derive(Debug, PartialEq, Eq)]
struct ParsedDirect {
    gh_token_fallback_var: Option<String>,
    program: String,
    args: Vec<String>,
}

#[cfg(unix)]
impl DirectRun {
    fn try_start(command: &str) -> Option<Self> {
        let parsed = parse_direct(command)?;
        let dir = dirs::home_dir().or_else(|| std::env::current_dir().ok())?;
        let resolved = which::which_in(&parsed.program, spawn_env::search_path(), &dir).ok()?;
        let (tx_pipe, rx_pipe) = tokio::net::unix::pipe::pipe().ok()?;
        let writer = tx_pipe.into_blocking_fd().ok()?;
        let writer_err = writer.try_clone().ok()?;
        let vars = spawn_env::vars(&Scope::Shell);
        let child = {
            let mut cmd = Command::new(&resolved);
            cmd.args(&parsed.args)
                .current_dir(&dir)
                .stdin(Stdio::null())
                .stdout(Stdio::from(writer))
                .stderr(Stdio::from(writer_err))
                .kill_on_drop(true);
            own_group(&mut cmd);
            for (name, value) in &vars {
                cmd.env(name, value);
            }
            if let Some(var) = &parsed.gh_token_fallback_var {
                cmd.env("GH_TOKEN", resolve_gh_token(var, &vars));
            }
            cmd.spawn().ok()?
        };
        crate::process::counted(std::ffi::OsStr::new(&parsed.program));
        Some(Self {
            child: GroupLeader::new(child),
            stdout: BufReader::new(rx_pipe),
            cwd: dir.to_string_lossy().into_owned(),
        })
    }

    async fn run<S: Sink>(&mut self, out: &mut Output<'_, S>) -> Result<End> {
        let mut line = Vec::new();

        loop {
            line.clear();

            if read_piece(&mut self.stdout, &mut line).await? == 0 {
                break;
            }

            out.push(&String::from_utf8_lossy(&line)).await?;
        }

        match timeout(SHELL_EXIT, self.child.child_mut().wait()).await {
            Ok(Ok(status)) => match status.code() {
                Some(exit_code) => Ok(End::Finished {
                    exit_code,
                    cwd: self.cwd.clone(),
                }),
                None => Ok(End::ShellEnded { exit_code: None }),
            },
            Ok(Err(_)) | Err(_) => Ok(End::ShellEnded { exit_code: None }),
        }
    }
}

#[cfg(unix)]
fn resolve_gh_token(
    fallback_var: &str,
    vars: &[(std::ffi::OsString, std::ffi::OsString)],
) -> std::ffi::OsString {
    let lookup = |name: &str| {
        vars.iter()
            .rfind(|(key, _)| key == std::ffi::OsStr::new(name))
            .map(|(_, value)| value.clone())
            .or_else(|| std::env::var_os(name))
    };

    if let Some(value) = lookup(fallback_var)
        && !value.is_empty()
    {
        return value;
    }

    lookup("GH_TOKEN").unwrap_or_default()
}

#[cfg(unix)]
fn parse_direct(command: &str) -> Option<ParsedDirect> {
    let mut rest = command.trim_matches([' ', '\t']);
    let mut gh_token_fallback_var = None;

    if let Some(after_prefix) = rest.strip_prefix("GH_TOKEN=\"${") {
        let (var, after) = after_prefix.split_once(":-$GH_TOKEN}\"")?;
        if var.is_empty()
            || var.as_bytes()[0].is_ascii_digit()
            || !var.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || !after.starts_with([' ', '\t'])
        {
            return None;
        }
        gh_token_fallback_var = Some(var.to_owned());
        rest = after.trim_start_matches([' ', '\t']);
    }

    let mut words = Vec::new();

    while !rest.is_empty() {
        if rest.starts_with(['\n', '\r']) {
            return None;
        }

        let mut word = String::new();
        let mut saw_piece = false;

        while !rest.is_empty() && !rest.starts_with([' ', '\t']) {
            if let Some(after_quote) = rest.strip_prefix('\'') {
                let (inside, after_close) = after_quote.split_once('\'')?;
                word.push_str(inside);
                rest = after_close;
                saw_piece = true;
            } else if let Some(after_quote) = rest.strip_prefix('"') {
                let (inside, after_close) = after_quote.split_once('"')?;
                if inside.contains(['$', '`', '\\']) {
                    return None;
                }
                word.push_str(inside);
                rest = after_close;
                saw_piece = true;
            } else {
                let ch = rest.chars().next()?;
                if !(ch.is_ascii_alphanumeric()
                    || matches!(
                        ch,
                        '_' | '-' | '.' | '/' | ':' | '@' | '+' | ',' | '=' | '%'
                    ))
                {
                    return None;
                }
                word.push(ch);
                rest = &rest[ch.len_utf8()..];
                saw_piece = true;
            }
        }

        if !saw_piece {
            return None;
        }

        words.push(word);
        rest = rest.trim_start_matches([' ', '\t']);
    }

    let mut iter = words.into_iter();
    let program = iter.next()?;
    if program.is_empty() || program.contains('=') || is_shell_word(&program) {
        return None;
    }

    Some(ParsedDirect {
        gh_token_fallback_var,
        program,
        args: iter.collect(),
    })
}

#[cfg(unix)]
fn is_shell_word(program: &str) -> bool {
    matches!(
        program,
        "." | ":"
            | "["
            | "[["
            | "!"
            | "alias"
            | "bg"
            | "bind"
            | "break"
            | "builtin"
            | "caller"
            | "case"
            | "cd"
            | "command"
            | "compgen"
            | "complete"
            | "compopt"
            | "continue"
            | "coproc"
            | "declare"
            | "dirs"
            | "disown"
            | "do"
            | "done"
            | "echo"
            | "elif"
            | "else"
            | "enable"
            | "esac"
            | "eval"
            | "exec"
            | "exit"
            | "export"
            | "false"
            | "fc"
            | "fg"
            | "fi"
            | "for"
            | "function"
            | "getopts"
            | "hash"
            | "help"
            | "history"
            | "if"
            | "in"
            | "jobs"
            | "kill"
            | "let"
            | "local"
            | "logout"
            | "mapfile"
            | "popd"
            | "printf"
            | "pushd"
            | "pwd"
            | "read"
            | "readarray"
            | "readonly"
            | "return"
            | "select"
            | "set"
            | "shift"
            | "shopt"
            | "source"
            | "suspend"
            | "test"
            | "then"
            | "time"
            | "times"
            | "trap"
            | "true"
            | "type"
            | "typeset"
            | "ulimit"
            | "umask"
            | "unalias"
            | "unset"
            | "until"
            | "wait"
            | "while"
    )
}

/// The shell that runs commands: bash, else sh; PowerShell on Windows.
#[cfg(not(windows))]
fn program() -> &'static str {
    static PROGRAM: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    PROGRAM.get_or_init(|| {
        if which::which("bash").is_ok() {
            "bash"
        } else {
            "sh"
        }
    })
}

#[cfg(windows)]
fn program() -> &'static str {
    powershell::program()
}

/// The command that runs `script` once in the shell, stderr merged into
/// stdout, and the shell's name.
pub(crate) fn one_shot(script: &str) -> (&'static str, Command) {
    let program = program();
    crate::process::counted(program.as_ref());
    let mut command = Command::new(program);
    #[cfg(windows)]
    command
        .args(powershell::one_shot_args())
        .env(powershell::SCRIPT_VAR, script);
    #[cfg(not(windows))]
    command.arg("-c").arg(format!("exec 2>&1\n{script}"));
    (program, command)
}

/// What a new shell is sent first.
fn setup() -> String {
    #[cfg(windows)]
    return powershell::session_setup();
    #[cfg(not(windows))]
    "exec 2>&1\n".to_owned()
}

/// What the shell is sent for one command.
fn script(command: &str, mark: &str) -> String {
    #[cfg(windows)]
    return powershell::script(command, mark);
    #[cfg(not(windows))]
    sh_script(command, mark)
}

#[cfg_attr(windows, allow(dead_code))]
/// What sh is sent for one command. `eval` keeps a syntax error in
/// `command` from leaving the shell waiting for more input, and stdin is
/// empty so a command that reads it does not eat the next one.
fn sh_script(command: &str, mark: &str) -> String {
    let quoted = command.replace('\'', r"'\''");
    format!(
        "{{ eval '{quoted}'\n}} < /dev/null\nprintf '\\n%s %d %s\\n' '{mark}' \"$?\" \"$PWD\"\n"
    )
}

/// The exit code and folder in the line the mark's printf wrote.
fn parse_mark(line: &str, mark: &str) -> Option<(i32, String)> {
    let rest = line.strip_prefix(mark)?.strip_prefix(' ')?;
    let (code, cwd) = rest.trim_end_matches('\n').split_once(' ')?;
    Some((code.parse().ok()?, cwd.to_owned()))
}

fn mark() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    format!("__beep_done_{nanos:x}_{:x}__", std::process::id())
}

/// Where a command's output goes: the session stream, or a list in tests.
trait Sink {
    async fn send_text(&mut self, text: String) -> Result<()>;
}

impl Sink for LinkTx {
    async fn send_text(&mut self, text: String) -> Result<()> {
        self.send(&Event::Output { text }).await
    }
}

/// Sends a command's output in batches, up to `MAX_OUTPUT`.
struct Output<'a, S> {
    tx: &'a mut S,
    batch: String,
    sent: usize,
    truncated: bool,
    flushed: Instant,
}

impl<'a, S: Sink> Output<'a, S> {
    fn new(tx: &'a mut S) -> Self {
        Self {
            tx,
            batch: String::new(),
            sent: 0,
            truncated: false,
            flushed: Instant::now(),
        }
    }

    async fn push(&mut self, text: &str) -> Result<()> {
        let room = MAX_OUTPUT.saturating_sub(self.sent + self.batch.len());
        if text.len() > room {
            self.truncated = true;
            let mut end = room;

            while !text.is_char_boundary(end) {
                end -= 1;
            }

            self.batch.push_str(&text[..end]);
        } else {
            self.batch.push_str(text);
        }

        if self.batch.len() >= BATCH || self.flushed.elapsed() >= FLUSH {
            self.flush().await?;
        }

        Ok(())
    }

    async fn flush(&mut self) -> Result<()> {
        self.flushed = Instant::now();

        if self.batch.is_empty() {
            return Ok(());
        }

        let text = std::mem::take(&mut self.batch);
        self.sent += text.len();
        self.tx.send_text(text).await
    }

    /// Sends what is left and says whether any output was dropped.
    async fn finish(mut self) -> Result<bool> {
        self.flush().await?;
        Ok(self.truncated)
    }
}

#[cfg(test)]
#[path = "../../tests/run_shell.rs"]
mod tests;
