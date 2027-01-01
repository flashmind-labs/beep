//! One pass over the logs: lists them, reads what each JSONL log gained
//! since the last pass, and reads a database again when it changed. A pass
//! reads a bounded number of log files and bytes and says when some are left.

use super::{
    Line, agy,
    billing::{AccountFiles, Accounts},
    claude, codex, databases, grok,
    ledger::{Database, LogFile, Stamp},
    pi,
    store::{Source, Write},
};
use crate::logs::found::{
    self, Agent, LogRoots, codex::is_rollout, is_jsonl, wal_path, walk_files,
};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap},
    ffi::OsStr,
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

/// The most log files, and the most databases of one agent, listed.
const MAX_LISTED: usize = 20_000;
/// The most log files read in one pass.
const MAX_FILES: usize = 200;
/// The most bytes of logs read in one pass.
const MAX_BYTES: u64 = 256 * 1024 * 1024;
/// The longest line parsed; a longer one, a tool's output, is skipped.
const MAX_LINE: u64 = 16 * 1024 * 1024;

/// Where each agent's logs are.
#[derive(Debug, Clone, Default)]
pub(crate) struct Roots {
    /// Claude Code's `projects` folder.
    pub(crate) claude: Option<PathBuf>,
    /// Codex's `sessions` folder.
    pub(crate) codex: Option<PathBuf>,
    /// pi's sessions folder.
    pub(crate) pi: Option<PathBuf>,
    /// omp's sessions folder.
    pub(crate) omp: Option<PathBuf>,
    /// Grok's sessions folder.
    pub(crate) grok: Option<PathBuf>,
    /// flsh's sessions folder, a database in each subfolder.
    pub(crate) flsh: Option<PathBuf>,
    /// OpenCode's database, or its data folder of them.
    pub(crate) opencode: Option<PathBuf>,
    /// Antigravity's conversations folder, a database each.
    pub(crate) agy: Option<PathBuf>,
    /// The files that tell how each agent signs in.
    pub(crate) accounts: AccountFiles,
}

impl Roots {
    pub(crate) fn locate() -> Self {
        let logs = LogRoots::locate();
        let accounts = AccountFiles {
            claude: crate::logs::claude_dir::config_dir(),
            codex: logs.codex.as_ref().map(|home| home.join("auth.json")),
            pi: logs.pi_agent.as_ref().map(|dir| dir.join("auth.json")),
            omp_agent: logs.omp_agent,
            grok: logs.grok_home.map(|home| home.join("auth.json")),
            opencode: logs.opencode.as_deref().map(found::opencode::auth_file_in),
        };
        Self {
            claude: crate::logs::claude_dir::projects_dir(),
            codex: logs.codex.map(|home| home.join("sessions")),
            pi: logs.pi,
            omp: logs.omp,
            grok: logs.grok,
            flsh: logs.flsh,
            opencode: logs.opencode,
            agy: found::agy::conversations_dir(),
            accounts,
        }
    }
}

/// Where Codex moves the sessions it archives, beside `sessions`.
const ARCHIVED: &str = "archived_sessions";

/// A log file found, and how it stands.
struct Listed {
    agent: Agent,
    path: PathBuf,
    stamp: Stamp,
}

/// What a pass left to do.
#[derive(Debug, Default)]
pub(crate) struct Pass {
    /// Logs are still unread: another pass goes on without waiting for a
    /// change.
    pub(crate) more: bool,
    /// A listing hit its bound, so some files are never read.
    pub(crate) truncated: bool,
}

/// What changed since `sources` were read, as writes to the store.
pub(crate) fn pass(mut sources: BTreeMap<PathBuf, Source>, roots: &Roots) -> (Vec<Write>, Pass) {
    let accounts = &mut Accounts::read(&roots.accounts);
    let mut done = Pass::default();
    let mut writes = Vec::new();
    let listed = list_logs(roots, &mut done);
    let databases = list_databases(roots, &mut done);
    let logs = listed.iter().map(|log| (log.agent, log.path.as_path()));
    let whole = databases
        .iter()
        .map(|(agent, path)| (*agent, path.as_path()));
    let mut moved = follow_moved(&mut sources, logs.chain(whole));
    let mut changed: Vec<(Listed, LogFile)> = Vec::new();

    for log in listed {
        let mut entry = match sources.get(&log.path) {
            Some(source) => match saved::<LogFile>(&log.path, source) {
                Some(entry) => entry,
                None => continue,
            },
            None => LogFile::new(log.agent),
        };

        if entry.stamp == log.stamp {
            continue;
        }

        // Refiled in another folder, which is written on its every line: how
        // far it was read says nothing now. One another machine counted stays
        // as it is, and any other is read as a new log.
        if let Some(from) = moved.remove(&log.path) {
            if entry.arrived {
                entry.stamp = log.stamp;
                entry.read = log.stamp.len;
                writes.push(Write::Moved {
                    from,
                    to: log.path.clone(),
                });
                writes.push(Write::Log {
                    path: log.path,
                    agent: log.agent,
                    log: entry,
                    rewritten: false,
                });
                continue;
            }

            writes.push(Write::Dropped { path: from });
            entry = LogFile::new(log.agent);
        }

        changed.push((log, entry));
    }

    writes.extend(
        moved
            .into_iter()
            .map(|(to, from)| Write::Moved { from, to }),
    );
    changed.sort_by_key(|(log, _)| Reverse(log.stamp.modified_ns));
    let mut budget = MAX_BYTES;
    let mut files = 0;

    for (log, mut entry) in changed {
        if files == MAX_FILES || budget == 0 {
            done.more = true;
            break;
        }

        // One that cannot be read takes none of the pass, so it never keeps
        // the others waiting.
        match read_log(&mut entry, &log, &mut budget, accounts) {
            Ok(rewritten) => {
                files += 1;
                writes.push(Write::Log {
                    path: log.path,
                    agent: log.agent,
                    log: entry,
                    rewritten,
                });
            }
            Err(e) => log::debug!("agent log not read; path={} error={e}", log.path.display()),
        }
    }

    done.more |= budget == 0;
    read_databases(&sources, databases, accounts, &mut writes);
    (writes, done)
}

/// The state saved of the source at `path`.
fn saved<T: serde::de::DeserializeOwned>(path: &Path, source: &Source) -> Option<T> {
    serde_json::from_str(&source.state)
        .inspect_err(|e| {
            log::warn!(
                "agent log state not read; path={} error={e}",
                path.display()
            )
        })
        .ok()
}

/// Whether the name of the file at `path` is its session's alone.
fn names_session(agent: Agent, path: &Path) -> bool {
    match agent {
        Agent::Claude | Agent::Codex | Agent::Agy => true,
        Agent::Flsh => is_jsonl(path),
        // A subagent's run is always `session.jsonl`.
        Agent::Pi | Agent::Omp => path.file_name() != Some(OsStr::new("session.jsonl")),
        // Its folder's name: see `session_name`.
        Agent::Grok => true,
        Agent::OpenCode => false,
    }
}

/// The name that is the session's alone: the file's, and for Grok, whose
/// every log is `updates.jsonl`, its folder's.
fn session_name(agent: Agent, path: &Path) -> Option<&OsStr> {
    match agent {
        Agent::Grok => path.parent()?.file_name(),
        _ => path.file_name(),
    }
}

/// Keeps what was read of a file that moved, such as a log Codex archived,
/// so it is not read, and counted, from its start again. Where each came
/// from, by its path now.
fn follow_moved<'a>(
    sources: &mut BTreeMap<PathBuf, Source>,
    listed: impl Iterator<Item = (Agent, &'a Path)>,
) -> BTreeMap<PathBuf, PathBuf> {
    let new: Vec<(Agent, &Path)> = listed
        .filter(|(agent, path)| names_session(*agent, path) && !sources.contains_key(*path))
        .collect();

    if new.is_empty() {
        return BTreeMap::new();
    }

    let mut named: HashMap<(Agent, &OsStr), Vec<&Path>> = HashMap::new();

    for (path, source) in sources.iter() {
        if let Some(name) = session_name(source.agent, path) {
            named.entry((source.agent, name)).or_default().push(path);
        }
    }

    let mut moves = Vec::new();

    for (agent, path) in new {
        let Some(name) = session_name(agent, path) else {
            continue;
        };

        if let Some(before) = named.get_mut(&(agent, name))
            && let Some(at) = before
                .iter()
                .position(|path| matches!(path.try_exists(), Ok(false)))
        {
            moves.push((before.remove(at).to_owned(), path.to_owned()));
        }
    }

    let mut moved = BTreeMap::new();

    for (from, to) in moves {
        if let Some(source) = sources.remove(&from) {
            sources.insert(to.clone(), source);
            moved.insert(to, from);
        }
    }

    moved
}

/// Every log of every agent.
fn list_logs(roots: &Roots, done: &mut Pass) -> Vec<Listed> {
    let mut out = Vec::new();

    if let Some(root) = &roots.claude {
        // `<project>/<session>.jsonl`, and a subagent's in
        // `<project>/<session>/subagents/`.
        for project in subfolders(root) {
            collect(Agent::Claude, &project, 0, &is_jsonl, &mut out);

            for session in subfolders(&project) {
                collect(
                    Agent::Claude,
                    &session.join("subagents"),
                    0,
                    &is_jsonl,
                    &mut out,
                );
            }
        }
    }

    let claude = out.len();

    if let Some(root) = &roots.codex {
        let mut logs = Vec::new();
        collect(Agent::Codex, root, 3, &is_rollout, &mut logs);
        // Codex moves a session it archives out of `sessions`, flat.
        let archived = root.with_file_name(ARCHIVED);
        collect(Agent::Codex, &archived, 0, &is_rollout, &mut logs);
        done.truncated |= logs.len() >= MAX_LISTED;
        out.append(&mut logs);
    }

    if let Some(root) = &roots.pi {
        let mut logs = Vec::new();
        collect(Agent::Pi, root, 1, &is_jsonl, &mut logs);

        // A session's subagents: `<time>_<id>/forks/<child>.jsonl` and
        // `<time>_<id>/<run>/run-<n>/session.jsonl`.
        for session in subfolders(root)
            .iter()
            .flat_map(|project| subfolders(project))
        {
            for depth in 1..=2 {
                collect(Agent::Pi, &session, depth, &is_jsonl, &mut logs);
            }
        }

        done.truncated |= logs.len() >= MAX_LISTED;
        out.append(&mut logs);
    }

    if let Some(root) = &roots.omp {
        let mut logs = Vec::new();
        collect(Agent::Omp, root, 1, &is_jsonl, &mut logs);
        done.truncated |= logs.len() >= MAX_LISTED;
        out.append(&mut logs);
    }

    if let Some(root) = &roots.grok {
        let mut logs = Vec::new();
        collect(Agent::Grok, root, 2, &found::grok::is_updates, &mut logs);
        done.truncated |= logs.len() >= MAX_LISTED;
        out.append(&mut logs);
    }

    done.truncated |= claude >= MAX_LISTED;
    out
}

fn subfolders(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

/// The files under `dir`, `depth` folders down, that `wanted` takes.
fn collect(
    agent: Agent,
    dir: &Path,
    depth: usize,
    wanted: &dyn Fn(&Path) -> bool,
    out: &mut Vec<Listed>,
) {
    walk_files(dir, depth, wanted, &mut |_, path| {
        if out.len() >= MAX_LISTED {
            return false;
        }
        // The store keeps paths as text.
        if path.to_str().is_some()
            && let Ok(stamp) = Stamp::of(&path)
        {
            out.push(Listed { agent, path, stamp });
        }
        out.len() < MAX_LISTED
    });
}

/// Reads what `log` gained since `entry` last read it, at most `budget`
/// bytes, which it takes down. Whether it was rewritten and read again from
/// its start.
fn read_log(
    entry: &mut LogFile,
    log: &Listed,
    budget: &mut u64,
    accounts: &mut Accounts,
) -> io::Result<bool> {
    // Rewritten shorter: read it again from the start.
    let rewritten = log.stamp.len < entry.read;

    if rewritten {
        *entry = LogFile::new(log.agent);
    }

    // Grok's log names neither its session nor its folder: its summary does.
    if log.agent == Agent::Grok {
        match grok::header(&log.path)? {
            Some(header) => {
                entry.take(header, accounts);
            }
            None => {
                entry.stamp = log.stamp;
                entry.read = log.stamp.len;
                return Ok(rewritten);
            }
        }
    }

    let mut file = File::open(&log.path)?;
    file.seek(SeekFrom::Start(entry.read))?;
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();

    loop {
        if *budget == 0 {
            // The rest waits; the stamp stays, so the next pass goes on.
            return Ok(rewritten);
        }

        line.clear();
        let got = (&mut reader).take(MAX_LINE).read_until(b'\n', &mut line)?;

        if got == 0 {
            break;
        }

        if !line.ends_with(b"\n") {
            if (got as u64) < MAX_LINE {
                // A line still being written.
                break;
            }

            let rest = skip_line(&mut reader)?;

            match rest {
                Some(skipped) => {
                    entry.read += got as u64 + skipped;
                    *budget = budget.saturating_sub(got as u64 + skipped);
                    continue;
                }
                None => break,
            }
        }

        entry.read += got as u64;
        *budget = budget.saturating_sub(got as u64);
        let Ok(text) = str::from_utf8(&line) else {
            continue;
        };

        if log.agent == Agent::Grok {
            for parsed in grok::lines(text) {
                entry.take(parsed, accounts);
            }
        } else if let Some(parsed) = parse(log.agent, text) {
            entry.take(parsed, accounts);
        }
    }

    entry.stamp = log.stamp;
    Ok(rewritten)
}

/// What the log at `path` says of its session, with none of what it spent:
/// the header's folder and provider, the model and the running totals a
/// request that follows needs.
pub(crate) fn header_of(agent: Agent, path: &Path, accounts: &AccountFiles) -> io::Result<LogFile> {
    let mut entry = LogFile::new(agent);
    let log = Listed {
        agent,
        path: path.to_owned(),
        stamp: Stamp::of(path)?,
    };
    let mut budget = MAX_BYTES;
    read_log(&mut entry, &log, &mut budget, &mut Accounts::read(accounts))?;
    // What it spent was counted where it ran.
    entry.parts.clear();
    Ok(entry)
}

/// Skips the rest of an overlong line: the bytes skipped, newline
/// included, or `None` when the line is not finished yet.
fn skip_line(reader: &mut impl BufRead) -> io::Result<Option<u64>> {
    let mut skipped = 0u64;

    loop {
        let buffer = reader.fill_buf()?;

        if buffer.is_empty() {
            return Ok(None);
        }

        match buffer.iter().position(|&b| b == b'\n') {
            Some(at) => {
                reader.consume(at + 1);
                return Ok(Some(skipped + at as u64 + 1));
            }
            None => {
                let len = buffer.len();
                reader.consume(len);
                skipped += len as u64;
            }
        }
    }
}

fn parse(agent: Agent, text: &str) -> Option<Line> {
    match agent {
        Agent::Claude if claude::wanted(text) => claude::line(text),
        Agent::Codex if codex::wanted(text) => codex::line(text),
        Agent::Pi | Agent::Omp if pi::wanted(text) => pi::line(text),
        _ => None,
    }
}

/// The databases of OpenCode and flsh, and flsh's session files and
/// Antigravity's conversations, each read whole like a database. A database
/// flsh has imported into session files is left out, so nothing counts twice.
fn list_databases(roots: &Roots, done: &mut Pass) -> Vec<(Agent, PathBuf)> {
    let mut out: Vec<(Agent, PathBuf)> = Vec::new();

    if let Some(root) = &roots.opencode {
        out.extend(
            found::opencode::databases_at(root)
                .into_iter()
                .map(|path| (Agent::OpenCode, path)),
        );
    }

    if let Some(root) = &roots.flsh {
        let databases: Vec<PathBuf> = found::flsh::databases(root).take(MAX_LISTED).collect();
        done.truncated |= databases.len() >= MAX_LISTED;
        out.extend(databases.into_iter().map(|path| (Agent::Flsh, path)));
        let mut files = Vec::new();
        collect(Agent::Flsh, root, 1, &is_jsonl, &mut files);
        done.truncated |= files.len() >= MAX_LISTED;
        out.extend(files.into_iter().map(|file| (Agent::Flsh, file.path)));
    }

    if let Some(root) = &roots.agy {
        let mut files = Vec::new();
        collect(
            Agent::Agy,
            root,
            0,
            &found::agy::is_conversation,
            &mut files,
        );
        done.truncated |= files.len() >= MAX_LISTED;
        out.extend(files.into_iter().map(|file| (Agent::Agy, file.path)));
    }

    out
}

/// A database's stamp, its write-ahead log counted when non-empty: SQLite
/// writes there first, whereas an empty `-wal` holds no frames.
fn database_stamp(path: &Path) -> io::Result<Stamp> {
    let main = Stamp::of(path)?;
    Ok(match Stamp::of(&wal_path(path)) {
        Ok(wal) if wal.len > 0 => Stamp {
            len: main.len.saturating_add(wal.len),
            modified_ns: main.modified_ns.max(wal.modified_ns),
        },
        _ => main,
    })
}

/// Reads each of `databases` that changed again, whole.
fn read_databases(
    sources: &BTreeMap<PathBuf, Source>,
    databases: Vec<(Agent, PathBuf)>,
    accounts: &mut Accounts,
    writes: &mut Vec<Write>,
) {
    // flsh imported it into session files, which are read: the marker says
    // so, not the bounded listing.
    let imported = sources.iter().filter(|(path, source)| {
        source.agent == Agent::Flsh
            && path.file_name() == Some(OsStr::new("sessions.db"))
            && path.with_file_name(".sqlite-imported").exists()
    });
    writes.extend(imported.map(|(path, _)| Write::Dropped { path: path.clone() }));

    for (agent, path) in databases {
        let Ok(stamp) = database_stamp(&path) else {
            continue;
        };

        let flsh_file = agent == Agent::Flsh && is_jsonl(&path);
        let billed_stamp = if flsh_file {
            match Stamp::of(&path.with_extension("openrouter.json")) {
                Ok(stamp) => Some(stamp),
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                Err(_) => continue,
            }
        } else {
            None
        };
        let previous = match sources.get(&path) {
            Some(source) => match saved::<Database>(&path, source) {
                Some(previous) => {
                    if previous.stamp == stamp && previous.billed_stamp == billed_stamp {
                        continue;
                    }

                    previous
                }
                None => continue,
            },
            None => Database::default(),
        };

        let read = match agent {
            Agent::OpenCode => databases::opencode(&path, accounts).map_err(|e| e.to_string()),
            Agent::Agy => {
                agy::conversation(&path, previous.skipped, accounts).map_err(|e| e.to_string())
            }
            _ if flsh_file => databases::flsh_file(&path, previous.counted.as_ref(), accounts)
                .map_err(|e| e.to_string()),
            _ => databases::flsh(&path, accounts).map_err(|e| e.to_string()),
        };

        match read {
            // Only now: a database that was locked is read on the next pass.
            Ok(mut parts) => {
                // What it spent here before it left and came back.
                for (session, part) in &mut parts {
                    if let Some(earlier) = previous.earlier.get(session) {
                        part.absorb(earlier);
                    }
                }

                writes.push(Write::Database {
                    path,
                    agent,
                    database: Database {
                        agent: Some(agent),
                        stamp,
                        billed_stamp,
                        ..previous
                    },
                    parts,
                });
            }
            Err(e) => log::debug!("agent database not read; path={} error={e}", path.display()),
        }
    }
}
