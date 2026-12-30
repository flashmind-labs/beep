//! The branch or worktree a new session starts on, as
//! `agent::CheckoutPlan` asks: made in the session's folder's git checkout
//! before the agent starts.

use crate::fs::git_read::{checkout, checkout_of_gone, git, repository, worktrees};
use crate::logs::found;
use crate::machine::env::locate::folder;
use crate::process::spawn_env;
use anyhow::{Context, Result, bail, ensure};
use beep_projects::{github_owner_var, model::github_remote_owner};
use beep_proto::{
    SecretText,
    node::agent::{CheckoutPlan, prompt_branch, valid_branch, valid_ref, worktree_path},
};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};
use tokio::task::spawn_blocking;

/// Beep's standing rule for a session in a git repository. A session runs
/// in the project folder, the main checkout, and works in worktrees under it.
pub(super) const GIT_RULE: &str = "## Git & worktrees\n\n\
    This folder is the project's git checkout, where this session runs. Before you \
    change project files, create a new branch and a git worktree for it under the repository's \
    .worktrees/ folder, both named for the work, and work there, unless this session already \
    has a worktree for that work. A session may use several worktrees and branches. Work that \
    changes nothing stays here. For read-only PR reviews, inspect the PR head by ref without \
    switching branches or creating a worktree. After a merge, remove every worktree this session created for \
    the merged work, with its folder and everything left in it (build output and other \
    artifacts), delete its branch and close the issues the merge resolves.";

/// Beep's standing rule for a session in `dir`: [`GIT_RULE`] in a git
/// checkout, none outside git.
pub(super) fn rule(dir: &Path) -> Option<&'static str> {
    dir.ancestors()
        .any(|at| at.join(".git").exists())
        .then_some(GIT_RULE)
}

/// The saved GitHub token for `dir`'s GitHub remote owner (`origin` first,
/// then its other remotes in name order), when the user gave one.
pub(super) fn github_token(dir: &Path) -> Option<SecretText> {
    let token_for = |remote: &str| {
        let owner = github_remote_owner(remote)?;
        let var = github_owner_var(&owner)?;
        spawn_env::secret(&var)
    };
    let found = checkout(dir)?;

    if let Some(token) = token_for(&found.origin) {
        return Some(token);
    }

    let repo = repository(dir)?;
    repo.remote_names().into_iter().find_map(|name| {
        let name: &gix::bstr::BStr = name.as_ref();
        if name == "origin" {
            return None;
        }
        let remote = repo.find_remote(name).ok()?;
        let url = remote.url(gix::remote::Direction::Fetch)?;
        token_for(&url.to_bstring().to_string())
    })
}

/// The project folder a session asked to run in `dir` runs in instead,
/// when `dir` is (or was, if removed) in a linked worktree: the main
/// checkout, so removing the worktree never loses the session. `None` for a
/// folder that is no worktree. Reads the file system, and git for a
/// worktree outside `.worktrees/`.
pub(super) fn project_of(dir: &Path) -> Option<PathBuf> {
    if !dir.exists() {
        return checkout_of_gone(dir);
    }

    // The nearest `.git` above is a file in a linked worktree.
    let git = dir
        .ancestors()
        .map(|at| at.join(".git"))
        .find(|git| git.exists())?;

    if git.is_dir() {
        return None;
    }

    found::checkout(dir).map(|checkout| checkout.root)
}

/// The most branch names tried, `beep/<slug>` then `-2` and on.
const MAX_NAMES: u32 = 100;

/// Where a checkout plan put the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Start {
    /// A new branch in the checkout itself.
    NewBranch,
    /// A new branch in a new worktree.
    NewWorktree,
    /// An existing branch, in the worktree that already had it.
    OwnWorktree,
    /// An existing branch, in a worktree made for it now.
    AddedWorktree,
}

/// What a checkout plan made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Made {
    /// The folder the session starts in: the one asked for, or its place
    /// in the worktree.
    pub(super) folder: PathBuf,
    /// The branch it is on.
    pub(super) branch: String,
    /// What a new branch was made from, as asked (`HEAD` when nothing
    /// was); the branch itself for an existing one.
    pub(super) base: String,
    pub(super) start: Start,
    /// The worktree the plan added, when it added one.
    pub(super) added: Option<PathBuf>,
}

impl Made {
    /// The first line of the session's transcript, saying where it runs.
    pub(super) fn note(&self) -> String {
        let (branch, base, folder) = (&self.branch, &self.base, self.folder.display());

        match self.start {
            Start::NewBranch => format!("Started on a new branch {branch} from {base}."),
            Start::NewWorktree => {
                format!("Started on a new branch {branch} from {base}, in the worktree {folder}.")
            }
            Start::OwnWorktree => {
                format!("Started on the branch {branch}, in its worktree {folder}.")
            }
            Start::AddedWorktree => {
                format!("Started on the branch {branch}, in a new worktree {folder}.")
            }
        }
    }

    /// What the agent is told of it: where it works, and for a new branch
    /// in the checkout itself, that it makes no worktree.
    pub(super) fn brief(&self) -> String {
        let (branch, folder) = (&self.branch, self.folder.display());

        match self.start {
            Start::NewBranch => format!(
                "Beep made the branch {branch} for this session in this checkout. Commit on it here \
                    and make no worktree. After a merge, delete the branch."
            ),
            Start::NewWorktree | Start::AddedWorktree => format!(
                "Beep made the worktree {folder} on the branch {branch} for this session. \
                Work and commit there."
            ),
            Start::OwnWorktree => format!(
                "This session works on the branch {branch} in its worktree {folder}. \
                Work and commit there."
            ),
        }
    }
}

/// Where a new session starts, and what it opens with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Place {
    /// The folder it starts in; the node's own default when `None`.
    pub(super) folder: Option<String>,
    /// The first line of its transcript, when a plan made a checkout.
    pub(super) note: Option<String>,
    /// Beep's word to the agent ahead of its first prompt, when a plan made
    /// a checkout.
    pub(super) brief: Option<String>,
    /// The worktree a plan added for the session, as git names it.
    pub(super) worktree: Option<String>,
    /// The branch the plan made for that worktree, when it made one.
    pub(super) new_branch: Option<String>,
    /// The branch the plan put the worktree on.
    pub(super) branch: Option<String>,
}

/// Takes back what a plan made for a session that did not start: the
/// worktree and the branch made with it.
pub(super) async fn undo(tree: String, new_branch: Option<String>) {
    let _ = spawn_blocking(move || {
        let Some(root) = checkout(Path::new(&tree)).map(|made| made.root) else {
            return;
        };
        let _ = git(&root, &["worktree", "remove", "--force", &tree]);

        if let Some(branch) = new_branch {
            let _ = git(&root, &["branch", "-D", &branch]);
        }
    })
    .await;
}

/// Where a session asked to start in `cwd` runs: what `plan` makes, or,
/// with no plan, `cwd` as it is. The git rule for the folder comes with the
/// session (`rule`).
pub(super) async fn place(
    cwd: Option<String>,
    plan: Option<CheckoutPlan>,
    prompt: &str,
) -> Result<Place> {
    let Some(plan) = plan else {
        return Ok(Place {
            folder: cwd,
            note: None,
            brief: None,
            worktree: None,
            new_branch: None,
            branch: None,
        });
    };
    let made = make_checkout(cwd.as_deref(), plan, prompt).await?;
    let folder = made
        .folder
        .to_str()
        .context("the new folder is not UTF-8")?
        .to_owned();
    Ok(Place {
        folder: Some(folder),
        note: Some(made.note()),
        brief: Some(made.brief()),
        new_branch: (made.start == Start::NewWorktree).then(|| made.branch.clone()),
        branch: made.added.is_some().then(|| made.branch.clone()),
        worktree: made
            .added
            .map(|tree| {
                tree.into_os_string()
                    .into_string()
                    .map_err(|_| anyhow::anyhow!("the new worktree's folder is not UTF-8"))
            })
            .transpose()?,
    })
}

/// Carries out `plan` in the git checkout of `cwd` (as `folder` reads it),
/// naming a new branch from `prompt` when the plan names none.
async fn make_checkout(cwd: Option<&str>, plan: CheckoutPlan, prompt: &str) -> Result<Made> {
    let dir = folder(cwd)?;
    let prompt = prompt.to_owned();
    spawn_blocking(move || make(&dir, &plan, &prompt))
        .await
        .context("the checkout task stopped")?
}

/// The checkout a plan is carried out in.
struct Checkout {
    /// The top of the worktree `dir` is in.
    top: PathBuf,
    /// `dir` below `top`, empty at the top.
    prefix: String,
    /// The main checkout, where worktrees go.
    root: PathBuf,
}

impl Checkout {
    fn of(dir: &Path) -> Result<Self> {
        let said = git(dir, &["rev-parse", "--show-toplevel", "--show-prefix"])
            .with_context(|| format!("{} is not in a git checkout", dir.display()))?;
        let mut lines = said.lines();
        let top = PathBuf::from(lines.next().unwrap_or_default().trim());
        let prefix = lines
            .next()
            .unwrap_or_default()
            .trim()
            .trim_end_matches('/')
            .to_owned();
        // Worktrees go in the main checkout, also when asked from another
        // worktree of it.
        let root = found::checkout(&top).map_or_else(|| top.clone(), |checkout| checkout.root);
        Ok(Self { top, prefix, root })
    }

    /// The same subfolder in the worktree `tree`, when it has one.
    fn inside(&self, tree: PathBuf) -> PathBuf {
        let inner = tree.join(&self.prefix);
        if self.prefix.is_empty() || !inner.is_dir() {
            tree
        } else {
            inner
        }
    }
}

/// Carries out `plan` in the git checkout `dir` is in.
pub(super) fn make(dir: &Path, plan: &CheckoutPlan, prompt: &str) -> Result<Made> {
    let base = plan.base().unwrap_or("HEAD");
    ensure!(valid_ref(base), "{base:?} is not a branch or commit name");

    if let Some(branch) = plan.branch() {
        ensure!(valid_branch(branch), "{branch:?} is not a branch name");
    }

    let at = Checkout::of(dir)?;

    match plan {
        CheckoutPlan::NewBranch { .. } => {
            let start = start_point(&at.top, base)?;
            let changed = git(&at.top, &["status", "--porcelain", "--untracked-files=no"])?;
            ensure!(
                changed.trim().is_empty(),
                "the checkout at {} has uncommitted changes; commit or stash them, or start in a new worktree",
                at.top.display()
            );
            let branch = free_branch(&at.top, None, &prompt_branch(prompt), 1)?;
            git(&at.top, &["switch", "--quiet", "-c", &branch, &start])?;
            Ok(Made {
                folder: dir.to_owned(),
                branch,
                base: base.to_owned(),
                start: Start::NewBranch,
                added: None,
            })
        }
        CheckoutPlan::NewWorktree { .. } => new_worktree(&at, base, &prompt_branch(prompt)),
        CheckoutPlan::NamedWorktree { branch, .. } => new_worktree(&at, base, branch),
        CheckoutPlan::BranchWorktree { branch } => branch_worktree(&at, branch),
        _ => bail!("this beep-node cannot make that checkout"),
    }
}

/// A new branch named `first` (or the first free name after it) from
/// `base`, in a new worktree.
fn new_worktree(at: &Checkout, base: &str, first: &str) -> Result<Made> {
    let start = start_point(&at.top, base)?;
    let mut tried = 1;
    // The branch is made first, so one taken since the check moves on to
    // the next name, and a worktree that fails to add takes back a branch
    // that is certainly ours.
    let branch = loop {
        let branch = free_branch(&at.top, Some(&at.root), first, tried)?;

        match git(&at.top, &["branch", "--quiet", &branch, &start]) {
            Ok(_) => break branch,
            Err(_) => tried += 1,
        }
    };
    let tree = at.root.join(worktree_path(&branch));
    let path = tree
        .to_str()
        .context("the checkout's folder is not UTF-8")?;

    if let Err(e) = git(&at.top, &["worktree", "add", "--quiet", path, &branch]) {
        let _ = git(&at.top, &["branch", "-D", &branch]);

        return Err(e);
    }

    exclude_worktrees(&at.root)?;
    Ok(Made {
        folder: at.inside(tree.clone()),
        branch,
        base: base.to_owned(),
        start: Start::NewWorktree,
        added: Some(tree),
    })
}

/// The existing `branch`: in the worktree that has it checked out, else in
/// a new worktree on it, fetched from `origin` first.
fn branch_worktree(at: &Checkout, branch: &str) -> Result<Made> {
    let made = |folder, start, added| Made {
        folder,
        branch: branch.to_owned(),
        base: branch.to_owned(),
        start,
        added,
    };

    if let Some(tree) = worktree_of(&at.top, branch)? {
        if tree.is_dir() {
            return Ok(made(at.inside(tree), Start::OwnWorktree, None));
        }
        // Its folder was deleted by hand; Git still counts it as checked out. Only this one is
        // let go of: another can be missing with its disk.
        let path = tree
            .to_str()
            .context("the worktree's folder is not UTF-8")?;
        git(&at.top, &["worktree", "remove", "--force", path])?;
    }
    // A branch only in this checkout is fine without a remote.
    let fetched = git(&at.top, &["fetch", "--quiet", "origin", branch]);
    let tree = at.root.join(worktree_path(branch));
    ensure!(
        !tree.exists(),
        "{} is there already, but not as a worktree of {branch}",
        tree.display()
    );
    let path = tree
        .to_str()
        .context("the checkout's folder is not UTF-8")?;
    let local = format!("refs/heads/{branch}");
    let remote = format!("refs/remotes/origin/{branch}");
    if git(&at.top, &["show-ref", "--verify", "--quiet", &local]).is_ok() {
        git(&at.top, &["worktree", "add", "--quiet", path, branch])?;
    } else if git(&at.top, &["show-ref", "--verify", "--quiet", &remote]).is_ok() {
        let tracked = format!("origin/{branch}");
        git(
            &at.top,
            &[
                "worktree", "add", "--quiet", "--track", "-b", branch, path, &tracked,
            ],
        )?;
    } else {
        let why = fetched
            .err()
            .map(|e| format!(" ({e:#})"))
            .unwrap_or_default();
        bail!(
            "there is no branch {branch} in the checkout at {} or on origin{why}",
            at.top.display()
        );
    }

    exclude_worktrees(&at.root)?;
    Ok(made(
        at.inside(tree.clone()),
        Start::AddedWorktree,
        Some(tree),
    ))
}

/// The folder of the worktree of the checkout at `top` that has `branch`
/// checked out, if one does.
fn worktree_of(top: &Path, branch: &str) -> Result<Option<PathBuf>> {
    Ok(worktrees(top)?
        .into_iter()
        .find(|tree| tree.branch.as_deref() == Some(branch))
        .map(|tree| PathBuf::from(tree.path)))
}

/// The commit `base` names in the checkout at `top`, else on `origin`.
fn start_point(top: &Path, base: &str) -> Result<String> {
    let mut candidates = vec![base.to_owned()];
    if base != "HEAD" {
        candidates.push(format!("origin/{base}"));
    }
    for candidate in candidates {
        let commit = format!("{candidate}^{{commit}}");

        if let Ok(sha) = git(top, &["rev-parse", "--verify", "--quiet", &commit]) {
            return Ok(sha.trim().to_owned());
        }
    }

    if base == "HEAD" {
        bail!("the checkout at {} has no commits yet", top.display());
    }

    bail!("there is no {base} in the checkout at {}", top.display())
}

/// The first of `first`, `first-2` and on that is no branch in the
/// checkout at `top` and, for a worktree, no folder in `root`.
fn free_branch(top: &Path, root: Option<&Path>, first: &str, from: u32) -> Result<String> {
    for n in from..=MAX_NAMES {
        let name = if n == 1 {
            first.to_owned()
        } else {
            format!("{first}-{n}")
        };
        let head = format!("refs/heads/{name}");
        let branch = git(top, &["show-ref", "--verify", "--quiet", &head]).is_ok();
        // A dangling link is a name git refuses too.
        let folder =
            root.is_some_and(|root| root.join(worktree_path(&name)).symlink_metadata().is_ok());

        if !branch && !folder {
            return Ok(name);
        }
    }

    bail!(
        "{first} and the next {} names after it are taken",
        MAX_NAMES - 1
    )
}

/// Keeps `.worktrees/` out of `git status` in the checkout at `root`: adds
/// it to `info/exclude` unless git ignores it already. The repo's own
/// `.gitignore` is left alone.
fn exclude_worktrees(root: &Path) -> Result<()> {
    // `.worktrees` exists now, so a pattern for folders only matches it.
    if git(root, &["check-ignore", "--quiet", ".worktrees"]).is_ok() {
        return Ok(());
    }

    let path = git(root, &["rev-parse", "--git-path", "info/exclude"])?;
    let path = root.join(path.trim());

    if let Some(info) = path.parent() {
        fs::create_dir_all(info).with_context(|| format!("making {}", info.display()))?;
    }

    let had = fs::read_to_string(&path).unwrap_or_default();
    let line = if had.is_empty() || had.ends_with('\n') {
        ".worktrees/\n"
    } else {
        "\n.worktrees/\n"
    };
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut file| file.write_all(line.as_bytes()))
        .with_context(|| format!("adding .worktrees/ to {}", path.display()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::process::Command;

    /// A temporary repository with one commit on `main`.
    pub(crate) fn repo(name: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::Builder::new()
            .prefix(&format!("beep-checkout-{name}"))
            .tempdir()
            .expect("a temporary folder");
        // Git reports real paths, and macOS temp folders sit behind a symlink.
        let work = fs::canonicalize(dir.path())
            .expect("the temporary folder")
            .join("work");
        fs::create_dir_all(work.join("src")).expect("the work folder");
        run(&work, &["init", "--quiet", "--initial-branch=main"]);
        fs::write(work.join("README.md"), "hi\n").expect("a file");
        fs::write(work.join("src/lib.rs"), "\n").expect("a file");
        run(&work, &["add", "."]);
        run(&work, &["commit", "--quiet", "-m", "first"]);
        (dir, work)
    }

    pub(crate) fn has_git() -> bool {
        Command::new("git").arg("--version").output().is_ok()
    }

    /// Runs git with a fixed identity, as a test sets a repository up.
    pub(crate) fn run(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .expect("git runs");
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    pub(in crate::agents) fn current(dir: &Path) -> String {
        run(dir, &["branch", "--show-current"])
    }

    #[test]
    fn a_new_branch_is_refused_on_uncommitted_changes() {
        let (_dir, work) = repo("dirty");
        fs::write(work.join("README.md"), "changed\n").expect("a change");
        let plan = CheckoutPlan::NewBranch { base: None };
        let error = make(&work, &plan, "go").expect_err("a dirty checkout");
        assert!(
            format!("{error:#}").contains("uncommitted changes"),
            "{error:#}"
        );
        assert_eq!(current(&work), "main", "the checkout stays put");
        // A file git does not track yet is no change to carry.
        run(&work, &["checkout", "--", "README.md"]);
        fs::write(work.join("notes.txt"), "mine\n").expect("a new file");
        make(&work, &plan, "go").expect("only an untracked file");
    }

    #[test]
    fn a_taken_name_gets_the_next_number() {
        let (_dir, work) = repo("taken");
        run(&work, &["branch", "beep/fix-it"]);
        fs::create_dir_all(work.join(".worktrees/beep-fix-it-2")).expect("a folder");
        let plan = CheckoutPlan::NewWorktree { base: None };
        let made = make(&work, &plan, "fix it").expect("the worktree");
        assert_eq!(made.branch, "beep/fix-it-3");
        assert_eq!(made.folder, work.join(".worktrees/beep-fix-it-3"));
        let branch =
            make(&work, &CheckoutPlan::NewBranch { base: None }, "fix it").expect("the branch");
        assert_eq!(
            branch.branch, "beep/fix-it-2",
            "only a branch takes a branch name"
        );
    }
}
