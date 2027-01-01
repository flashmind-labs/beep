//! The user's skills on this machine: the agents' skills folders under the
//! home folder, each skill a folder with a `SKILL.md`, hashed over its files.
//! Every function here blocks.

use crate::{fs::fsat, machine::provision::installed_by_beep};
use anyhow::{Context, Result, bail};
use beep_proto::node::skills::{Listed, SkillFile};
use serde_bytes::ByteBuf;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// The skills folders the agents Beep runs read, under the home folder:
/// Claude Code's, the shared `~/.agents/skills` (Codex, pi, omp, Antigravity
/// and OpenCode read it), and each agent's own.
const READ: [&str; 8] = [
    ".claude/skills",
    ".agents/skills",
    ".codex/skills",
    ".pi/agent/skills",
    ".omp/agent/skills",
    ".grok/skills",
    ".gemini/skills",
    ".config/opencode/skills",
];
/// The agents' folders that make `~/.agents/skills` worth writing to.
const AGENTS_READERS: [&str; 6] = [
    ".agents",
    ".codex",
    ".pi",
    ".omp",
    ".gemini",
    ".config/opencode",
];

/// Marks a picked copy in the record of held names.
const KEPT: &str = "kept";

/// The most files one skill may have and still sync.
pub(crate) const MAX_FILES: usize = 256;
/// The most bytes one skill may hold and still sync.
pub(crate) const MAX_BYTES: u64 = 2 * 1024 * 1024;
/// How deep a skill's folders may go.
const MAX_DEPTH: usize = 8;

/// The skills found on disk.
#[derive(Debug, Default)]
pub(super) struct Scan {
    /// The user's own, one entry per content.
    pub listed: Vec<Listed>,
    /// Every name a skills folder holds, Beep's own and the ones too big
    /// to sync among them: a name here is never written.
    pub names: BTreeSet<String>,
}

/// Each skill folder's hash as last read, kept between scans: a folder
/// whose files have the same paths, sizes and modification times is not
/// read again.
#[derive(Default)]
pub(super) struct Hashes(HashMap<PathBuf, Hashed>);

/// A folder's files when it was last read, and what they came to.
struct Hashed {
    stamps: Vec<Stamp>,
    /// `None` for Beep's own skill.
    skill: Option<Summary>,
}

/// One file of a skill as its metadata tells it.
#[derive(PartialEq)]
struct Stamp {
    path: String,
    len: u64,
    modified: Option<SystemTime>,
}

/// What `scan` lists of one copy.
#[derive(Clone)]
struct Summary {
    hash: String,
    bytes: u64,
    changed: u64,
}

/// The skills folders under `home` that `scan` reads.
pub(crate) fn roots(home: &Path) -> Vec<PathBuf> {
    READ.iter().map(|rel| home.join(rel)).collect()
}

/// Whether any path in a watcher event can change a synced skill under `roots`.
/// Ignores hidden entries such as `.system` or `.DS_Store` that `scan` skips.
pub(crate) fn relevant_change(roots: &[PathBuf], paths: &[PathBuf]) -> bool {
    paths.iter().any(|path| {
        roots.iter().any(|root| {
            if path == root {
                return true;
            }
            if root.starts_with(path) {
                return root.exists();
            }
            let Ok(relative) = path.strip_prefix(root) else {
                return false;
            };
            relative
                .components()
                .all(|part| part.as_os_str().to_str().is_some_and(valid_part))
        })
    })
}

/// Reads every skills folder under `home`; only folders whose files
/// changed since `hashes` saw them are read and hashed.
pub(super) fn scan(home: &Path, hashes: &mut Hashes) -> Scan {
    let mut names = BTreeSet::new();
    let mut visited = HashSet::new();
    // Name and hash, to that copy.
    let mut copies: BTreeMap<(String, String), Listed> = BTreeMap::new();

    for rel in READ {
        let root = home.join(rel);
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };

        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let dir = entry.path();

            if !valid_part(&name) || !dir.is_dir() {
                continue;
            }

            names.insert(name.clone());

            match summary(&dir, hashes) {
                Ok(Some(found)) => {
                    let copy = copies
                        .entry((name.clone(), found.hash.clone()))
                        .or_insert_with(|| Listed {
                            name,
                            hash: found.hash,
                            folders: Vec::new(),
                            // The follow task fills these in from what it synced.
                            ver: 0,
                            edited: false,
                            kept: false,
                            changed: 0,
                            bytes: found.bytes,
                        });
                    copy.folders.push(label(rel));
                    copy.changed = copy.changed.max(found.changed);
                }
                Ok(None) => {}
                Err(e) => log::debug!("skill {name} in {} not read: {e:#}", label(rel)),
            }

            visited.insert(dir);
        }
    }

    hashes.0.retain(|dir, _| visited.contains(dir));
    Scan {
        listed: copies.into_values().collect(),
        names,
    }
}

/// The copy in `dir`, read and hashed only when its files changed since
/// `hashes` saw them.
fn summary(dir: &Path, hashes: &mut Hashes) -> Result<Option<Summary>> {
    let Some(listing) = list(dir)? else {
        hashes.0.remove(dir);
        return Ok(None);
    };
    let stamps: Vec<Stamp> = listing
        .entries
        .iter()
        .map(|entry| Stamp {
            path: entry.rel.clone(),
            len: entry.len,
            modified: entry.modified,
        })
        .collect();
    if let Some(hashed) = hashes.0.get(dir)
        && hashed.stamps == stamps
    {
        return Ok(hashed.skill.clone());
    }

    let skill = load(&listing)?.map(|files| Summary {
        hash: hash(&files),
        bytes: listing.bytes,
        changed: listing.changed,
    });
    hashes.0.insert(
        dir.to_owned(),
        Hashed {
            stamps,
            skill: skill.clone(),
        },
    );
    Ok(skill)
}

/// `~/` and `rel`, as the user knows the folder on any system.
fn label(rel: &str) -> String {
    format!("~/{rel}")
}

/// The files of the skill named `name` while its copy hashes to `hash`, from
/// the first skills folder that holds one.
pub(super) fn files_of(home: &Path, name: &str, hash: &str) -> Vec<SkillFile> {
    if !valid_part(name) {
        return Vec::new();
    }

    for rel in READ {
        if let Ok(Some(files)) = read(&home.join(rel).join(name))
            && self::hash(&files) == hash
        {
            return files;
        }
    }

    Vec::new()
}

/// A skill's files as their metadata tells them, before any is read.
#[derive(Default)]
struct Listing {
    /// Sorted by path.
    entries: Vec<Entry>,
    bytes: u64,
    /// When the newest file changed, in milliseconds since the Unix epoch.
    changed: u64,
}

/// One file of a `Listing`.
struct Entry {
    /// The path in the skill, `/` between its parts.
    rel: String,
    path: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
}

/// A skill's files; `None` when the folder is no skill the user made: no
/// `SKILL.md`, Beep's own, or too big to sync.
pub(crate) fn read(dir: &Path) -> Result<Option<Vec<SkillFile>>> {
    match list(dir)? {
        Some(listing) => load(&listing),
        None => Ok(None),
    }
}

/// The files under `dir` by their metadata; `None` with no `SKILL.md` or
/// past a limit.
fn list(dir: &Path) -> Result<Option<Listing>> {
    match fs::metadata(dir.join("SKILL.md")) {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).context("reading SKILL.md"),
    }

    let mut listing = Listing::default();

    if !walk(dir, "", 0, &mut listing)? {
        log::debug!("{} is too big to sync", dir.display());
        return Ok(None);
    }

    listing.entries.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(Some(listing))
}

/// Reads the files `listing` names; `None` for Beep's own skill.
fn load(listing: &Listing) -> Result<Option<Vec<SkillFile>>> {
    let mut files = Vec::with_capacity(listing.entries.len());

    for entry in &listing.entries {
        let data =
            fs::read(&entry.path).with_context(|| format!("reading {}", entry.path.display()))?;
        if entry.rel == "SKILL.md" && installed_by_beep(&String::from_utf8_lossy(&data)) {
            return Ok(None);
        }

        files.push(SkillFile {
            path: entry.rel.clone(),
            data: ByteBuf::from(data),
        });
    }

    Ok(Some(files))
}

/// Adds the files under `dir` to `found`; false once the skill is past a
/// limit. Names starting with a dot (`.git`, `.DS_Store`) are left out.
fn walk(dir: &Path, prefix: &str, depth: usize, found: &mut Listing) -> Result<bool> {
    if depth > MAX_DEPTH {
        return Ok(false);
    }

    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };

        if !valid_part(&name) {
            continue;
        }

        let path = entry.path();
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        // Follows links, as the agents do.
        let meta = fs::metadata(&path).with_context(|| format!("reading {}", path.display()))?;
        if meta.is_dir() {
            if !walk(&path, &rel, depth + 1, found)? {
                return Ok(false);
            }
        } else if meta.is_file() {
            found.bytes += meta.len();

            if found.entries.len() >= MAX_FILES || found.bytes > MAX_BYTES {
                return Ok(false);
            }

            let modified = meta.modified().ok();
            // A clock before 1970 reads as no time.
            if let Some(ms) = modified
                .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
                .and_then(|since| u64::try_from(since.as_millis()).ok())
            {
                found.changed = found.changed.max(ms);
            }

            found.entries.push(Entry {
                rel,
                path,
                len: meta.len(),
                modified,
            });
        }
    }

    Ok(true)
}

/// SHA-256 over each file's path, length and bytes, in path order.
pub(crate) fn hash(files: &[SkillFile]) -> String {
    let mut sorted: Vec<&SkillFile> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let mut digest = Sha256::new();

    for file in sorted {
        digest.update(file.path.as_bytes());
        digest.update([0]);
        digest.update((file.data.len() as u64).to_le_bytes());
        digest.update(&file.data);
    }

    hex::encode(digest.finalize())
}

/// Whether `part` is a plain file or folder name, safe on every system: no
/// separators, no `..`, nothing hidden.
pub(crate) fn valid_part(part: &str) -> bool {
    !part.is_empty()
        && part.len() <= 255
        && !part.starts_with('.')
        && !part.chars().any(|c| {
            c.is_control() || matches!(c, '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*')
        })
}

/// The skills folders a skill from another machine goes into: Claude Code's
/// when `~/.claude` exists, `~/.agents/skills` when an agent that reads it is
/// there.
pub(crate) fn targets(home: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if home.join(".claude").is_dir() {
        out.push(home.join(".claude/skills"));
    }
    if AGENTS_READERS.iter().any(|rel| home.join(rel).is_dir()) {
        out.push(home.join(".agents/skills"));
    }
    out
}

/// Whether `files` are a skill's files Beep may write: plain names only.
pub(crate) fn check(name: &str, files: &[SkillFile]) -> Result<()> {
    if !valid_part(name) {
        bail!("{name:?} is not a skill name");
    }

    for file in files {
        if !file.path.split('/').all(valid_part) {
            bail!("{:?} is not a path in a skill", file.path);
        }
    }

    Ok(())
}

/// Writes `files` into `.<name>.beep` in `dir`, in place of any left there,
/// and returns that folder.
pub(crate) fn stage(dir: &Path, name: &str, files: &[SkillFile]) -> Result<PathBuf> {
    let partial = dir.join(format!(".{name}.beep"));
    remove(&partial)?;

    for file in files {
        let path = file
            .path
            .split('/')
            .fold(partial.clone(), |p, part| p.join(part));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }

        fs::write(&path, &file.data).with_context(|| format!("writing {}", path.display()))?;

        // The mode does not travel with a skill; a script says what it is.
        if file.data.starts_with(b"#!") {
            fsat::set_mode(&path, 0o755)
                .with_context(|| format!("making {} executable", path.display()))?;
        }
    }

    Ok(partial)
}

/// Removes the folder `path`; nothing when there is none.
pub(crate) fn remove(path: &Path) -> Result<()> {
    match fs::remove_dir_all(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("removing {}", path.display()))
        }
        _ => Ok(()),
    }
}

/// Writes `files` as the skill folder `<dir>/<name>`, replacing any existing
/// folder or link atomically.
pub(crate) fn write_skill(dir: &Path, name: &str, files: &[SkillFile]) -> Result<()> {
    check(name, files)?;
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let partial = stage(dir, name, files)?;
    let place = dir.join(name);

    match fs::symlink_metadata(&place) {
        Ok(_) => swap(&partial, dir, name),
        Err(_) => {
            fs::rename(&partial, &place).with_context(|| format!("writing {}", place.display()))
        }
    }
}

/// Writes the skill `name` into each target folder that has nothing by that
/// name. Each copy is written beside its place and renamed, so an agent never
/// reads half a skill. Whether any was written.
pub(super) fn install(home: &Path, name: &str, files: &[SkillFile]) -> Result<bool> {
    check(name, files)?;
    let mut wrote = false;

    for dir in targets(home) {
        if fs::symlink_metadata(dir.join(name)).is_ok() {
            continue;
        }

        write_skill(&dir, name, files)?;
        wrote = true;
    }

    Ok(wrote)
}

/// Puts `files` in place of the skill `name` in each of `folders` (labels as
/// `scan` gives them) whose copy still hashes to `old`, so an edit made here
/// since is kept. The new copy is staged beside the old one, then the two
/// are swapped: an agent reads the old skill or the new one, never half.
/// How many copies were replaced.
pub(super) fn replace(
    home: &Path,
    name: &str,
    files: &[SkillFile],
    folders: &[String],
    old: &str,
) -> Result<usize> {
    check(name, files)?;
    let mut replaced = 0;

    for rel in READ.iter().filter(|rel| folders.contains(&label(rel))) {
        let dir = home.join(rel);
        let place = dir.join(name);

        if !matches!(read(&place), Ok(Some(now)) if hash(&now) == old) {
            continue;
        }

        write_skill(&dir, name, files)?;
        replaced += 1;
    }

    Ok(replaced)
}

/// Puts the staged folder `partial` in place of `<dir>/<name>`, folder or link: the old one is
/// moved aside first and put back if the new one cannot go in, so an agent reads the old skill
/// or the new one, never half.
pub(crate) fn swap(partial: &Path, dir: &Path, name: &str) -> Result<()> {
    let place = dir.join(name);
    let aside = dir.join(format!(".{name}.beep-old"));
    remove_entry(&aside)?;
    fs::rename(&place, &aside).with_context(|| format!("moving {}", place.display()))?;

    if let Err(e) = fs::rename(partial, &place) {
        // The old copy goes back rather than leave no skill.
        if let Err(back) = fs::rename(&aside, &place) {
            log::warn!("{} not put back: {back}", place.display());
        }

        return Err(e).with_context(|| format!("writing {}", place.display()));
    }

    // A link's own folder stays as it is, so nothing is taken from it.
    if fs::symlink_metadata(&aside).is_ok_and(|meta| meta.is_dir())
        && let Err(e) = carry_unlisted(&aside, &place)
    {
        // The new skill is in place; what it has no room for stays in the old folder.
        let kept = dir.join(format!(".{name}.beep-kept-{}", uuid::Uuid::new_v4()));
        log::warn!("files of the old {name} stay in {}: {e:#}", kept.display());

        return fs::rename(&aside, &kept).with_context(|| format!("keeping {}", kept.display()));
    }

    remove_entry(&aside)
}

/// Moves what no listing of a skill names, such as `.git` and `.env`, from its
/// old folder `from` to its new one `to`: no version of the skill holds it.
fn carry_unlisted(from: &Path, to: &Path) -> Result<()> {
    for entry in fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
        let entry = entry?;
        let (old, new) = (entry.path(), to.join(entry.file_name()));

        if !entry.file_name().to_str().is_some_and(valid_part) {
            fs::create_dir_all(to).with_context(|| format!("creating {}", to.display()))?;
            fs::rename(&old, &new).with_context(|| format!("keeping {}", new.display()))?;
        } else if entry.file_type()?.is_dir() {
            carry_unlisted(&old, &new)?;
        }
    }

    Ok(())
}

/// Whether the skill folder `path` holds anything its listing leaves out, such
/// as `.git`, other than what macOS leaves in any folder.
pub(crate) fn holds_unlisted(path: &Path) -> Result<bool> {
    for entry in fs::read_dir(path).with_context(|| format!("reading {}", path.display()))? {
        let entry = entry?;
        let name = entry.file_name();
        let unlisted = !name.to_str().is_some_and(valid_part) && name != ".DS_Store";

        if unlisted || entry.file_type()?.is_dir() && holds_unlisted(&entry.path())? {
            return Ok(true);
        }
    }

    Ok(false)
}

/// Removes `path`, a folder or a link to one, never what a link points at; nothing when there is
/// none.
pub(crate) fn remove_entry(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => remove(path),
        Ok(_) => remove_link(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// Removes the link or file `path`. A link to a folder on Windows is a folder entry.
fn remove_link(path: &Path) -> Result<()> {
    fs::remove_file(path)
        .or_else(|e| {
            if cfg!(windows) {
                fs::remove_dir(path)
            } else {
                Err(e)
            }
        })
        .with_context(|| format!("removing {}", path.display()))
}

/// Puts the copy of `name` that hashes to `hash` in place of each of `old`,
/// the other copies here, as the user kept it.
pub(super) fn keep(home: &Path, name: &str, hash: &str, old: &[Listed]) -> Result<()> {
    let files = files_of(home, name, hash);

    if files.is_empty() {
        bail!("the copy kept is gone or changed");
    }

    for copy in old {
        replace(home, name, &files, &copy.folders, &copy.hash)?;
    }

    Ok(())
}

/// The copy of a skill this machine last synced: its hash and how many
/// edits it has been through in the mesh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Base {
    pub hash: String,
    pub ver: u64,
    /// The user picked it to end a conflict.
    pub kept: bool,
}

/// The skill names this machine has held, each with the copy it last synced,
/// in a file of the node's own: one line per name, then a tab, the hash, a
/// tab and the version when it has one, and a tab and `kept` when the user
/// picked it. A name in it is never fetched again, so a skill the user
/// deleted here stays deleted.
#[derive(Default)]
pub(super) struct Seen {
    file: PathBuf,
    names: BTreeMap<String, Option<Base>>,
    /// Changed since it was last written.
    dirty: bool,
}

impl Seen {
    pub(super) fn load(file: &Path) -> Result<Self> {
        let text = match fs::read_to_string(file) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e).with_context(|| format!("reading {}", file.display())),
        };
        let names = text
            .lines()
            .filter(|line| !line.is_empty())
            .map(|line| {
                let mut parts = line.split('\t');
                let name = parts.next().unwrap_or_default().to_owned();
                let base = match (parts.next(), parts.next().map(str::parse)) {
                    (Some(hash), Some(Ok(ver))) => Some(Base {
                        hash: hash.to_owned(),
                        ver,
                        kept: parts.next() == Some(KEPT),
                    }),
                    _ => None,
                };
                (name, base)
            })
            .collect();
        Ok(Self {
            file: file.to_owned(),
            names,
            dirty: false,
        })
    }

    pub(super) fn contains(&self, name: &str) -> bool {
        self.names.contains_key(name)
    }

    pub(super) fn base(&self, name: &str) -> Option<&Base> {
        self.names.get(name).and_then(Option::as_ref)
    }

    /// Keeps `name` as held, with no copy synced yet when it is new.
    pub(super) fn hold(&mut self, name: &str) {
        if !self.names.contains_key(name) {
            self.names.insert(name.to_owned(), None);
            self.dirty = true;
        }
    }

    /// Records `base` as the copy of `name` last synced.
    pub(super) fn set(&mut self, name: &str, base: Base) {
        if self.base(name) != Some(&base) {
            self.names.insert(name.to_owned(), Some(base));
            self.dirty = true;
        }
    }

    /// The file's text when it needs writing, and from then on it counts as
    /// written.
    pub(super) fn unsaved(&mut self) -> Option<Saved> {
        if !self.dirty {
            return None;
        }

        self.dirty = false;
        let mut text = String::new();

        for (name, base) in &self.names {
            text.push_str(name);

            if let Some(base) = base {
                text.push_str(&format!("\t{}\t{}", base.hash, base.ver));

                if base.kept {
                    text.push_str(&format!("\t{KEPT}"));
                }
            }

            text.push('\n');
        }

        Some(Saved {
            file: self.file.clone(),
            text,
        })
    }
}

/// The record's text, to write off the async workers.
pub(super) struct Saved {
    file: PathBuf,
    text: String,
}

impl Saved {
    /// Writes the record beside its place and renames it in.
    pub(super) fn write(&self) -> Result<()> {
        write_atomic(&self.file, &self.text)
    }
}

pub(crate) fn write_atomic(file: &Path, bytes: impl AsRef<[u8]>) -> Result<()> {
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }

    let partial = file.with_extension("beep");
    fs::write(&partial, bytes).with_context(|| format!("writing {}", partial.display()))?;
    fs::rename(&partial, file).with_context(|| format!("writing {}", file.display()))
}

#[cfg(test)]
#[path = "../tests/agents_skills_disk.rs"]
mod tests;
