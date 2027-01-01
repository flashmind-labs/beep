//! What was last read from a session file (`Memo`), kept in memory while the
//! file's modification time and length stay the same, so listing again reads
//! only the files that changed. One thread at a time reads a file: the others
//! wait for it and take what it read, or read only what came since. So a read
//! blocks, and belongs on a blocking thread.

use crate::lock;
use std::{
    collections::HashMap,
    convert::Infallible,
    fs::{self, Metadata},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::SystemTime,
};

/// What a file looked like when it was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    modified: SystemTime,
    len: u64,
}

impl TryFrom<&Metadata> for Stamp {
    type Error = std::io::Error;

    fn try_from(meta: &Metadata) -> Result<Self, Self::Error> {
        Ok(Self {
            modified: meta.modified()?,
            len: meta.len(),
        })
    }
}

fn stamp_of(file: &Path) -> Option<Stamp> {
    fs::metadata(file)
        .ok()
        .as_ref()
        .and_then(|meta| Stamp::try_from(meta).ok())
}

pub(crate) fn wal_path(path: &Path) -> PathBuf {
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    PathBuf::from(wal)
}

fn non_empty_stamp_of(file: &Path) -> Option<Stamp> {
    stamp_of(file).filter(|stamp| stamp.len > 0)
}

/// Values read from files, by the first file's path, at most `cap`; past
/// that the half used longest ago is dropped.
#[derive(Debug)]
pub(crate) struct Memo<V> {
    cap: usize,
    /// The most all kept values weigh together, the one just read aside.
    weight: Option<Weight<V>>,
    kept: Mutex<Kept<V>>,
}

#[derive(Debug)]
struct Weight<V> {
    max: usize,
    of: fn(&V) -> usize,
}

#[derive(Debug)]
struct Kept<V> {
    entries: HashMap<PathBuf, Entry<V>>,
    /// Held by the thread that reads a file, for those that wait for it.
    reading: HashMap<PathBuf, Arc<Mutex<()>>>,
    /// Counts lookups, to tell which entries were used last.
    clock: u64,
}

#[derive(Debug)]
struct Entry<V> {
    /// One per file read, `None` for one that was not there.
    stamps: Vec<Option<Stamp>>,
    value: V,
    used: u64,
}

impl<V: Clone> Memo<V> {
    pub(crate) fn new(cap: usize) -> Self {
        Self {
            cap,
            weight: None,
            kept: Mutex::new(Kept {
                entries: HashMap::new(),
                reading: HashMap::new(),
                clock: 0,
            }),
        }
    }

    /// As `new`, keeping values that weigh at most `max` together by `of`,
    /// those used longest ago dropped first. The one just read always stays.
    pub(crate) fn weighed(cap: usize, max: usize, of: fn(&V) -> usize) -> Self {
        Self {
            weight: Some(Weight { max, of }),
            ..Self::new(cap)
        }
    }

    /// The value `read` makes from `path`, kept from the last time while
    /// the file is unchanged. A failed read is not kept.
    pub(crate) fn read<E>(&self, path: &Path, read: impl FnOnce() -> Result<V, E>) -> Result<V, E> {
        self.read_files(&[path], |_| read())
    }

    /// As `read`, for a read that cannot fail.
    pub(crate) fn get(&self, path: &Path, read: impl FnOnce() -> V) -> V {
        let Ok(value) = self.read(path, || Ok::<_, Infallible>(read()));
        value
    }

    /// As `read`, giving `read` the value kept for the file as it was
    /// before it changed, when there is one, to bring up to date.
    pub(crate) fn read_since<E>(
        &self,
        path: &Path,
        read: impl FnOnce(Option<V>) -> Result<V, E>,
    ) -> Result<V, E> {
        self.read_files(&[path], read)
    }

    /// As `read_since`, bringing the kept value up to date where it is, so
    /// that nothing is copied. `read` leaves a usable value when it fails: it
    /// is kept as it was, to be read on from next time.
    pub(crate) fn update<E>(
        &self,
        path: &Path,
        read: impl FnOnce(&mut V) -> Result<(), E>,
    ) -> Result<V, E>
    where
        V: Default,
    {
        let stamps = || vec![stamp_of(path)];
        self.one_reader(path, stamps, |stamps| {
            // Taken out, so that the value is not shared while it is read on.
            let kept = lock(&self.kept).entries.remove(path);
            let (before, mut value) = match kept {
                Some(entry) => (Some(entry.stamps), entry.value),
                None => (None, V::default()),
            };
            let read = read(&mut value);
            let stamps = match (&read, before) {
                (Ok(()), _) => Some(stamps),
                (Err(_), before) => before,
            };
            if let Some(stamps) = stamps {
                self.keep(path.to_path_buf(), stamps, value.clone());
            }

            read.map(|()| value)
        })
    }

    /// As `read`, for the SQLite database at `database`, kept while neither
    /// it nor a non-empty `-wal` file changes. An empty `-wal` holds no
    /// frames and can be created whenever a reader opens a WAL database.
    pub(crate) fn read_database<E>(
        &self,
        database: &Path,
        read: impl FnOnce() -> Result<V, E>,
    ) -> Result<V, E> {
        let wal = wal_path(database);
        let stamps = || vec![stamp_of(database), non_empty_stamp_of(&wal)];
        self.read_with_stamps(database, stamps, |_| read())
    }

    /// Reuse a decoded prefix while refreshing a changing SQLite transcript.
    pub(crate) fn read_database_since<E>(
        &self,
        database: &Path,
        read: impl FnOnce(Option<V>) -> Result<V, E>,
    ) -> Result<V, E> {
        let wal = wal_path(database);
        let stamps = || vec![stamp_of(database), non_empty_stamp_of(&wal)];
        self.one_reader(database, stamps, |stamps| {
            let previous = lock(&self.kept).entries.remove(database);
            let previous = previous.filter(|entry| {
                matches!((entry.stamps[0], stamps[0]), (Some(old), Some(new)) if old.len <= new.len && old.modified <= new.modified)
            });
            let value = read(previous.map(|entry| entry.value))?;
            self.keep(database.to_path_buf(), stamps, value.clone());
            Ok(value)
        })
    }

    /// A value made from `files`, kept while none of them changes, appears
    /// or goes. The first must be there for it to be kept.
    fn read_files<E>(
        &self,
        files: &[&Path],
        read: impl FnOnce(Option<V>) -> Result<V, E>,
    ) -> Result<V, E> {
        let stamps = || files.iter().map(|file| stamp_of(file)).collect();
        let Some(key) = files.first() else {
            return read(None);
        };
        self.read_with_stamps(key, stamps, read)
    }

    fn read_with_stamps<E>(
        &self,
        key: &Path,
        stamps: impl Fn() -> Vec<Option<Stamp>>,
        read: impl FnOnce(Option<V>) -> Result<V, E>,
    ) -> Result<V, E> {
        if stamps().first().and_then(|stamp| *stamp).is_none() {
            return read(None);
        }

        self.one_reader(key, stamps, |stamps| {
            // A failed read leaves what is kept.
            let before = lock(&self.kept)
                .entries
                .get(key)
                .map(|entry| entry.value.clone());
            let value = read(before)?;
            self.keep(key.to_path_buf(), stamps, value.clone());
            Ok(value)
        })
    }

    /// The value kept for `key` while it has `stamps`, else what `read` makes
    /// while no other thread reads the file.
    fn one_reader<E>(
        &self,
        key: &Path,
        stamps: impl Fn() -> Vec<Option<Stamp>>,
        read: impl FnOnce(Vec<Option<Stamp>>) -> Result<V, E>,
    ) -> Result<V, E> {
        if let Some(value) = self.kept_value(key, &stamps()) {
            return Ok(value);
        }

        let gate = lock(&self.kept)
            .reading
            .entry(key.to_path_buf())
            .or_default()
            .clone();
        let reading = lock(&gate);
        // Taken again: the file may have been read while this one waited.
        let now = stamps();
        let value = match self.kept_value(key, &now) {
            Some(value) => Ok(value),
            None => read(now),
        };
        drop(reading);

        let mut kept = lock(&self.kept);
        // The map's and this one: nobody waits.
        if Arc::strong_count(&gate) == 2 {
            kept.reading.remove(key);
        }
        drop(kept);

        value
    }

    /// The value kept for `key` while it has `stamps`.
    fn kept_value(&self, key: &Path, stamps: &[Option<Stamp>]) -> Option<V> {
        let mut kept = lock(&self.kept);
        kept.clock += 1;
        let now = kept.clock;
        let entry = kept.entries.get_mut(key)?;

        if entry.stamps != stamps {
            return None;
        }

        entry.used = now;
        Some(entry.value.clone())
    }

    fn keep(&self, key: PathBuf, stamps: Vec<Option<Stamp>>, value: V) {
        let mut kept = lock(&self.kept);
        let used = kept.clock;
        kept.entries.insert(
            key.clone(),
            Entry {
                stamps,
                value,
                used,
            },
        );

        if kept.entries.len() > self.cap {
            let mut ages: Vec<u64> = kept.entries.values().map(|entry| entry.used).collect();
            let middle = ages.len() / 2;
            let (_, &mut oldest_kept, _) = ages.select_nth_unstable(middle);
            kept.entries.retain(|_, entry| entry.used >= oldest_kept);
        }

        let Some(weight) = &self.weight else {
            return;
        };
        let mut total: usize = kept.entries.values().map(|e| (weight.of)(&e.value)).sum();
        while total > weight.max {
            let oldest = kept
                .entries
                .iter()
                .filter(|(path, _)| **path != key)
                .min_by_key(|(_, entry)| entry.used)
                .map(|(path, _)| path.clone());
            let Some(entry) = oldest.and_then(|path| kept.entries.remove(&path)) else {
                return;
            };
            total -= (weight.of)(&entry.value);
        }
    }
}

#[cfg(test)]
#[path = "../../tests/logs_found_memo.rs"]
mod tests;
