//! Git worktree discovery, active-worktree resolution from session transcripts,
//! and local/remote file tree flattening.

use crate::state::{ChatEntry, ChatEntryKind, RemoteFileEntry, WorktreeSummary};
use beep_proto::{MAX_TREE_DEPTH, WorkFolder, WorkTree};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    path::{Component, Path, PathBuf},
    process::Command,
};

/// Abbreviated commit SHA length matching `beep-node` worktree summaries.
const SHORT_HEAD_LEN: usize = 7;

/// Maximum entries returned by a local fallback file tree walk.
const MAX_LOCAL_FILE_ENTRIES: usize = 2_000;

/// Heavy build and metadata directories skipped during local fallback file tree walks.
const SKIPPED_LOCAL_DIRS: &[&str] = &[".git", "target", "node_modules", ".worktrees", ".firecrawl"];

/// Tokens after which the next shell argument typically names a working directory.
const DIR_FLAG_TOKENS: &[&str] = &[
    "cd",
    "pushd",
    "-C",
    "--cwd",
    "--directory",
    "--work-tree",
    "--prefix",
];

/// Resolves which repository worktree a session's Changes and Files tabs should inspect.
///
/// Priority order:
/// 1. `manual_pick` when it matches a listed worktree (or is non-empty when `worktrees` is empty).
/// 2. Most recent transcript mention (scanning `entries` in reverse across tool labels/details and
///    markdown) of a linked worktree in `worktrees`, with the longest path match winning.
/// 3. Listed worktree whose `branch` matches `known_branch` (preferring linked worktrees before
///    checking `created` so a parent checkout's `main` branch never hides a session-created worktree).
/// 4. Listed worktree with `created == true`.
/// 5. `cwd.to_path_buf()`.
pub fn resolve_active_worktree(
    cwd: &Path,
    known_branch: Option<&str>,
    worktrees: &[WorktreeSummary],
    entries: &[ChatEntry],
    manual_pick: Option<&Path>,
) -> PathBuf {
    if let Some(pick) = manual_pick
        && !pick.as_os_str().is_empty()
    {
        if worktrees.is_empty() {
            return pick.to_path_buf();
        }
        if let Some(matched) = find_matching_worktree(pick, cwd, worktrees) {
            return matched;
        }
    }

    if !worktrees.is_empty() {
        for entry in entries.iter().rev() {
            if let ChatEntryKind::Assistant { tools, .. } = &entry.kind {
                for step in tools.iter().rev() {
                    let combined = match step.detail.as_deref() {
                        Some(detail) if !detail.is_empty() => {
                            format!("{}\n{detail}", step.label)
                        }
                        _ => step.label.clone(),
                    };
                    if let Some(found) = find_linked_worktree_in_text(&combined, cwd, worktrees) {
                        return found;
                    }
                }
            }

            if !entry.markdown.is_empty()
                && let Some(found) = find_linked_worktree_in_text(&entry.markdown, cwd, worktrees)
            {
                return found;
            }
        }
    }

    let normalized_branch = known_branch
        .map(str::trim)
        .map(|b| b.strip_prefix("refs/heads/").unwrap_or(b))
        .filter(|b| !b.is_empty() && *b != "HEAD");

    if let Some(branch) = normalized_branch
        && let Some(wt) = worktrees.iter().find(|wt| {
            is_eligible_linked_worktree(wt, cwd, worktrees) && wt.branch.as_deref() == Some(branch)
        })
    {
        return wt.path.clone();
    }

    if let Some(wt) = worktrees
        .iter()
        .find(|wt| wt.created && !is_parent_repo_root(wt, cwd, worktrees))
    {
        return wt.path.clone();
    }

    if let Some(branch) = normalized_branch
        && let Some(wt) = worktrees.iter().find(|wt| {
            !is_parent_repo_root(wt, cwd, worktrees) && wt.branch.as_deref() == Some(branch)
        })
    {
        return if wt.own {
            cwd.to_path_buf()
        } else {
            wt.path.clone()
        };
    }

    cwd.to_path_buf()
}

/// Lists git worktrees for `cwd` locally via `git -C <dir> worktree list --porcelain` off the
/// async runtime worker pool. Returns an empty vector if `cwd` is not inside a git repository.
pub async fn list_local_worktrees(cwd: &Path) -> Vec<WorktreeSummary> {
    let target = cwd.to_path_buf();
    tokio::task::spawn_blocking(move || list_local_worktrees_sync(&target))
        .await
        .unwrap_or_default()
}

/// Parses `git worktree list --porcelain` output into [`WorktreeSummary`] records (excluding bare
/// repositories), preserving Git's order (main checkout first).
pub fn parse_worktree_porcelain(text: &str) -> Vec<WorktreeSummary> {
    let mut found = Vec::new();
    let mut current: Option<(WorktreeSummary, bool)> = None;

    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            if let Some((wt, bare)) = current.take()
                && !bare
                && !wt.path.as_os_str().is_empty()
            {
                found.push(wt);
            }
            continue;
        }

        if let Some(path) = line.strip_prefix("worktree ") {
            if let Some((wt, bare)) = current.take()
                && !bare
                && !wt.path.as_os_str().is_empty()
            {
                found.push(wt);
            }
            current = Some((
                WorktreeSummary {
                    path: PathBuf::from(path),
                    branch: None,
                    head: String::new(),
                    own: false,
                    created: false,
                },
                false,
            ));
            continue;
        }

        let Some((wt, bare)) = current.as_mut() else {
            continue;
        };

        if let Some(head) = line.strip_prefix("HEAD ") {
            wt.head = head.chars().take(SHORT_HEAD_LEN).collect();
        } else if let Some(branch) = line.strip_prefix("branch ") {
            let short = branch.strip_prefix("refs/heads/").unwrap_or(branch);
            wt.branch = Some(short.to_owned());
        } else if line == "detached" {
            wt.branch = None;
        } else if line == "bare" {
            *bare = true;
        }
    }

    if let Some((wt, bare)) = current
        && !bare
        && !wt.path.as_os_str().is_empty()
    {
        found.push(wt);
    }

    found
}

/// True when `a` and `b` refer to the same normalized path string (ignoring trailing slashes
/// and macOS `/private/var` or `/private/tmp` symlink prefixes).
pub(crate) fn paths_match(a: &Path, b: &Path) -> bool {
    canonical_comparable_str(&a.to_string_lossy()) == canonical_comparable_str(&b.to_string_lossy())
}

fn canonical_comparable_str(raw: &str) -> String {
    let norm = normalize_path_str(raw);
    if let Some(rest) = norm.strip_prefix("/private/var/") {
        format!("/var/{rest}")
    } else if norm == "/private/var" {
        "/var".to_owned()
    } else if let Some(rest) = norm.strip_prefix("/private/tmp/") {
        format!("/tmp/{rest}")
    } else if norm == "/private/tmp" {
        "/tmp".to_owned()
    } else {
        norm
    }
}

/// Flattens a `beep_proto::WorkTree` into depth-first pre-order [`RemoteFileEntry`] items
/// (directories before files at each level).
pub(crate) fn flatten_work_tree(tree: &WorkTree) -> Vec<RemoteFileEntry> {
    if tree.folders.is_empty() {
        return Vec::new();
    }

    let by_path: HashMap<&str, &WorkFolder> = tree
        .folders
        .iter()
        .map(|folder| (folder.path.as_str(), folder))
        .collect();

    let start = if by_path.contains_key("") {
        ""
    } else {
        tree.folders[0].path.as_str()
    };

    let mut out = Vec::new();
    let mut visited = HashSet::new();
    visited.insert(start.to_owned());
    visit_work_folder(start, &by_path, &mut visited, &mut out);
    out
}

fn visit_work_folder(
    folder_path: &str,
    by_path: &HashMap<&str, &WorkFolder>,
    visited: &mut HashSet<String>,
    out: &mut Vec<RemoteFileEntry>,
) {
    let Some(folder) = by_path.get(folder_path) else {
        return;
    };

    for entry in &folder.entries {
        if entry.name.is_empty() || entry.name == ".git" {
            continue;
        }
        let rel = if folder.path.is_empty() {
            entry.name.clone()
        } else {
            format!("{}/{}", folder.path, entry.name)
        };
        out.push(RemoteFileEntry {
            path: rel.clone(),
            is_dir: entry.folder,
        });
        if entry.folder && visited.insert(rel.clone()) {
            visit_work_folder(&rel, by_path, visited, out);
        }
    }
}

/// Walks a local directory `root` off the async worker pool in depth-first pre-order, skipping
/// heavy build/VCS directories and bounding total entries.
pub(crate) async fn walk_local_files(root: &Path) -> Vec<RemoteFileEntry> {
    let root_buf = root.to_path_buf();
    tokio::task::spawn_blocking(move || walk_local_files_sync(&root_buf))
        .await
        .unwrap_or_default()
}

fn walk_local_files_sync(root: &Path) -> Vec<RemoteFileEntry> {
    if !root.is_dir() {
        return Vec::new();
    }
    let mut out = Vec::new();
    walk_local_dir(root, "", 1, &mut out);
    out
}

fn walk_local_dir(dir: &Path, prefix: &str, depth: u32, out: &mut Vec<RemoteFileEntry>) {
    if out.len() >= MAX_LOCAL_FILE_ENTRIES || depth > MAX_TREE_DEPTH {
        return;
    }

    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };

    let mut items: Vec<(String, PathBuf, bool)> = Vec::new();
    for entry in read_dir.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.is_empty() || name == ".git" {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let is_dir = file_type.is_dir();
        if is_dir && SKIPPED_LOCAL_DIRS.contains(&name.as_str()) {
            continue;
        }
        items.push((name, entry.path(), is_dir));
    }

    items.sort_by(
        |(name_a, _, dir_a), (name_b, _, dir_b)| match (dir_a, dir_b) {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            _ => name_a
                .to_ascii_lowercase()
                .cmp(&name_b.to_ascii_lowercase())
                .then_with(|| name_a.cmp(name_b)),
        },
    );

    for (name, full_path, is_dir) in items {
        if out.len() >= MAX_LOCAL_FILE_ENTRIES {
            break;
        }
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        out.push(RemoteFileEntry {
            path: rel.clone(),
            is_dir,
        });
        if is_dir && depth < MAX_TREE_DEPTH {
            walk_local_dir(&full_path, &rel, depth + 1, out);
        }
    }
}

fn list_local_worktrees_sync(cwd: &Path) -> Vec<WorktreeSummary> {
    let query_dir = if cwd.exists() {
        cwd.to_path_buf()
    } else if let Some(checkout) = checkout_of_gone(cwd) {
        checkout
    } else {
        return Vec::new();
    };

    let Ok(out) = Command::new("git")
        .arg("-C")
        .arg(&query_dir)
        .args(["worktree", "list", "--porcelain"])
        .output()
    else {
        return Vec::new();
    };

    if !out.status.success() {
        return Vec::new();
    }

    let text = String::from_utf8_lossy(&out.stdout);
    let mut trees = parse_worktree_porcelain(&text);
    trees.retain(|wt| wt.path.is_dir());

    let canon_query = std::fs::canonicalize(&query_dir).unwrap_or(query_dir);
    let own_idx = trees
        .iter()
        .enumerate()
        .filter_map(|(idx, wt)| {
            let canon_wt = std::fs::canonicalize(&wt.path).unwrap_or_else(|_| wt.path.clone());
            canon_query
                .starts_with(&canon_wt)
                .then_some((idx, canon_wt.as_os_str().len()))
        })
        .max_by_key(|(_, len)| *len)
        .map(|(idx, _)| idx);

    if let Some(idx) = own_idx
        && let Some(wt) = trees.get_mut(idx)
    {
        wt.own = true;
    }

    trees
}

fn checkout_of_gone(folder: &Path) -> Option<PathBuf> {
    let parts: Vec<_> = folder.components().collect();
    let is_named =
        |at: usize, name: &str| parts.get(at).is_some_and(|part| part.as_os_str() == name);
    let split_at = (0..parts.len()).find(|&at| {
        (is_named(at, ".worktrees") && parts.len() > at + 1)
            || (is_named(at, ".claude") && is_named(at + 1, "worktrees") && parts.len() > at + 2)
    })?;
    let checkout: PathBuf = parts[..split_at].iter().collect();
    (checkout.parent().is_some() && checkout.join(".git").exists()).then_some(checkout)
}

fn find_matching_worktree(
    pick: &Path,
    cwd: &Path,
    worktrees: &[WorktreeSummary],
) -> Option<PathBuf> {
    for wt in worktrees {
        if paths_match(&wt.path, pick) {
            return Some(wt.path.clone());
        }
        if wt.own && paths_match(cwd, pick) {
            return Some(cwd.to_path_buf());
        }
    }

    None
}

fn is_own_worktree(wt: &WorktreeSummary, cwd: &Path) -> bool {
    wt.own || paths_match(&wt.path, cwd)
}

fn is_linked_worktree_path(path: &Path) -> bool {
    let norm = normalize_path_str(&path.to_string_lossy());
    nested_worktree_tail(&norm).is_some()
}

fn is_parent_checkout_of(parent: &Path, child: &Path) -> bool {
    let parent_norm = canonical_comparable_str(&parent.to_string_lossy());
    let child_norm = canonical_comparable_str(&child.to_string_lossy());
    child_norm.len() > parent_norm.len() && path_is_within_norm(&child_norm, &parent_norm)
}

fn is_parent_repo_root(wt: &WorktreeSummary, cwd: &Path, worktrees: &[WorktreeSummary]) -> bool {
    if is_linked_worktree_path(&wt.path) {
        return false;
    }
    if is_linked_worktree_path(cwd) && is_parent_checkout_of(&wt.path, cwd) {
        return true;
    }
    worktrees.iter().any(|other| {
        is_linked_worktree_path(&other.path) && is_parent_checkout_of(&wt.path, &other.path)
    })
}

fn is_eligible_linked_worktree(
    wt: &WorktreeSummary,
    cwd: &Path,
    worktrees: &[WorktreeSummary],
) -> bool {
    if is_linked_worktree_path(&wt.path) {
        return true;
    }
    !is_own_worktree(wt, cwd) && !is_parent_repo_root(wt, cwd, worktrees)
}

#[derive(Clone, Copy)]
struct MentionMatch {
    start: usize,
    end: usize,
    wt_len: usize,
    wt_idx: usize,
}

fn continues_into_nested_worktrees(after: &str) -> bool {
    after == "/.worktrees"
        || after.starts_with("/.worktrees/")
        || after == "/.claude/worktrees"
        || after.starts_with("/.claude/worktrees/")
}

fn find_linked_worktree_in_text(
    text: &str,
    cwd: &Path,
    worktrees: &[WorktreeSummary],
) -> Option<PathBuf> {
    if !worktrees
        .iter()
        .any(|wt| is_eligible_linked_worktree(wt, cwd, worktrees))
    {
        return None;
    }

    let mut own_roots = Vec::new();
    let cwd_norm = normalize_path_str(&cwd.to_string_lossy());
    if !cwd_norm.is_empty() && cwd_norm != "/" {
        own_roots.push(cwd_norm);
    }
    for wt in worktrees.iter().filter(|wt| wt.own) {
        let own_norm = normalize_path_str(&wt.path.to_string_lossy());
        if !own_norm.is_empty() && own_norm != "/" && !own_roots.contains(&own_norm) {
            own_roots.push(own_norm);
        }
    }

    let mut repo_roots = own_roots.clone();
    for wt in worktrees {
        if is_parent_repo_root(wt, cwd, worktrees) {
            let root_norm = normalize_path_str(&wt.path.to_string_lossy());
            if !root_norm.is_empty() && root_norm != "/" && !repo_roots.contains(&root_norm) {
                repo_roots.push(root_norm);
            }
        }
    }

    // Match across ALL listed worktrees (including `own` and parent checkouts) first so that at
    // every mention offset the longest matching worktree path shadows any shorter parent prefix.
    let mut raw_matches: Vec<MentionMatch> = Vec::new();

    for (idx, wt) in worktrees.iter().enumerate() {
        let wt_norm = normalize_path_str(&wt.path.to_string_lossy());
        if wt_norm.is_empty() || wt_norm == "/" {
            continue;
        }
        let wt_len = wt_norm.len();
        let wt_is_linked = is_linked_worktree_path(&wt.path);

        let mut needles: Vec<String> = vec![wt_norm.clone()];
        if !is_own_worktree(wt, cwd) {
            for base in &own_roots {
                if let Some(rest) = wt_norm
                    .strip_prefix(base.as_str())
                    .and_then(|s| s.strip_prefix('/'))
                    && !rest.is_empty()
                    && !needles.iter().any(|n| n == rest)
                {
                    needles.push(rest.to_owned());
                }
            }
        }
        if let Some(nested_rel) = nested_worktree_tail(&wt_norm)
            && !needles.iter().any(|n| n == nested_rel)
        {
            needles.push(nested_rel.to_owned());
        }

        for needle in &needles {
            for (start, end) in find_path_needle_spans(text, needle) {
                if !wt_is_linked && continues_into_nested_worktrees(&text[end..]) {
                    continue;
                }
                raw_matches.push(MentionMatch {
                    start,
                    end,
                    wt_len,
                    wt_idx: idx,
                });
            }
        }
    }

    // Also resolve tokenized paths (such as `../sibling-wt/src/lib.rs` or `cd ../sibling-wt`)
    // against `cwd` and `own` roots so relative paths with `..` match non-nested linked worktrees.
    let mut prev_token = "";
    for (offset, raw_token) in iter_word_tokens(text) {
        let token_end = offset + raw_token.len();
        let cleaned = clean_path_token(raw_token);
        let dir_hint = DIR_FLAG_TOKENS.contains(&prev_token);
        prev_token = raw_token;

        if cleaned.is_empty() || cleaned.starts_with('-') || cleaned.starts_with('~') {
            continue;
        }
        if cleaned.contains("://") && !cleaned.starts_with("file://") {
            continue;
        }
        let path_part = cleaned.strip_prefix("file://").unwrap_or(cleaned);
        if !path_part.starts_with('/') && !dir_hint && !path_part.contains('/') {
            continue;
        }

        if path_part.starts_with('/') {
            let resolved = lexically_normalize_posix(path_part);
            if let Some((wt_idx, wt_len)) = longest_worktree_containing(&resolved, cwd, worktrees) {
                if !is_linked_worktree_path(&worktrees[wt_idx].path)
                    && nested_worktree_tail(&resolved).is_some()
                {
                    continue;
                }
                raw_matches.push(MentionMatch {
                    start: offset,
                    end: token_end,
                    wt_len,
                    wt_idx,
                });
            }
            continue;
        }

        let has_parent_hop = path_part == ".."
            || path_part.starts_with("../")
            || path_part.contains("/../")
            || path_part.ends_with("/..");
        let has_wt_marker = path_part == ".worktrees"
            || path_part.starts_with(".worktrees/")
            || path_part == ".claude/worktrees"
            || path_part.starts_with(".claude/worktrees/")
            || nested_worktree_tail(path_part).is_some();

        let bases = if has_wt_marker {
            &repo_roots
        } else {
            &own_roots
        };
        if bases.is_empty() {
            continue;
        }

        for base in bases {
            let resolved = lexically_normalize_posix(&format!("{base}/{path_part}"));
            if let Some((wt_idx, wt_len)) = longest_worktree_containing(&resolved, cwd, worktrees) {
                if !is_linked_worktree_path(&worktrees[wt_idx].path)
                    && nested_worktree_tail(&resolved).is_some()
                {
                    continue;
                }
                if wt_len > base.len() || has_parent_hop || has_wt_marker {
                    raw_matches.push(MentionMatch {
                        start: offset,
                        end: token_end,
                        wt_len,
                        wt_idx,
                    });
                }
            }
        }
    }

    if raw_matches.is_empty() {
        return None;
    }

    // Order by start ascending, then longer span first, then longer worktree path first so
    // enclosing or longer worktree matches at the same mention eliminate shorter prefix matches.
    raw_matches.sort_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then_with(|| b.end.cmp(&a.end))
            .then_with(|| b.wt_len.cmp(&a.wt_len))
            .then_with(|| a.wt_idx.cmp(&b.wt_idx))
    });

    let mut active: Vec<MentionMatch> = Vec::new();
    let mut resolved_mentions: Vec<MentionMatch> = Vec::new();

    for m in raw_matches {
        active.retain(|prev| prev.end >= m.start);
        let shadowed = active.iter().any(|prev| {
            let same_start_longer = prev.start == m.start && prev.wt_len > m.wt_len;
            let encloses = prev.start <= m.start
                && m.end <= prev.end
                && (prev.wt_len > m.wt_len
                    || (prev.wt_len == m.wt_len && (prev.end - prev.start) >= (m.end - m.start)));
            same_start_longer || encloses
        });
        if !shadowed {
            active.push(m);
            resolved_mentions.push(m);
        }
    }

    resolved_mentions
        .into_iter()
        .filter(|m| is_eligible_linked_worktree(&worktrees[m.wt_idx], cwd, worktrees))
        .max_by(|a, b| a.start.cmp(&b.start).then_with(|| a.wt_len.cmp(&b.wt_len)))
        .map(|m| worktrees[m.wt_idx].path.clone())
}

fn nested_worktree_tail(wt_norm: &str) -> Option<&str> {
    for marker in ["/.worktrees/", "/.claude/worktrees/"] {
        if let Some(pos) = wt_norm.rfind(marker) {
            let tail = &wt_norm[pos + 1..];
            let after_marker = &wt_norm[pos + marker.len()..];
            if !after_marker.is_empty() {
                return Some(tail);
            }
        }
    }
    for rel_marker in [".worktrees/", ".claude/worktrees/"] {
        if let Some(after) = wt_norm.strip_prefix(rel_marker)
            && !after.is_empty()
        {
            return Some(wt_norm);
        }
    }
    None
}

fn find_path_needle_spans(text: &str, needle: &str) -> Vec<(usize, usize)> {
    if needle.is_empty() {
        return Vec::new();
    }

    let mut spans = Vec::new();
    let mut search_from = 0usize;
    let absolute_needle = needle.starts_with('/');
    let allow_slash_prefix =
        needle.starts_with(".worktrees/") || needle.starts_with(".claude/worktrees/");

    while let Some(rel_pos) = text[search_from..].find(needle) {
        let start = search_from + rel_pos;
        let end = start + needle.len();

        let left_ok = if start == 0 {
            true
        } else {
            let before = &text[..start];
            let prev = before.chars().next_back().unwrap_or(' ');
            if absolute_needle {
                before.ends_with("file://") || is_left_delimiter(prev)
            } else if allow_slash_prefix {
                prev == '/' || is_left_delimiter(prev)
            } else {
                is_left_delimiter(prev)
            }
        };

        let right_ok = if end == text.len() {
            true
        } else {
            let after = &text[end..];
            let next = after.chars().next().unwrap_or(' ');
            next == '/'
                || next == '\\'
                || is_right_delimiter(next)
                || (next == '.'
                    && after[1..]
                        .chars()
                        .next()
                        .is_none_or(|ch| ch.is_whitespace() || is_right_delimiter(ch)))
        };

        if left_ok && right_ok {
            spans.push((start, end));
        }

        search_from = start + 1;
        while search_from < text.len() && !text.is_char_boundary(search_from) {
            search_from += 1;
        }
    }

    spans
}

fn is_left_delimiter(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '"' | '\'' | '`' | '(' | '[' | '{' | '<' | '=' | ':' | ',' | ';' | '|' | '&'
        )
}

fn is_right_delimiter(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '"' | '\'' | '`' | ')' | ']' | '}' | '>' | ':' | '#' | '?' | ',' | ';' | '|' | '&'
        )
}

fn iter_word_tokens(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut token_start: Option<usize> = None;

    for (idx, ch) in text.char_indices() {
        let is_sep = ch.is_whitespace()
            || matches!(
                ch,
                '"' | '\''
                    | '`'
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '<'
                    | '>'
                    | ';'
                    | '|'
                    | '&'
                    | ','
            );
        if is_sep {
            if let Some(start) = token_start.take() {
                out.push((start, &text[start..idx]));
            }
        } else if token_start.is_none() {
            token_start = Some(idx);
        }
    }

    if let Some(start) = token_start {
        out.push((start, &text[start..]));
    }

    out
}

fn clean_path_token(raw: &str) -> &str {
    let mut s = raw.trim_matches(|c: char| matches!(c, '"' | '\'' | '`'));
    if let Some((before_hash, _)) = s.split_once('#') {
        s = before_hash;
    }
    // Strip trailing `:line` or `:line:col` suffixes (preserving `file://`).
    while let Some((head, tail)) = s.rsplit_once(':') {
        if !head.is_empty()
            && !head.ends_with("file")
            && !tail.is_empty()
            && tail.chars().all(|c| c.is_ascii_digit() || c == '-')
        {
            s = head;
        } else {
            break;
        }
    }
    s = s.trim_end_matches(['.', ':', ';']);
    s
}

fn longest_worktree_containing(
    path_norm: &str,
    cwd: &Path,
    worktrees: &[WorktreeSummary],
) -> Option<(usize, usize)> {
    let cwd_norm = normalize_path_str(&cwd.to_string_lossy());
    let mut best: Option<(usize, usize)> = None;

    for (idx, wt) in worktrees.iter().enumerate() {
        let wt_norm = normalize_path_str(&wt.path.to_string_lossy());
        if path_is_within_norm(path_norm, &wt_norm)
            && best.is_none_or(|(_, len)| wt_norm.len() > len)
        {
            best = Some((idx, wt_norm.len()));
        }
        if wt.own
            && path_is_within_norm(path_norm, &cwd_norm)
            && best.is_none_or(|(_, len)| cwd_norm.len() > len)
        {
            best = Some((idx, cwd_norm.len()));
        }
    }

    best
}

pub(crate) fn normalize_path_str(raw: &str) -> String {
    let slashed = raw.trim().replace('\\', "/");
    let trimmed = slashed.trim_end_matches('/');
    if trimmed.is_empty() && slashed.starts_with('/') {
        "/".to_owned()
    } else {
        trimmed.to_owned()
    }
}

pub(crate) fn path_is_within_norm(path: &str, root: &str) -> bool {
    !root.is_empty()
        && root != "/"
        && (path == root
            || path
                .strip_prefix(root)
                .is_some_and(|rest| rest.starts_with('/')))
}

fn lexically_normalize_posix(raw: &str) -> String {
    let normalized = raw.replace('\\', "/");
    let is_abs = normalized.starts_with('/');
    let mut stack: Vec<&str> = Vec::new();

    for part in Path::new(&normalized).components() {
        match part {
            Component::RootDir | Component::CurDir => {}
            Component::ParentDir => {
                let _ = stack.pop();
            }
            Component::Normal(seg) => {
                if let Some(s) = seg.to_str()
                    && !s.is_empty()
                {
                    stack.push(s);
                }
            }
            Component::Prefix(_) => {}
        }
    }

    if is_abs {
        format!("/{}", stack.join("/"))
    } else {
        stack.join("/")
    }
}
