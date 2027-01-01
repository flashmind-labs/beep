//! Where this machine keeps a session's transcript, writing one in, and the
//! pure per-harness transcript folder rewrites.

use crate::agents::{delete::Delete, listings::Listings, sessions};
use crate::logs::claude_dir;
use crate::logs::found::{self, Agent};
use anyhow::{Context, Result, ensure};
use beep_proto::SessionId;
use beep_proto::node::agent::Status;
use beep_proto::watched;
use std::{
    fmt::Write as _,
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use tokio::task::spawn_blocking;

/// The harnesses a session can move between.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Harness {
    Claude,
    Codex,
    Pi,
    Omp,
    Grok,
    Flsh,
    Agy,
}

impl From<Harness> for Agent {
    fn from(harness: Harness) -> Self {
        match harness {
            Harness::Claude => Self::Claude,
            Harness::Codex => Self::Codex,
            Harness::Pi => Self::Pi,
            Harness::Omp => Self::Omp,
            Harness::Grok => Self::Grok,
            Harness::Flsh => Self::Flsh,
            Harness::Agy => Self::Agy,
        }
    }
}

impl TryFrom<Agent> for Harness {
    type Error = Agent;

    /// The harness for `agent`; an error for one that keeps sessions in a
    /// database shared by all of them.
    fn try_from(agent: Agent) -> std::result::Result<Self, Self::Error> {
        match agent {
            Agent::Claude => Ok(Self::Claude),
            Agent::Codex => Ok(Self::Codex),
            Agent::Pi => Ok(Self::Pi),
            Agent::Omp => Ok(Self::Omp),
            Agent::Grok => Ok(Self::Grok),
            Agent::Flsh => Ok(Self::Flsh),
            Agent::Agy => Ok(Self::Agy),
            Agent::OpenCode => Err(agent),
        }
    }
}

/// A transcript as the target machine stores it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Stored {
    pub(crate) bytes: Vec<u8>,
    /// Where it goes, relative to the harness's store: Claude's `projects`
    /// folder, Codex's home, pi's or flsh's sessions folder, Antigravity's
    /// conversations folder.
    pub(crate) path: PathBuf,
}

/// A session's folders before and after moving between machines.
#[derive(Clone)]
pub(super) struct Folders {
    pub(super) old: PathBuf,
    pub(super) new: PathBuf,
}

impl Folders {
    pub(super) fn remap(&self, value: &str) -> Option<String> {
        remap(value, &self.old, &self.new)
    }
}

/// `value` with the folder `old` swapped for `new`, when it is `old` or
/// inside it; `None` for any other value.
fn remap(value: &str, old: &Path, new: &Path) -> Option<String> {
    match value.strip_prefix("file://") {
        Some(rest) => {
            let moved = under(&decode(rest)?, old, new)?;
            Some(format!("file://{}", encode(&moved)))
        }
        None => under(value, old, new),
    }
}

fn under(path: &str, old: &Path, new: &Path) -> Option<String> {
    let rest = Path::new(path).strip_prefix(old).ok()?;
    let moved = if rest.as_os_str().is_empty() {
        new.to_path_buf()
    } else {
        new.join(rest)
    };
    Some(moved.to_str()?.to_owned())
}

fn encode(path: &str) -> String {
    let mut out = String::with_capacity(path.len());

    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }

    out
}

fn decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;

    while let Some(&byte) = bytes.get(i) {
        if byte == b'%' {
            let hex = text.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(byte);
            i += 1;
        }
    }

    String::from_utf8(out).ok()
}

impl Listings {
    /// The transcript file of session `id` of `harness` here, when there
    /// is one.
    pub(super) async fn transcript_file(
        &self,
        harness: Harness,
        id: &SessionId,
    ) -> Option<PathBuf> {
        self.store_file(Some(Into::<Agent>::into(harness)), id)
            .await
            .ok()
            .flatten()
    }

    /// Whether flsh session `id` is here only in the database of a flsh
    /// from before 0.2.9.
    pub(super) async fn flsh_in_database(&self, id: &SessionId) -> bool {
        let (stores, id) = (self.stores().clone(), id.to_owned());
        spawn_blocking(move || {
            stores
                .sessions(Some(Agent::Flsh))
                .iter()
                .any(|seen| seen.id == id && seen.file.is_none())
        })
        .await
        .unwrap_or(false)
    }
}

/// The folders the harnesses keep their sessions in on this machine, which
/// may not exist yet.
#[derive(Debug, Clone)]
pub(crate) struct StoreRoots {
    /// Claude Code's `projects` folder.
    pub(crate) claude: PathBuf,
    /// Codex's home; its sessions are in `sessions/`.
    pub(crate) codex: PathBuf,
    /// pi's sessions folder.
    pub(crate) pi: PathBuf,
    /// omp's sessions folder.
    pub(crate) omp: PathBuf,
    /// Grok's sessions folder.
    pub(crate) grok: PathBuf,
    /// flsh's sessions folder.
    pub(crate) flsh: PathBuf,
    /// Antigravity's conversations folder.
    pub(crate) agy: PathBuf,
}

impl StoreRoots {
    /// As the harnesses find them: their environment variables, else the
    /// home folder. `None` without a home folder to fall back on.
    pub(crate) fn locate() -> Option<Self> {
        let claude = claude_dir::config_dir()?.join("projects");
        let codex = found::codex::configured()?;
        let pi = found::pi::configured()?;
        let omp = found::omp::configured()?;
        let grok = found::grok::configured()?;
        let flsh = found::flsh::sessions_dir()?;
        let agy = found::agy::conversations_dir()?;
        Some(Self {
            claude,
            codex,
            pi,
            omp,
            grok,
            flsh,
            agy,
        })
    }

    fn of(&self, harness: Harness) -> &Path {
        match harness {
            Harness::Claude => &self.claude,
            Harness::Codex => &self.codex,
            Harness::Pi => &self.pi,
            Harness::Omp => &self.omp,
            Harness::Grok => &self.grok,
            Harness::Flsh => &self.flsh,
            Harness::Agy => &self.agy,
        }
    }

    /// Where `stored` goes, as a full path.
    pub(crate) fn path(&self, harness: Harness, stored: &Stored) -> PathBuf {
        self.of(harness).join(&stored.path)
    }
}

/// Writes `stored` at `path`, readable by this user only. A transcript
/// already there that is not a start of it is kept beside it as
/// `<name>.replaced-<time>` (each replacement under a name of its own, so a
/// second never destroys the first); one that is, is replaced, as the new
/// one only adds to it.
pub(super) fn write(path: &Path, stored: &Stored) -> Result<()> {
    let dir = path.parent().context("the transcript has no folder")?;
    fs::create_dir_all(dir)?;

    if let Ok(before) = fs::read(path)
        && !stored.bytes.starts_with(&before)
    {
        fs::rename(path, aside_name(path))?;
    }

    let mut partial = path.as_os_str().to_owned();
    partial.push(".partial");
    let partial = PathBuf::from(partial);
    let mut file = private(&partial)?;
    file.write_all(&stored.bytes)?;
    file.sync_all()?;
    fs::rename(partial, path)?;
    Ok(())
}

/// A name beside `path` for the transcript it replaces, not taken yet.
pub(super) fn aside_name(path: &Path) -> PathBuf {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    let mut n = 0;

    loop {
        let mut aside = path.as_os_str().to_owned();
        aside.push(format!(".replaced-{now}"));
        if n > 0 {
            aside.push(format!("-{n}"));
        }

        let aside = PathBuf::from(aside);

        if !aside.exists() {
            return aside;
        }
        n += 1;
    }
}

fn private(path: &Path) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

impl Delete {
    /// Refiles a closed conversation in another working folder.
    pub(crate) async fn relocate_session(
        &self,
        agent: &str,
        id: &SessionId,
        destination: &str,
    ) -> anyhow::Result<()> {
        let store = self.sessions.store_of(id);
        let _store = store.lock().await;
        let which: Agent = agent.parse().ok().context("unknown agent")?;
        ensure!(
            matches!(
                which,
                Agent::Claude | Agent::Codex | Agent::Pi | Agent::Omp | Agent::Grok | Agent::Agy
            ),
            "this agent cannot move projects yet"
        );
        ensure!(super::saved::valid_id(id.as_ref()), "invalid session id");
        let ours = sessions::find_session(&self.sessions.read(), id);
        let agent_id = match &ours {
            Some(session) => {
                ensure!(
                    session.agent == agent && session.info().state.status == Status::Ended,
                    "close the session before moving it"
                );
                watched::read(&session.live, |live| live.agent_session.clone())
                    .context("session has no agent id")?
            }
            None => id.clone(),
        };
        ensure!(
            self.sessions
                .read()
                .values()
                .filter(|session| session.agent == agent
                    && watched::read(&session.live, |live| {
                        live.agent_session.as_ref() == Some(&agent_id)
                    }))
                .all(|session| session.info().state.status == Status::Ended),
            "close the session before moving it"
        );
        self.check_closed_files(which, &agent_id, ours.is_some())
            .await?;
        let harness = Harness::try_from(which).map_err(|_| anyhow::anyhow!("unsupported agent"))?;
        let file = self
            .listings
            .transcript_file(harness, &agent_id)
            .await
            .context("session transcript not found")?;
        let mut owned = self.sessions.owned();
        owned.remove(&agent_id);
        let old = PathBuf::from(
            self.listings
                .find_external(which, &agent_id, owned)
                .await?
                .context("session not found")?
                .cwd,
        );
        ensure!(old.is_absolute(), "session working folder is unknown");
        let new = PathBuf::from(destination);
        ensure!(
            new.is_absolute() && new.is_dir(),
            "destination folder does not exist"
        );
        let agent_id_for_record = agent_id.clone();
        let moved_cwd = destination.to_owned();
        spawn_blocking(move || -> anyhow::Result<()> {
            if harness == Harness::Agy {
                return agy::relocate(&file, &Folders { old, new });
            }

            if harness == Harness::Grok {
                return grok::relocate(&file, &Folders { old, new });
            }

            let bytes = std::fs::read(&file)?;
            let name = file
                .file_name()
                .and_then(|name| name.to_str())
                .context("invalid transcript filename")?;
            let stored = rewrite(harness, &bytes, &agent_id, name, &Folders { old, new });
            let target = if harness == Harness::Codex {
                file.clone()
            } else {
                file.parent()
                    .and_then(Path::parent)
                    .context("transcript store unavailable")?
                    .join(&stored.path)
            };
            let side = file.with_extension("");
            let target_side = target.with_extension("");
            ensure!(
                target == file || !side.exists() || !target_side.exists(),
                "destination already contains session data"
            );
            ensure!(
                target == file || !target.exists(),
                "destination already contains this session"
            );
            write(&target, &stored)?;

            if target != file {
                let moving_side =
                    matches!(harness, Harness::Claude | Harness::Omp) && side.is_dir();
                if moving_side && let Err(error) = std::fs::rename(&side, &target_side) {
                    let _ = std::fs::remove_file(&target);
                    return Err(error.into());
                }

                if let Err(error) = std::fs::remove_file(&file) {
                    if moving_side {
                        let _ = std::fs::rename(&target_side, &side);
                    }
                    let _ = std::fs::remove_file(&target);
                    return Err(error.into());
                }
            }

            Ok(())
        })
        .await??;

        for (key, session) in self.sessions.read().iter() {
            if session.agent == agent
                && (key == id
                    || watched::read(&session.live, |live| {
                        live.agent_session.as_ref() == Some(&agent_id_for_record)
                    }))
            {
                session.moved_to(&moved_cwd);
            }
        }

        Ok(())
    }
}

/// `transcript` of session `id`, written for a session that worked in
/// `folders.old` and now works in `folders.new`. `file_name` is the name the source kept
/// it under (Codex and pi put the start time in it). Only the folder
/// fields change; every other byte stays. An Antigravity conversation is a
/// database and is put in place with `agy::arrive` instead.
pub(super) fn rewrite(
    harness: Harness,
    transcript: &[u8],
    id: &SessionId,
    file_name: &str,
    folders: &Folders,
) -> Stored {
    match harness {
        Harness::Claude => claude::rewrite(transcript, id, folders),
        Harness::Codex => codex::rewrite(transcript, file_name, folders),
        Harness::Pi => pi::rewrite(transcript, file_name, folders),
        Harness::Omp => omp::rewrite(transcript, file_name, folders),
        Harness::Flsh => flsh::rewrite(transcript, id, folders),
        // Neither is one file: `arrive` puts them in place.
        Harness::Grok => grok::rewrite(transcript, id),
        Harness::Agy => agy::rewrite(transcript, id),
    }
}

pub(super) mod claude {
    use crate::agents::moving::json::{Step, replace, string_spans};
    use crate::agents::moving::store::{Folders, Stored};
    use crate::logs::claude_dir::slug;
    use beep_proto::SessionId;
    use std::path::PathBuf;

    pub(in crate::agents::moving) fn rewrite(
        transcript: &[u8],
        id: &SessionId,
        folders: &Folders,
    ) -> Stored {
        let mut bytes = Vec::with_capacity(transcript.len() + 64);

        for line in transcript.split_inclusive(|b| *b == b'\n') {
            let spans = string_spans(line, &[Step::Key("cwd")]);
            bytes.extend(replace(line, &spans, |cwd| folders.remap(cwd)));
        }
        Stored {
            bytes,
            path: PathBuf::from(slug(&folders.new)).join(format!("{id}.jsonl")),
        }
    }
}

pub(super) mod codex {
    use crate::agents::moving::json::{Step, replace, string_at, string_spans};
    use crate::agents::moving::store::{Folders, Stored};
    use std::path::PathBuf;

    pub(in crate::agents::moving) fn rewrite(
        transcript: &[u8],
        file_name: &str,
        folders: &Folders,
    ) -> Stored {
        let mut bytes = Vec::with_capacity(transcript.len() + 64);

        for line in transcript.split_inclusive(|b| *b == b'\n') {
            let mut spans = match string_at(line, &[Step::Key("type")]).as_deref() {
                Some("session_meta") => {
                    let mut spans = string_spans(line, &[Step::Key("payload"), Step::Key("cwd")]);
                    spans.extend(string_spans(
                        line,
                        &[
                            Step::Key("payload"),
                            Step::Key("runtime_workspace_roots"),
                            Step::Each,
                        ],
                    ));
                    spans
                }
                Some("turn_context") => {
                    string_spans(line, &[Step::Key("payload"), Step::Key("cwd")])
                }
                _ => Vec::new(),
            };
            spans.sort_by_key(|span| span.start);
            bytes.extend(replace(line, &spans, |folder| folders.remap(folder)));
        }
        Stored {
            bytes,
            path: day_folder(file_name).join(file_name),
        }
    }

    fn day_folder(file_name: &str) -> PathBuf {
        let day = file_name.strip_prefix("rollout-").unwrap_or(file_name);
        let mut parts = day.splitn(3, '-');
        let (year, month, rest) = (parts.next(), parts.next(), parts.next());
        let date = rest.and_then(|rest| rest.get(..2));

        match (year, month, date) {
            (Some(y), Some(m), Some(d)) => PathBuf::from("sessions").join(y).join(m).join(d),
            _ => PathBuf::from("sessions"),
        }
    }
}

pub(super) mod pi {
    use crate::agents::moving::json::{Step, replace, string_at, string_spans};
    use crate::agents::moving::store::{Folders, Stored};
    use crate::logs::found::pi::folder_name;
    use std::path::PathBuf;

    pub(in crate::agents::moving) fn rewrite(
        transcript: &[u8],
        file_name: &str,
        folders: &Folders,
    ) -> Stored {
        let mut lines = transcript.split_inclusive(|b| *b == b'\n');
        let mut bytes = Vec::with_capacity(transcript.len() + 64);

        if let Some(header) = lines.next() {
            if string_at(header, &[Step::Key("type")]).as_deref() == Some("session") {
                let spans = string_spans(header, &[Step::Key("cwd")]);
                bytes.extend(replace(header, &spans, |cwd| folders.remap(cwd)));
            } else {
                bytes.extend_from_slice(header);
            }
        }

        for line in lines {
            bytes.extend_from_slice(line);
        }
        Stored {
            bytes,
            path: PathBuf::from(folder_name(&folders.new)).join(file_name),
        }
    }
}

pub(super) mod omp {
    use crate::agents::moving::json::{Step, replace, string_at, string_spans};
    use crate::agents::moving::store::{Folders, Stored};
    use crate::logs::found::omp::folder_name;
    use std::path::PathBuf;

    pub(in crate::agents::moving) fn rewrite(
        transcript: &[u8],
        file_name: &str,
        folders: &Folders,
    ) -> Stored {
        let mut lines = transcript.split_inclusive(|b| *b == b'\n');
        let mut bytes = Vec::with_capacity(transcript.len() + 64);
        let mut rewrote_header = false;

        // Line 1 may be omp's fixed-width `title` slot, with `session` on line 2.
        for _ in 0..2 {
            let Some(line) = lines.next() else {
                break;
            };
            if !rewrote_header
                && string_at(line, &[Step::Key("type")]).as_deref() == Some("session")
            {
                let mut spans = string_spans(line, &[Step::Key("cwd")]);
                spans.extend(string_spans(
                    line,
                    &[Step::Key("additionalDirectories"), Step::Each],
                ));
                spans.sort_by_key(|span| span.start);
                bytes.extend(replace(line, &spans, |cwd| folders.remap(cwd)));
                rewrote_header = true;
            } else {
                bytes.extend_from_slice(line);
            }
        }

        for line in lines {
            bytes.extend_from_slice(line);
        }
        Stored {
            bytes,
            path: PathBuf::from(folder_name(&folders.new)).join(file_name),
        }
    }
}

pub(super) mod flsh {
    use crate::agents::moving::json::{Step, replace, string_spans};
    use crate::agents::moving::store::{Folders, Stored};
    use crate::logs::found::flsh::{file_name, folder_hash};
    use crate::machine::env::output;
    use anyhow::{Result, bail};
    use beep_proto::SessionId;
    use beep_proto::node::harness::{is_newer, parse_version};
    use std::path::PathBuf;

    const FIRST_JSONL: &str = "0.2.9";

    pub(in crate::agents::moving) fn rewrite(
        transcript: &[u8],
        id: &SessionId,
        folders: &Folders,
    ) -> Stored {
        let mut lines = transcript.split_inclusive(|b| *b == b'\n');
        let mut bytes = Vec::with_capacity(transcript.len() + 64);

        if let Some(header) = lines.next() {
            let spans = string_spans(header, &[Step::Key("metadata"), Step::Key("working_dir")]);
            bytes.extend(replace(header, &spans, |dir| folders.remap(dir)));
        }

        for line in lines {
            bytes.extend_from_slice(line);
        }
        Stored {
            bytes,
            path: PathBuf::from(folder_hash(&folders.new)).join(file_name(id.as_ref())),
        }
    }

    pub(in crate::agents::moving) async fn check(program: &str, machine: &str) -> Result<()> {
        let version = output(program, &["--version"])
            .await
            .as_deref()
            .and_then(parse_version);
        match version {
            Some(version) if is_newer(FIRST_JSONL, &version) => bail!(outdated(machine)),
            _ => Ok(()),
        }
    }

    pub(in crate::agents::moving) fn outdated(machine: &str) -> String {
        format!("Update flsh on {machine} to {FIRST_JSONL} to move this session")
    }
}

pub(super) mod grok {
    use crate::agents::moving::store::{Folders, Stored, aside_name, private};
    use crate::logs::found::grok::{HISTORY, SUMMARY, UPDATES, group_name};
    use anyhow::{Context, Result, ensure};
    use beep_proto::SessionId;
    use serde::{Deserialize, Serialize};
    use serde_json::Value;
    use std::{
        fs::{self, File},
        io::{BufRead, BufReader, BufWriter, Write},
        path::{Path, PathBuf},
    };

    /// The files Grok resumes a session from, in the order they are sent.
    const FILES: [&str; 3] = [SUMMARY, HISTORY, UPDATES];

    /// One line of one of a session's files, as a move sends it.
    #[derive(Serialize, Deserialize)]
    struct Line {
        file: String,
        line: String,
    }

    pub(in crate::agents::moving) fn rewrite(transcript: &[u8], id: &SessionId) -> Stored {
        Stored {
            bytes: transcript.to_vec(),
            path: format!("{id}.jsonl").into(),
        }
    }

    /// The session whose transcript is `updates` as one file at `into`,
    /// which is replaced.
    pub(in crate::agents::moving) fn snapshot(updates: &Path, into: &Path) -> Result<()> {
        if let Some(dir) = into.parent() {
            fs::create_dir_all(dir)?;
        }

        let mut out = BufWriter::new(private(into)?);

        for name in FILES {
            let path = updates.with_file_name(name);

            if name == SUMMARY {
                let summary: Value = serde_json::from_slice(&fs::read(&path)?)?;
                send(&mut out, name, summary.to_string())?;
                continue;
            }

            let file = File::open(&path).with_context(|| format!("the session has no {name}"))?;

            for line in BufReader::new(file).lines() {
                send(&mut out, name, line?)?;
            }
        }

        out.flush()?;
        Ok(())
    }

    fn send(out: &mut impl Write, file: &str, line: String) -> Result<()> {
        let line = Line {
            file: file.to_owned(),
            line,
        };
        serde_json::to_writer(&mut *out, &line)?;
        out.write_all(b"\n")?;
        Ok(())
    }

    /// Puts session `id`, brought from another machine as the file `copy`,
    /// in the sessions folder `root` for the folder `folders.new`, and
    /// answers its transcript. A session already there goes aside.
    pub(in crate::agents::moving) fn arrive(
        copy: &Path,
        root: &Path,
        id: &SessionId,
        folders: &Folders,
    ) -> Result<PathBuf> {
        let group = root.join(group_name(&folders.new));
        let session = group.join(id.as_ref());
        let partial = group.join(format!(".{id}.partial"));
        fs::create_dir_all(&group)?;

        if partial.exists() {
            fs::remove_dir_all(&partial)?;
        }

        fs::create_dir(&partial)?;
        let mut files = Vec::new();

        for name in FILES {
            files.push((name, BufWriter::new(private(&partial.join(name))?)));
        }

        for line in BufReader::new(File::open(copy)?).lines() {
            // A copy cut off mid-line ends at its last whole line.
            let Ok(Line { file, line }) = serde_json::from_str(&line?) else {
                break;
            };
            let (_, out) = files
                .iter_mut()
                .find(|(name, _)| *name == file)
                .with_context(|| format!("a Grok session has no {file}"))?;
            out.write_all(line.as_bytes())?;
            out.write_all(b"\n")?;
        }

        for (_, mut out) in files {
            out.flush()?;
        }

        refile(&partial.join(SUMMARY), folders)?;

        let aside = session.exists().then(|| aside_name(&session));

        if let Some(aside) = &aside {
            fs::rename(&session, aside)?;
        }

        if let Err(e) = fs::rename(&partial, &session) {
            if let Some(aside) = &aside {
                let _ = fs::rename(aside, &session);
            }

            return Err(e.into());
        }

        Ok(session.join(UPDATES))
    }

    /// Refiles the session whose transcript is `updates`, which no session
    /// has open, and the subagents it started, under the folder
    /// `folders.new`.
    pub(in crate::agents::moving) fn relocate(updates: &Path, folders: &Folders) -> Result<()> {
        let session = updates.parent().context("the session has no folder")?;
        let id = session.file_name().context("the session has no id")?;
        let from = session.parent().context("the session has no folder")?;
        let root = from.parent().context("the session store is unavailable")?;
        let group = root.join(group_name(&folders.new));

        if group == from {
            return refile(&session.join(SUMMARY), folders);
        }

        ensure!(
            !group.join(id).exists(),
            "destination already contains this session"
        );
        fs::create_dir_all(&group)?;
        // The subagents first: `updates` names what is left to move.
        let children = fs::read_dir(session.join("subagents"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|child| child.file_name())
            .filter(|child| from.join(child).is_dir() && !group.join(child).exists());

        let names: Vec<_> = children.chain([id.to_owned()]).collect();

        for (at, name) in names.iter().enumerate() {
            let (source, target) = (from.join(name), group.join(name));
            let moved = fs::rename(&source, &target)
                .map_err(anyhow::Error::from)
                .and_then(|()| refile(&target.join(SUMMARY), folders));

            if let Err(e) = moved {
                // All or none: what moved goes back under its old folder.
                let back = Folders {
                    old: folders.new.clone(),
                    new: folders.old.clone(),
                };

                for name in &names[..=at] {
                    let (source, target) = (from.join(name), group.join(name));

                    if target.exists() && fs::rename(&target, &source).is_ok() {
                        let _ = refile(&source.join(SUMMARY), &back);
                    }
                }

                return Err(e);
            }
        }

        Ok(())
    }

    /// Names `folders.new` as the folder of the session `summary` is of.
    fn refile(summary: &Path, folders: &Folders) -> Result<()> {
        let mut value: Value = serde_json::from_slice(&fs::read(summary)?)?;
        let cwd = value["info"]["cwd"]
            .as_str()
            .context("the session names no folder")?;

        if let Some(moved) = folders.remap(cwd) {
            value["info"]["cwd"] = Value::String(moved);
            let partial = summary.with_extension("json.partial");
            private(&partial)?.write_all(&serde_json::to_vec_pretty(&value)?)?;
            fs::rename(partial, summary)?;
        }

        Ok(())
    }
}

pub(super) mod agy {
    use crate::agents::moving::store::{Folders, Stored, aside_name, decode, encode};
    use anyhow::{Context, Result, ensure};
    use beep_proto::SessionId;
    use prost::encoding::{WireType, decode_key, decode_varint, encode_key, encode_varint};
    use rusqlite::{Connection, OpenFlags, params};
    use std::{
        fs,
        path::{Path, PathBuf},
        time::Duration,
    };

    /// The tables that name the folder the conversation works in, as a
    /// query for their rows, the update of one, and the fields (by their
    /// numbers) that hold the folder as a `file://` URI.
    struct Place {
        select: &'static str,
        update: &'static str,
        fields: &'static [&'static [u32]],
    }

    const PLACES: [Place; 3] = [
        Place {
            select: "SELECT rowid, data FROM trajectory_metadata_blob",
            update: "UPDATE trajectory_metadata_blob SET data = ?1 WHERE rowid = ?2",
            fields: &[&[1, 1], &[1, 2], &[7]],
        },
        Place {
            select: "SELECT idx, data FROM executor_metadata",
            update: "UPDATE executor_metadata SET data = ?1 WHERE idx = ?2",
            fields: &[&[10, 12], &[17, 12]],
        },
        Place {
            select: "SELECT idx, step_payload FROM steps WHERE step_type = 14",
            update: "UPDATE steps SET step_payload = ?1 WHERE idx = ?2",
            fields: &[&[19, 12, 12]],
        },
    ];

    pub(in crate::agents::moving) fn rewrite(transcript: &[u8], id: &SessionId) -> Stored {
        Stored {
            bytes: transcript.to_vec(),
            path: format!("{id}.db").into(),
        }
    }

    /// Puts the conversation `copy`, brought from another machine, in place
    /// as `db` for the folders `folders`, without reading it into memory. It
    /// is refiled before anything is touched; the conversation `db` held
    /// goes aside with its log and index, and comes back if the new one
    /// cannot be put in place.
    pub(in crate::agents::moving) fn arrive(
        copy: &Path,
        db: &Path,
        folders: &Folders,
    ) -> Result<()> {
        let dir = db.parent().context("the conversation has no folder")?;
        fs::create_dir_all(dir)?;
        let partial = with_suffix(db, ".partial");
        fs::copy(copy, &partial)?;

        if let Err(e) = relocate(&partial, folders) {
            let _ = fs::remove_file(&partial);
            return Err(e);
        }

        let aside = db.exists().then(|| aside_name(db));

        if let Some(aside) = &aside {
            for suffix in ["", "-wal", "-shm"] {
                let (from, to) = (with_suffix(db, suffix), with_suffix(aside, suffix));

                if from.exists() {
                    fs::rename(from, to)?;
                }
            }
        } else {
            for suffix in ["-wal", "-shm"] {
                match fs::remove_file(with_suffix(db, suffix)) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                    _ => {}
                }
            }
        }

        if let Err(e) = fs::rename(&partial, db) {
            let _ = fs::remove_file(&partial);

            if let Some(aside) = &aside {
                for suffix in ["", "-wal", "-shm"] {
                    let (from, to) = (with_suffix(aside, suffix), with_suffix(db, suffix));

                    if from.exists() {
                        let _ = fs::rename(from, to);
                    }
                }
            }

            return Err(e.into());
        }

        Ok(())
    }

    fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    }

    /// Refiles the conversation in database `db`, which no session has
    /// open, from the folder `folders.old` to `folders.new`. Only fields
    /// that name the folder change; text inside tool calls stays.
    pub(in crate::agents::moving) fn relocate(db: &Path, folders: &Folders) -> Result<()> {
        let mut conn = Connection::open_with_flags(
            db,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(Duration::from_secs(5))?;
        let tx = conn.transaction()?;
        let mut filed = false;

        for (at, place) in PLACES.iter().enumerate() {
            let rows = tx
                .prepare(place.select)?
                .query_map([], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, Option<Vec<u8>>>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;

            for (key, data) in rows {
                let Some(data) = data else { continue };
                let Some(moved) = refile(&data, place.fields, folders) else {
                    continue;
                };
                tx.execute(place.update, params![moved, key])?;
                filed |= at == 0;
            }
        }

        // The conversation's own record names its folder: when no such field
        // changed, Antigravity stores it some other way and the session
        // would resume in the old folder.
        ensure!(
            filed || folders.old == folders.new,
            "Antigravity changed how it stores conversations; update Beep to move this session"
        );

        tx.commit().context("saving the conversation's new folder")
    }

    /// `uri`, a `file://` URI of the folder `folders.old` or of one inside
    /// it, as the URI of the same place under `folders.new`. Windows paths
    /// are URIs as agy writes them (`file:///c%3A/Users/me`), whatever
    /// machine runs this.
    pub(in crate::agents::moving) fn remap_uri(uri: &str, folders: &Folders) -> Option<String> {
        let decoded = decode(uri.strip_prefix("file://")?)?;
        let path = fold(
            decoded
                .strip_prefix('/')
                .filter(|rest| drive(rest))
                .unwrap_or(&decoded),
        );
        let old = fold(&slashed(&folders.old));
        let rest = path.strip_prefix(old.trim_end_matches('/'))?;

        if !rest.is_empty() && !rest.starts_with('/') {
            return None;
        }

        let new = slashed(&folders.new);
        let moved = format!("{}{rest}", new.trim_end_matches('/'));

        Some(if drive(&moved) {
            let letter = moved[..1].to_ascii_lowercase();
            format!("file:///{letter}%3A{}", encode(&moved[2..]))
        } else {
            format!("file://{}", encode(&moved))
        })
    }

    fn slashed(path: &Path) -> String {
        path.to_string_lossy().replace('\\', "/")
    }

    /// Whether `path` starts with a drive, `C:`.
    fn drive(path: &str) -> bool {
        let bytes = path.as_bytes();
        bytes.len() >= 2
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes.get(2).is_none_or(|next| *next == b'/')
    }

    /// `path` with its drive letter in lower case, which Windows does not
    /// tell apart.
    fn fold(path: &str) -> String {
        if drive(path) {
            format!("{}{}", path[..1].to_ascii_lowercase(), &path[1..])
        } else {
            path.to_owned()
        }
    }

    /// `message` with each of `fields` that holds a folder of `folders.old`
    /// naming `folders.new`; `None` when none does.
    fn refile(message: &[u8], fields: &[&[u32]], folders: &Folders) -> Option<Vec<u8>> {
        let mut current: Option<Vec<u8>> = None;

        for field in fields {
            let from = current.as_deref().unwrap_or(message);

            if let Some(moved) = replace(from, field, folders) {
                current = Some(moved);
            }
        }

        current
    }

    /// `message` with the string at the path of field numbers `path`
    /// swapped for what `folders` makes of it, the lengths around it
    /// following and every other byte as it was. `None` for no change, or
    /// for bytes that are not a message.
    fn replace(message: &[u8], path: &[u32], folders: &Folders) -> Option<Vec<u8>> {
        let (first, deeper) = path.split_first()?;
        let mut out: Vec<u8> = Vec::new();
        let mut copied = 0;
        let mut cursor = message;

        while !cursor.is_empty() {
            let start = message.len() - cursor.len();
            let (tag, wire) = decode_key(&mut cursor).ok()?;

            match wire {
                WireType::Varint => {
                    decode_varint(&mut cursor).ok()?;
                }
                WireType::SixtyFourBit => cursor = cursor.get(8..)?,
                WireType::ThirtyTwoBit => cursor = cursor.get(4..)?,
                WireType::LengthDelimited => {
                    let len = usize::try_from(decode_varint(&mut cursor).ok()?).ok()?;
                    let content = cursor.get(..len)?;
                    cursor = &cursor[len..];

                    if tag == *first {
                        let moved = if deeper.is_empty() {
                            std::str::from_utf8(content)
                                .ok()
                                .and_then(|text| remap_uri(text, folders))
                                .map(String::into_bytes)
                        } else {
                            replace(content, deeper, folders)
                        };

                        if let Some(moved) = moved {
                            out.extend_from_slice(&message[copied..start]);
                            encode_key(tag, WireType::LengthDelimited, &mut out);
                            encode_varint(moved.len() as u64, &mut out);
                            out.extend_from_slice(&moved);
                            copied = message.len() - cursor.len();
                        }
                    }
                }
                WireType::StartGroup | WireType::EndGroup => return None,
            }
        }

        if copied == 0 {
            return None;
        }

        out.extend_from_slice(&message[copied..]);
        Some(out)
    }

    /// A consistent copy of the conversation in `db` at `into`, which is
    /// replaced: what its write-ahead log holds is in it, and the log is not.
    /// The session that writes `db` may still run.
    pub(in crate::agents::moving) fn snapshot(db: &Path, into: &Path) -> Result<()> {
        if let Some(dir) = into.parent() {
            std::fs::create_dir_all(dir)?;
        }

        match std::fs::remove_file(into) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }

        let conn = Connection::open_with_flags(
            db,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.execute("VACUUM INTO ?1", [into.to_string_lossy()])
            .context("copying the conversation")?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../tests/agents_moving_store.rs"]
mod tests;
