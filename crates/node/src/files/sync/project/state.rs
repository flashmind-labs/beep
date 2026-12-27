//! What a project keeps on disk between runs, and its state in memory.

use crate::files::sync::{
    disk::Stat,
    map::{Counts, Map, Replica, Version, is_conflict},
    root::RootId,
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::Path,
};

/// The last change this node has from a peer's replica.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::files::sync) struct Cursor {
    pub(in crate::files::sync) replica: Replica,
    pub(in crate::files::sync) seq: u64,
}

/// A file as the last scan or write left it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Seen {
    pub(super) stat: Stat,
    #[serde(with = "serde_bytes")]
    pub(super) hash: [u8; 32],
    /// The version of the list entry its content is.
    pub(super) version: Version,
}

/// Whether Git belongs to this machine or is still being copied initially.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) enum GitCopy {
    Pending { peer: Option<String> },
    Finished,
}

/// What a project keeps on disk between runs.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct Saved {
    pub(super) map: Map,
    pub(super) seen: BTreeMap<String, Seen>,
    /// By peer key.
    pub(super) cursors: BTreeMap<String, Cursor>,
    /// The folder it belongs to.
    #[serde(default)]
    pub(super) root: Option<RootId>,
    /// The peers this checkout has merged with (see
    /// `Shared::first_contact`), by peer key.
    #[serde(default)]
    pub(super) matched: BTreeSet<String>,
    /// A ref HEAD names moved, and the index is not rebuilt yet.
    #[serde(default)]
    pub(super) index_stale: bool,
    /// Missing in state written before Git became local after the first copy.
    #[serde(default)]
    pub(super) git_copy: Option<GitCopy>,
    /// The checkout observed throughout the last complete scan.
    #[serde(default)]
    pub(super) checkout: Option<crate::files::sync::gitdir::Checkout>,
    /// Saved before our checkout changes, so a restart still recognizes its base.
    #[serde(default)]
    pub(super) fast_forward: Option<crate::files::sync::gitdir::Oid>,
    /// Once Git owns a checkout, removing .git must not reenable file sync.
    #[serde(default)]
    pub(super) git_only: bool,
}

pub(super) struct State {
    pub(super) saved: Saved,
    /// How many seen files hold each hash: what this node can serve.
    pub(super) have: HashMap<[u8; 32], u32>,
    pub(super) unsaved: bool,
}

impl State {
    pub(super) fn new(saved: Saved) -> Self {
        let mut have = HashMap::new();

        for seen in saved.seen.values() {
            *have.entry(seen.hash).or_default() += 1;
        }
        Self {
            saved,
            have,
            unsaved: false,
        }
    }

    /// A copy of what to save, once after each change.
    pub(super) fn snapshot(&mut self) -> Option<Saved> {
        if !self.unsaved {
            return None;
        }

        self.unsaved = false;
        Some(self.saved.clone())
    }

    pub(super) fn set_seen(&mut self, path: &str, seen: Seen) {
        *self.have.entry(seen.hash).or_default() += 1;

        if let Some(old) = self.saved.seen.insert(path.to_owned(), seen) {
            self.forget_hash(&old.hash);
        }

        self.unsaved = true;
    }

    pub(super) fn remove_seen(&mut self, path: &str) -> Option<Seen> {
        let old = self.saved.seen.remove(path)?;
        self.forget_hash(&old.hash);
        self.unsaved = true;
        Some(old)
    }

    fn forget_hash(&mut self, hash: &[u8; 32]) {
        if let Some(count) = self.have.get_mut(hash) {
            *count -= 1;

            if *count == 0 {
                self.have.remove(hash);
            }
        }
    }
}

/// Compact project state kept in memory while the full `.state` (`map` and
/// `seen`) is evicted to disk between active scans and merges.
#[derive(Default)]
pub(super) struct Summary {
    /// What the list goes on from when it is read back.
    pub(super) counts: Counts,
    pub(super) seq: u64,
    pub(super) last_change: u64,
    pub(super) git_only: bool,
    pub(super) git_copy: Option<GitCopy>,
    pub(super) checkout: Option<crate::files::sync::gitdir::Checkout>,
    pub(super) cursors: BTreeMap<String, Cursor>,
    pub(super) files: u64,
    pub(super) bytes: u64,
    pub(super) conflicts: Vec<String>,
    /// Sorted unique hashes currently held on disk; searched with binary search
    /// so idle projects pay zero hash-table overhead.
    pub(super) have: Box<[[u8; 32]]>,
}

impl Summary {
    pub(super) fn from_state(state: &State) -> Self {
        let git_only = state.saved.git_only;
        let bytes = state.saved.seen.values().map(|seen| seen.stat.size).sum();
        let conflicts = state
            .saved
            .map
            .entries()
            .filter(|entry| !git_only && entry.file.is_some() && is_conflict(&entry.path))
            .map(|entry| entry.path.clone())
            .collect();
        let mut have: Vec<[u8; 32]> = state.have.keys().copied().collect();
        have.sort_unstable();
        Self {
            counts: state.saved.map.counts(),
            seq: state.saved.map.seq(),
            last_change: state.saved.map.last_change(),
            git_only,
            git_copy: state.saved.git_copy.clone(),
            checkout: state.saved.checkout,
            cursors: state.saved.cursors.clone(),
            files: state.saved.seen.len() as u64,
            bytes,
            conflicts,
            have: have.into_boxed_slice(),
        }
    }

    pub(super) fn has(&self, hash: &[u8; 32]) -> bool {
        self.have.binary_search(hash).is_ok()
    }
}

/// Project state backed by disk: `loaded` holds the full `State` while a scan,
/// merge, or apply is active, and is dropped once saved and idle so `summary`
/// answers read-only queries without keeping `map` and `seen` in RAM.
pub(super) struct StoredState {
    pub(super) summary: Summary,
    pub(super) loaded: Option<State>,
    /// `loaded` is empty and only stands in for a file that could not be read:
    /// it is never saved, and the file is read again at the next chance.
    stands_in: bool,
    pub(super) on_disk: bool,
    pub(super) epoch: u64,
}

impl StoredState {
    pub(super) fn new(state: State, on_disk: bool) -> Self {
        if on_disk && !state.unsaved {
            let summary = Summary::from_state(&state);
            return Self {
                summary,
                loaded: None,
                stands_in: false,
                on_disk: true,
                epoch: 0,
            };
        }

        Self {
            summary: Summary::default(),
            loaded: Some(state),
            stands_in: false,
            on_disk,
            epoch: 0,
        }
    }

    pub(super) fn install(&mut self, state: State, on_disk: bool) {
        self.summary.have = Box::default();
        self.loaded = Some(state);
        self.stands_in = false;
        self.on_disk = on_disk;
        self.epoch = self.epoch.wrapping_add(1);
    }

    /// Puts an empty state in place while the file cannot be read.
    pub(super) fn stand_in(&mut self) {
        self.loaded = Some(State::new(Saved::default()));
        self.stands_in = true;
    }

    pub(super) fn is_loaded(&self) -> bool {
        self.loaded.is_some() && !self.stands_in
    }

    pub(super) fn unsaved(&self) -> bool {
        self.is_loaded() && self.loaded.as_ref().is_some_and(|state| state.unsaved)
    }

    /// What to save, once after each change.
    pub(super) fn snapshot(&mut self) -> Option<Saved> {
        if !self.is_loaded() {
            return None;
        }

        self.loaded.as_mut().and_then(State::snapshot)
    }

    /// Drops `map` and `seen` from memory once the state on disk is current.
    pub(super) fn evict(&mut self) -> bool {
        if self.stands_in {
            self.loaded = None;
            self.stands_in = false;
            return true;
        }

        if !self.on_disk {
            return false;
        }

        let Some(state) = self.loaded.as_ref() else {
            return false;
        };

        if state.unsaved {
            return false;
        }

        self.summary = Summary::from_state(state);
        self.loaded = None;
        self.epoch = self.epoch.wrapping_add(1);
        true
    }
}

/// What `file` holds, and whether it was there. `counts` are those of the
/// list this process saved there and dropped, `None` for its first read. A
/// file that is there but cannot be read now is an error: starting over would
/// save an empty state over it.
pub(super) fn read_saved(file: &Path, counts: Option<Counts>) -> Result<(Saved, bool)> {
    let bytes = match fs::read(file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok((Saved::default(), false));
        }
        Err(e) => return Err(e).with_context(|| format!("reading {}", file.display())),
    };

    match beep_proto::lenient::from_slice::<Saved>(&bytes) {
        Ok(mut saved) => {
            saved.map = match counts {
                Some(counts) => saved.map.reloaded(counts),
                None => saved.map.loaded(),
            };
            Ok((saved, true))
        }
        Err(e) => {
            // Kept aside, not lost, and a fresh replica starts.
            let aside = file.with_extension("unreadable");
            log::warn!(
                "starting over: {} is unreadable ({e}); kept as {}",
                file.display(),
                aside.display()
            );

            if let Err(e) = fs::rename(file, &aside) {
                log::warn!("could not keep {}: {e}", file.display());
            }

            Ok((Saved::default(), false))
        }
    }
}

/// Gives the list saved in `file` a new replica, keeping what it lists; blocks. One that does
/// not read is left for the project to set aside, which starts a new replica too.
pub(in crate::files::sync) fn renew_replica(file: &Path) -> Result<()> {
    let bytes = fs::read(file)?;
    let Ok(mut saved) = beep_proto::lenient::from_slice::<Saved>(&bytes) else {
        return Ok(());
    };
    saved.map.renew_replica();

    crate::fs::note::write(file, &rmp_serde::to_vec(&saved)?)
}
