//! Local and remote git worktree diff loading into `WorktreeDiff`.

use crate::diff::{DiffFile, DiffLine, DiffLineKind, WorktreeDiff, parse_unified_diff};
use anyhow::{Context, Result, bail};
use beep_proto::{DiffLineKind as ProtoLineKind, WorkDiff};
use std::path::Path;
use tokio::process::Command;

/// Reads the current branch and unified diff for a local git checkout in `cwd`.
pub(crate) async fn load_worktree_diff(cwd: &Path) -> Result<WorktreeDiff> {
    if !cwd.exists() {
        bail!("working directory does not exist: {}", cwd.display());
    }

    let branch = read_branch(cwd).await;
    let raw = read_unified_diff(cwd).await?;
    Ok(parse_unified_diff(&raw, branch))
}

async fn read_branch(cwd: &Path) -> Option<String> {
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

async fn read_unified_diff(cwd: &Path) -> Result<String> {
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

/// Converts a remote node's `WorkDiff` into the UI's `WorktreeDiff`.
pub(crate) fn from_proto_work_diff(diff: WorkDiff, branch: Option<String>) -> WorktreeDiff {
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

        files.push(DiffFile {
            path: file.path,
            additions: file.additions as usize,
            deletions: file.deletions as usize,
            lines,
        });
    }

    let total_additions = diff.additions as usize;
    let total_deletions = diff.deletions as usize;

    WorktreeDiff {
        branch,
        files,
        total_additions,
        total_deletions,
    }
}
