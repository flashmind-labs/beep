//! Whether a project's folder on a machine holds the last copy of anything, asked before the
//! folder is deleted: one other machine must surely have every file of it, and every commit
//! sync carries, and what sync does not carry is listed for the user. Any doubt keeps the
//! folder.

use crate::{
    desk::Desk,
    notice_read::digest,
    peer::PeerShell,
    records::{find_project, read},
};
use beep_mesh::{Key, PeerClient};
use beep_projects::{Shell, is_windows, quote};
use beep_proto::node::{
    mesh_state::SyncSpec,
    sync::{
        Held, Holding, PROTOCOL, ProjectStatus, Reply, Request, State, ignored_folder,
        ignored_project,
    },
};
use futures::{StreamExt, stream::FuturesUnordered};
use iroh::EndpointId;
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

/// How long a node may take to scan a project again.
const RESCAN_WAIT: Duration = Duration::from_secs(130);
/// How long a node has to answer what it holds, which it may wait 20 s to be sure of.
const HOLDINGS_WAIT: Duration = Duration::from_secs(30);
/// How long a script that lists a folder may take.
const LIST_LIMIT: Duration = Duration::from_secs(120);
/// How long a short script may take.
const SHORT_LIMIT: Duration = Duration::from_secs(30);
/// The most left-out paths a plain folder's node is asked for.
const SKIPPED: u32 = 1000;
/// The most bytes of words one script writes into a list.
const CHUNK: usize = 8_000;
/// The most names one line of the list shows.
const NAMES: usize = 10;
/// What the listing scripts print before each of their lines.
const LINE: &str = "BEEP:";

/// Why the folder stays: the end of "<folder> on <machine> stays: ".
pub(crate) type Why = String;

/// What was seen when the folder may be deleted.
pub(crate) struct Safe {
    /// The machine that has the files.
    pub(crate) other: EndpointId,
    /// What a repository holds that only it has, as listed; `None` for plain files.
    repository: Option<Vec<Only>>,
    /// Everything only this machine has.
    only_here: Vec<Only>,
    /// The run of the mark on the machine that loses the folder, made before it was looked
    /// at.
    pub(crate) mark: Option<String>,
}

/// One line of what only the folder has.
#[derive(Debug, Clone, PartialEq)]
struct Only {
    /// What a confirmation is bound to: it leaves out sizes, which change by themselves.
    key: String,
    text: String,
}

impl Safe {
    pub(crate) fn lines(&self) -> Vec<String> {
        self.only_here
            .iter()
            .map(|only| only.text.clone())
            .collect()
    }

    /// What a delete of what `lines` lists is given; `None` when it lists nothing.
    pub(crate) fn confirm(&self) -> Option<String> {
        let keys: Vec<&str> = self
            .only_here
            .iter()
            .map(|only| only.key.as_str())
            .collect();

        (!keys.is_empty()).then(|| format!("{:016x}", digest(&keys)))
    }
}

/// A machine asked about a project.
struct Asked {
    name: String,
    client: PeerClient,
    shell: PeerShell,
}

/// What a repository on the machine that loses it holds.
#[derive(Default)]
struct Repository {
    refs: Vec<(String, String)>,
    head: Option<String>,
    head_branch: Option<String>,
    default_branch: String,
    /// It has only part of its history.
    shallow: bool,
    /// The commits linked worktrees are at.
    tips: Vec<String>,
    /// What is listed whatever the other machine has.
    local: Vec<Only>,
}

impl Desk {
    /// Looks whether `project`'s folder on `machine` may be deleted, while the machine still
    /// syncs it. `mark` names the run whose mark the delete compares with; the caller tidies
    /// it away.
    pub(crate) async fn check_last_copy(
        &self,
        project: &str,
        machine: EndpointId,
        folder: &str,
        mark: Option<&str>,
    ) -> Result<Safe, Why> {
        let stored = find_project(&self.mesh, project)
            .ok_or_else(|| "the project is not known.".to_owned())?;
        let source = self.asked(machine).await?;
        if let Some(id) = mark {
            make_mark(&source, folder, id).await?;
        }
        let ignored: Vec<String> = read::<SyncSpec>(&self.mesh, &Key::Sync(stored.name.clone()))
            .and_then(|spec| spec.ignored.normalized().ok())
            .filter(|config| config.enabled)
            .map(|config| config.folders)
            .unwrap_or_default();
        let mut datasets = vec![stored.name.clone()];
        datasets.extend(
            ignored
                .iter()
                .map(|path| ignored_project(&stored.name, path)),
        );

        let git_only = rescan(&source, &stored.name).await?.git_only;
        let held = holdings(&source, &stored.name, &[]).await?;

        if let Some(why) = datasets.iter().find_map(|name| unsure(&held, name)) {
            return Err(format!("{} cannot say what it holds: {why}.", source.name));
        }
        let repository = match git_only {
            true => Some(repository(&source.shell, &source.name, folder, &ignored).await?),
            false => None,
        };

        let wanted = Wanted {
            project: &stored.name,
            git_only,
            held: &held,
            datasets: &datasets,
        };
        let mut others: FuturesUnordered<_> = stored
            .places
            .keys()
            .filter(|other| **other != machine && self.mesh.is_member(**other))
            .map(|other| self.has_it(*other, &wanted, repository.as_ref()))
            .collect();
        let mut found = None;
        let mut reasons = Vec::new();

        while let Some(answer) = others.next().await {
            match answer {
                Ok(answer) => {
                    found = Some(answer);
                    break;
                }
                Err(why) => reasons.push(why),
            }
        }

        drop(others);
        let Some((other, unshared)) = found else {
            let what = match repository {
                Some(_) => "files and commits",
                None => "files",
            };
            reasons.sort();

            return Err(format!(
                "no other online machine has all of its {what} yet. {}",
                reasons.join(" ")
            )
            .trim_end()
            .to_owned());
        };
        let mut only_here = Vec::new();
        let repository = repository.map(|repository| {
            let mut listed = repository.local;
            listed.extend(unshared);
            only_here.extend(listed.clone());
            listed
        });

        for name in datasets.iter().skip(usize::from(repository.is_some())) {
            only_here.extend(left_out(&source, name, folder).await?);
        }

        Ok(Safe {
            other,
            repository,
            only_here,
            mark: mark.map(str::to_owned),
        })
    }

    /// Looks again, once the node let go: the node of the other machine must still run the
    /// project with its folder there, and a repository must hold nothing that was not
    /// listed.
    pub(crate) async fn check_still(
        &self,
        project: &str,
        machine: EndpointId,
        folder: &str,
        safe: &Safe,
    ) -> Result<(), Why> {
        let gone = || "the machine that had its files no longer does.".to_owned();
        let stored = find_project(&self.mesh, project).ok_or_else(gone)?;
        let Some(place) = stored.places.get(&safe.other) else {
            return Err(gone());
        };

        if !self.mesh.is_member(safe.other) {
            return Err(gone());
        }

        let other = self.asked(safe.other).await?;
        // Its own node, asked only now that this one let go. A controller that takes the
        // project off that machine asks this node only after that one let go, so of two that
        // do both at once no two can pass.
        let said = statuses(&other).await?;
        let of_project = |status: &&ProjectStatus| {
            status.name == stored.name
                || ignored_folder(&status.name).is_some_and(|(of, _)| of == stored.name)
        };
        let runs = |status: &ProjectStatus| {
            matches!(status.state, State::Idle | State::Syncing)
                && !status.paused
                && status.error.is_none()
        };

        if !said.iter().any(|status| status.name == stored.name)
            || !said.iter().filter(of_project).all(runs)
        {
            return Err(format!("{} does not run it at this moment.", other.name));
        }

        let script = format!(
            "{}[ -d \"$d\" ] && echo '{LINE}there'\n",
            enter(&place.folder)
        );
        let there = run(&other.shell, &other.name, &script, SHORT_LIMIT).await?;

        if !there.contains(&format!("{LINE}there")) {
            return Err(gone());
        }

        let Some(listed) = &safe.repository else {
            return Ok(());
        };
        let source = self.asked(machine).await?;
        let ignored: Vec<String> = read::<SyncSpec>(&self.mesh, &Key::Sync(stored.name.clone()))
            .and_then(|spec| spec.ignored.normalized().ok())
            .filter(|config| config.enabled)
            .map(|config| config.folders)
            .unwrap_or_default();
        let repository = repository(&source.shell, &source.name, folder, &ignored).await?;
        let unshared = compare(&other.shell, &other.name, &place.folder, &repository).await?;
        let changed = repository
            .local
            .iter()
            .chain(&unshared)
            .any(|only| !listed.iter().any(|known| known.key == only.key));

        if changed {
            return Err("something in it changed while it was being removed.".to_owned());
        }

        Ok(())
    }

    /// Removes the mark of run `id` from `folder` on `machine`; a deleted folder took it.
    pub(crate) async fn tidy_mark(&self, machine: EndpointId, folder: &str, id: &str) {
        match self.asked(machine).await {
            Ok(asked) => tidy(&asked.shell, folder, id).await,
            Err(why) => log::warn!("a temporary file may be left in {folder}: {why}"),
        }
    }

    async fn asked(&self, machine: EndpointId) -> Result<Asked, Why> {
        let name = self.mesh.name_of(machine);
        let offline = || format!("{name} is offline.");
        let seen = self.seen_one(machine).await.ok_or_else(offline)?;

        if seen.machine.shell().is_err() {
            return Err(offline());
        }

        let windows = seen.env.as_ref().is_some_and(|env| is_windows(&env.os));
        let client = self.machines.client(machine).await.map_err(|_| offline())?;
        let shell = PeerShell::new(client.clone(), windows).complete_output();

        Ok(Asked {
            name,
            client,
            shell,
        })
    }

    /// What of the repository `other` does not have, when it surely has everything `wanted`
    /// says; why not, else.
    async fn has_it(
        &self,
        other: EndpointId,
        wanted: &Wanted<'_>,
        repository: Option<&Repository>,
    ) -> Result<(EndpointId, Vec<Only>), Why> {
        let asked = self.asked(other).await?;
        let status = rescan(&asked, wanted.project).await?;

        if status.git_only != wanted.git_only {
            return Err(format!(
                "{} keeps it another way, as files or as a repository.",
                asked.name
            ));
        }

        let held = holdings(&asked, wanted.project, wanted.held).await?;

        for name in wanted.datasets {
            if let Some(why) = unsure(&held, name) {
                return Err(format!("{} cannot say what it holds: {why}.", asked.name));
            }

            if held_of(&held, name) != held_of(wanted.held, name) {
                return Err(format!("{} does not hold the same files.", asked.name));
            }
        }

        let unshared = match repository {
            Some(repository) => {
                let folder = find_project(&self.mesh, wanted.project)
                    .and_then(|stored| Some(stored.places.get(&other)?.folder.clone()))
                    .ok_or_else(|| format!("{} no longer has it.", asked.name))?;
                compare(&asked.shell, &asked.name, &folder, repository).await?
            }
            None => Vec::new(),
        };

        Ok((other, unshared))
    }
}

/// What another machine has to have.
struct Wanted<'a> {
    project: &'a str,
    git_only: bool,
    held: &'a [Holding],
    datasets: &'a [String],
}

fn held_of(held: &[Holding], name: &str) -> Option<Held> {
    held.iter()
        .find(|holding| holding.name == name)
        .and_then(|holding| holding.held)
}

/// Why the node did not say what `name` holds; `None` when it did.
fn unsure(held: &[Holding], name: &str) -> Option<String> {
    match held.iter().find(|holding| holding.name == name) {
        Some(Holding { held: Some(_), .. }) => None,
        Some(Holding { why, .. }) => Some(why.clone().unwrap_or_else(|| "no reason".to_owned())),
        None => Some("it does not sync there".to_owned()),
    }
}

/// What the node's last scan saw; a node from before this ends the stream without a word.
async fn holdings(asked: &Asked, project: &str, expect: &[Holding]) -> Result<Vec<Holding>, Why> {
    let request = Request::Holdings {
        project: project.to_owned(),
        expect: expect.to_vec(),
    };
    let reply = asked
        .client
        .call_within(HOLDINGS_WAIT, PROTOCOL, &request)
        .await;

    match reply {
        Ok(Reply::Holdings { datasets }) => Ok(datasets),
        Ok(Reply::Error { message }) => Err(format!("{}: {message}.", asked.name)),
        // It still answers what it knew before.
        _ if statuses(asked).await.is_ok() => Err(older(&asked.name)),
        _ => Err(format!("{} did not answer.", asked.name)),
    }
}

fn older(name: &str) -> Why {
    format!("{name} runs an older Beep, which cannot say what it holds. Update it there.")
}

async fn rescan(asked: &Asked, project: &str) -> Result<ProjectStatus, Why> {
    let request = Request::Rescan {
        project: project.to_owned(),
    };
    let reply = asked
        .client
        .call_within(RESCAN_WAIT, PROTOCOL, &request)
        .await;

    match reply {
        Ok(Reply::Rescanned { status }) => Ok(status),
        Ok(Reply::Error { message }) => {
            Err(format!("{} could not check it: {message}", asked.name))
        }
        // It still answers what it knew before.
        _ if statuses(asked).await.is_ok() => Err(older(&asked.name)),
        _ => Err(format!("{} did not answer.", asked.name)),
    }
}

async fn statuses(asked: &Asked) -> Result<Vec<ProjectStatus>, Why> {
    match asked.client.call(PROTOCOL, &Request::Status {}).await {
        Ok(Reply::Status { projects }) => Ok(projects),
        _ => Err(format!("{} did not answer.", asked.name)),
    }
}

/// The start of a script: it goes into `folder`, after which every path is a fixed one, so
/// no name of the folder is ever read as a pattern.
pub(crate) fn enter(folder: &str) -> String {
    let word = quote(&beep_projects::model::plain_path(folder));

    format!(
        "d={word}\n\
         if command -v cygpath >/dev/null 2>&1; then d=$(cygpath -u -- \"$d\"); fi\n\
         cd -- \"$d\" || exit 1\n"
    )
}

/// Sets `$p`, the start of the name of each temporary file of `id`: in `.git` for a
/// repository, where it never travels, else one of the node's own names, which sync leaves
/// alone. Either is on the file system of what it is compared with.
pub(crate) fn prefix(id: &str) -> String {
    format!("if [ -d .git ]; then p=./.git/beep-{id}-; else p=./.beep-{id}-; fi\n")
}

/// A name for one run's temporary files.
pub(crate) fn run_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Removes every temporary file of `id` in `folder`. Called on each way out, as a script
/// that was cut off removed nothing.
pub(crate) async fn tidy(shell: &dyn Shell, folder: &str, id: &str) {
    let script = format!(
        "{}rm -f -- ./.git/beep-{id}-*.tmp ./.beep-{id}-*.tmp\n",
        enter(folder)
    );

    if let Err(e) = shell.run(&script, SHORT_LIMIT).await {
        log::warn!("a temporary file may be left in {folder}: {e:#}");
    }
}

/// Puts `words`, a line each, into the temporary file `what` of `id`, in scripts short
/// enough for every machine: Windows takes a whole script in one environment variable.
async fn put_list(
    shell: &dyn Shell,
    name: &str,
    folder: &str,
    id: &str,
    what: &str,
    words: impl Iterator<Item = String>,
) -> Result<(), Why> {
    let mut chunks = vec![String::new()];

    for word in words {
        let word = quote(&word);

        if chunks
            .last()
            .is_some_and(|chunk| !chunk.is_empty() && chunk.len() + word.len() > CHUNK)
        {
            chunks.push(String::new());
        }

        if let Some(chunk) = chunks.last_mut() {
            chunk.push(' ');
            chunk.push_str(&word);
        }
    }

    for (at, chunk) in chunks.iter().enumerate() {
        let file = format!("\"${{p}}{what}.tmp\"");
        let write = match (at, chunk.is_empty()) {
            (_, true) => format!(": > {file}"),
            (0, false) => format!("printf '%s\\n'{chunk} > {file}"),
            (_, false) => format!("printf '%s\\n'{chunk} >> {file}"),
        };
        let script = format!(
            "{}{}{write} && printf '{LINE}end\\t\\n'\n",
            enter(folder),
            prefix(id)
        );
        listing(shell, name, &script).await?;
    }

    Ok(())
}

/// Runs `script` there; anything but a clean end is no answer.
async fn run(shell: &dyn Shell, name: &str, script: &str, limit: Duration) -> Result<String, Why> {
    match shell.run(script, limit).await {
        Ok(ran) if !ran.timed_out => Ok(ran.output),
        _ => Err(format!("{name} did not answer.")),
    }
}

/// The lines a listing script printed, by their tag. A script that did not reach its end
/// told nothing.
async fn listing(
    shell: &dyn Shell,
    name: &str,
    script: &str,
) -> Result<Vec<(String, String)>, Why> {
    let output = run(shell, name, script, LIST_LIMIT).await?;
    let lines: Vec<(String, String)> = output
        .lines()
        .filter_map(|line| line.strip_prefix(LINE)?.split_once('\t'))
        .map(|(tag, value)| (tag.to_owned(), value.trim_end_matches('\r').to_owned()))
        .collect();

    if !lines.iter().any(|(tag, _)| tag == "end") {
        return Err(format!("its files on {name} could not be listed."));
    }

    Ok(lines)
}

/// Makes the mark `find` compares ctimes with, in the folder itself, so both come from one
/// clock.
async fn make_mark(asked: &Asked, folder: &str, id: &str) -> Result<(), Why> {
    let script = format!(
        "{}{}: > \"${{p}}mark.tmp\" && printf '{LINE}end\\t\\n'\n",
        enter(folder),
        prefix(id)
    );
    listing(&asked.shell, &asked.name, &script).await.map(drop)
}

/// What the repository in `folder` holds: its refs, and what Git keeps to one machine.
async fn repository(
    shell: &dyn Shell,
    name: &str,
    folder: &str,
    synced: &[String],
) -> Result<Repository, Why> {
    let id = run_id();
    let held = inventory(shell, name, folder, synced, &id).await;
    tidy(shell, folder, &id).await;

    held
}

async fn inventory(
    shell: &dyn Shell,
    name: &str,
    folder: &str,
    synced: &[String],
    id: &str,
) -> Result<Repository, Why> {
    // Ignored folders that sync are not this machine's alone.
    let excludes: String = synced
        .iter()
        .map(|path| format!(" {}", quote(&format!(":(exclude){path}"))))
        .collect();
    let script = format!(
        "{enter}[ -d .git ] || exit 1\n\
         export GIT_OPTIONAL_LOCKS=0\n\
         t=./.git/beep-{id}-list.tmp\n\
         trap 'rm -f \"$t\"' EXIT\n\
         if [ -f .git/shallow ]; then printf '{LINE}shallow\\t\\n'; fi\n\
         git for-each-ref --format='%(objectname) %(refname)' > \"$t\" || exit 1\n\
         awk '$2 !~ /^refs\\/remotes\\// {{ print \"{LINE}ref\\t\" $0 }}' \"$t\"\n\
         {{ git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitattributes'; printf '%s\\0' .git/info/attributes; }} > \"$t\" || exit 1\n\
         if [ -n \"$(xargs -0 sh -c 'for f; do [ -f \"$f\" ] && grep -l filter=lfs \"$f\"; done' _ < \"$t\")\" ]; then printf '{LINE}lfs\\t\\n'; fi\n\
         printf '{LINE}head\\t%s %s\\n' \"$(git rev-parse -q --verify HEAD)\" \"$(git symbolic-ref -q HEAD)\"\n\
         printf '{LINE}default\\t%s\\n' \"$(git symbolic-ref -q refs/remotes/origin/HEAD)\"\n\
         git -c core.quotePath=false status --porcelain --untracked-files=all > \"$t\" || exit 1\n\
         awk '/^\\?\\?/ {{ u++; if (u <= {NAMES}) print \"{LINE}untracked_name\\t\" substr($0, 4); next }} \
         {{ c++; if (c <= {NAMES}) print \"{LINE}changed_name\\t\" substr($0, 4) }} \
         END {{ print \"{LINE}changed\\t\" c + 0; print \"{LINE}untracked\\t\" u + 0 }}' \"$t\"\n\
         git ls-files -z -o -i --exclude-standard -- . ':(exclude).beep-sync' ':(exclude).beep-*.tmp'{excludes} > \"$t\" || exit 1\n\
         xargs -0 sh -c '[ $# -eq 0 ] || ls -ldn -- \"$@\"' _ < \"$t\" 2>/dev/null | \
         awk '{{ n++; s += $5 }} END {{ print \"{LINE}ignored\\t\" n + 0; print \"{LINE}ignored_bytes\\t\" s + 0 }}'\n\
         tr '\\0' '\\n' < \"$t\" | head -n {NAMES} | while IFS= read -r line; do printf '{LINE}ignored_name\\t%s\\n' \"$line\"; done\n\
         git stash list > \"$t\" || exit 1\n\
         awk 'END {{ print \"{LINE}stashes\\t\" NR }}' \"$t\"\n\
         git worktree list --porcelain > \"$t\" || exit 1\n\
         sed -n 's/^worktree //p' \"$t\" | {{\n\
         n=0; main=1\n\
         while IFS= read -r w; do\n\
         if [ $main = 1 ]; then main=0; continue; fi\n\
         [ -d \"$w\" ] || continue\n\
         s=$(git -C \"$w\" status --porcelain --untracked-files=all) || exit 1\n\
         [ -z \"$s\" ] || n=$((n+1))\n\
         h=$(git -C \"$w\" rev-parse -q --verify HEAD) && printf '{LINE}tip\\t%s\\n' \"$h\"\n\
         done\n\
         printf '{LINE}worktrees\\t%s\\n' \"$n\"\n\
         }} || exit 1\n\
         git submodule status > \"$t\" || exit 1\n\
         awk '!/^-/ {{ n++ }} END {{ print \"{LINE}submodules\\t\" n + 0 }}' \"$t\"\n\
         printf '{LINE}end\\t\\n'\n",
        enter = enter(folder),
    );
    let lines = listing(shell, name, &script).await?;
    let mut held = Repository {
        default_branch: "refs/heads/main".to_owned(),
        ..Repository::default()
    };
    let value = |wanted: &str| {
        lines
            .iter()
            .find_map(|(tag, value)| (tag == wanted).then_some(value.as_str()))
            .and_then(|value| value.trim().parse::<u64>().ok())
            .unwrap_or(0)
    };
    let names = |wanted: &str| {
        lines
            .iter()
            .filter_map(|(tag, value)| (tag == wanted).then_some(value.as_str()))
            .collect::<Vec<_>>()
    };

    for (tag, value) in &lines {
        match tag.as_str() {
            "ref" => {
                if let Some((oid, name)) = value.split_once(' ') {
                    held.refs.push((name.to_owned(), oid.to_owned()));
                }
            }
            "head" => {
                let mut parts = value.split_whitespace();
                held.head = parts.next().filter(|p| is_oid(p)).map(str::to_owned);
                held.head_branch = value
                    .split_whitespace()
                    .find(|part| part.starts_with("refs/"))
                    .map(str::to_owned);
            }
            "default" => {
                if let Some(name) = value.strip_prefix("refs/remotes/origin/") {
                    held.default_branch = format!("refs/heads/{name}");
                }
            }
            "tip" if is_oid(value) => held.tips.push(value.clone()),
            "shallow" => held.shallow = true,
            _ => {}
        }
    }

    let (changed, untracked, ignored) = (value("changed"), value("untracked"), value("ignored"));
    let mut add = |count: u64, what: &str, detail: &str, names: &[&str]| {
        if count > 0 {
            let listed = shown(names, count);
            let text = format!("{count} {what}{detail}{listed}");
            let key = format!("{count} {what}{listed}");
            held.local.push(Only { key, text });
        }
    };
    add(
        changed,
        plural(changed, "changed or staged file", "changed or staged files"),
        "",
        &names("changed_name"),
    );
    add(
        untracked,
        plural(untracked, "untracked file", "untracked files"),
        "",
        &names("untracked_name"),
    );
    add(
        ignored,
        plural(ignored, "ignored file", "ignored files"),
        &format!(" ({})", size(value("ignored_bytes"))),
        &names("ignored_name"),
    );
    let stashes = value("stashes");
    add(stashes, plural(stashes, "stash", "stashes"), "", &[]);
    let worktrees = value("worktrees");
    add(
        worktrees,
        plural(
            worktrees,
            "linked worktree with changes",
            "linked worktrees with changes",
        ),
        "",
        &[],
    );
    let submodules = value("submodules");
    add(
        submodules,
        plural(submodules, "submodule", "submodules"),
        "",
        &[],
    );

    if lines.iter().any(|(tag, _)| tag == "lfs") {
        let large = "large files (LFS)".to_owned();
        held.local.push(Only {
            key: large.clone(),
            text: large,
        });
    }

    Ok(held)
}

/// What of `repository` the one in `folder` there does not have, as lines; why it is no
/// copy when it lacks a commit sync carries, or part of its history, or does not say.
///
/// Sync carries the default branch, and the checked-out one where the other has a branch of
/// that name.
async fn compare(
    shell: &dyn Shell,
    name: &str,
    folder: &str,
    repository: &Repository,
) -> Result<Vec<Only>, Why> {
    let id = run_id();
    let only = compared(shell, name, folder, repository, &id).await;
    tidy(shell, folder, &id).await;

    only
}

async fn compared(
    shell: &dyn Shell,
    name: &str,
    folder: &str,
    repository: &Repository,
    id: &str,
) -> Result<Vec<Only>, Why> {
    let wanted: HashSet<&str> = repository
        .refs
        .iter()
        .map(|(_, oid)| oid.as_str())
        .chain(repository.head.as_deref())
        .chain(repository.tips.iter().map(String::as_str))
        .filter(|oid| is_oid(oid))
        .collect();
    let lines = wanted.iter().map(|oid| format!("{oid}^{{commit}}"));
    put_list(shell, name, folder, id, "want", lines).await?;
    // Whether each is here and reached by a ref, asked of all at once.
    let script = format!(
        "{enter}[ -d .git ] || exit 1\n\
         {prefix}\
         if [ -f .git/shallow ]; then printf '{LINE}shallow\\t\\n'; fi\n\
         if [ -n \"$(git config --get extensions.partialClone)$(git config --get-regexp '^remote\\..*\\.promisor$' | grep ' true$')\" ]; then printf '{LINE}partial\\t\\n'; fi\n\
         git for-each-ref --format='{LINE}ref%09%(objectname) %(refname)' refs/heads refs/tags || exit 1\n\
         git cat-file --batch-check='%(objectname) %(objecttype)' < \"${{p}}want.tmp\" > \"${{p}}found.tmp\" || exit 1\n\
         awk '$2 == \"commit\" {{ print $1 }}' \"${{p}}found.tmp\" | git rev-list --ignore-missing --stdin --not --all > \"${{p}}out.tmp\" || exit 1\n\
         paste -d ' ' \"${{p}}want.tmp\" \"${{p}}found.tmp\" | awk -v out=\"${{p}}out.tmp\" 'BEGIN {{ while ((getline l < out) > 0) gone[l] = 1 }} \
         $3 == \"commit\" && !($2 in gone) {{ sub(/\\^\\{{commit\\}}$/, \"\", $1); print \"{LINE}has\\t\" $1 }}'\n\
         printf '{LINE}end\\t\\n'\n",
        enter = enter(folder),
        prefix = prefix(id),
    );
    let lines = listing(shell, name, &script).await?;
    let told = |wanted: &str| lines.iter().any(|(tag, _)| tag == wanted);

    if told("partial") {
        return Err(format!(
            "{name} has a partial clone of it, which lacks files of its history."
        ));
    }

    if told("shallow") && !repository.shallow {
        return Err(format!("{name} has only part of its history."));
    }

    let has: HashSet<&str> = lines
        .iter()
        .filter_map(|(tag, value)| (tag == "has").then_some(value.as_str()))
        .collect();
    let refs: HashMap<&str, &str> = lines
        .iter()
        .filter(|(tag, _)| tag == "ref")
        .filter_map(|(_, value)| value.split_once(' '))
        .map(|(oid, name)| (name, oid))
        .collect();
    let carried = |name: &str| {
        name == repository.default_branch
            || repository.head_branch.as_deref() == Some(name) && refs.contains_key(name)
    };
    let lacks_carried = repository
        .refs
        .iter()
        .any(|(name, oid)| carried(name) && !has.contains(oid.as_str()));

    if lacks_carried {
        return Err(format!("{name} lacks a commit of it."));
    }

    // Copies of other machines' and hosts' branches are theirs, and stashes are counted.
    let own = |name: &str| !name.starts_with("refs/remotes/") && name != "refs/stash";
    let mut branches = Vec::new();

    for (name, oid) in repository.refs.iter().filter(|(name, _)| own(name)) {
        let held = match name.starts_with("refs/tags/") {
            true => refs.get(name.as_str()) == Some(&oid.as_str()),
            false => has.contains(oid.as_str()),
        };

        if !held {
            let short = name
                .strip_prefix("refs/heads/")
                .or_else(|| name.strip_prefix("refs/tags/"))
                .unwrap_or(name);
            branches.push(short);
        }
    }

    let detached = repository.head_branch.is_none()
        && repository
            .head
            .as_deref()
            .is_some_and(|head| !has.contains(head));

    if detached {
        branches.push("the detached HEAD");
    }

    if repository
        .tips
        .iter()
        .any(|tip| !has.contains(tip.as_str()))
    {
        branches.push("a linked worktree's commit");
    }

    let count = branches.len() as u64;
    let text = format!(
        "{count} {} no other machine has{}",
        plural(count, "branch or tag", "branches or tags"),
        shown(&branches, count)
    );

    Ok(match count {
        0 => Vec::new(),
        _ => vec![Only {
            key: format!("{text} {branches:?}"),
            text,
        }],
    })
}

/// How many files `paths` in `folder` are, and their bytes, as listing lines.
async fn sizes(
    shell: &dyn Shell,
    name: &str,
    folder: &str,
    paths: &[String],
) -> Result<Vec<(String, String)>, Why> {
    let id = run_id();
    let lines = async {
        let words = paths.iter().map(|path| format!("./{path}"));
        put_list(shell, name, folder, &id, "paths", words).await?;
        let script = format!(
            "{enter}{prefix}\
             while IFS= read -r f; do\n\
             if [ -d \"$f\" ] && [ ! -L \"$f\" ]; then find \"$f\" ! -type d ! -name '.beep-*.tmp' -exec ls -ldn {{}} +; \
             elif [ -e \"$f\" ] || [ -L \"$f\" ]; then ls -ldn -- \"$f\"; fi\n\
             done < \"${{p}}paths.tmp\" 2>/dev/null | awk '{{ n++; s += $5 }} END {{ print \"{LINE}files\\t\" n + 0; print \"{LINE}bytes\\t\" s + 0 }}'\n\
             printf '{LINE}end\\t\\n'\n",
            enter = enter(folder),
            prefix = prefix(&id),
        );
        listing(shell, name, &script).await
    }
    .await;
    tidy(shell, folder, &id).await;

    lines
}

/// What the rules leave out of `dataset`, whose project is in `folder`.
async fn left_out(asked: &Asked, dataset: &str, folder: &str) -> Result<Option<Only>, Why> {
    let request = Request::Skipped {
        project: dataset.to_owned(),
        limit: SKIPPED,
    };
    let skipped = match asked.client.call(PROTOCOL, &request).await {
        Ok(Reply::Skipped { skipped }) => skipped,
        _ => return Err(format!("its files on {} could not be listed.", asked.name)),
    };

    if skipped.paths.is_empty() {
        return Ok(None);
    }

    let under = ignored_folder(dataset).map_or(String::new(), |(_, path)| format!("{path}/"));
    let paths: Vec<String> = skipped
        .paths
        .iter()
        .map(|left| format!("{under}{}", left.path))
        .collect();
    let lines = sizes(&asked.shell, &asked.name, folder, &paths).await?;
    let value = |wanted: &str| {
        lines
            .iter()
            .find_map(|(tag, value)| (tag == wanted).then_some(value.as_str()))
            .and_then(|value| value.trim().parse::<u64>().ok())
            .unwrap_or(0)
    };
    let (files, bytes) = (value("files"), value("bytes"));
    let count = paths.len() as u64;
    let names: Vec<&str> = paths.iter().map(String::as_str).collect();
    let mut listed = shown(&names, count);

    if skipped.truncated {
        listed.push_str(" and more");
    }

    let what = plural(
        files,
        "file that sync leaves out",
        "files that sync leaves out",
    );

    Ok(Some(Only {
        key: format!("{files} {what}{listed}"),
        text: format!("{files} {what} ({}){listed}", size(bytes)),
    }))
}

/// The first of `names`, of `count` things in all.
fn shown(names: &[&str], count: u64) -> String {
    if names.is_empty() {
        return String::new();
    }

    let first: Vec<&str> = names.iter().take(NAMES).copied().collect();
    let more = count.saturating_sub(first.len() as u64);
    let and = match more {
        0 => String::new(),
        _ => format!(" and {more} more"),
    };

    format!(": {}{and}", first.join(", "))
}

fn plural<'a>(count: u64, one: &'a str, many: &'a str) -> &'a str {
    match count {
        1 => one,
        _ => many,
    }
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} B"),
        1_000..1_000_000 => format!("{} kB", bytes / 1_000),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

fn is_oid(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
#[path = "tests/last_copy.rs"]
mod tests;
