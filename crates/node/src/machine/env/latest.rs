//! The machine's latest probe, shared by every `status/1` stream and
//! `list_machines`. One task probes while anyone follows it: at once when
//! the last report is old, every [`REPROBE`] and on [`changed`], never two
//! probes at a time. A probe once started runs to its end.

use beep_proto::node::EnvReport;
use beep_proto::watched;
use futures::future::BoxFuture;
use std::sync::{
    Arc, LazyLock,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
use tokio::{
    runtime::{Handle, Runtime},
    sync::watch,
    time::Instant,
};

/// How often the machine is probed again while followed.
pub(crate) const REPROBE: Duration = Duration::from_secs(10 * 60);

/// Changed each time something the report holds changed, such as a
/// sign-in that ended signed in.
static CHANGED: LazyLock<watch::Sender<()>> = LazyLock::new(|| watch::channel(()).0);

/// Has the machine probed again, as something its report holds changed.
pub(crate) fn changed() {
    CHANGED.send_replace(());
}

/// A probe's report and when it was made.
#[derive(Clone, Debug)]
pub(crate) struct Probed {
    pub(crate) report: EnvReport,
    pub(crate) at: Instant,
}

type Probe = Arc<dyn Fn() -> BoxFuture<'static, EnvReport> + Send + Sync>;

pub(crate) struct Probes {
    latest: watch::Sender<Option<Probed>>,
    /// Whether the probing task runs.
    running: AtomicBool,
    probe: Probe,
    /// Where the probing task runs; `None` for the caller's runtime.
    runtime: Option<Handle>,
}

/// The machine's probing task runs here, so it outlives the runtime of
/// whichever caller started it; `None` when no thread could be started.
static RUNTIME: LazyLock<Option<Runtime>> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .thread_name("beep-probe")
        .enable_all()
        .build()
        .inspect_err(|e| log::warn!("starting the probe thread failed: {e}"))
        .ok()
});

static MACHINE: LazyLock<Arc<Probes>> = LazyLock::new(|| {
    let mut probes = Probes::build(|| Box::pin(super::probe()));
    probes.runtime = RUNTIME.as_ref().map(Runtime::handle).cloned();
    Arc::new(probes)
});

/// This machine's probes.
pub(crate) fn machine() -> &'static Arc<Probes> {
    &MACHINE
}

/// A report of this machine no older than [`REPROBE`], probing for it when
/// the last one is older.
pub(crate) async fn fresh() -> EnvReport {
    let mut latest = machine().follow();
    let probed = watched::wait_for(&mut latest, |probed| {
        probed.as_ref().is_some_and(|p| p.at.elapsed() < REPROBE)
    })
    .await;

    match probed {
        Ok(()) => watched::read(&latest, |probed| {
            probed
                .as_ref()
                .map(|p| p.report.clone())
                .unwrap_or_default()
        }),
        // The sender lives in `Probes`, which outlives this call.
        Err(_) => EnvReport::default(),
    }
}

impl Probes {
    #[cfg(test)]
    pub(crate) fn new(
        probe: impl Fn() -> BoxFuture<'static, EnvReport> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self::build(probe))
    }

    fn build(probe: impl Fn() -> BoxFuture<'static, EnvReport> + Send + Sync + 'static) -> Self {
        Self {
            latest: watch::channel(None).0,
            running: AtomicBool::new(false),
            probe: Arc::new(probe),
            runtime: None,
        }
    }

    /// Follows the latest report, starting the probing task if it stopped.
    pub(crate) fn follow(self: &Arc<Self>) -> watch::Receiver<Option<Probed>> {
        let latest = self.latest.subscribe();

        if !self.running.swap(true, Ordering::SeqCst) {
            let task = Self::keep_probing(Unfinished(Some(self.clone())));

            match &self.runtime {
                Some(runtime) => drop(runtime.spawn(task)),
                None => drop(tokio::spawn(task)),
            }
        }

        latest
    }

    /// A task dropped with its runtime, even before it first ran, never
    /// reaches `stop`: `guard` then lets the next follower start a new one.
    async fn keep_probing(mut guard: Unfinished) {
        if let Some(probes) = guard.0.clone() {
            probes.probe_while_followed().await;
        }
        guard.0 = None;
    }

    async fn probe_while_followed(&self) {
        let mut changes = CHANGED.subscribe();
        changes.mark_unchanged();

        loop {
            let due = watched::read_sent(&self.latest, |probed| {
                probed
                    .as_ref()
                    .map_or_else(Instant::now, |probed| probed.at + REPROBE)
            });

            // Leaving wins over a due or changed probe, so none starts unfollowed.
            tokio::select! {
                biased;
                () = self.latest.closed() => {
                    if self.stop() {
                        return;
                    }
                    continue;
                }
                _ = tokio::time::sleep_until(due) => {}
                Ok(()) = changes.changed() => {}
            }

            // The probe reads the machine as it is now, so a change heard until it ends,
            // such as an install it reports on, does not start another one.
            changes.mark_unchanged();

            // A started probe finishes even when its followers leave, so the
            // next one gets its report: a peer waits only a few seconds for
            // it, less than a probe can take.
            let report = (self.probe)().await;
            self.latest.send_replace(Some(Probed {
                report,
                at: Instant::now(),
            }));
        }
    }

    /// Stops the task when nobody follows the reports; false when someone
    /// started following while it stopped, and it carries on.
    fn stop(&self) -> bool {
        self.running.store(false, Ordering::SeqCst);

        self.latest.receiver_count() == 0 || self.running.swap(true, Ordering::SeqCst)
    }
}

/// Marks the probing task stopped when it is dropped before it ends.
struct Unfinished(Option<Arc<Probes>>);

impl Drop for Unfinished {
    fn drop(&mut self) {
        if let Some(probes) = self.0.take() {
            probes.running.store(false, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
#[path = "../../tests/machine_env_latest.rs"]
mod tests;
