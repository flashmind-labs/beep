//! Logging for the node and server binaries: `log` and `tracing` events
//! (iroh logs with `tracing`) filtered by `RUST_LOG`, written as
//! `<time>   INFO <target>: <file>:<line> <message>` to stderr, to a daily
//! file, or both.

use anyhow::{Context, Result};
use std::{
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tracing::{Event, Subscriber};
use tracing_log::NormalizeEvent;
use tracing_subscriber::{
    EnvFilter,
    fmt::{
        FmtContext, FormatEvent, FormatFields,
        format::Writer,
        time::{FormatTime, SystemTime as Utc},
    },
    layer::SubscriberExt,
    registry::LookupSpan,
    util::SubscriberInitExt,
};

/// Starts logging with `default_filter` unless `RUST_LOG` is set: to stderr
/// when `stderr`, and to `file` when given.
pub fn start(default_filter: &str, stderr: bool, file: Option<RollingFile>) -> Result<()> {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default_filter));
    let stderr = stderr.then(|| {
        tracing_subscriber::fmt::layer()
            .event_format(TextLayout)
            .with_ansi(false)
            .with_writer(io::stderr)
    });
    let file = file.map(|file| {
        tracing_subscriber::fmt::layer()
            .event_format(TextLayout)
            .with_ansi(false)
            .with_writer(Arc::new(file))
    });
    tracing_subscriber::registry()
        .with(filter)
        .with(stderr)
        .with(file)
        .try_init()
        .context("starting the log")
}

/// `2026-11-03T14:30:59.238909Z   INFO beep_node::link: link.rs:10 connected`.
struct TextLayout;

impl<S, N> FormatEvent<S, N> for TextLayout
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        // Events from `log` carry their real target and file this way.
        let normalized = event.normalized_metadata();
        let meta = normalized.as_ref().unwrap_or_else(|| event.metadata());
        Utc.format_time(&mut writer)?;
        let level = meta.level();
        write!(writer, " {level:>6}")?;
        let file = meta
            .file()
            .map(|file| {
                Path::new(file)
                    .file_name()
                    .map_or(file.into(), |name| name.to_string_lossy())
            })
            .unwrap_or_default();
        let line = meta.line().unwrap_or_default();
        write!(writer, " {}: {file}:{line} ", meta.target())?;
        if let Some(scope) = ctx.event_scope() {
            for span in scope.from_root() {
                let extensions = span.extensions();
                if let Some(fields) =
                    extensions.get::<tracing_subscriber::fmt::FormattedFields<N>>()
                {
                    write!(writer, "{}{{{fields}}} ", span.name())?;
                }
            }
        }
        ctx.format_fields(writer.by_ref(), event)?;
        writeln!(writer)
    }
}

/// A request that takes this long is logged at `INFO` however it ends.
pub(crate) const SLOW_REQUEST: Duration = Duration::from_secs(1);

/// A reason is cut to this many characters in the log.
const REASON_CHARS: usize = 120;

/// Logs a request's phases at `DEBUG`, and its end, including when its
/// future is dropped: at `INFO` only when it failed, was refused, was dropped
/// or took `SLOW_REQUEST`, as most requests take a few milliseconds and a busy
/// app makes thousands a minute. A stream that lives as long as its
/// connection is marked with `stream`: its normal end is `DEBUG` with outcome
/// `closed`. Pass operation labels only, never request bodies or credentials.
///
/// Outcomes: `ok`, `refused` (the handler answered an error, see `refuse`),
/// `error` (see `fail`), `cancelled` (dropped before it finished) and
/// `closed` (a stream that ended).
pub struct RequestTrace {
    id: uuid::Uuid,
    operation: String,
    started: Instant,
    phase: &'static str,
    outcome: &'static str,
    reason: Option<String>,
    stream: bool,
}

impl RequestTrace {
    pub fn new(operation: impl Into<String>) -> Self {
        let trace = Self {
            id: uuid::Uuid::new_v4(),
            operation: operation.into(),
            started: Instant::now(),
            phase: "received",
            outcome: "cancelled",
            reason: None,
            stream: false,
        };
        trace.record();
        trace
    }

    pub fn phase(&mut self, phase: &'static str) {
        self.phase = phase;
        self.record();
    }

    pub fn finish(&mut self, success: bool) {
        self.outcome = if success { "ok" } else { "error" };
    }

    /// The request failed for `reason`.
    pub fn fail(&mut self, reason: impl fmt::Display) {
        self.outcome = "error";
        self.reason = Some(cut(reason));
    }

    /// The handler answered an error, `reason`, and the answer was sent.
    pub fn refuse(&mut self, reason: impl fmt::Display) {
        self.outcome = "refused";
        self.reason = Some(cut(reason));
    }

    /// Marks this request as a stream that lives as long as its connection.
    pub fn long_lived(&mut self) {
        self.stream = true;
    }

    /// Marks this request a stream and runs it: its end is `ok`, or `error`
    /// with the reason, and a stream that is dropped counts as closed.
    pub async fn stream<T, E: fmt::Display>(
        &mut self,
        stream: impl Future<Output = Result<T, E>>,
    ) -> Result<T, E> {
        self.long_lived();
        let result = stream.await;
        self.end(&result);

        result
    }

    /// Ends the request as `ok`, or as `error` with the reason.
    pub fn end<T, E: fmt::Display>(&mut self, result: &Result<T, E>) {
        match result {
            Ok(_) => self.finish(true),
            Err(e) => self.fail(format!("{e:#}")),
        }
    }

    /// Whether the end is quiet: a request that went well and was quick, or
    /// a stream that ended without an error.
    fn ends_quietly(&self, elapsed: Duration) -> bool {
        match self.outcome {
            "ok" => self.stream || elapsed < SLOW_REQUEST,
            "cancelled" => self.stream,
            _ => false,
        }
    }

    fn record(&self) {
        tracing::debug!(request = %self.id, operation = self.operation, phase = self.phase,
            elapsed_ms = self.started.elapsed().as_millis(), "request progress");
    }
}

/// Only the outermost part of `reason`, the text before the first `: `: the
/// rest of an error chain can hold paths and git's output, which can hold a
/// remote's credentials, and logs end up in problem reports.
fn cut(reason: impl fmt::Display) -> String {
    let reason = reason.to_string();
    let outer = reason
        .split_once(": ")
        .map_or(reason.as_str(), |(outer, _)| outer);

    outer.chars().take(REASON_CHARS).collect()
}

impl Drop for RequestTrace {
    fn drop(&mut self) {
        let elapsed = self.started.elapsed();
        let quiet = self.ends_quietly(elapsed);
        let outcome = if quiet && self.stream {
            "closed"
        } else {
            self.outcome
        };

        if quiet {
            tracing::debug!(request = %self.id, operation = self.operation, phase = self.phase,
                outcome, elapsed_ms = elapsed.as_millis(), "request ended");
        } else if let Some(reason) = &self.reason {
            tracing::info!(request = %self.id, operation = self.operation, phase = self.phase,
                outcome, reason, elapsed_ms = elapsed.as_millis(), "request ended");
        } else {
            tracing::info!(request = %self.id, operation = self.operation, phase = self.phase,
                outcome, elapsed_ms = elapsed.as_millis(), "request ended");
        }
    }
}

/// A log file that starts afresh each day (UTC), and at `max_bytes` when one is set:
/// `beep.log` is moved to `beep.<date>.log`, and only the newest `keep` of those stay.
pub struct RollingFile {
    current: PathBuf,
    keep: usize,
    max_bytes: u64,
    open: Mutex<Open>,
}

struct Open {
    file: File,
    day: i64,
    /// The bytes of the file.
    bytes: u64,
}

impl RollingFile {
    /// Opens `path` to append to, first moving it aside if it was last
    /// written on an earlier day.
    pub fn new(path: &Path, keep: usize) -> Result<Self> {
        if let Some(folder) = path.parent()
            && !folder.as_os_str().is_empty()
        {
            fs::create_dir_all(folder).with_context(|| format!("creating {}", folder.display()))?;
        }

        let today = day(SystemTime::now());
        let mut rolling = Self {
            current: path.to_owned(),
            keep,
            max_bytes: u64::MAX,
            open: Mutex::new(Open {
                file: append(path)?,
                day: today,
                bytes: 0,
            }),
        };
        let written = fs::metadata(path)
            .ok()
            .filter(|metadata| metadata.len() > 0)
            .and_then(|metadata| metadata.modified().ok())
            .map(day);
        if let Some(written) = written
            && written < today
        {
            let file = rolling.roll(written)?;

            match rolling.open.get_mut() {
                Ok(open) => open.file = file,
                Err(poisoned) => poisoned.into_inner().file = file,
            }
        }

        let bytes = fs::metadata(path).map_or(0, |metadata| metadata.len());

        match rolling.open.get_mut() {
            Ok(open) => open.bytes = bytes,
            Err(poisoned) => poisoned.into_inner().bytes = bytes,
        }

        Ok(rolling)
    }

    /// The file also starts afresh rather than grow past `max_bytes`.
    #[must_use]
    pub fn max_bytes(mut self, max_bytes: u64) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    /// Moves the current file to its dated name, removes the oldest dated
    /// files beyond `keep` and opens a new current file.
    fn roll(&self, day: i64) -> Result<File> {
        let (stem, suffix) = self.stem_and_suffix();
        let folder = self.folder();
        let date = date(day);
        let dated = (0..)
            .map(|n| match n {
                0 => folder.join(format!("{stem}.{date}{suffix}")),
                n => folder.join(format!("{stem}.{date}.{n}{suffix}")),
            })
            .find(|path| !path.exists())
            .context("no free name for the old log")?;
        fs::rename(&self.current, &dated)
            .with_context(|| format!("moving {} aside", self.current.display()))?;
        self.prune(&stem, &suffix)?;
        append(&self.current)
    }

    /// Removes the oldest dated files beyond `keep`.
    fn prune(&self, stem: &str, suffix: &str) -> Result<()> {
        let folder = self.folder();
        let prefix = format!("{stem}.");
        let mut dated: Vec<(SystemTime, PathBuf)> = fs::read_dir(&folder)
            .with_context(|| format!("reading {}", folder.display()))?
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                name.starts_with(&prefix) && name.ends_with(suffix) && entry.path() != self.current
            })
            .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
            .collect();
        dated.sort();
        let extra = dated.len().saturating_sub(self.keep);

        for (_, path) in dated.into_iter().take(extra) {
            fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
        }

        Ok(())
    }

    fn folder(&self) -> PathBuf {
        match self.current.parent() {
            Some(folder) if !folder.as_os_str().is_empty() => folder.to_owned(),
            _ => PathBuf::from("."),
        }
    }

    /// `beep` and `.log` for `beep.log`.
    fn stem_and_suffix(&self) -> (String, String) {
        let stem = self
            .current
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let suffix = self
            .current
            .extension()
            .map(|extension| format!(".{}", extension.to_string_lossy()))
            .unwrap_or_default();
        (stem, suffix)
    }
}

impl Write for &RollingFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut open = self
            .open
            .lock()
            .map_err(|_| io::Error::other("the log lock is poisoned"))?;
        let today = day(SystemTime::now());

        let full = open.bytes > 0 && open.bytes.saturating_add(buf.len() as u64) > self.max_bytes;

        if today > open.day || full {
            match self.roll(open.day) {
                Ok(file) => open.file = file,
                // Keep writing to the old file rather than lose lines.
                Err(e) => eprintln!("rolling the log over: {e:#}"),
            }

            open.day = today;
            open.bytes = 0;
        }

        let written = open.file.write(buf)?;
        open.bytes = open.bytes.saturating_add(written as u64);

        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut open = self
            .open
            .lock()
            .map_err(|_| io::Error::other("the log lock is poisoned"))?;
        open.file.flush()
    }
}

fn append(path: &Path) -> Result<File> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("opening the log {}", path.display()))
}

/// Days since 1970-01-01, UTC.
fn day(time: SystemTime) -> i64 {
    let seconds = time.duration_since(UNIX_EPOCH).map_or(0, |since| {
        i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
    });
    seconds.div_euclid(86_400)
}

/// `2026-11-03` for a day since 1970-01-01 (Howard Hinnant's
/// `civil_from_days`).
fn date(day: i64) -> String {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}
