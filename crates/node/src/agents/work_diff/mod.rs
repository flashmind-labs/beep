//! What changed in a checkout, for the apps' diff viewer (`read`): the git
//! diff from where the head left the base, plus the working tree's changes and
//! untracked files when the head is the working tree.

mod parse;
#[cfg(feature = "host")]
mod read;

use beep_proto::{
    MAX_DIFF_FILE_LINES, MAX_DIFF_LINES, MAX_DIFF_SHOWN_LINES, WorkDiff, node::agent::DiffAsk,
};
use parse::{Caps, DiffParser, Keep};

#[cfg(feature = "host")]
pub(super) use read::read;

/// The diff `ask` names in the folder `root` on this machine, for a caller that names the
/// folder itself: no node's reach is checked. Blocks on git and the file system.
#[cfg(feature = "host")]
pub fn local_diff(root: &std::path::Path, ask: &DiffAsk) -> anyhow::Result<WorkDiff> {
    let real = crate::fs::paths::canonicalize(root)
        .map_err(|e| anyhow::anyhow!("the folder {} is not there: {e}", root.display()))?;
    read(&real, ask)
}

/// The lines git shows around each change for `ask`.
#[cfg(feature = "host")]
pub(super) fn context(ask: &DiffAsk) -> u32 {
    ask.context.clamp(3, 50_000)
}

/// Bytes of text one file keeps, and all of them.
const FILE_BYTES: usize = 512 * 1024;
const TOTAL_BYTES: usize = 4 * 1024 * 1024;
/// Bytes of text a file named in `only` keeps.
const SHOWN_BYTES: usize = 4 * 1024 * 1024;

fn patch_caps(shown: bool) -> Caps {
    if shown {
        Caps {
            file_lines: MAX_DIFF_SHOWN_LINES,
            file_bytes: SHOWN_BYTES,
            total_lines: MAX_DIFF_SHOWN_LINES,
            total_bytes: SHOWN_BYTES,
        }
    } else {
        Caps {
            file_lines: MAX_DIFF_FILE_LINES,
            file_bytes: FILE_BYTES,
            total_lines: MAX_DIFF_LINES,
            total_bytes: TOTAL_BYTES,
        }
    }
}

/// A parser for the files `ask` wants, with the limits it keeps to.
fn parser(ask: &DiffAsk) -> DiffParser {
    let shown = !ask.only.is_empty();
    let keep = Keep {
        only: ask.only.iter().cloned().collect(),
        lockfiles: ask.lockfiles || shown,
    };
    DiffParser::new(patch_caps(shown), keep)
}

/// Parses a complete Git patch with the same limits as a live worktree diff.
pub fn parse_git_patch(ask: &DiffAsk, text: &str) -> WorkDiff {
    let mut parser = parser(ask);

    for line in text.lines() {
        parser.line(line);
    }

    let parsed = parser.finish();
    WorkDiff {
        root: ask.root.clone(),
        base: ask.base.clone(),
        merge_base: ask.base.clone(),
        working_tree: false,
        files: parsed.files,
        additions: parsed.additions,
        deletions: parsed.deletions,
        more: parsed.more,
    }
}
