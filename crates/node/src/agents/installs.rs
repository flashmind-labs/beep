//! Keeps the agents' adapters installed: at start and every hour after, the
//! node detects its agents again, installs the adapters missing, one at a
//! time, and offers what it can start now.

use super::{
    adapters::{install, layout, prune},
    catalog::{Catalog, Install, Scan},
    kinds::{AgentKind, Detection},
    models,
};
use crate::{
    known::{Adapter, Known, known},
    lock,
    status::Agent,
};
use anyhow::Context;
use beep_proto::node::AdapterInstall;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{sync::watch, task::spawn_blocking, time::Instant};
use tokio_util::task::AbortOnDropHandle;

/// Time between scheduled detections.
const RECHECK: Duration = Duration::from_secs(60 * 60);

/// Share an unchanged result across a burst of requests for missing agents.
const MISS_RETRY: Duration = Duration::from_secs(1);

impl Catalog {
    /// Installs the adapters the agents found here lack into the node's
    /// folder `node_dir`, in the background, now and on every detection
    /// after; `extra` are the agents from `node.toml`. Dropping the handle
    /// stops the work.
    pub fn install_adapters(
        self: &Arc<Self>,
        node_dir: PathBuf,
        extra: Vec<AgentKind>,
    ) -> AbortOnDropHandle<()> {
        self.set_detector(node_dir.clone(), extra);
        // Before any session starts: none of an earlier run is alive.
        prune::prune(&layout::root(&node_dir));
        let catalog = self.clone();
        AbortOnDropHandle::new(tokio::spawn(async move {
            loop {
                catalog.keep_adapters(&node_dir).await;
                tokio::select! {
                    () = tokio::time::sleep(RECHECK) => {}
                    () = catalog.adapters.again.notified() => {}
                    () = crate::machine::wsl::agents_changed() => {}
                }
            }
        }))
    }

    /// Records what `detection` found and sets the agents it can start;
    /// the known agents still lacking an adapter and whether the offered
    /// agents changed come back.
    fn apply(&self, detection: Detection) -> (Vec<&'static Known>, bool) {
        self.adapters.saw(&detection);
        let changed = self.set_kinds(detection.kinds);
        (detection.lacking, changed)
    }

    /// Runs one detection off the async workers, updates adapter states and
    /// offered agents, and returns any known agents still lacking an adapter.
    async fn detect_now(&self, scan: Scan<'_>) -> Option<Vec<&'static Known>> {
        let detector = crate::lock(&self.detector).clone()?;
        let mut last_miss = self.detecting.lock().await;
        // A scan ahead of us may already have found the agent.
        if let Scan::Missing(name) = scan
            && (last_miss.is_some_and(|at| at.elapsed() < MISS_RETRY)
                || self
                    .kinds()
                    .iter()
                    .any(|kind| name.is_none_or(|name| kind.name == name)))
        {
            return None;
        }

        let detection = match spawn_blocking(move || detector()).await {
            Ok(detection) => detection,
            Err(e) => {
                log::warn!("detecting the coding agents failed: {e}");
                return None;
            }
        };
        let (lacking, changed) = self.apply(detection);

        if changed {
            *last_miss = None;
            crate::machine::env::changed();
        } else if matches!(scan, Scan::Missing(_)) {
            *last_miss = Some(Instant::now());
        }

        Some(lacking)
    }

    /// Re-runs agent detection now and wakes the adapter installer if any
    /// newly found agent lacks an adapter.
    pub(super) async fn redetect(&self, scan: Scan<'_>) {
        if let Some(lacking) = self.detect_now(scan).await
            && !lacking.is_empty()
        {
            self.adapters.again.notify_one();
        }
    }

    /// One detection, and the installs it calls for, one at a time.
    async fn keep_adapters(&self, node_dir: &Path) {
        let Some(lacking) = self.detect_now(Scan::Refresh).await else {
            return;
        };

        if lacking.is_empty() {
            return;
        }

        let root = layout::root(node_dir);

        for known in lacking {
            // An update of it is under way: it ends the need or the next
            // detection finds it still lacking.
            let Some(_claim) = self.adapters.claim(known.name) else {
                continue;
            };
            log::info!("{} found, installing its adapter", known.cli);
            self.adapters.set(known.name, Install::Running);

            match install::adapter(&root, known).await {
                Ok(installed) => {
                    log::info!(
                        "{} adapter installed at {}",
                        known.name,
                        installed.script.display()
                    );
                    self.adapters.set(known.name, Install::Done);
                    self.detect_now(Scan::Refresh).await;
                }
                Err(e) => {
                    log::warn!(
                        "{} adapter not installed, trying again in an hour: {e:#}",
                        known.name
                    );
                    self.adapters
                        .set(known.name, Install::Failed(format!("{e:#}")));
                }
            }
        }
    }

    /// A session of the agent `name` is starting: looks in the background
    /// for a newer release of its adapter when it runs the node's own, and
    /// installs it for the sessions after. One install or check per agent
    /// runs at a time, so starts while offline do not pile up.
    pub(in crate::agents) fn check_adapter(self: &Arc<Self>, name: &str) {
        let Some(known) = known(name).filter(|known| matches!(known.adapter, Adapter::Npm { .. }))
        else {
            return;
        };
        let Some(root) = lock(&self.adapters.root).clone() else {
            return;
        };

        if !self.adapters.is_own(name) {
            return;
        }

        let catalog = self.clone();
        tokio::spawn(async move {
            let Some(_claim) = catalog.adapters.claim(known.name) else {
                return;
            };
            catalog.update_adapter(&root, known).await;
        });
    }

    /// Installs a newer release of `known`'s adapter when there is one and it
    /// works, then points the agent at it and reads its models again.
    async fn update_adapter(&self, root: &Path, known: &'static Known) {
        let staged = match install::stage_update(root, known).await {
            Ok(Some(staged)) => staged,
            Ok(None) => return,
            Err(e) => {
                log::info!("{} adapter not updated: {e:#}", known.name);
                return;
            }
        };

        if let Err(e) = self.works(&staged).await {
            log::warn!(
                "the new {} adapter does not work, keeping the old one: {e:#}",
                known.name
            );
            install::discard(staged).await;
            return;
        }

        match install::commit(root, staged).await {
            Ok(installed) => {
                log::info!(
                    "{} adapter updated to {}",
                    known.name,
                    installed.script.display()
                );
                self.detect_now(Scan::Refresh).await;
                self.refresh_models(known.name).await;
            }
            Err(e) => log::warn!("{} adapter not updated: {e:#}", known.name),
        }
    }

    /// Whether the staged adapter starts and makes a session.
    async fn works(&self, staged: &install::Staged) -> anyhow::Result<()> {
        let mut kind = self
            .configured(staged.known.name)
            .context("this machine no longer has the agent")?;
        kind.program = staged.node.to_string_lossy().into_owned();
        kind.args = vec![staged.script.to_string_lossy().into_owned()];
        kind.bridge = None;

        models::works(&kind).await
    }

    /// Reads the models of the agent `name` again, and tells watchers when
    /// they are not the ones kept.
    async fn refresh_models(&self, name: &str) {
        let Some(kind) = self.configured(name) else {
            return;
        };
        let (old, list) = self.models.refresh(name, models::find(kind)).await;

        if old.is_none_or(|old| old != list) {
            crate::events::system().changed(beep_proto::node::events::Topic::keyed(
                beep_proto::node::events::AGENT_MODELS_TOPIC,
                name.to_owned(),
            ));
        }
    }

    /// Detects and installs the missing adapters now, as Try again asks:
    /// the failed ones read as installing at once.
    pub(crate) fn install_adapters_now(&self) {
        self.adapters.states.send_if_modified(|installs| {
            let mut any = false;

            for install in installs.values_mut() {
                if matches!(install, Install::Failed(_)) {
                    *install = Install::Running;
                    any = true;
                }
            }

            any
        });
        self.adapters.again.notify_one();
    }

    /// The agents this node offers and how their adapters stand, for
    /// `beep-node status`.
    pub(crate) fn agent_report(&self) -> Vec<Agent> {
        self.adapters.report(&self.kinds())
    }

    /// The adapters on their way or failed, for `EnvReport::adapters`.
    pub(crate) fn adapter_installs(&self) -> Vec<AdapterInstall> {
        self.adapters.pending()
    }

    /// Changes each time an adapter install starts, ends or is forgotten.
    pub(crate) fn adapters_changed(&self) -> watch::Receiver<BTreeMap<&'static str, Install>> {
        self.adapters.states.subscribe()
    }
}
