//! The pictures in sessions' transcripts (`Images`), kept by `image_key` so
//! the apps can ask for one by its `[image: image-<key>]` line.

use crate::lock;
use crate::logs::picture::{MAX_LINE, Picture, each_picture, find_in, has_base64};
use beep_proto::SessionId;
use beep_proto::image_key;
use serde_json::Value;
use std::{
    cmp::Reverse,
    collections::{HashMap, VecDeque},
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// The most subagent transcripts searched for a session's picture.
const MAX_SUBAGENT_FILES: usize = 64;
/// The most pictures and bytes kept for one session...
const SESSION_IMAGES: usize = 8;
const SESSION_BYTES: usize = 8 * 1024 * 1024;
/// ...and for all of them.
const MAX_IMAGES: usize = 32;
const MAX_BYTES: usize = 16 * 1024 * 1024;
/// The pictures kept, oldest first, bounded per session and overall. One
/// evicted, or lost when the node restarted, is found again in the agent's
/// own session file (`find_in_file`), through `files`.
#[derive(Debug, Default)]
pub(crate) struct Images {
    kept: Mutex<Kept>,
    files: FileIndexes,
}

#[derive(Debug, Default)]
struct Kept {
    held: VecDeque<Held>,
    bytes: usize,
}

#[derive(Debug)]
struct Held {
    session: SessionId,
    key: String,
    picture: Arc<Picture>,
}

impl Images {
    /// Keeps `picture` for `session`, dropping the oldest past the limits.
    /// One larger than a session's room is not kept.
    pub(crate) fn keep(&self, session: &SessionId, picture: Picture) {
        if picture.data.len() > SESSION_BYTES {
            return;
        }

        let key = image_key(&picture.data);
        let picture = Arc::new(picture);
        let mut kept = lock(&self.kept);
        kept.take(session, &key);
        kept.bytes += picture.data.len();
        kept.held.push_back(Held {
            session: session.clone(),
            key,
            picture,
        });

        loop {
            let (count, bytes) = kept.of(session);

            if count <= SESSION_IMAGES && bytes <= SESSION_BYTES {
                break;
            }

            kept.drop_oldest(Some(session));
        }

        while kept.held.len() > MAX_IMAGES || kept.bytes > MAX_BYTES {
            kept.drop_oldest(None);
        }
    }

    /// The picture `key` in the session file at `path`. Blocks: a session
    /// file can be hundreds of MiB.
    pub(crate) fn find_in_file(&self, path: &Path, key: &str) -> io::Result<Option<Picture>> {
        if let Some(found) = self.files.find(path, key)? {
            return Ok(Some(found));
        }

        // A Claude subagent's pictures reach its parent's live log but are
        // written only to `<session>/subagents/agent-<id>.jsonl`.
        for file in subagent_files(path) {
            if let Some(found) = self.files.find(&file, key)? {
                return Ok(Some(found));
            }
        }

        Ok(None)
    }

    /// The picture `key` of `session`, when kept; it is then the newest.
    pub(crate) fn get(&self, session: &SessionId, key: &str) -> Option<Arc<Picture>> {
        let mut kept = lock(&self.kept);
        let held = kept.take(session, key)?;
        let picture = held.picture.clone();
        kept.bytes += picture.data.len();
        kept.held.push_back(held);
        Some(picture)
    }
}

/// The transcripts of the subagents of the Claude session at `path`, newest
/// first, at most `MAX_SUBAGENT_FILES`.
fn subagent_files(path: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(path.with_extension("").join("subagents")) else {
        return Vec::new();
    };
    let mut files: Vec<_> = entries
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "jsonl"))
        .map(|entry| {
            let modified = entry.metadata().and_then(|meta| meta.modified()).ok();
            (Reverse(modified), entry.path())
        })
        .collect();

    files.sort();
    files.truncate(MAX_SUBAGENT_FILES);
    files.into_iter().map(|(_, path)| path).collect()
}

impl Kept {
    fn take(&mut self, session: &SessionId, key: &str) -> Option<Held> {
        let at = self
            .held
            .iter()
            .position(|held| held.session == *session && held.key == key)?;
        let held = self.held.remove(at)?;
        self.bytes -= held.picture.data.len();
        Some(held)
    }

    /// How many pictures `session` has and their bytes.
    fn of(&self, session: &SessionId) -> (usize, usize) {
        self.held
            .iter()
            .filter(|held| held.session == *session)
            .fold((0, 0), |(count, bytes), held| {
                (count + 1, bytes + held.picture.data.len())
            })
    }

    /// Drops the oldest picture, of `session` only when given.
    fn drop_oldest(&mut self, session: Option<&SessionId>) {
        let at = self
            .held
            .iter()
            .position(|held| session.is_none_or(|session| held.session == *session));
        if let Some(held) = at.and_then(|at| self.held.remove(at)) {
            self.bytes -= held.picture.data.len();
        }
    }
}

/// The session files indexed; the one used longest ago goes.
const MAX_FILES: usize = 8;

/// The indexes of the session files read lately, last used last.
#[derive(Debug, Default)]
struct FileIndexes {
    files: Mutex<VecDeque<Arc<FileIndex>>>,
}

#[derive(Debug)]
struct FileIndex {
    path: PathBuf,
    scanned: Mutex<Scanned>,
}

/// What a scan of a file found. No picture's bytes are kept.
#[derive(Debug, Default)]
struct Scanned {
    /// Where the first line not read for good starts: a last line without
    /// its newline may still be being written, so it is read again.
    end: u64,
    /// The offset of the line holding each picture, by key.
    lines: HashMap<String, u64>,
    /// All the bytes scans read, for the tests to see what was read again.
    #[cfg(test)]
    read: u64,
}

impl FileIndexes {
    fn find(&self, path: &Path, key: &str) -> io::Result<Option<Picture>> {
        let index = self.index_of(path);
        let Some(at) = index.line_of(key)? else {
            return Ok(None);
        };

        if let Some(found) = picture_at(path, at, key)? {
            return Ok(Some(found));
        }
        // The line does not hold it any more: the file was replaced.
        *lock(&index.scanned) = Scanned::default();

        match index.line_of(key)? {
            Some(at) => picture_at(path, at, key),
            None => Ok(None),
        }
    }

    fn index_of(&self, path: &Path) -> Arc<FileIndex> {
        let mut files = lock(&self.files);
        let index = files
            .iter()
            .position(|file| file.path == path)
            .and_then(|at| files.remove(at))
            .unwrap_or_else(|| {
                Arc::new(FileIndex {
                    path: path.to_owned(),
                    scanned: Mutex::default(),
                })
            });
        files.push_back(index.clone());

        if files.len() > MAX_FILES {
            files.pop_front();
        }

        index
    }
}

impl FileIndex {
    fn line_of(&self, key: &str) -> io::Result<Option<u64>> {
        let mut scanned = lock(&self.scanned);
        let file = File::open(&self.path)?;
        let len = file.metadata()?.len();

        if len < scanned.end {
            *scanned = Scanned::default();
        }

        if let Some(&at) = scanned.lines.get(key) {
            return Ok(Some(at));
        }

        if len > scanned.end {
            scanned.scan(file)?;
        }

        Ok(scanned.lines.get(key).copied())
    }
}

impl Scanned {
    fn scan(&mut self, mut file: File) -> io::Result<()> {
        file.seek(SeekFrom::Start(self.end))?;
        let mut lines = BufReader::new(file);
        let mut line = Vec::new();
        let limit = u64::try_from(MAX_LINE).unwrap_or(u64::MAX);

        loop {
            line.clear();
            let read = (&mut lines).take(limit).read_until(b'\n', &mut line)?;

            if read == 0 {
                return Ok(());
            }

            let ended = line.last() == Some(&b'\n');

            if !ended && read == MAX_LINE {
                let rest = lines.skip_until(b'\n')?;
                self.passed(read + rest);
                continue;
            }

            self.index_line(&line);

            if !ended {
                self.count_read(read);
                return Ok(());
            }

            self.passed(read);
        }
    }

    fn index_line(&mut self, line: &[u8]) {
        if !has_base64(line) {
            return;
        }

        let Ok(value) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        let at = self.end;
        let _: ControlFlow<()> = each_picture(&value, &mut |picture| {
            self.lines.entry(image_key(&picture.data)).or_insert(at);
            ControlFlow::Continue(())
        });
    }

    fn passed(&mut self, read: usize) {
        self.end += u64::try_from(read).unwrap_or(u64::MAX);
        self.count_read(read);
    }

    #[cfg(test)]
    fn count_read(&mut self, read: usize) {
        self.read += u64::try_from(read).unwrap_or(u64::MAX);
    }

    #[cfg(not(test))]
    fn count_read(&mut self, _: usize) {}
}

fn picture_at(path: &Path, at: u64, key: &str) -> io::Result<Option<Picture>> {
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(at))?;
    let mut line = Vec::new();
    BufReader::new(file)
        .take(u64::try_from(MAX_LINE).unwrap_or(u64::MAX))
        .read_until(b'\n', &mut line)?;
    let Ok(value) = serde_json::from_slice::<Value>(&line) else {
        return Ok(None);
    };
    Ok(find_in(&value, key))
}

#[cfg(test)]
#[path = "../tests/agents_image_index.rs"]
mod index_tests;

#[cfg(test)]
#[path = "../tests/agents_images.rs"]
mod tests;
