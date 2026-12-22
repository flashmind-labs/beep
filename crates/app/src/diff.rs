//! Unified diff model and parser for the side-by-side changes pane.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum DiffScope {
    #[default]
    Branch,
    Uncommitted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffLineKind {
    Context,
    Added,
    Removed,
    HunkHeader,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffFile {
    pub path: String,
    pub additions: usize,
    pub deletions: usize,
    pub lines: Vec<DiffLine>,
    #[serde(default)]
    pub left_out_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WorktreeDiff {
    pub branch: Option<String>,
    #[serde(default)]
    pub base: Option<String>,
    pub files: Vec<DiffFile>,
    pub total_additions: usize,
    pub total_deletions: usize,
    /// Files counted by the node but omitted from the list.
    #[serde(default)]
    pub omitted_files: usize,
}

impl WorktreeDiff {
    pub fn file_count(&self) -> usize {
        self.files.len().saturating_add(self.omitted_files)
    }
}

/// Parses standard `git diff` unified output into structured files and line numbers.
pub fn parse_unified_diff(raw: &str, branch: Option<String>) -> WorktreeDiff {
    let mut files = Vec::new();
    let mut current: Option<DiffFile> = None;
    let mut old_ln: u32 = 0;
    let mut new_ln: u32 = 0;

    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            if let Some(file) = current.take() {
                files.push(file);
            }
            let path = rest
                .split(" b/")
                .nth(1)
                .unwrap_or(rest)
                .trim_matches('"')
                .to_owned();
            current = Some(DiffFile {
                path,
                additions: 0,
                deletions: 0,
                lines: Vec::new(),
                left_out_reason: None,
            });
            continue;
        }

        let Some(file) = current.as_mut() else {
            continue;
        };

        if line.starts_with("index ")
            || line.starts_with("--- ")
            || line.starts_with("+++ ")
            || line.starts_with("new file mode")
            || line.starts_with("deleted file mode")
            || line.starts_with("similarity index")
            || line.starts_with("rename from")
            || line.starts_with("rename to")
        {
            continue;
        }

        if line.starts_with("@@ ") {
            let (o, n) = parse_hunk_starts(line);
            old_ln = o;
            new_ln = n;
            file.lines.push(DiffLine {
                kind: DiffLineKind::HunkHeader,
                old_line: None,
                new_line: None,
                text: line.to_owned(),
            });
            continue;
        }

        if let Some(body) = line.strip_prefix('+') {
            file.additions += 1;
            file.lines.push(DiffLine {
                kind: DiffLineKind::Added,
                old_line: None,
                new_line: Some(new_ln),
                text: body.to_owned(),
            });
            new_ln = new_ln.saturating_add(1);
        } else if let Some(body) = line.strip_prefix('-') {
            file.deletions += 1;
            file.lines.push(DiffLine {
                kind: DiffLineKind::Removed,
                old_line: Some(old_ln),
                new_line: None,
                text: body.to_owned(),
            });
            old_ln = old_ln.saturating_add(1);
        } else if let Some(body) = line.strip_prefix(' ') {
            file.lines.push(DiffLine {
                kind: DiffLineKind::Context,
                old_line: Some(old_ln),
                new_line: Some(new_ln),
                text: body.to_owned(),
            });
            old_ln = old_ln.saturating_add(1);
            new_ln = new_ln.saturating_add(1);
        }
    }

    if let Some(file) = current {
        files.push(file);
    }

    let total_additions = files.iter().map(|f| f.additions).sum();
    let total_deletions = files.iter().map(|f| f.deletions).sum();

    WorktreeDiff {
        branch,
        base: None,
        files,
        total_additions,
        total_deletions,
        omitted_files: 0,
    }
}

fn parse_hunk_starts(header: &str) -> (u32, u32) {
    let mut old_start = 1u32;
    let mut new_start = 1u32;
    for part in header.split_whitespace() {
        if let Some(rest) = part.strip_prefix('-') {
            if let Some(num) = rest.split(',').next().and_then(|s| s.parse().ok()) {
                old_start = num;
            }
        } else if let Some(rest) = part.strip_prefix('+')
            && let Some(num) = rest.split(',').next().and_then(|s| s.parse().ok())
        {
            new_start = num;
        }
    }
    (old_start, new_start)
}

#[cfg(test)]
#[path = "tests/diff.rs"]
mod tests;
