//! Single-slot draft pre-warming for the direct Claude Code CLI bridge.
//!
//! When a user starts a new draft, the node can start one `claude` CLI process
//! (and optionally run its `initialize` control handshake, with zero model
//! calls) so `session/new` can adopt it immediately. Unused entries are bounded
//! to a single process and dropped after [`PREWARM_TTL`].

use super::cli::{Cli, Launch};
use crate::agents::{launch, pipe::Frame};
use crate::machine::wsl::DistroName;
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::{
    future::Future,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock, Weak},
    time::Duration,
};
use tokio::{
    process::Command,
    sync::{mpsc, oneshot},
    time::{Instant, sleep_until},
};
use tokio_util::task::AbortOnDropHandle;

/// Idle lifetime of an unused pre-warmed Claude Code CLI process.
pub const PREWARM_TTL: Duration = Duration::from_secs(15);

/// Launch configuration that a pre-warmed Claude Code CLI must match before
/// `session/new` may adopt it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PrewarmKey {
    pub cwd: PathBuf,
    pub wsl: Option<DistroName>,
    pub program: String,
    pub extra_args: Vec<String>,
    pub mcp: Option<String>,
    pub system: Option<String>,
    pub asks: bool,
    pub disallowed: Vec<String>,
}

impl PrewarmKey {
    /// A key for a draft in `cwd` with default CLI program and empty options.
    #[allow(dead_code)]
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self {
            cwd: cwd.into(),
            wsl: None,
            program: "claude".to_owned(),
            extra_args: Vec::new(),
            mcp: None,
            system: None,
            asks: false,
            disallowed: Vec::new(),
        }
    }

    /// A key built from a `Command` template (program and user arguments) in
    /// `cwd`, inside `wsl` when given.
    #[allow(dead_code)]
    pub fn from_command(
        template: &Command,
        cwd: impl Into<PathBuf>,
        wsl: Option<DistroName>,
    ) -> Self {
        let std_cmd = template.as_std();
        let program = std_cmd.get_program().to_string_lossy().into_owned();
        let extra_args = std_cmd
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();

        Self {
            cwd: cwd.into(),
            wsl,
            program,
            extra_args,
            mcp: None,
            system: None,
            asks: false,
            disallowed: Vec::new(),
        }
    }
}

/// A pre-warmed Claude Code CLI ready to be adopted by `session/new`.
/// Dropping it kills the underlying process group.
pub struct PrewarmedCli {
    pub(super) session_id: String,
    pub(super) pid: Option<u32>,
    pub(super) cli: Cli,
    pub(super) initialized: Option<Value>,
}

enum EntryState<H> {
    Warming,
    Ready { handle: H, expires_at: Instant },
}

struct SlotEntry<H> {
    key: PrewarmKey,
    generation: u64,
    expires_at: Instant,
    state: EntryState<H>,
    _task: AbortOnDropHandle<()>,
}

struct SlotState<H> {
    generation: u64,
    entry: Option<SlotEntry<H>>,
}

/// Bounded single-entry pre-warm slot with an idle deadline TTL.
///
/// At most one entry is held or warming at any time: arming a new entry drops
/// and cancels any previous one, and an unused entry is dropped automatically
/// once its TTL expires.
pub struct PrewarmSlot<H = PrewarmedCli> {
    inner: Arc<Mutex<SlotState<H>>>,
    ttl: Duration,
}

impl<H> Clone for PrewarmSlot<H> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            ttl: self.ttl,
        }
    }
}

impl<H: Send + 'static> Default for PrewarmSlot<H> {
    fn default() -> Self {
        Self::new()
    }
}

impl<H: Send + 'static> PrewarmSlot<H> {
    /// Creates a slot with the default [`PREWARM_TTL`] (15 s).
    pub fn new() -> Self {
        Self::with_ttl(PREWARM_TTL)
    }

    /// Creates a slot with a custom idle TTL.
    pub fn with_ttl(ttl: Duration) -> Self {
        Self {
            inner: Arc::new(Mutex::new(SlotState {
                generation: 0,
                entry: None,
            })),
            ttl,
        }
    }

    /// Arms the slot for `key` by running `spawn` in the background.
    ///
    /// Cancels and drops any prior armed or warming entry immediately, and
    /// schedules a deadline that drops the entry if it is not taken within
    /// the slot's TTL.
    #[allow(dead_code)]
    pub fn arm<F>(&self, key: PrewarmKey, spawn: F)
    where
        F: Future<Output = Result<H>> + Send + 'static,
    {
        let deadline = Instant::now() + self.ttl;
        let replaced = {
            let mut state = crate::lock(&self.inner);
            state.generation = state.generation.wrapping_add(1);
            let generation = state.generation;
            let weak = Arc::downgrade(&self.inner);
            let task = tokio::spawn(drive_prewarm(weak, generation, deadline, spawn));

            state.entry.replace(SlotEntry {
                key,
                generation,
                expires_at: deadline,
                state: EntryState::Warming,
                _task: AbortOnDropHandle::new(task),
            })
        };

        drop(replaced);
    }

    /// Returns the ready handle if the slot holds an unexpired entry matching
    /// `key`.
    ///
    /// A mismatched key leaves the current entry armed. A matching entry that
    /// is expired or still warming is dropped and returns `None`.
    pub fn take(&self, key: &PrewarmKey) -> Option<H> {
        let now = Instant::now();
        let mut expired_handle = None;
        let (taken, dropped) = {
            let mut state = crate::lock(&self.inner);

            if state.entry.as_ref().is_none_or(|entry| entry.key != *key) {
                return None;
            }

            let entry = state.entry.take()?;

            match entry.state {
                EntryState::Ready { handle, expires_at } if now < expires_at => {
                    (Some(handle), Some(entry._task))
                }
                EntryState::Ready { handle, .. } => {
                    expired_handle = Some(handle);
                    (None, Some(entry._task))
                }
                EntryState::Warming => (None, Some(entry._task)),
            }
        };

        drop(dropped);
        drop(expired_handle);
        taken
    }

    /// Immediately cancels and drops any armed or warming entry.
    #[allow(dead_code)]
    pub fn cancel(&self) {
        let old = {
            let mut state = crate::lock(&self.inner);
            state.entry.take()
        };

        drop(old);
    }

    /// Whether an unexpired entry is currently warming or ready in the slot.
    #[allow(dead_code)]
    pub fn is_armed(&self) -> bool {
        let now = Instant::now();
        let state = crate::lock(&self.inner);

        state
            .entry
            .as_ref()
            .is_some_and(|entry| now < entry.expires_at)
    }

    /// Whether an unexpired entry is ready to be taken.
    #[allow(dead_code)]
    pub fn is_ready(&self) -> bool {
        let now = Instant::now();
        let state = crate::lock(&self.inner);

        state.entry.as_ref().is_some_and(|entry| {
            matches!(
                entry.state,
                EntryState::Ready { expires_at, .. } if now < expires_at
            )
        })
    }
}

async fn drive_prewarm<H, F>(
    inner: Weak<Mutex<SlotState<H>>>,
    generation: u64,
    deadline: Instant,
    spawn: F,
) where
    H: Send + 'static,
    F: Future<Output = Result<H>> + Send + 'static,
{
    let sleep = sleep_until(deadline);
    tokio::pin!(sleep);

    let handle = tokio::select! {
        biased;
        () = &mut sleep => {
            clear_if_current(&inner, generation);
            return;
        }
        result = spawn => match result {
            Ok(handle) => handle,
            Err(error) => {
                log::debug!("Claude Code prewarm failed: {error:#}");
                clear_if_current(&inner, generation);
                return;
            }
        },
    };

    let unused = {
        let Some(inner) = inner.upgrade() else {
            return;
        };
        let mut state = crate::lock(&inner);

        match state.entry.as_mut() {
            Some(entry) if entry.generation == generation => {
                entry.state = EntryState::Ready {
                    handle,
                    expires_at: deadline,
                };
                None
            }
            _ => Some(handle),
        }
    };

    if let Some(handle) = unused {
        drop(handle);
        return;
    }

    sleep.await;
    clear_if_current(&inner, generation);
}

fn clear_if_current<H>(inner: &Weak<Mutex<SlotState<H>>>, generation: u64) {
    let expired = inner.upgrade().and_then(|inner| {
        let mut state = crate::lock(&inner);
        state.entry.take_if(|entry| entry.generation == generation)
    });

    drop(expired);
}

/// Starts a Claude Code CLI process for `key` with a fresh session id and,
/// when `run_initialize` is true, completes the `initialize` control
/// handshake without making any model call.
#[allow(dead_code)]
pub async fn prewarm_cli(
    template: Command,
    key: &PrewarmKey,
    run_initialize: bool,
) -> Result<PrewarmedCli> {
    let session_id = uuid::Uuid::new_v4().to_string();
    let launch = Launch {
        cwd: &key.cwd,
        wsl: key.wsl.as_ref(),
        session: &session_id,
        resume: false,
        mcp: key.mcp.clone(),
        system: key.system.clone(),
        asks: key.asks,
        disallowed: key.disallowed.clone(),
    };
    let (lines, _stderr) = mpsc::channel(launch::STDERR_LINES);
    let (pid_tx, mut pid_rx) = oneshot::channel();
    let mut launcher = launch::Cli::new(template, lines, Some(pid_tx));
    let mut cli = Cli::start(&mut launcher, &launch)?;
    let pid = pid_rx.try_recv().ok();

    let initialized = if run_initialize {
        Some(handshake_initialize(&mut cli).await?)
    } else {
        None
    };

    Ok(PrewarmedCli {
        session_id,
        pid,
        cli,
        initialized,
    })
}

async fn handshake_initialize(cli: &mut Cli) -> Result<Value> {
    let request_id = cli.control(json!({"subtype": "initialize"}));

    while let Some(frame) = cli.pipe.frames.recv().await {
        let Frame::Json(frame) = frame else {
            continue;
        };

        if frame["type"].as_str() != Some("control_response") {
            continue;
        }

        let response = &frame["response"];

        if response["request_id"].as_str() != Some(request_id.as_str()) {
            continue;
        }

        return match response["subtype"].as_str() {
            Some("success") => Ok(response["response"].clone()),
            _ => {
                let error = response["error"]
                    .as_str()
                    .unwrap_or("Claude Code refused initialize");
                bail!("Claude Code prewarm initialize failed: {error}");
            }
        };
    }

    bail!("Claude Code exited before answering initialize during prewarm");
}

static DRAFT_SLOT: OnceLock<PrewarmSlot<PrewarmedCli>> = OnceLock::new();

/// The node's shared single-slot draft pre-warm pool.
pub fn draft_slot() -> &'static PrewarmSlot<PrewarmedCli> {
    DRAFT_SLOT.get_or_init(PrewarmSlot::new)
}

/// Arms the shared draft pre-warm slot for a new Claude Code session using
/// `template` and `key`. Runs process startup and, when `run_initialize` is
/// true, the `initialize` control handshake (zero model calls).
#[allow(dead_code)]
pub fn arm_draft(template: Command, key: PrewarmKey, run_initialize: bool) {
    let spawn_key = key.clone();
    draft_slot().arm(key, async move {
        prewarm_cli(template, &spawn_key, run_initialize).await
    });
}

/// Immediately cancels and drops any armed draft pre-warm entry.
#[allow(dead_code)]
pub fn cancel_draft() {
    draft_slot().cancel();
}
