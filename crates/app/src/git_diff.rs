//! Local and remote git worktree diff loading into `WorktreeDiff`.

use crate::diff::{DiffFile, DiffLine, DiffLineKind, DiffScope, WorktreeDiff, parse_unified_diff};
use anyhow::{Context, Result, bail};
use beep_proto::{
    DiffLeftOut, DiffLineKind as ProtoLineKind, DiffStatus as ProtoDiffStatus, WorkDiff,
};
use std::{
    collections::HashSet,
    path::{Component, Path, PathBuf},
};
use tokio::{io::AsyncReadExt, process::Command};

/// Maximum untracked text files appended to a local worktree diff.
const MAX_UNTRACKED_FILES: usize = 50;

/// Maximum directory entries inspected from `git ls-files --others` per refresh.
const MAX_UNTRACKED_CANDIDATES: usize = 500;

/// Maximum per-file size (`64 KB`) for synthetic untracked file previews.
const MAX_UNTRACKED_FILE_BYTES: u64 = 64 * 1024;

/// Maximum per-file size (`4 MiB`) when loading a single omitted file on demand.
const MAX_SHOWN_UNTRACKED_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// Reads the current branch and default-branch unified diff for a local git checkout in `cwd`.
pub(crate) async fn load_worktree_diff(cwd: &Path) -> Result<WorktreeDiff> {
    load_worktree_diff_with_scope(cwd, DiffScope::Branch).await
}

/// Reads the current branch and unified diff for `cwd` according to `scope`,
/// appending bounded untracked non-ignored text files as synthetic additions.
pub(crate) async fn load_worktree_diff_with_scope(
    cwd: &Path,
    scope: DiffScope,
) -> Result<WorktreeDiff> {
    if !cwd.exists() {
        bail!("working directory does not exist: {}", cwd.display());
    }

    let toplevel = read_toplevel(cwd)
        .await
        .unwrap_or_else(|| cwd.to_path_buf());
    let branch = read_branch(cwd).await;
    let (raw, base) = match scope {
        DiffScope::Branch => read_branch_scope_diff(cwd, branch.as_deref()).await?,
        DiffScope::Uncommitted => {
            let raw = read_unified_diff_head(cwd).await?;
            (raw, Some("HEAD".to_owned()))
        }
    };

    let mut diff = parse_unified_diff(&raw, branch);
    diff.base = base;
    append_untracked_files(&toplevel, &mut diff).await;
    Ok(diff)
}

/// Loads the unified diff for a single relative `file_path` inside `cwd` at `scope`, used as the
/// local fallback for on-demand loading of omitted/collapsed files.
pub(crate) async fn load_worktree_file_diff(
    cwd: &Path,
    scope: DiffScope,
    file_path: &str,
) -> Result<Option<DiffFile>> {
    if !cwd.exists() {
        bail!("working directory does not exist: {}", cwd.display());
    }
    let trimmed = file_path.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }

    let toplevel = read_toplevel(cwd)
        .await
        .unwrap_or_else(|| cwd.to_path_buf());
    let branch = read_branch(&toplevel).await;
    let raw = match scope {
        DiffScope::Branch => {
            read_branch_scope_file_diff(&toplevel, branch.as_deref(), trimmed).await?
        }
        DiffScope::Uncommitted => read_unified_diff_head_file(&toplevel, trimmed).await?,
    };

    let mut parsed = parse_unified_diff(&raw, branch);
    if !parsed.files.is_empty() {
        let found = parsed
            .files
            .iter()
            .position(|f| f.path == trimmed)
            .map(|idx| parsed.files.swap_remove(idx))
            .or_else(|| parsed.files.into_iter().next());
        return Ok(found);
    }

    Ok(read_single_untracked_file(&toplevel, trimmed).await)
}

async fn read_toplevel(cwd: &Path) -> Option<PathBuf> {
    let out = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(cwd)
        .output()
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let trimmed = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if trimmed.is_empty() {
        return None;
    }
    let path = PathBuf::from(trimmed);
    path.exists().then_some(path)
}

pub(crate) async fn read_branch(cwd: &Path) -> Option<String> {
    let out = Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(cwd)
        .output()
        .await
        .ok()?;
    if out.status.success() {
        let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !name.is_empty() {
            return Some(name);
        }
    }

    // Fresh repositories before their first commit have no HEAD object yet.
    let sym = Command::new("git")
        .args(["symbolic-ref", "--short", "HEAD"])
        .current_dir(cwd)
        .output()
        .await
        .ok()?;
    if sym.status.success() {
        let name = String::from_utf8_lossy(&sym.stdout).trim().to_owned();
        if !name.is_empty() {
            return Some(name);
        }
    }

    None
}

async fn read_branch_scope_diff(
    cwd: &Path,
    branch: Option<&str>,
) -> Result<(String, Option<String>)> {
    if let Some(target) = resolve_default_branch_target(cwd).await
        && let Some(head_oid) = rev_parse_commit(cwd, "HEAD").await
        && let Some(target_oid) = rev_parse_commit(cwd, &target).await
    {
        let short_target = target.strip_prefix("origin/").unwrap_or(&target);
        let different_commit = head_oid != target_oid;
        let different_branch =
            branch.is_some_and(|b| b != "HEAD" && b != target && b != short_target);

        if (different_commit || different_branch)
            && let Some(merge_base) = compute_merge_base(cwd, &target, "HEAD").await
            && let Ok(raw) = read_unified_diff_against(cwd, &merge_base).await
        {
            let base_label = if branch == Some(short_target) {
                target
            } else {
                short_target.to_owned()
            };
            return Ok((raw, Some(base_label)));
        }
    }

    let raw = read_unified_diff_head(cwd).await?;
    Ok((raw, None))
}

async fn resolve_default_branch_target(cwd: &Path) -> Option<String> {
    if let Ok(sym) = Command::new("git")
        .args(["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
        .current_dir(cwd)
        .output()
        .await
        && sym.status.success()
    {
        let target = String::from_utf8_lossy(&sym.stdout).trim().to_owned();
        if !target.is_empty() && rev_parse_commit(cwd, &target).await.is_some() {
            return Some(target);
        }
    }

    for candidate in ["main", "master", "origin/main", "origin/master"] {
        if rev_parse_commit(cwd, candidate).await.is_some() {
            return Some(candidate.to_owned());
        }
    }

    None
}

async fn rev_parse_commit(cwd: &Path, rev: &str) -> Option<String> {
    let spec = format!("{rev}^{{commit}}");
    let out = Command::new("git")
        .args(["rev-parse", "--verify", "--quiet", &spec])
        .current_dir(cwd)
        .output()
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let oid = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!oid.is_empty()).then_some(oid)
}

async fn compute_merge_base(cwd: &Path, target: &str, head: &str) -> Option<String> {
    let out = Command::new("git")
        .args(["merge-base", target, head])
        .current_dir(cwd)
        .output()
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let oid = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!oid.is_empty()).then_some(oid)
}

async fn read_unified_diff_against(cwd: &Path, base_rev: &str) -> Result<String> {
    let out = Command::new("git")
        .args(["diff", "--no-color", base_rev])
        .current_dir(cwd)
        .output()
        .await
        .with_context(|| format!("running git diff {base_rev} in {}", cwd.display()))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    bail!(
        "git diff {base_rev} failed in {}: {}",
        cwd.display(),
        stderr.trim()
    )
}

async fn read_unified_diff_head(cwd: &Path) -> Result<String> {
    let against_head = Command::new("git")
        .args(["diff", "--no-color", "HEAD"])
        .current_dir(cwd)
        .output()
        .await
        .with_context(|| format!("running git diff HEAD in {}", cwd.display()))?;
    if against_head.status.success() {
        return Ok(String::from_utf8_lossy(&against_head.stdout).into_owned());
    }

    // Fall back when HEAD is unborn (initial repo before first commit).
    let worktree = Command::new("git")
        .args(["diff", "--no-color"])
        .current_dir(cwd)
        .output()
        .await
        .with_context(|| format!("running git diff in {}", cwd.display()))?;
    if worktree.status.success() {
        let stdout = String::from_utf8_lossy(&worktree.stdout).into_owned();
        if !stdout.is_empty() {
            return Ok(stdout);
        }

        let cached = Command::new("git")
            .args(["diff", "--no-color", "--cached"])
            .current_dir(cwd)
            .output()
            .await
            .with_context(|| format!("running git diff --cached in {}", cwd.display()))?;
        if cached.status.success() {
            return Ok(String::from_utf8_lossy(&cached.stdout).into_owned());
        }
    }

    let stderr = String::from_utf8_lossy(&against_head.stderr);
    bail!("git diff failed in {}: {}", cwd.display(), stderr.trim())
}

async fn read_branch_scope_file_diff(
    toplevel: &Path,
    branch: Option<&str>,
    file_path: &str,
) -> Result<String> {
    if let Some(target) = resolve_default_branch_target(toplevel).await
        && let Some(head_oid) = rev_parse_commit(toplevel, "HEAD").await
        && let Some(target_oid) = rev_parse_commit(toplevel, &target).await
    {
        let short_target = target.strip_prefix("origin/").unwrap_or(&target);
        let different_commit = head_oid != target_oid;
        let different_branch =
            branch.is_some_and(|b| b != "HEAD" && b != target && b != short_target);

        if (different_commit || different_branch)
            && let Some(merge_base) = compute_merge_base(toplevel, &target, "HEAD").await
            && let Ok(raw) = read_unified_diff_against_file(toplevel, &merge_base, file_path).await
        {
            return Ok(raw);
        }
    }

    read_unified_diff_head_file(toplevel, file_path).await
}

async fn read_unified_diff_against_file(
    toplevel: &Path,
    base_rev: &str,
    file_path: &str,
) -> Result<String> {
    let out = Command::new("git")
        .args(["diff", "--no-color", "-U3", base_rev, "--", file_path])
        .current_dir(toplevel)
        .output()
        .await
        .with_context(|| {
            format!(
                "running git diff {base_rev} -- {file_path} in {}",
                toplevel.display()
            )
        })?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    bail!(
        "git diff {base_rev} -- {file_path} failed in {}: {}",
        toplevel.display(),
        stderr.trim()
    )
}

async fn read_unified_diff_head_file(toplevel: &Path, file_path: &str) -> Result<String> {
    let against_head = Command::new("git")
        .args(["diff", "--no-color", "-U3", "HEAD", "--", file_path])
        .current_dir(toplevel)
        .output()
        .await
        .with_context(|| {
            format!(
                "running git diff HEAD -- {file_path} in {}",
                toplevel.display()
            )
        })?;
    if against_head.status.success() {
        return Ok(String::from_utf8_lossy(&against_head.stdout).into_owned());
    }

    let worktree = Command::new("git")
        .args(["diff", "--no-color", "-U3", "--", file_path])
        .current_dir(toplevel)
        .output()
        .await
        .with_context(|| format!("running git diff -- {file_path} in {}", toplevel.display()))?;
    if worktree.status.success() {
        let stdout = String::from_utf8_lossy(&worktree.stdout).into_owned();
        if !stdout.is_empty() {
            return Ok(stdout);
        }

        let cached = Command::new("git")
            .args(["diff", "--no-color", "-U3", "--cached", "--", file_path])
            .current_dir(toplevel)
            .output()
            .await
            .with_context(|| {
                format!(
                    "running git diff --cached -- {file_path} in {}",
                    toplevel.display()
                )
            })?;
        if cached.status.success() {
            return Ok(String::from_utf8_lossy(&cached.stdout).into_owned());
        }
    }

    let stderr = String::from_utf8_lossy(&against_head.stderr);
    bail!(
        "git diff -- {file_path} failed in {}: {}",
        toplevel.display(),
        stderr.trim()
    )
}

async fn read_single_untracked_file(toplevel: &Path, rel_path: &str) -> Option<DiffFile> {
    let candidate = Path::new(rel_path);
    if candidate.is_absolute()
        || candidate.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return None;
    }

    let full_path = toplevel.join(candidate);
    let meta = tokio::fs::symlink_metadata(&full_path).await.ok()?;
    if !meta.is_file() || meta.len() > MAX_SHOWN_UNTRACKED_FILE_BYTES {
        return None;
    }

    let file = tokio::fs::File::open(&full_path).await.ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_SHOWN_UNTRACKED_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .await
        .ok()?;
    if bytes.len() as u64 > MAX_SHOWN_UNTRACKED_FILE_BYTES || bytes.contains(&0) {
        return None;
    }
    let text = std::str::from_utf8(&bytes).ok()?;
    Some(build_synthetic_added_file(rel_path.to_owned(), text))
}

fn build_synthetic_added_file(rel_path: String, text: &str) -> DiffFile {
    let text_lines: Vec<&str> = text.lines().collect();
    let additions = text_lines.len();
    let hunk_header = if additions == 0 {
        "@@ -0,0 +0,0 @@".to_owned()
    } else {
        format!("@@ -0,0 +1,{additions} @@")
    };

    let mut lines = Vec::with_capacity(additions + 1);
    lines.push(DiffLine {
        kind: DiffLineKind::HunkHeader,
        old_line: None,
        new_line: None,
        text: hunk_header,
    });
    for (idx, line) in text_lines.into_iter().enumerate() {
        lines.push(DiffLine {
            kind: DiffLineKind::Added,
            old_line: None,
            new_line: Some(u32::try_from(idx + 1).unwrap_or(u32::MAX)),
            text: line.to_owned(),
        });
    }

    DiffFile {
        path: rel_path,
        additions,
        deletions: 0,
        lines,
        left_out_reason: None,
    }
}

async fn append_untracked_files(toplevel: &Path, diff: &mut WorktreeDiff) {
    let Ok(out) = Command::new("git")
        .args([
            "-c",
            "core.quotepath=off",
            "ls-files",
            "-z",
            "--others",
            "--exclude-standard",
            "--full-name",
        ])
        .current_dir(toplevel)
        .output()
        .await
    else {
        return;
    };
    if !out.status.success() || out.stdout.is_empty() {
        return;
    }

    let mut seen: HashSet<String> = diff.files.iter().map(|f| f.path.clone()).collect();
    let mut added_count = 0usize;

    for raw_entry in out
        .stdout
        .split(|&b| b == 0)
        .filter(|entry| !entry.is_empty())
        .take(MAX_UNTRACKED_CANDIDATES)
    {
        if added_count >= MAX_UNTRACKED_FILES {
            break;
        }

        let rel_path = String::from_utf8_lossy(raw_entry).into_owned();
        if rel_path.is_empty() || rel_path.ends_with('/') || !seen.insert(rel_path.clone()) {
            continue;
        }

        let full_path = toplevel.join(&rel_path);
        let Ok(meta) = tokio::fs::symlink_metadata(&full_path).await else {
            continue;
        };
        if !meta.is_file() || meta.len() > MAX_UNTRACKED_FILE_BYTES {
            continue;
        }

        let Ok(file) = tokio::fs::File::open(&full_path).await else {
            continue;
        };
        let mut bytes = Vec::new();
        if file
            .take(MAX_UNTRACKED_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .await
            .is_err()
        {
            continue;
        }
        if bytes.len() as u64 > MAX_UNTRACKED_FILE_BYTES || bytes.contains(&0) {
            continue;
        }
        let Ok(text) = std::str::from_utf8(&bytes) else {
            continue;
        };

        let synthetic = build_synthetic_added_file(rel_path, text);
        diff.total_additions = diff.total_additions.saturating_add(synthetic.additions);
        diff.files.push(synthetic);
        added_count += 1;
    }
}

/// Converts a remote node's `WorkDiff` into the UI's `WorktreeDiff`.
pub(crate) fn from_proto_work_diff(diff: WorkDiff, branch: Option<String>) -> WorktreeDiff {
    let base = (!diff.base.trim().is_empty()).then(|| diff.base.clone());
    let mut files = Vec::with_capacity(diff.files.len());

    for file in diff.files {
        let mut lines = Vec::new();

        for hunk in file.hunks {
            let header = if hunk.section.is_empty() {
                format!(
                    "@@ -{},{} +{},{} @@",
                    hunk.old_start, hunk.old_lines, hunk.new_start, hunk.new_lines
                )
            } else {
                format!(
                    "@@ -{},{} +{},{} @@ {}",
                    hunk.old_start, hunk.old_lines, hunk.new_start, hunk.new_lines, hunk.section
                )
            };
            lines.push(DiffLine {
                kind: DiffLineKind::HunkHeader,
                old_line: None,
                new_line: None,
                text: header,
            });

            let mut old_ln = hunk.old_start;
            let mut new_ln = hunk.new_start;

            for line in hunk.lines {
                match line.kind {
                    ProtoLineKind::Context {} => {
                        lines.push(DiffLine {
                            kind: DiffLineKind::Context,
                            old_line: Some(old_ln),
                            new_line: Some(new_ln),
                            text: line.text,
                        });
                        old_ln = old_ln.saturating_add(1);
                        new_ln = new_ln.saturating_add(1);
                    }
                    ProtoLineKind::Added {} => {
                        lines.push(DiffLine {
                            kind: DiffLineKind::Added,
                            old_line: None,
                            new_line: Some(new_ln),
                            text: line.text,
                        });
                        new_ln = new_ln.saturating_add(1);
                    }
                    ProtoLineKind::Removed {} => {
                        lines.push(DiffLine {
                            kind: DiffLineKind::Removed,
                            old_line: Some(old_ln),
                            new_line: None,
                            text: line.text,
                        });
                        old_ln = old_ln.saturating_add(1);
                    }
                }
            }
        }

        let left_out_reason = match file.left_out {
            Some(DiffLeftOut::Lockfile {}) => Some("Lockfile hidden, click to load".to_owned()),
            Some(DiffLeftOut::TooLarge {}) => Some("Large file hidden, click to load".to_owned()),
            Some(DiffLeftOut::OverTotal {}) => {
                Some("Collapsed in large diff, click to load".to_owned())
            }
            None if file.status == ProtoDiffStatus::Binary {} => Some("Binary file".to_owned()),
            None => None,
        };

        files.push(DiffFile {
            path: file.path,
            additions: file.additions as usize,
            deletions: file.deletions as usize,
            lines,
            left_out_reason,
        });
    }

    let total_additions = diff.additions as usize;
    let total_deletions = diff.deletions as usize;

    WorktreeDiff {
        branch,
        base,
        files,
        total_additions,
        total_deletions,
        omitted_files: diff.more as usize,
    }
}
