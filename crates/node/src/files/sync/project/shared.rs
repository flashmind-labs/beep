//! What a project's task shares with the pulls and the node.

use super::{
    list::{left_by_rules, merge_peer, plan},
    state::{Cursor, GitCopy, Saved, State, StoredState, read_saved},
};
use crate::files::place::Folder;
use crate::files::sync::{
    disk::{self, Stat},
    gitdir::{self, BranchTip, Checkout, Repo, WriteGuard},
    ignored::IgnoredRoot,
    map::{Changes, Entry, Replica, is_conflict, original_of, valid_path},
    rules::Rules,
    scan::{self, MAX_FILES},
    watch::Key,
};
use crate::occupancy::Occupancy;
use anyhow::{Context, Result, bail};
use beep_proto::node::sync::{Keep, ListPosition, MAX_SKIPPED, Project, ProjectStatus, Skipped};
use beep_proto::watched;
use iroh::{EndpointAddr, EndpointId};
use iroh_blobs::Hash;
use std::{
    collections::{HashMap, HashSet},
    fs,
    ops::{Deref, DerefMut},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{Notify, watch},
    task::spawn_blocking,
    time::{Instant, timeout},
};
use tokio_util::sync::CancellationToken;

/// The longest a scan before matching a peer may take; the pull tries again.
const MATCH_SCAN: Duration = Duration::from_secs(30);

/// What a project's task shares with the pulls and the node.
pub(in crate::files::sync) struct Shared {
    pub(super) bootstrap_paths: RwLock<Option<HashSet<String>>>,
    /// Whether the project opted in to automatic Git recovery.
    pub(super) recovery: Arc<AtomicBool>,
    /// Who works in this checkout, which a recovery asks.
    pub(super) occupancy: Occupancy,
    pub(super) name: String,
    pub(super) key: Key,
    pub(super) root: Arc<Folder>,
    pub(super) ignored: Option<IgnoredRoot>,
    pub(super) file: PathBuf,
    pub(super) replica: Replica,
    pub(super) state: Mutex<StoredState>,
    pub(super) rules: Arc<RwLock<Rules>>,
    /// The project's sync rules from the mesh, read with its `.beepignore`.
    pub(in crate::files::sync) rules_text: String,
    /// The list's last change.
    pub(super) seq: watch::Sender<u64>,
    /// The latest list that can be sent without losing a peer's cursor on restart.
    pub(super) saved_seq: watch::Sender<u64>,
    pub(super) status: watch::Sender<ProjectStatus>,
    pub(super) peers: watch::Sender<Vec<EndpointAddr>>,
    /// Wakes the task when a pull merged something.
    pub(super) merged: Notify,
    /// Wakes the task to scan when this node changed the folder itself.
    pub(super) touched: Notify,
    /// Wakes the task to scan at once, for `rescan`.
    pub(super) forced: Notify,
    /// Wakes the task to bring the list in line before a peer is matched.
    pub(super) matching: Notify,
    /// Raised when a peer's advertised commits or branch tips change.
    pub(super) peer_commits: watch::Sender<u64>,
    /// How many scans `forced` asked for are done.
    pub(super) rescans: watch::Sender<u64>,
    /// Paused by the server: no scans, fetches or pulls.
    pub(super) paused: watch::Sender<bool>,
    pub(super) stop: CancellationToken,
    /// The peers yet to send what they had, or to prove out of reach. Until
    /// they have, this node cannot say it is in sync.
    unheard: Mutex<HashSet<EndpointId>>,
    /// When each peer last sent all it had, from a pull that went through.
    /// Unlike `unheard`, a pull that failed does not set it.
    caught: Mutex<HashMap<EndpointId, Instant>>,
    /// Commits peers advertised on their current pulls.
    pub(super) peer_heads: Mutex<HashMap<EndpointId, (Checkout, Option<String>)>>,
    pub(super) peer_branches: Mutex<HashMap<EndpointId, Vec<BranchTip>>>,
    /// When the last round that brought the folder in line with the list
    /// began. It saw every merge made before that.
    applied: Mutex<Instant>,
    /// Raised to end the pulls, so each starts again from the peer's list.
    pull_again: watch::Sender<u64>,
}

impl Shared {
    /// Loads the state of `project` in `root`, kept in `file`; blocks.
    pub(in crate::files::sync) fn load(
        project: Project,
        key: Key,
        root: Arc<Folder>,
        file: PathBuf,
        occupancy: Occupancy,
    ) -> Result<Arc<Self>> {
        let (mut saved, on_disk) = read_saved(&file, None)?;
        let migrated = saved.git_copy.is_none();

        let mut copying = gitdir::is_copying(root.path());

        // With no saved state, the mark alone does not say the copy was cut short: it can be
        // left on a whole repository, whose work a copy going on would write over.
        if migrated && copying && is_whole(root.path()) {
            gitdir::end_copying(root.path())?;
            copying = false;
        }

        if migrated {
            saved.git_copy = Some(if root.path().join(gitdir::GIT).exists() && !copying {
                GitCopy::Finished
            } else {
                GitCopy::Pending { peer: None }
            });
            // Existing indexes, including staged work, stay owned by Git.
            saved.index_stale = false;
        }

        // Saved as finished, and stopped before the mark went.
        if copying && matches!(saved.git_copy, Some(GitCopy::Finished)) {
            gitdir::end_copying(root.path())?;
        }

        let ignored = IgnoredRoot::parse(&project.name, root.path())?;
        let git_only = ignored.is_none()
            && (saved.git_only
                || root.path().join(gitdir::GIT).exists()
                || saved.checkout.is_some_and(|checkout| checkout.present)
                || matches!(&saved.git_copy, Some(GitCopy::Finished)));
        let mode_changed = saved.git_only != git_only;
        saved.git_only = git_only;
        let mut state = State::new(saved);
        state.unsaved |= migrated || mode_changed || !on_disk;
        let rules = match &ignored {
            Some(scope) => scope.rules(root.path())?,
            None => Rules::load(root.path(), &project.rules)?,
        };
        let replica = state.saved.map.replica();
        let seq = state.saved.map.seq();
        let unheard = project.peers.iter().map(|addr| addr.id).collect();
        let status = ProjectStatus {
            name: project.name.clone(),
            folder: root.path().to_string_lossy().into_owned(),
            ..ProjectStatus::default()
        };
        let mut peer_branches = HashMap::new();

        if matches!(state.saved.git_copy, Some(GitCopy::Finished))
            && let Some(repo) = Repo::open(root.path())
        {
            for peer in &project.peers {
                match repo.cached_branches(&peer.id) {
                    Ok(tips) if !tips.is_empty() => {
                        peer_branches.insert(peer.id, tips);
                    }
                    Ok(_) => {}
                    Err(e) => log::warn!("cached Git branch tips could not be read: {e:#}"),
                }
            }
        }

        Ok(Arc::new(Self {
            bootstrap_paths: RwLock::new(
                root.path()
                    .join(".git/beep-recovery")
                    .exists()
                    .then(HashSet::new),
            ),
            recovery: Arc::default(),
            occupancy,
            name: project.name,
            key,
            root,
            ignored,
            file,
            replica,
            state: Mutex::new(StoredState::new(state, on_disk)),
            rules: Arc::new(RwLock::new(rules)),
            rules_text: project.rules,
            seq: watch::Sender::new(seq),
            saved_seq: watch::Sender::new(seq),
            status: watch::Sender::new(status),
            peers: watch::Sender::new(project.peers),
            merged: Notify::new(),
            touched: Notify::new(),
            forced: Notify::new(),
            matching: Notify::new(),
            peer_commits: watch::Sender::new(0),
            rescans: watch::Sender::new(0),
            paused: watch::Sender::new(project.paused),
            stop: CancellationToken::new(),
            unheard: Mutex::new(unheard),
            caught: Mutex::default(),
            peer_heads: Mutex::default(),
            peer_branches: Mutex::new(peer_branches),
            applied: Mutex::new(Instant::now()),
            pull_again: watch::Sender::new(0),
        }))
    }

    /// Blocks only inside the blocking pool, keeping Git's index stable for the write.
    pub(super) fn write_guard(&self, checkout: Option<Checkout>) -> Result<WriteGuard> {
        match &self.ignored {
            Some(scope) => scope.guard(),
            None => WriteGuard::acquire(self.root(), checkout),
        }
    }

    pub(super) async fn check_ignored(&self) -> Result<()> {
        if let Some(scope) = self.ignored.clone() {
            spawn_blocking(move || scope.check()).await??;
        }

        Ok(())
    }

    /// Locks the full project state, reloading `.state` from disk if it was
    /// evicted while idle. Work that reads or changes files calls
    /// `ensure_loaded` first, which can say that the file cannot be read.
    pub(super) fn lock(&self) -> StateGuard<'_> {
        let mut guard = crate::lock(&self.state);

        if guard.loaded.is_none() {
            let counts = guard.summary.counts;

            match read_saved(&self.file, Some(counts)) {
                Ok((saved, on_disk)) => guard.install(State::new(saved), on_disk),
                Err(e) => {
                    log::error!("{}: its state cannot be read: {e:#}", self.name);
                    guard.stand_in();
                }
            }
        }

        StateGuard(guard)
    }

    /// Ensures the full `.state` is loaded off the async runtime before a
    /// scan, apply, or resolve runs.
    pub(super) async fn ensure_loaded(&self) -> Result<()> {
        loop {
            let (expected, counts) = {
                let guard = crate::lock(&self.state);
                if guard.is_loaded() {
                    return Ok(());
                }
                (guard.epoch, guard.summary.counts)
            };

            let file = self.file.clone();
            let (saved, on_disk) =
                spawn_blocking(move || read_saved(&file, Some(counts))).await??;
            let mut guard = crate::lock(&self.state);

            if guard.is_loaded() {
                return Ok(());
            }

            if guard.epoch == expected {
                guard.install(State::new(saved), on_disk);
                return Ok(());
            }
        }
    }

    /// Drops `map` and `seen` from RAM when the `.state` on disk is up to date.
    pub(super) fn evict_state(&self) -> bool {
        crate::lock(&self.state).evict()
    }

    pub(super) fn unsaved(&self) -> bool {
        crate::lock(&self.state).unsaved()
    }

    pub(super) fn snapshot_for_save(&self) -> Option<Saved> {
        crate::lock(&self.state).snapshot()
    }

    pub(super) fn mark_persisted(&self) {
        let mut guard = crate::lock(&self.state);
        guard.on_disk = true;
        guard.epoch = guard.epoch.wrapping_add(1);
    }

    pub(super) fn mark_unsaved(&self) {
        if let Some(state) = crate::lock(&self.state).loaded.as_mut() {
            state.unsaved = true;
        }
    }

    pub(super) fn status_counts(&self) -> (bool, u64, u64, Vec<String>) {
        let guard = crate::lock(&self.state);

        match guard.loaded.as_ref() {
            Some(state) => {
                let git_only = state.saved.git_only;
                let files = state.saved.seen.len() as u64;
                let bytes = state.saved.seen.values().map(|seen| seen.stat.size).sum();
                let conflicts = state
                    .saved
                    .map
                    .entries()
                    .filter(|entry| !git_only && entry.file.is_some() && is_conflict(&entry.path))
                    .map(|entry| entry.path.clone())
                    .collect();
                (git_only, files, bytes, conflicts)
            }
            None => (
                guard.summary.git_only,
                guard.summary.files,
                guard.summary.bytes,
                guard.summary.conflicts.clone(),
            ),
        }
    }

    pub(super) fn is_git_only(&self) -> bool {
        let guard = crate::lock(&self.state);
        match guard.loaded.as_ref() {
            Some(state) => state.saved.git_only,
            None => guard.summary.git_only,
        }
    }

    pub(super) fn cached_checkout(&self) -> Option<Checkout> {
        let guard = crate::lock(&self.state);
        match guard.loaded.as_ref() {
            Some(state) => state.saved.checkout,
            None => guard.summary.checkout,
        }
    }

    pub(super) fn have_hashes(&self) -> Vec<Hash> {
        let guard = crate::lock(&self.state);

        match guard.loaded.as_ref() {
            Some(state) => state
                .have
                .keys()
                .map(|hash| Hash::from_bytes(*hash))
                .collect(),
            None => guard
                .summary
                .have
                .iter()
                .map(|hash| Hash::from_bytes(*hash))
                .collect(),
        }
    }

    pub(in crate::files::sync) fn set_recovery(&self, enabled: bool) {
        let changed = self.recovery.swap(enabled, Ordering::SeqCst) != enabled;

        if changed {
            if enabled {
                *crate::write_lock(&self.bootstrap_paths) = Some(HashSet::new());
            }

            self.forced.notify_one();
        }
    }

    pub(in crate::files::sync) fn name(&self) -> &str {
        &self.name
    }

    pub(in crate::files::sync) fn root(&self) -> &Path {
        self.root.path()
    }

    pub(in crate::files::sync) fn key(&self) -> Key {
        self.key
    }

    /// Where its state is kept.
    pub(in crate::files::sync) fn file(&self) -> &Path {
        &self.file
    }

    pub(in crate::files::sync) fn replica(&self) -> Replica {
        self.replica
    }

    pub(in crate::files::sync) fn subscribe(&self) -> watch::Receiver<u64> {
        self.seq.subscribe()
    }

    pub(in crate::files::sync) fn watch_saved(&self) -> watch::Receiver<u64> {
        self.saved_seq.subscribe()
    }

    pub(in crate::files::sync) fn status(&self) -> ProjectStatus {
        watched::read_sent(&self.status, Clone::clone)
    }

    #[cfg(test)]
    pub(in crate::files::sync) fn watch_status(&self) -> watch::Receiver<ProjectStatus> {
        self.status.subscribe()
    }

    pub(in crate::files::sync) fn has_peer(&self, peer: &EndpointId) -> bool {
        watched::read_sent(&self.peers, |peers| {
            peers.iter().any(|addr| addr.id == *peer)
        })
    }

    pub(in crate::files::sync) fn watch_peers(&self) -> watch::Receiver<Vec<EndpointAddr>> {
        self.peers.subscribe()
    }

    pub(in crate::files::sync) fn peer_ids(&self) -> Vec<EndpointId> {
        watched::read_sent(&self.peers, |peers| {
            peers.iter().map(|addr| addr.id).collect()
        })
    }

    pub(in crate::files::sync) fn set_peers(&self, peers: Vec<EndpointAddr>) {
        self.peers.send_if_modified(|now| {
            let changed = *now != peers;
            *now = peers;
            changed
        });
    }

    /// Whether this node holds `hash` of the project, to serve it.
    pub(in crate::files::sync) fn has(&self, hash: &Hash) -> bool {
        let guard = crate::lock(&self.state);

        match guard.loaded.as_ref() {
            Some(state) => state.have.contains_key(hash.as_bytes()),
            None => guard.summary.has(hash.as_bytes()),
        }
    }

    /// The last change after `since`, if there is one.
    pub(in crate::files::sync) fn last_change_after(&self, since: u64) -> Option<u64> {
        let guard = crate::lock(&self.state);
        let last = match guard.loaded.as_ref() {
            Some(state) => state.saved.map.last_change(),
            None => guard.summary.last_change,
        };
        Some(last).filter(|&last| last > since)
    }

    /// The pulls start over: every peer has to be heard again.
    pub(super) fn listen_again(&self) {
        *crate::lock(&self.unheard) = self.peer_ids().into_iter().collect();
    }

    /// `peer` sent what it had, or could not be asked.
    pub(in crate::files::sync) fn heard(&self, peer: &EndpointId) {
        if crate::lock(&self.unheard).remove(peer) {
            // Publishes the status again.
            self.merged.notify_one();
        }
    }

    /// `peer` sent all it had, and a pull that went through brought it.
    pub(in crate::files::sync) fn caught_up(&self, peer: &EndpointId) {
        crate::lock(&self.caught).insert(*peer, Instant::now());
        // Publishes the status again, for whoever waits on it.
        self.merged.notify_one();
    }

    /// A round that began at `began` is done.
    pub(super) fn applied_from(&self, began: Instant) {
        *crate::lock(&self.applied) = began;
        // Whoever waits for a round after a pull looks again.
        self.status.send_modify(|_| {});
    }

    /// Whether a pull that went through brought all `peer` had after
    /// `since`, and a round of bringing the folder in line has come after
    /// it. A peer that is out of reach never does. What the round could
    /// not do yet is in the status.
    #[cfg(test)]
    pub(in crate::files::sync) fn caught_up_since(
        &self,
        peer: &EndpointId,
        since: Instant,
    ) -> bool {
        let caught = crate::lock(&self.caught).get(peer).copied();
        caught.is_some_and(|at| at >= since && *crate::lock(&self.applied) >= at)
    }

    /// Ends the pulls; each starts again and says what its peer has.
    pub(in crate::files::sync) fn pull_again(&self) {
        self.pull_again.send_modify(|count| *count += 1);
    }

    pub(in crate::files::sync) fn watch_pull_again(&self) -> watch::Receiver<u64> {
        self.pull_again.subscribe()
    }

    pub(super) fn heard_all(&self) -> bool {
        crate::lock(&self.unheard).is_empty()
    }

    pub(in crate::files::sync) async fn changes(
        &self,
        since: u64,
        limit: usize,
        checkout: Checkout,
    ) -> Result<Changes> {
        let (file, counts) = {
            let guard = crate::lock(&self.state);
            let saved_seq = watched::read_sent(&self.saved_seq, |saved| *saved);

            if let Some(state) = guard.loaded.as_ref() {
                if state.saved.checkout != Some(checkout) {
                    bail!("the file list changed base before this batch was sent");
                }

                let map = &state.saved.map;

                // An unsaved edit can move a path past this page. If a crash restores
                // its old position, peers that got the page would skip the path.
                if map.seq() > saved_seq {
                    return Ok(Changes {
                        entries: Vec::new(),
                        upto: since,
                    });
                }

                return Ok(map.since(since, limit));
            }

            if guard.summary.checkout != Some(checkout) {
                bail!("the file list changed base before this batch was sent");
            }

            if guard.summary.seq > saved_seq || since >= guard.summary.seq {
                return Ok(Changes {
                    entries: Vec::new(),
                    upto: since,
                });
            }

            (self.file.clone(), guard.summary.counts)
        };

        // Read the `.state` file transiently off the async worker pool so a
        // peer catch-up never pins `map` and `seen` back in RAM.
        let (saved, _) = spawn_blocking(move || read_saved(&file, Some(counts))).await??;

        if saved.checkout != Some(checkout) {
            bail!("the file list changed base before this batch was sent");
        }

        Ok(saved.map.since(since, limit))
    }

    pub(in crate::files::sync) fn may_export(&self, path: &str) -> bool {
        crate::read_lock(&self.bootstrap_paths)
            .as_ref()
            .is_none_or(|allowed| allowed.contains(path))
    }

    pub(super) fn recovery_enabled(&self) -> bool {
        self.recovery.load(Ordering::SeqCst)
    }

    pub(in crate::files::sync) async fn stopped(&self) {
        self.stop.cancelled().await;
    }

    pub(in crate::files::sync) fn is_stopped(&self) -> bool {
        self.stop.is_cancelled()
    }

    pub(in crate::files::sync) fn stop(&self) {
        self.stop.cancel();
    }

    pub(in crate::files::sync) fn cursor(&self, peer: &EndpointId) -> Cursor {
        let guard = crate::lock(&self.state);
        let key = peer.to_string();
        let cursors = match guard.loaded.as_ref() {
            Some(state) => &state.saved.cursors,
            None => &guard.summary.cursors,
        };
        cursors.get(&key).copied().unwrap_or_default()
    }

    /// The commit this checkout is at, even when Git files stay local.
    pub(in crate::files::sync) async fn head(&self) -> Result<Checkout> {
        let root = self.root().to_owned();
        let head = spawn_blocking(move || Checkout::read(&root)).await?;
        Ok(head)
    }

    /// What the rules leave out of the folder, at most `limit` paths.
    pub(in crate::files::sync) async fn skipped(&self, limit: u32) -> Result<Skipped> {
        let (root, rules) = (self.root().to_owned(), self.rules.clone());
        let limit = limit.min(MAX_SKIPPED) as usize;
        let walked =
            spawn_blocking(move || scan::walk(&root, &crate::read_lock(&rules), limit)).await??;

        Ok(Skipped {
            paths: walked.skipped,
            through_git: 0,
            truncated: walked.skipped_more,
        })
    }

    /// The last change of its own list.
    pub(super) fn list_position(&self) -> ListPosition {
        ListPosition {
            replica: self.replica,
            seq: self.last_change_after(0).unwrap_or(0),
        }
    }

    /// Whether a peer's entry was ever left out of the list though the peer counts it sent.
    pub(super) fn left_out(&self) -> bool {
        let guard = crate::lock(&self.state);
        match guard.loaded.as_ref() {
            Some(state) => state.saved.left_out,
            None => guard.summary.left_out,
        }
    }

    /// The peers' cursors, when the folder holds everything the list has up to them. A file
    /// project's folder must have each listed file and none listed as deleted; a Git
    /// checkout's files travel through Git, so only its first copy counts.
    pub(super) async fn settled_positions(&self) -> Option<Vec<ListPosition>> {
        if self.copy_under_way() || self.ensure_loaded().await.is_err() {
            return None;
        }

        let git = self.is_git_only() || self.head().await.ok()?.present;
        let (positions, unchecked) = {
            let state = self.lock();
            let rules = crate::read_lock(&self.rules);
            let positions = state
                .saved
                .cursors
                .values()
                .map(|cursor| ListPosition {
                    replica: cursor.replica,
                    seq: cursor.seq,
                })
                .collect();

            if git {
                (positions, Vec::new())
            } else if plan(&state, &rules).is_empty() {
                (positions, left_by_rules(&state, &rules))
            } else {
                return None;
            }
        };
        let root = self.root().to_owned();
        let held = spawn_blocking(move || {
            unchecked.iter().all(|(path, size, mtime_ms)| {
                fs::symlink_metadata(root.join(path)).is_ok_and(|meta| {
                    let stat = Stat::from(&meta);
                    stat.size == *size && stat.mtime_ms() == *mtime_ms
                })
            })
        })
        .await
        .unwrap_or(false);

        held.then_some(positions)
    }

    /// Whether a first Git copy is coming in: a peer was chosen, or its mark is there.
    /// `copies_git` is also true of a folder of plain files, which waits for no copy.
    pub(super) fn copy_under_way(&self) -> bool {
        let chosen = {
            let guard = crate::lock(&self.state);
            let copy = match guard.loaded.as_ref() {
                Some(state) => &state.saved.git_copy,
                None => &guard.summary.git_copy,
            };
            matches!(copy, Some(GitCopy::Pending { peer: Some(_) }))
        };

        chosen || gitdir::is_copying(self.root())
    }

    /// Whether this folder still needs its first Git copy.
    pub(in crate::files::sync) fn copies_git(&self) -> bool {
        let pending = {
            let guard = crate::lock(&self.state);
            let copy = match guard.loaded.as_ref() {
                Some(state) => &state.saved.git_copy,
                None => &guard.summary.git_copy,
            };
            matches!(copy, Some(GitCopy::Pending { .. }))
        };
        pending && crate::read_lock(&self.rules).syncs_git()
    }

    pub(in crate::files::sync) fn observe_head(
        &self,
        peer: &EndpointId,
        checkout: Checkout,
        branch: Option<String>,
    ) {
        let head = (checkout, branch);
        let before = crate::lock(&self.peer_heads).insert(*peer, head.clone());

        if before != Some(head) {
            self.peer_commits_changed();
        }
    }

    pub(in crate::files::sync) fn observe_branches(&self, peer: &EndpointId, tips: Vec<BranchTip>) {
        let before = crate::lock(&self.peer_branches).insert(*peer, tips.clone());

        if before != Some(tips) {
            self.peer_commits_changed();
        }
    }

    pub(in crate::files::sync) fn branch_aware(&self, peer: &EndpointId) -> bool {
        crate::lock(&self.peer_branches).contains_key(peer)
    }

    pub(in crate::files::sync) fn forget_branches(&self, peer: &EndpointId) {
        if crate::lock(&self.peer_branches).remove(peer).is_some() {
            self.peer_commits_changed();
        }
    }

    /// Wakes the task for a round: only a change in what peers advertise
    /// does, so a peer that reconnects with the same commits costs nothing.
    fn peer_commits_changed(&self) {
        self.peer_commits.send_modify(|count| *count += 1);
    }

    /// Checks the checkout before accepting a peer's files. Different
    /// commits wait for the user or an agent to push and pull through Git.
    pub(in crate::files::sync) async fn first_contact(
        &self,
        peer: &EndpointId,
        checkout: Checkout,
        branch: Option<String>,
    ) -> Result<()> {
        self.scan_before_matching().await?;
        let own = self.head().await?;
        self.observe_head(peer, checkout, branch);
        let copies_git = self.copies_git();
        if copies_git {
            self.ensure_loaded().await?;
            let mut state = self.lock();
            if let Some(GitCopy::Pending { peer: donor }) = &mut state.saved.git_copy {
                if donor
                    .as_ref()
                    .is_some_and(|donor| donor != &peer.to_string())
                {
                    bail!("waiting for the first Git copy from another peer");
                }

                if checkout.present && donor.is_none() {
                    *donor = Some(peer.to_string());
                    state.unsaved = true;
                }
            }

            if checkout.present && !state.saved.git_only {
                state.saved.git_only = true;
                state.unsaved = true;
            }
        } else if own.differs(checkout) && !self.branch_aware(peer) {
            bail!("Git commits differ; push and pull through Git before syncing files");
        }
        self.merged.notify_one();
        Ok(())
    }

    /// Whether an established checkout must wait for Git before writing files.
    pub(in crate::files::sync) async fn check_git(&self) -> Result<Checkout> {
        self.check_ignored().await?;

        if self.copies_git() {
            return Ok(Checkout::default());
        }

        let root = self.root().to_owned();
        let own = spawn_blocking(move || -> Result<Checkout> {
            if let Some(repo) = Repo::open(&root) {
                repo.check_recovery()?;
            }

            if gitdir::is_busy(&root) {
                bail!("{}", gitdir::busy_reason(&root));
            }

            Ok(Checkout::read(&root))
        })
        .await??;
        let aware: HashSet<_> = crate::lock(&self.peer_branches).keys().copied().collect();
        let heads = crate::lock(&self.peer_heads);

        if heads
            .iter()
            .any(|(peer, head)| self.has_peer(peer) && !aware.contains(peer) && own.differs(head.0))
        {
            bail!("Git commits differ; push and pull through Git before syncing files");
        }

        Ok(own)
    }

    /// A list can only travel under the checkout its completed scan read.
    pub(in crate::files::sync) async fn list_checkout(&self) -> Result<Checkout> {
        self.check_ignored().await?;
        let now = self.head().await?;

        let cached_checkout = {
            let guard = crate::lock(&self.state);
            match guard.loaded.as_ref() {
                Some(state) => state.saved.checkout,
                None => guard.summary.checkout,
            }
        };

        if cached_checkout != Some(now) {
            bail!("waiting for a scan of the current Git checkout");
        }

        let root = self.root().to_owned();
        let busy =
            spawn_blocking(move || gitdir::is_busy(&root).then(|| gitdir::busy_reason(&root)))
                .await?;
        if let Some(reason) = busy {
            bail!("{reason}");
        }

        Ok(now)
    }

    /// The initial donor has sent its whole list successfully.
    pub(super) fn git_copy_received(&self) -> bool {
        let guard = crate::lock(&self.state);
        let copy = match guard.loaded.as_ref() {
            Some(state) => &state.saved.git_copy,
            None => &guard.summary.git_copy,
        };

        match copy {
            Some(GitCopy::Pending { peer: Some(peer) }) => crate::lock(&self.caught)
                .keys()
                .any(|id| id.to_string() == *peer),
            _ => false,
        }
    }

    /// Brings the list in line with the folder before comparing or sending it.
    /// A list from before the user's last edits would count those as older.
    /// The task scans what the watcher reported, and the whole folder only
    /// when the watcher cannot vouch for it, so a peer that reconnects often
    /// does not cost a full scan each time.
    pub(in crate::files::sync) async fn scan_before_matching(&self) -> Result<()> {
        self.wait_for_scan(&self.matching, MATCH_SCAN).await?;
        self.check_ignored().await?;
        Ok(())
    }

    /// Merges what a peer sent, and where it got to. An error leaves the cursor, and the peer
    /// has moved on: only a new pull gets these again.
    pub(in crate::files::sync) async fn merge_from(
        &self,
        peer: &EndpointId,
        entries: &[Entry],
        cursor: Cursor,
    ) -> Result<()> {
        if entries.is_empty() && self.cursor(peer) == cursor {
            self.merged.notify_one();
            return Ok(());
        }

        self.ensure_loaded().await?;
        let allowed_git = crate::read_lock(&self.rules).syncs_git();
        let mut state = self.lock();
        let copies_git =
            allowed_git && matches!(state.saved.git_copy, Some(GitCopy::Pending { .. }));
        if copies_git && let Some(GitCopy::Pending { peer: donor }) = &mut state.saved.git_copy {
            match donor {
                Some(donor) if donor != &peer.to_string() => return Ok(()),
                None if entries.iter().any(|entry| gitdir::in_git(&entry.path)) => {
                    *donor = Some(peer.to_string());
                    state.unsaved = true;
                }
                _ => {}
            }
        }

        let worktree_files = |entries: &[Entry]| {
            entries
                .iter()
                .filter(|entry| entry.file.is_some() && !gitdir::in_git(&entry.path))
                .count()
        };
        let sent_files = worktree_files(entries);
        let entries: Vec<_> = entries
            .iter()
            .filter(|entry| {
                if copies_git
                    && matches!(
                        state.saved.git_copy,
                        Some(GitCopy::Pending { peer: Some(_) })
                    )
                {
                    gitdir::in_git(&entry.path)
                } else {
                    !self.root().join(gitdir::GIT).exists()
                        && !state.saved.git_only
                        && !gitdir::in_git(&entry.path)
                }
            })
            .cloned()
            .collect();
        // A file the peer listed and this node does not take is one it does not have.
        let skips_files = worktree_files(&entries) < sent_files;
        let merged = merge_peer(&mut state.saved.map, &entries);
        state.saved.left_out |= skips_files || merged.refused > 0;

        if merged.refused > 0 {
            log::warn!(
                "{}: left out {} entries from {peer}: bad paths, or past {MAX_FILES} files",
                self.name,
                merged.refused
            );
        }

        let changed = merged.changed;
        state.saved.cursors.insert(peer.to_string(), cursor);
        state.unsaved = true;
        let seq = state.saved.map.seq();
        drop(state);

        if changed {
            self.seq.send_replace(seq);
        }

        self.merged.notify_one();

        Ok(())
    }

    pub(super) fn publish(&self, update: impl FnOnce(&mut ProjectStatus)) {
        let changed = self.status.send_if_modified(|status| {
            let before = status.clone();
            update(status);
            *status != before
        });

        if changed {
            crate::events::system().changed(beep_proto::node::events::Topic::new("sync"));
        }
    }

    pub(in crate::files::sync) fn is_paused(&self) -> bool {
        watched::read_sent(&self.paused, |paused| *paused)
    }

    /// Pauses the project or resumes it; the task follows.
    pub(in crate::files::sync) fn set_paused(&self, paused: bool) {
        self.paused.send_if_modified(|now| {
            let changed = *now != paused;
            *now = paused;
            changed
        });
    }

    /// Scans the folder now and brings it in line with what the peers
    /// sent, then says how the project stands. Waits at most `limit`.
    pub(in crate::files::sync) async fn rescan(&self, limit: Duration) -> Result<ProjectStatus> {
        self.wait_for_scan(&self.forced, limit).await
    }

    /// Asks the task through `ask` to scan, and waits at most `limit`.
    async fn wait_for_scan(&self, ask: &Notify, limit: Duration) -> Result<ProjectStatus> {
        if self.is_paused() {
            bail!("sync of {} is paused; resume it to sync", self.name);
        }

        let mut done = self.rescans.subscribe();
        let before = watched::read_and_update(&mut done, |count| *count);
        ask.notify_one();
        timeout(limit, watched::wait_for(&mut done, |count| *count > before))
            .await
            .with_context(|| format!("{} did not finish scanning in time", self.name))?
            .context("the project stopped")?;
        Ok(self.status())
    }

    /// Settles the conflict copy at `path`: deletes it, or puts it in
    /// place of the file it stands beside. The folder changes on this
    /// machine only; the scan that follows syncs it.
    pub(in crate::files::sync) async fn resolve(&self, path: &str, keep: Keep) -> Result<()> {
        if self.is_paused() {
            bail!(
                "sync of {} is paused; resume it to settle conflicts",
                self.name
            );
        }

        if gitdir::in_git(path) {
            bail!("resolve Git conflicts through Git on this machine");
        }

        if !valid_path(path) || !is_conflict(path) {
            bail!("{path} is not a conflict copy");
        }

        let original =
            original_of(path).with_context(|| format!("{path} is not a conflict copy"))?;

        self.ensure_loaded().await?;
        let (copy, beside) = {
            let state = self.lock();
            let stat = |p: &str| state.saved.seen.get(p).map(|seen| seen.stat);
            (stat(path), stat(&original))
        };
        let copy = copy.with_context(|| format!("{path} is not on this machine yet"))?;
        let (root, path) = (self.root.clone(), path.to_owned());
        let settle_it = Settle { copy, beside, keep };
        let ignored = self.ignored.clone();
        spawn_blocking(move || {
            let _guard = ignored.as_ref().map(IgnoredRoot::guard).transpose()?;
            settle(&root, &path, &original, settle_it)
        })
        .await??;
        self.touched.notify_one();
        Ok(())
    }
}

/// Whether the repository in `root` is one `finish_copy` would accept, and has an index:
/// an unborn one with none is what a copy cut after `HEAD` leaves, which goes on.
fn is_whole(root: &Path) -> bool {
    Repo::open(root).is_some_and(|repo| !repo.has_no_index() && repo.finish_copy().unwrap_or(false))
}

/// Guard over the loaded [`State`], guaranteed present by [`Shared::lock`].
pub(super) struct StateGuard<'a>(MutexGuard<'a, StoredState>);

impl Deref for StateGuard<'_> {
    type Target = State;

    fn deref(&self) -> &Self::Target {
        self.0
            .loaded
            .as_ref()
            .expect("Shared::lock loads state before constructing StateGuard")
    }
}

impl DerefMut for StateGuard<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.0
            .loaded
            .as_mut()
            .expect("Shared::lock loads state before constructing StateGuard")
    }
}

/// What the scan last saw of a conflict copy and the file beside it, and
/// which to keep.
struct Settle {
    copy: Stat,
    beside: Option<Stat>,
    keep: Keep,
}

/// Settles conflict copy `path` of `original` on disk, if neither changed
/// since the last scan; blocks.
fn settle(root: &Folder, path: &str, original: &str, settle: Settle) -> Result<()> {
    const CHANGED: &str = "changed on this machine since it was scanned; try again in a moment";

    match settle.keep {
        Keep::Original => {
            if !disk::remove(root, path, &settle.copy)? {
                bail!("{path} {CHANGED}");
            }
        }
        Keep::Copy => {
            if let Some(beside) = settle.beside
                && !disk::remove(root, original, &beside)?
            {
                bail!("{original} {CHANGED}");
            }

            if disk::rename(root, path, original, &settle.copy)?.is_none() {
                bail!("{path} {CHANGED}");
            }
        }
    }

    Ok(())
}
