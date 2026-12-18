//! Native project file explorer panel (`FileTreePane`) and bounded directory scanner.
//!
//! Scans project trees without polling or file watchers, skipping heavy build and VCS
//! directories (`.git`, `target`, `node_modules`, `.worktrees`, `.firecrawl`) by default
//! (with a live `Show ignored` toggle) and capping results to `DEFAULT_MAX_FILE_ENTRIES` (`500`)
//! so huge repositories open immediately.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use beep_app::RemoteFileEntry;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, VirtualListScrollHandle, v_virtual_list};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, ElementId, Entity, EventEmitter,
    FocusHandle, Focusable as _, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ParentElement as _, Pixels, Point, Render,
    ScrollStrategy, SharedString, Size, StatefulInteractiveElement as _, Styled as _, Subscription,
    Task, Window, div, point, px, rgb, size,
};

use crate::icons::{self, UiGlyph};
use crate::theme::{BeepPalette, RADIUS_SM, mono_font, sans_font};

/// Default entry cap for project file scans so monorepos stay instant.
pub const DEFAULT_MAX_FILE_ENTRIES: usize = 500;

/// Compact filter bar height inside the Files tab.
pub const FILE_TREE_TOOLBAR_HEIGHT_PX: f32 = 42.0;

/// Compact single-line height for each file or directory row (`25px`).
pub const FILE_TREE_ROW_HEIGHT_PX: f32 = 25.0;

/// Safety bound on raw directory entries inspected in a single folder.
const MAX_RAW_DIRENTS_PER_DIR: usize = 4_096;

/// Directory and worktree metadata names skipped during default project scans.
pub const IGNORED_DIR_NAMES: &[&str] =
    &[".git", "target", "node_modules", ".worktrees", ".firecrawl"];

/// Events emitted by [`FileTreePane`] to the parent workspace.
#[derive(Debug, Clone, PartialEq)]
pub enum FileTreeEvent {
    /// User clicked or activated a file row to open in the appropriate native GPUI viewer or code pane.
    OpenFile(PathBuf),
    /// User clicked the refresh button to reload the active worktree tree.
    Refresh,
    /// User closed the pane.
    Close,
    /// User requested a dedicated preview for a relative file path.
    PreviewFile(String),
    /// User requested mentioning one or more relative paths in the chat composer.
    MentionPaths(Vec<String>),
    /// User requested copying absolute or relative path strings to the system clipboard.
    CopyPath { paths: Vec<String>, relative: bool },
    /// User requested creating a new file inside `dir_rel` (`""` for the root folder).
    RequestNewFile { dir_rel: String },
    /// User requested creating a new folder inside `dir_rel` (`""` for the root folder).
    RequestNewFolder { dir_rel: String },
    /// User requested renaming a single relative path.
    RequestRename { path: String },
    /// User requested deleting one or more relative paths permanently.
    RequestDelete { paths: Vec<String> },
    /// User pasted copied or cut relative `paths` into `dest_dir_rel` (`""` for the root folder).
    PasteFiles {
        paths: Vec<String>,
        dest_dir_rel: String,
        cut: bool,
    },
    /// User requested revealing a local path in the OS file manager.
    RevealLocal(String),
    /// User requested opening a local path in its default external OS application.
    OpenExternalLocal(String),
    /// User right-clicked a row (`target_path = Some(rel_path)`) or empty tree space (`None`).
    ContextMenuRequested {
        target_path: Option<String>,
        target_is_dir: bool,
        selected_paths: Vec<String>,
        position: Point<Pixels>,
    },
}

/// Active cut/copy file clipboard scoped to a specific project root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileClipboard {
    pub root: Option<PathBuf>,
    pub paths: Vec<String>,
    pub cut: bool,
}

/// Kind of filesystem entry represented by a [`FileNode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileNodeKind {
    Directory,
    File,
}

/// Native GPUI viewer category classified from a file's extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileViewerKind {
    Pdf,
    Model3d,
    Svg,
    Html,
    Code,
}

impl FileViewerKind {
    /// Classifies `path` so clicking a file routes directly to `PdfPreviewPane`,
    /// `Viewer3dPane`, `SvgPreviewPane`, `LazyHtmlPreview`, or code view.
    pub fn for_path(path: &Path) -> Self {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);

        match ext.as_deref() {
            Some("pdf") => Self::Pdf,
            Some("glb" | "gltf" | "obj" | "stl") => Self::Model3d,
            Some("svg") => Self::Svg,
            Some("html" | "htm") => Self::Html,
            _ => Self::Code,
        }
    }

    /// True when Beep renders this file in a dedicated rich preview pane.
    pub const fn is_rich_preview(self) -> bool {
        matches!(self, Self::Pdf | Self::Model3d | Self::Svg | Self::Html)
    }
}

/// One scanned directory or file entry in depth-first pre-order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileNode {
    pub name: String,
    pub path: PathBuf,
    pub rel_path: String,
    pub kind: FileNodeKind,
    pub depth: usize,
    pub badge: Option<&'static str>,
}

impl FileNode {
    /// True when this node represents a directory.
    pub const fn is_dir(&self) -> bool {
        matches!(self.kind, FileNodeKind::Directory)
    }

    /// True when this node represents a file.
    pub const fn is_file(&self) -> bool {
        matches!(self.kind, FileNodeKind::File)
    }

    /// Target viewer category for this entry.
    pub fn viewer_kind(&self) -> FileViewerKind {
        FileViewerKind::for_path(&self.path)
    }
}

/// Returns a short uppercase extension or filename badge (`PDF`, `3D`, `SVG`, `HTML`, `RS`, etc.).
pub fn extension_badge(path: &Path) -> Option<&'static str> {
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        let lower = ext.to_ascii_lowercase();
        let badge = match lower.as_str() {
            "pdf" => "PDF",
            "glb" | "gltf" | "obj" | "stl" => "3D",
            "svg" => "SVG",
            "html" | "htm" => "HTML",
            "rs" => "RS",
            "toml" => "TOML",
            "json" | "jsonl" => "JSON",
            "md" | "mdx" => "MD",
            "ts" | "tsx" => "TS",
            "js" | "jsx" | "mjs" | "cjs" => "JS",
            "css" => "CSS",
            "py" => "PY",
            "sh" | "bash" | "zsh" => "SH",
            "yml" | "yaml" => "YAML",
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "ico" => "IMG",
            "mp4" | "mov" | "webm" => "VID",
            "mp3" | "wav" | "ogg" | "flac" => "AUD",
            "lock" => "LOCK",
            "sql" => "SQL",
            "wgsl" | "glsl" => "GPU",
            _ => return None,
        };
        return Some(badge);
    }

    let name = path.file_name().and_then(|n| n.to_str())?;
    if name.eq_ignore_ascii_case("justfile") {
        Some("JUST")
    } else if name.eq_ignore_ascii_case("dockerfile") {
        Some("DOCKER")
    } else if name.eq_ignore_ascii_case("makefile") {
        Some("MAKE")
    } else {
        None
    }
}

/// Returns `true` when an entry name belongs to the skipped VCS/build directory set.
pub fn is_ignored_dir_name(name: &str) -> bool {
    IGNORED_DIR_NAMES
        .iter()
        .any(|ignored| name.eq_ignore_ascii_case(ignored))
}

/// Scans `root` up to `max_entries` entries, skipping `.git`, `target`, `node_modules`,
/// `.worktrees`, and `.firecrawl`, and ordering directories before alphabetical files
/// at every directory level.
pub fn scan_project_files(root: &Path, max_entries: usize) -> Vec<FileNode> {
    scan_project_files_inner(root, max_entries, false).0
}

/// Scans `root` up to `max_entries`, optionally including ignored build/vendor directories
/// (while always skipping `.git` VCS metadata).
pub fn scan_project_files_with_ignored(
    root: &Path,
    max_entries: usize,
    show_ignored: bool,
) -> Vec<FileNode> {
    scan_project_files_inner(root, max_entries, show_ignored).0
}

/// Converts flat [`RemoteFileEntry`] paths for `root` into depth-first pre-order [`FileNode`]
/// records (directories first, then alphabetical files at every level), honoring `show_ignored`
/// and capping total nodes at `max_entries`.
pub fn remote_entries_to_file_nodes(
    root: &Path,
    entries: &[RemoteFileEntry],
    max_entries: usize,
    show_ignored: bool,
) -> Vec<FileNode> {
    remote_entries_to_file_nodes_inner(root, entries, max_entries, show_ignored).0
}

struct RemoteTrieNode {
    name: String,
    rel_path: String,
    is_dir: bool,
    children: Vec<usize>,
    child_by_name: HashMap<String, usize>,
}

fn remote_entries_to_file_nodes_inner(
    root: &Path,
    entries: &[RemoteFileEntry],
    max_entries: usize,
    show_ignored: bool,
) -> (Vec<FileNode>, bool) {
    if entries.is_empty() {
        return (Vec::new(), false);
    }

    let mut trie = vec![RemoteTrieNode {
        name: String::new(),
        rel_path: String::new(),
        is_dir: true,
        children: Vec::new(),
        child_by_name: HashMap::new(),
    }];

    for entry in entries {
        let normalized = entry.path.replace('\\', "/");
        let segments: Vec<&str> = normalized
            .split('/')
            .filter(|seg| !seg.is_empty() && *seg != ".")
            .collect();
        if segments.is_empty() || segments.contains(&"..") {
            continue;
        }

        if segments.iter().any(|seg| seg.eq_ignore_ascii_case(".git")) {
            continue;
        }

        if !show_ignored {
            let ancestor_ignored = segments[..segments.len() - 1]
                .iter()
                .any(|seg| is_ignored_dir_name(seg));
            let leaf_ignored = entry.is_dir && is_ignored_dir_name(segments[segments.len() - 1]);
            if ancestor_ignored || leaf_ignored {
                continue;
            }
        }

        let mut cur = 0usize;
        for (idx, seg) in segments.iter().enumerate() {
            let is_last = idx + 1 == segments.len();
            let seg_is_dir = !is_last || entry.is_dir;

            if let Some(&existing_idx) = trie[cur].child_by_name.get(*seg) {
                if seg_is_dir {
                    trie[existing_idx].is_dir = true;
                }
                cur = existing_idx;
            } else {
                let rel_path = if trie[cur].rel_path.is_empty() {
                    (*seg).to_owned()
                } else {
                    format!("{}/{seg}", trie[cur].rel_path)
                };
                let next_idx = trie.len();
                trie.push(RemoteTrieNode {
                    name: (*seg).to_owned(),
                    rel_path,
                    is_dir: seg_is_dir,
                    children: Vec::new(),
                    child_by_name: HashMap::new(),
                });
                trie[cur].child_by_name.insert((*seg).to_owned(), next_idx);
                trie[cur].children.push(next_idx);
                cur = next_idx;
            }
        }
    }

    if max_entries == 0 {
        return (Vec::new(), !trie[0].children.is_empty());
    }

    for idx in 0..trie.len() {
        if !trie[idx].children.is_empty() {
            trie[idx].is_dir = true;
            let mut kids = std::mem::take(&mut trie[idx].children);
            kids.sort_by(|&a, &b| {
                (!trie[a].is_dir)
                    .cmp(&(!trie[b].is_dir))
                    .then_with(|| cmp_alphabetical(&trie[a].name, &trie[b].name))
            });
            trie[idx].children = kids;
        }
    }

    let mut arena: Vec<ArenaNode> =
        Vec::with_capacity(trie.len().saturating_sub(1).min(max_entries));
    let mut root_children: Vec<usize> = Vec::new();
    let mut queue: VecDeque<(usize, Option<usize>, usize)> = VecDeque::new();
    let mut truncated = false;

    queue.push_back((0, None, 0));

    while let Some((trie_idx, parent_arena_idx, child_depth)) = queue.pop_front() {
        let children = &trie[trie_idx].children;
        if arena.len() >= max_entries {
            if !children.is_empty() {
                truncated = true;
                break;
            }
            continue;
        }

        for &child_trie_idx in children {
            if arena.len() >= max_entries {
                truncated = true;
                break;
            }

            let child = &trie[child_trie_idx];
            let full_path = root.join(&child.rel_path);
            let kind = if child.is_dir {
                FileNodeKind::Directory
            } else {
                FileNodeKind::File
            };
            let badge = if child.is_dir {
                None
            } else {
                extension_badge(&full_path)
            };

            let arena_idx = arena.len();
            arena.push(ArenaNode {
                name: child.name.clone(),
                path: full_path,
                rel_path: child.rel_path.clone(),
                kind,
                depth: child_depth,
                badge,
                children: Vec::new(),
            });

            match parent_arena_idx {
                None => root_children.push(arena_idx),
                Some(p_idx) => arena[p_idx].children.push(arena_idx),
            }

            if child.is_dir {
                queue.push_back((child_trie_idx, Some(arena_idx), child_depth + 1));
            }
        }
    }

    if !truncated {
        while let Some((trie_idx, _, _)) = queue.pop_front() {
            if !trie[trie_idx].children.is_empty() {
                truncated = true;
                break;
            }
        }
    }

    let mut ordered = Vec::with_capacity(arena.len());
    let mut stack: Vec<usize> = root_children.into_iter().rev().collect();

    while let Some(idx) = stack.pop() {
        let node = &mut arena[idx];
        for &child_idx in node.children.iter().rev() {
            stack.push(child_idx);
        }

        ordered.push(FileNode {
            name: std::mem::take(&mut node.name),
            path: std::mem::take(&mut node.path),
            rel_path: std::mem::take(&mut node.rel_path),
            kind: node.kind,
            depth: node.depth,
            badge: node.badge,
        });
    }

    (ordered, truncated)
}

struct ArenaNode {
    name: String,
    path: PathBuf,
    rel_path: String,
    kind: FileNodeKind,
    depth: usize,
    badge: Option<&'static str>,
    children: Vec<usize>,
}

struct RawDirEntry {
    name: String,
    path: PathBuf,
    is_dir: bool,
}

fn scan_project_files_inner(
    root: &Path,
    max_entries: usize,
    show_ignored: bool,
) -> (Vec<FileNode>, bool) {
    if max_entries == 0 || !root.is_dir() {
        return (Vec::new(), false);
    }

    let mut arena: Vec<ArenaNode> = Vec::with_capacity(max_entries.min(512));
    let mut root_children: Vec<usize> = Vec::new();
    let mut queue: VecDeque<Option<usize>> = VecDeque::new();
    let mut truncated = false;

    queue.push_back(None);

    while let Some(parent_idx) = queue.pop_front() {
        let (dir_path, child_depth, rel_prefix) = match parent_idx {
            None => (root.to_path_buf(), 0usize, String::new()),
            Some(idx) => (
                arena[idx].path.clone(),
                arena[idx].depth + 1,
                arena[idx].rel_path.clone(),
            ),
        };

        let (entries, dir_overflowed) = read_sorted_dir_entries(&dir_path, show_ignored);
        if dir_overflowed {
            truncated = true;
        }

        if arena.len() >= max_entries {
            if !entries.is_empty() {
                truncated = true;
                break;
            }
            continue;
        }

        for entry in entries {
            if arena.len() >= max_entries {
                truncated = true;
                break;
            }

            let rel_path = if rel_prefix.is_empty() {
                entry.name.clone()
            } else {
                format!("{rel_prefix}/{}", entry.name)
            };
            let kind = if entry.is_dir {
                FileNodeKind::Directory
            } else {
                FileNodeKind::File
            };
            let badge = if entry.is_dir {
                None
            } else {
                extension_badge(&entry.path)
            };

            let node_idx = arena.len();
            arena.push(ArenaNode {
                name: entry.name,
                path: entry.path,
                rel_path,
                kind,
                depth: child_depth,
                badge,
                children: Vec::new(),
            });

            match parent_idx {
                None => root_children.push(node_idx),
                Some(p_idx) => arena[p_idx].children.push(node_idx),
            }

            if entry.is_dir {
                queue.push_back(Some(node_idx));
            }
        }
    }

    if !truncated {
        while let Some(Some(dir_idx)) = queue.pop_front() {
            let (entries, _) = read_sorted_dir_entries(&arena[dir_idx].path, show_ignored);
            if !entries.is_empty() {
                truncated = true;
                break;
            }
        }
    }

    let mut ordered = Vec::with_capacity(arena.len());
    let mut stack: Vec<usize> = root_children.into_iter().rev().collect();

    while let Some(idx) = stack.pop() {
        let node = &mut arena[idx];
        for &child_idx in node.children.iter().rev() {
            stack.push(child_idx);
        }

        ordered.push(FileNode {
            name: std::mem::take(&mut node.name),
            path: std::mem::take(&mut node.path),
            rel_path: std::mem::take(&mut node.rel_path),
            kind: node.kind,
            depth: node.depth,
            badge: node.badge,
        });
    }

    (ordered, truncated)
}

fn read_sorted_dir_entries(dir: &Path, show_ignored: bool) -> (Vec<RawDirEntry>, bool) {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return (Vec::new(), false);
    };

    let mut entries = Vec::new();
    let mut overflowed = false;

    for item in read_dir {
        let Ok(entry) = item else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.is_empty() {
            continue;
        }

        // Always skip `.git` VCS metadata; skip build/worktree dirs unless `show_ignored` is on.
        if name.eq_ignore_ascii_case(".git") || (!show_ignored && is_ignored_dir_name(&name)) {
            continue;
        }

        let Ok(ft) = entry.file_type() else {
            continue;
        };

        let path = entry.path();
        let is_dir = if ft.is_dir() {
            true
        } else if ft.is_file() {
            false
        } else if ft.is_symlink() {
            match std::fs::metadata(&path) {
                Ok(meta) if meta.is_file() => false,
                _ => continue,
            }
        } else {
            continue;
        };

        if entries.len() >= MAX_RAW_DIRENTS_PER_DIR {
            overflowed = true;
            break;
        }

        entries.push(RawDirEntry { name, path, is_dir });
    }

    entries.sort_by(|a, b| {
        (!a.is_dir)
            .cmp(&(!b.is_dir))
            .then_with(|| cmp_alphabetical(&a.name, &b.name))
    });

    (entries, overflowed)
}

fn cmp_alphabetical(a: &str, b: &str) -> Ordering {
    let mut a_chars = a.chars();
    let mut b_chars = b.chars();

    loop {
        match (a_chars.next(), b_chars.next()) {
            (Some(ca), Some(cb)) => {
                let ord = ca.to_ascii_lowercase().cmp(&cb.to_ascii_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (None, None) => return a.cmp(b),
        }
    }
}

/// Filters `nodes` according to `collapsed_dirs` (when `query` is empty) or
/// case-insensitive substring match against `rel_path`, `name`, or `badge`
/// while preserving ancestor directories above every matched entry.
pub fn visible_file_nodes<'a>(
    nodes: &'a [FileNode],
    collapsed_dirs: &HashSet<PathBuf>,
    query: &str,
) -> Vec<&'a FileNode> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        let mut visible = Vec::with_capacity(nodes.len());
        let mut skip_below_depth: Option<usize> = None;

        for node in nodes {
            if let Some(collapsed_depth) = skip_below_depth {
                if node.depth > collapsed_depth {
                    continue;
                }
                skip_below_depth = None;
            }

            visible.push(node);

            if node.is_dir() && collapsed_dirs.contains(&node.path) {
                skip_below_depth = Some(node.depth);
            }
        }

        return visible;
    }

    let needle = trimmed.to_ascii_lowercase();
    let mut keep = vec![false; nodes.len()];
    let mut need_ancestor_below: Option<usize> = None;

    for idx in (0..nodes.len()).rev() {
        let node = &nodes[idx];
        let direct_match = node_matches_query(node, &needle);
        let is_needed_ancestor =
            node.is_dir() && need_ancestor_below.is_some_and(|below| node.depth < below);

        if direct_match {
            keep[idx] = true;
            if node.depth > 0 {
                need_ancestor_below =
                    Some(need_ancestor_below.map_or(node.depth, |cur| cur.max(node.depth)));
            } else {
                need_ancestor_below = None;
            }
        } else if is_needed_ancestor {
            keep[idx] = true;
            need_ancestor_below = (node.depth > 0).then_some(node.depth);
        }
    }

    nodes
        .iter()
        .enumerate()
        .filter_map(|(idx, node)| keep[idx].then_some(node))
        .collect()
}

fn node_matches_query(node: &FileNode, needle_lower: &str) -> bool {
    node.rel_path.to_ascii_lowercase().contains(needle_lower)
        || node
            .badge
            .is_some_and(|b| b.to_ascii_lowercase().contains(needle_lower))
}

fn normalize_rel_str(raw: &str) -> String {
    if raw.contains('\\') {
        raw.replace('\\', "/").trim_matches('/').to_owned()
    } else {
        raw.trim_matches('/').to_owned()
    }
}

/// Deduplicates `paths` while preserving first-seen order and dropping any entry whose
/// ancestor directory is also present in `paths`.
pub fn selection_roots(paths: &[String]) -> Vec<String> {
    let mut all = HashSet::with_capacity(paths.len());
    let mut unique = Vec::with_capacity(paths.len());

    for raw in paths {
        let cleaned = normalize_rel_str(raw);
        if !cleaned.is_empty() && all.insert(cleaned.clone()) {
            unique.push(cleaned);
        }
    }

    unique
        .into_iter()
        .filter(|path| {
            for (idx, ch) in path.char_indices() {
                if ch == '/' && all.contains(&path[..idx]) {
                    return false;
                }
            }
            true
        })
        .collect()
}

/// Returns the parent relative directory of `path`, or `""` for top-level entries and `""`.
pub fn parent_rel_path(path: &str) -> String {
    let cleaned = normalize_rel_str(path);
    match cleaned.rfind('/') {
        Some(idx) => cleaned[..idx].to_owned(),
        None => String::new(),
    }
}

/// Joins `name` inside relative folder `dir` (`""` for the workspace root).
pub fn join_rel_path(dir: &str, name: &str) -> String {
    let d = normalize_rel_str(dir);
    let n = normalize_rel_str(name);
    if d.is_empty() {
        n
    } else if n.is_empty() {
        d
    } else {
        format!("{d}/{n}")
    }
}

/// Validates a single file or folder name (not a slash-separated path), returning an error
/// message when empty, `.` or `..`, `.git`, or containing slashes, colons, or control chars.
pub fn file_name_error(name: &str) -> Option<&'static str> {
    let trimmed = name.trim();
    let invalid = trimmed.is_empty()
        || name == "."
        || name == ".."
        || trimmed == "."
        || trimmed == ".."
        || name
            .chars()
            .any(|c| matches!(c, '/' | '\\' | ':') || (c as u32) <= 0x1f)
        || trimmed.eq_ignore_ascii_case(".git");

    invalid.then_some("Use a file name without slashes, colons, or Git metadata.")
}

/// True when `path` has a previewable extension (images, HTML, SVG, PDF, 3D models, or Markdown).
pub fn is_previewable_path(path: &str) -> bool {
    let Some(ext) = Path::new(path).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "gif"
            | "avif"
            | "ico"
            | "bmp"
            | "html"
            | "htm"
            | "svg"
            | "pdf"
            | "glb"
            | "gltf"
            | "obj"
            | "stl"
            | "md"
            | "markdown"
            | "mp4"
            | "m4v"
            | "webm"
            | "mov"
            | "mp3"
            | "wav"
            | "m4a"
            | "ogg"
            | "oga"
            | "opus"
            | "flac"
    )
}

/// Native GPUI project file explorer pane inside the tabbed Right Dock.
pub struct FileTreePane {
    open: bool,
    root: Option<PathBuf>,
    remote_entries: Option<Vec<RemoteFileEntry>>,
    nodes: Vec<FileNode>,
    truncated: bool,
    loading: bool,
    scan_generation: u64,
    scan_task: Option<Task<()>>,
    show_ignored: bool,
    max_entries: usize,
    collapsed_dirs: HashSet<PathBuf>,
    expanded_dirs: HashSet<PathBuf>,
    selected_path: Option<PathBuf>,
    selected_paths: HashSet<PathBuf>,
    anchor_path: Option<PathBuf>,
    clipboard: Option<FileClipboard>,
    status_note: Option<String>,
    visible_cache: Vec<FileNode>,
    item_sizes: Rc<Vec<Size<Pixels>>>,
    cache_dirty: bool,
    search_query: String,
    scroll_handle: VirtualListScrollHandle,
    tree_focus: Option<FocusHandle>,
    search_input: Option<Entity<InputState>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<FileTreeEvent> for FileTreePane {}

impl Default for FileTreePane {
    fn default() -> Self {
        Self::new_idle()
    }
}

impl FileTreePane {
    /// Creates a closed `FileTreePane` with its search input and tree focus handle ready.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut pane = Self::new_idle();
        pane.tree_focus = Some(cx.focus_handle());
        pane.ensure_search_input(window, cx);
        pane
    }

    /// Creates a closed `FileTreePane` without requiring a `Window` upfront.
    /// The search input and tree focus handle are initialized lazily on first render.
    pub fn new_idle() -> Self {
        Self {
            open: false,
            root: None,
            remote_entries: None,
            nodes: Vec::new(),
            truncated: false,
            loading: false,
            scan_generation: 0,
            scan_task: None,
            show_ignored: false,
            max_entries: DEFAULT_MAX_FILE_ENTRIES,
            collapsed_dirs: HashSet::new(),
            expanded_dirs: HashSet::new(),
            selected_path: None,
            selected_paths: HashSet::new(),
            anchor_path: None,
            clipboard: None,
            status_note: None,
            visible_cache: Vec::new(),
            item_sizes: Rc::new(Vec::new()),
            cache_dirty: true,
            search_query: String::new(),
            scroll_handle: VirtualListScrollHandle::new(),
            tree_focus: None,
            search_input: None,
            _subscriptions: Vec::new(),
        }
    }

    /// Creates an open `FileTreePane` immediately populated from `root`.
    pub fn from_root(root: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut pane = Self::new(window, cx);
        pane.open_root(root, cx);
        pane
    }

    /// Asynchronously scans `root` (bounded to `DEFAULT_MAX_FILE_ENTRIES = 500`) on a background
    /// executor, marks the pane open immediately, and notifies GPUI when the scan finishes.
    pub fn open_root(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        self.spawn_local_scan(root, cx);
    }

    fn spawn_local_scan(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        let generation = self.begin_local_scan(root.clone());
        let max_entries = self.max_entries;
        let show_ignored = self.show_ignored;

        let bg = cx.background_spawn(async move {
            scan_project_files_inner(&root, max_entries, show_ignored)
        });
        self.scan_task = Some(cx.spawn(async move |weak, cx| {
            let (nodes, truncated) = bg.await;
            let _ = weak.update(cx, |this, cx| {
                if this.finish_local_scan(generation, nodes, truncated) {
                    cx.notify();
                }
            });
        }));

        cx.notify();
    }

    fn begin_local_scan(&mut self, root: PathBuf) -> u64 {
        let same_root = self.root.as_ref() == Some(&root);
        self.scan_generation = self.scan_generation.wrapping_add(1);
        let generation = self.scan_generation;

        self.open = true;
        self.root = Some(root);
        self.remote_entries = None;
        self.loading = true;

        if !same_root {
            self.collapsed_dirs.clear();
            self.expanded_dirs.clear();
            self.selected_path = None;
            self.selected_paths.clear();
            self.anchor_path = None;
            self.status_note = None;
            self.nodes.clear();
            self.truncated = false;
            self.scroll_handle
                .base_handle()
                .set_offset(point(px(0.0), px(0.0)));
            self.mark_visible_cache_dirty();
        }

        generation
    }

    fn finish_local_scan(
        &mut self,
        generation: u64,
        nodes: Vec<FileNode>,
        truncated: bool,
    ) -> bool {
        if self.scan_generation != generation || !self.open {
            return false;
        }

        self.loading = false;
        self.sync_collapsed_dirs_for_nodes(&nodes);
        self.nodes = nodes;
        self.truncated = truncated;
        self.mark_visible_cache_dirty();
        true
    }

    #[cfg(test)]
    fn open_root_sync(&mut self, root: PathBuf) {
        let generation = self.begin_local_scan(root.clone());
        let (nodes, truncated) =
            scan_project_files_inner(&root, self.max_entries, self.show_ignored);
        let _ = self.finish_local_scan(generation, nodes, truncated);
    }

    /// Populates the file tree from controller-fetched [`RemoteFileEntry`] records for `root`,
    /// preserving sorted directory hierarchy, badges, ignored-folder filtering, and entry caps.
    pub fn set_remote_entries(
        &mut self,
        root: PathBuf,
        entries: &[RemoteFileEntry],
        cx: &mut Context<Self>,
    ) {
        self.apply_remote_entries(root, entries);
        cx.notify();
    }

    fn apply_remote_entries(&mut self, root: PathBuf, entries: &[RemoteFileEntry]) {
        self.scan_generation = self.scan_generation.wrapping_add(1);
        self.loading = false;
        self.scan_task = None;

        let same_root = self.root.as_ref() == Some(&root);
        let had_remote_nodes = same_root && self.remote_entries.is_some() && !self.nodes.is_empty();
        if !same_root {
            self.collapsed_dirs.clear();
            self.expanded_dirs.clear();
            self.selected_path = None;
            self.selected_paths.clear();
            self.anchor_path = None;
            self.status_note = None;
            self.scroll_handle
                .base_handle()
                .set_offset(point(px(0.0), px(0.0)));
        } else if !had_remote_nodes && self.nodes.is_empty() {
            self.collapsed_dirs.clear();
        }

        let (nodes, truncated) =
            remote_entries_to_file_nodes_inner(&root, entries, self.max_entries, self.show_ignored);
        self.sync_collapsed_dirs_for_nodes(&nodes);

        self.open = true;
        self.root = Some(root);
        self.remote_entries = Some(entries.to_vec());
        self.nodes = nodes;
        self.truncated = truncated;
        self.mark_visible_cache_dirty();
    }

    fn sync_collapsed_dirs_for_nodes(&mut self, nodes: &[FileNode]) {
        if !nodes.is_empty() {
            self.expanded_dirs
                .retain(|dir| nodes.iter().any(|n| n.is_dir() && &n.path == dir));
        }
        self.collapsed_dirs = nodes
            .iter()
            .filter(|node| node.is_dir() && !self.expanded_dirs.contains(&node.path))
            .map(|node| node.path.clone())
            .collect();
    }

    /// Re-scans the current project root (or emits [`FileTreeEvent::Refresh`] for remote roots)
    /// while preserving collapsed directory state.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        cx.emit(FileTreeEvent::Refresh);
        let Some(root) = self.root.clone() else {
            return;
        };
        if let Some(ref entries) = self.remote_entries
            && !root.is_dir()
        {
            let (nodes, truncated) = remote_entries_to_file_nodes_inner(
                &root,
                entries,
                self.max_entries,
                self.show_ignored,
            );
            self.scan_generation = self.scan_generation.wrapping_add(1);
            self.loading = false;
            self.scan_task = None;
            self.sync_collapsed_dirs_for_nodes(&nodes);
            self.nodes = nodes;
            self.truncated = truncated;
            self.mark_visible_cache_dirty();
            cx.notify();
            return;
        }
        self.spawn_local_scan(root, cx);
    }

    /// Toggles whether ignored build/worktree folders (`target`, `node_modules`, `.worktrees`)
    /// are included in the tree scan.
    pub fn toggle_show_ignored(&mut self, cx: &mut Context<Self>) {
        self.show_ignored = !self.show_ignored;
        if let (Some(root), Some(entries)) = (self.root.as_ref(), self.remote_entries.as_ref()) {
            let (nodes, truncated) = remote_entries_to_file_nodes_inner(
                root,
                entries,
                self.max_entries,
                self.show_ignored,
            );
            self.scan_generation = self.scan_generation.wrapping_add(1);
            self.loading = false;
            self.scan_task = None;
            self.sync_collapsed_dirs_for_nodes(&nodes);
            self.nodes = nodes;
            self.truncated = truncated;
            self.mark_visible_cache_dirty();
            cx.notify();
            return;
        }
        self.refresh(cx);
    }

    /// Closes the file tree pane, clears cached entries, and emits [`FileTreeEvent::Close`].
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.scan_generation = self.scan_generation.wrapping_add(1);
        self.loading = false;
        self.scan_task = None;
        self.open = false;
        self.remote_entries = None;
        self.clear_selection_inner();
        self.status_note = None;
        self.nodes.clear();
        self.visible_cache.clear();
        self.item_sizes = Rc::new(Vec::new());
        self.cache_dirty = false;
        self.truncated = false;
        cx.emit(FileTreeEvent::Close);
        cx.notify();
    }

    /// True while the file tree pane is open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// True while an asynchronous local directory scan is in flight.
    pub const fn is_loading(&self) -> bool {
        self.loading
    }

    /// Monotonic generation counter incremented on each scan or root replacement.
    pub const fn scan_generation(&self) -> u64 {
        self.scan_generation
    }

    /// Currently opened project root directory, if any.
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// Currently opened project root directory, if any (alias for [`Self::root`]).
    pub fn root_path(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// Deduplicates `paths` while dropping entries whose ancestor directory is also selected.
    pub fn selection_roots(paths: &[String]) -> Vec<String> {
        selection_roots(paths)
    }

    /// Returns the parent relative directory of `path`, or `""` for top-level entries.
    pub fn parent_rel_path(path: &str) -> String {
        parent_rel_path(path)
    }

    /// Joins `name` inside relative folder `dir` (`""` for the workspace root).
    pub fn join_rel_path(dir: &str, name: &str) -> String {
        join_rel_path(dir, name)
    }

    /// Validates a single file or folder name, returning an error message when invalid.
    pub fn file_name_error(name: &str) -> Option<&'static str> {
        file_name_error(name)
    }

    /// True when `path` has a previewable extension (images, HTML, SVG, PDF, 3D models, or Markdown).
    pub fn is_previewable_path(path: &str) -> bool {
        is_previewable_path(path)
    }

    /// Bounded pre-order slice of scanned directories and files.
    pub fn nodes(&self) -> &[FileNode] {
        &self.nodes
    }

    /// True when the directory scan hit the `max_entries` ceiling.
    pub fn is_truncated(&self) -> bool {
        self.truncated
    }

    /// Currently primary selected file path, if any.
    pub fn selected_path(&self) -> Option<&Path> {
        self.selected_path.as_deref()
    }

    /// True when at least one visible tree entry is currently selected.
    pub fn has_selection(&self) -> bool {
        self.visible_selected_count() > 0
    }

    /// Clears the active row selection and notifies GPUI.
    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        if !self.selected_paths.is_empty()
            || self.selected_path.is_some()
            || self.anchor_path.is_some()
        {
            self.clear_selection_inner();
            cx.notify();
        }
    }

    fn clear_selection_inner(&mut self) {
        self.selected_paths.clear();
        self.selected_path = None;
        self.anchor_path = None;
    }

    /// Returns deduplicated relative selection roots in visible tree order.
    pub fn selected_paths_roots(&self) -> Vec<String> {
        if self.selected_paths.is_empty() {
            return Vec::new();
        }
        if self.nodes.is_empty() {
            let mut raw: Vec<String> = self
                .selected_paths
                .iter()
                .map(|p| self.normalize_rel_path(&p.to_string_lossy()))
                .filter(|s| !s.is_empty())
                .collect();
            raw.sort();
            return selection_roots(&raw);
        }
        let visible_selected: Vec<String> = self
            .visible_cache
            .iter()
            .filter(|node| self.selected_paths.contains(&node.path))
            .map(|node| node.rel_path.clone())
            .collect();
        selection_roots(&visible_selected)
    }

    fn visible_selected_count(&self) -> usize {
        if self.selected_paths.is_empty() {
            return 0;
        }
        if self.nodes.is_empty() {
            return self.selected_paths.len();
        }
        self.visible_cache
            .iter()
            .filter(|node| self.selected_paths.contains(&node.path))
            .count()
    }

    /// Returns active `(paths, cut)` clipboard contents when scoped to the current root.
    pub fn clipboard_info(&self) -> Option<(Vec<String>, bool)> {
        let clip = self.clipboard.as_ref()?;
        if clip.root != self.root || clip.paths.is_empty() {
            return None;
        }
        Some((clip.paths.clone(), clip.cut))
    }

    /// Stores `paths` in the file clipboard for the current root and updates `status_note`.
    pub fn set_clipboard(&mut self, paths: Vec<String>, cut: bool, cx: &mut Context<Self>) {
        self.set_clipboard_inner(paths, cut);
        cx.notify();
    }

    fn set_clipboard_inner(&mut self, paths: Vec<String>, cut: bool) {
        let roots = selection_roots(&paths);
        if roots.is_empty() {
            self.clipboard = None;
            return;
        }
        let count = roots.len();
        let noun = if count == 1 { "item" } else { "items" };
        let verb = if cut { "Cut" } else { "Copied" };
        self.clipboard = Some(FileClipboard {
            root: self.root.clone(),
            paths: roots,
            cut,
        });
        self.status_note = Some(format!("{verb} {count} {noun}"));
    }

    /// Clears the file clipboard and notifies GPUI.
    pub fn clear_clipboard(&mut self, cx: &mut Context<Self>) {
        if self.clipboard.take().is_some() {
            cx.notify();
        }
    }

    /// Current status note shown in the quiet footer strip, if any.
    pub fn status_note(&self) -> Option<&str> {
        self.status_note.as_deref()
    }

    /// Sets or clears the quiet footer status note and schedules a redraw.
    pub fn set_status_note(&mut self, note: Option<String>, cx: &mut Context<Self>) {
        let cleaned = note.and_then(|s| {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        });
        if self.status_note != cleaned {
            self.status_note = cleaned;
            cx.notify();
        }
    }

    /// True when the clipboard matches the current project root, is non-empty, and does not
    /// attempt to copy or move any folder into itself or one of its own descendants.
    pub fn can_paste_files(&self, dest_dir_rel: &str) -> bool {
        let Some(ref clip) = self.clipboard else {
            return false;
        };
        if clip.root != self.root || clip.paths.is_empty() {
            return false;
        }
        let dest = self.normalize_rel_path(dest_dir_rel);
        !clip.paths.iter().any(|raw_path| {
            let p = normalize_rel_str(raw_path);
            !p.is_empty() && (p == dest || dest.starts_with(&format!("{p}/")))
        })
    }

    /// Resolves the destination relative directory (`""` for root) for a context-menu target.
    pub fn destination_dir_for(&self, target_path: Option<&str>, target_is_dir: bool) -> String {
        let Some(raw) = target_path else {
            return String::new();
        };
        let rel = self.normalize_rel_path(raw);
        if rel.is_empty() {
            String::new()
        } else if target_is_dir {
            rel
        } else {
            parent_rel_path(&rel)
        }
    }

    /// Opens a file (emitting [`FileTreeEvent::OpenFile`]) or toggles a folder's expanded state.
    pub fn trigger_open_path(&mut self, path: &str, cx: &mut Context<Self>) {
        let rel = self.normalize_rel_path(path);
        let as_path = Path::new(path);
        let matched = self
            .nodes
            .iter()
            .find(|n| (!rel.is_empty() && n.rel_path == rel) || n.path == as_path)
            .map(|n| (n.path.clone(), n.is_dir()));

        if let Some((full_path, is_dir)) = matched {
            if is_dir {
                self.select_single_path(full_path.clone());
                let filtering = !self.search_query.trim().is_empty();
                if filtering {
                    if self.collapsed_dirs.remove(&full_path) {
                        self.expanded_dirs.insert(full_path);
                        self.mark_visible_cache_dirty();
                    }
                    cx.notify();
                } else {
                    self.toggle_directory(&full_path, cx);
                }
            } else {
                self.select_file(full_path, cx);
            }
            return;
        }

        let resolved = if as_path.is_absolute() {
            as_path.to_path_buf()
        } else if let Some(ref root) = self.root {
            root.join(&rel)
        } else {
            PathBuf::from(&rel)
        };

        if resolved.is_dir() {
            self.select_single_path(resolved.clone());
            self.toggle_directory(&resolved, cx);
        } else {
            self.select_file(resolved, cx);
        }
    }

    fn normalize_rel_path(&self, raw: &str) -> String {
        if raw.is_empty() {
            return String::new();
        }
        let as_path = Path::new(raw);
        if as_path.is_absolute()
            && let Some(ref root) = self.root
            && let Ok(stripped) = as_path.strip_prefix(root)
        {
            return normalize_rel_str(&stripped.to_string_lossy());
        }
        normalize_rel_str(raw)
    }

    fn is_cut_in_clipboard(&self, rel_path: &str) -> bool {
        let Some(ref clip) = self.clipboard else {
            return false;
        };
        if !clip.cut || clip.root != self.root {
            return false;
        }
        clip.paths
            .iter()
            .any(|p| p == rel_path || rel_path.starts_with(&format!("{p}/")))
    }

    fn active_paste_destination(&self) -> String {
        let Some(ref picked) = self.selected_path else {
            return String::new();
        };
        let Some(node) = self.visible_cache.iter().find(|n| &n.path == picked) else {
            return String::new();
        };
        if node.is_dir() {
            node.rel_path.clone()
        } else {
            parent_rel_path(&node.rel_path)
        }
    }

    /// Overrides the maximum number of scanned entries (defaults to `500`).
    pub fn set_max_entries(&mut self, max_entries: usize) {
        self.max_entries = max_entries.max(1);
    }

    /// Toggles the collapsed/expanded state of a directory path.
    pub fn toggle_directory(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.apply_toggle_directory(path);
        cx.notify();
    }

    fn apply_toggle_directory(&mut self, path: &Path) {
        if self.collapsed_dirs.remove(path) {
            self.expanded_dirs.insert(path.to_path_buf());
        } else {
            self.expanded_dirs.remove(path);
            self.collapsed_dirs.insert(path.to_path_buf());
        }
        self.mark_visible_cache_dirty();
    }

    /// Expands all directories in the tree.
    pub fn expand_all(&mut self, cx: &mut Context<Self>) {
        self.expanded_dirs = self
            .nodes
            .iter()
            .filter(|node| node.is_dir())
            .map(|node| node.path.clone())
            .collect();
        if !self.collapsed_dirs.is_empty() {
            self.collapsed_dirs.clear();
            self.mark_visible_cache_dirty();
            cx.notify();
        }
    }

    /// Collapses every directory in the scanned tree.
    pub fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.expanded_dirs.clear();
        self.collapsed_dirs = self
            .nodes
            .iter()
            .filter(|node| node.is_dir())
            .map(|node| node.path.clone())
            .collect();
        self.mark_visible_cache_dirty();
        cx.notify();
    }

    fn select_single_path(&mut self, path: PathBuf) {
        self.selected_paths.clear();
        self.selected_paths.insert(path.clone());
        self.anchor_path = Some(path.clone());
        self.selected_path = Some(path);
    }

    fn toggle_select_path(&mut self, target_path: PathBuf) {
        if self.selected_paths.remove(&target_path) {
            self.anchor_path = Some(target_path.clone());
            if self.selected_path.as_ref() == Some(&target_path) {
                self.selected_path = self
                    .visible_cache
                    .iter()
                    .rev()
                    .find(|n| self.selected_paths.contains(&n.path))
                    .map(|n| n.path.clone());
            }
        } else {
            self.selected_paths.insert(target_path.clone());
            self.selected_path = Some(target_path.clone());
            self.anchor_path = Some(target_path);
        }
    }

    fn range_select_to(&mut self, target_path: PathBuf, additive: bool) {
        if self.cache_dirty {
            self.rebuild_visible_cache();
        }
        let anchor_candidate = self.anchor_path.clone();
        let start = anchor_candidate
            .as_ref()
            .and_then(|anchor| self.visible_cache.iter().position(|n| &n.path == anchor));
        let end = self
            .visible_cache
            .iter()
            .position(|n| n.path == target_path);

        if let (Some(a), Some(b)) = (start, end) {
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            if !additive {
                self.selected_paths.clear();
            }
            for node in &self.visible_cache[lo..=hi] {
                self.selected_paths.insert(node.path.clone());
            }
            self.selected_path = Some(target_path);
        } else {
            if !additive {
                self.selected_paths.clear();
            }
            self.selected_paths.insert(target_path.clone());
            self.anchor_path = Some(target_path.clone());
            self.selected_path = Some(target_path);
        }
    }

    fn select_on_right_click(&mut self, target_path: &Path) {
        if !self.selected_paths.contains(target_path) {
            self.select_single_path(target_path.to_path_buf());
        }
    }

    fn select_all_visible(&mut self) -> bool {
        if self.cache_dirty {
            self.rebuild_visible_cache();
        }
        if self.visible_cache.is_empty() {
            return false;
        }
        self.selected_paths = self.visible_cache.iter().map(|n| n.path.clone()).collect();
        let keep_picked = self
            .selected_path
            .as_ref()
            .is_some_and(|p| self.selected_paths.contains(p));
        if !keep_picked {
            let first = self.visible_cache[0].path.clone();
            self.selected_path = Some(first.clone());
            self.anchor_path = Some(first);
        }
        true
    }

    fn move_selection_by(
        &mut self,
        step: isize,
        boundary_end: Option<bool>,
        extend_range: bool,
    ) -> Option<usize> {
        if self.cache_dirty {
            self.rebuild_visible_cache();
        }
        if self.visible_cache.is_empty() {
            return None;
        }
        let last = self.visible_cache.len() - 1;
        let cur = self
            .selected_path
            .as_ref()
            .and_then(|p| self.visible_cache.iter().position(|n| &n.path == p))
            .or_else(|| {
                self.anchor_path
                    .as_ref()
                    .and_then(|p| self.visible_cache.iter().position(|n| &n.path == p))
            });

        let next_idx = match boundary_end {
            Some(false) => 0,
            Some(true) => last,
            None => match cur {
                Some(idx) => (idx as isize + step).clamp(0, last as isize) as usize,
                None => 0,
            },
        };

        let target_path = self.visible_cache[next_idx].path.clone();
        if extend_range {
            if self.anchor_path.is_none()
                && let Some(cur_idx) = cur
            {
                self.anchor_path = Some(self.visible_cache[cur_idx].path.clone());
            }
            self.range_select_to(target_path, false);
        } else {
            self.select_single_path(target_path);
        }
        Some(next_idx)
    }

    fn set_selected_folder_expanded(&mut self, expand: bool) -> bool {
        let Some(ref picked) = self.selected_path else {
            return false;
        };
        let Some(dir_path) = self
            .visible_cache
            .iter()
            .find(|n| &n.path == picked && n.is_dir())
            .map(|n| n.path.clone())
        else {
            return false;
        };

        let changed = if expand {
            if self.collapsed_dirs.remove(&dir_path) {
                self.expanded_dirs.insert(dir_path);
                true
            } else {
                false
            }
        } else if !self.collapsed_dirs.contains(&dir_path) {
            self.expanded_dirs.remove(&dir_path);
            self.collapsed_dirs.insert(dir_path);
            true
        } else {
            false
        };

        if changed {
            self.mark_visible_cache_dirty();
        }
        changed
    }

    /// Marks `path` as selected and emits [`FileTreeEvent::OpenFile`].
    pub fn select_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.select_single_path(path.clone());
        cx.emit(FileTreeEvent::OpenFile(path));
        cx.notify();
    }

    /// Ensures the tree list focus handle exists and moves window focus to it.
    pub fn focus_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.ensure_tree_focus(cx);
        handle.focus(window, cx);
        cx.notify();
    }

    /// Returns `true` when the tree list container (not the filter input) holds window focus.
    pub fn is_tree_focused(&self, window: &Window, cx: &App) -> bool {
        !self.is_filter_focused(window, cx)
            && self
                .tree_focus
                .as_ref()
                .is_some_and(|h| h.is_focused(window))
    }

    fn ensure_tree_focus(&mut self, cx: &mut Context<Self>) -> FocusHandle {
        self.tree_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone()
    }

    /// Ensures the file filter input exists, focuses it, and schedules a redraw.
    pub fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.ensure_search_input(window, cx);
        input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// Returns `true` when the file filter input currently holds window focus.
    pub fn is_filter_focused(&self, window: &Window, cx: &App) -> bool {
        self.search_input
            .as_ref()
            .is_some_and(|i| i.read(cx).focus_handle(cx).is_focused(window))
    }

    fn mark_visible_cache_dirty(&mut self) {
        self.cache_dirty = true;
        self.rebuild_visible_cache();
    }

    fn sync_search_query(&mut self, query: &str) -> bool {
        if !self.cache_dirty && self.search_query == query {
            return false;
        }
        if self.search_query != query {
            self.search_query.clear();
            self.search_query.push_str(query);
        }
        self.rebuild_visible_cache();
        true
    }

    fn rebuild_visible_cache(&mut self) {
        self.visible_cache =
            visible_file_nodes(&self.nodes, &self.collapsed_dirs, &self.search_query)
                .into_iter()
                .cloned()
                .collect();
        if self.item_sizes.len() != self.visible_cache.len() {
            let row_size = size(px(0.0), px(FILE_TREE_ROW_HEIGHT_PX));
            self.item_sizes = Rc::new(vec![row_size; self.visible_cache.len()]);
        }
        self.cache_dirty = false;
    }

    fn handle_row_click(
        &mut self,
        target_path: PathBuf,
        is_dir: bool,
        filtering: bool,
        event: &ClickEvent,
        cx: &mut Context<Self>,
    ) {
        let mods = event.modifiers();
        let cmd_or_ctrl = mods.platform || mods.control;

        if mods.shift {
            self.range_select_to(target_path, cmd_or_ctrl);
            cx.notify();
            return;
        }

        if cmd_or_ctrl {
            self.toggle_select_path(target_path);
            cx.notify();
            return;
        }

        if is_dir {
            self.select_single_path(target_path.clone());
            if filtering {
                if self.collapsed_dirs.remove(&target_path) {
                    self.expanded_dirs.insert(target_path);
                    self.mark_visible_cache_dirty();
                }
                cx.notify();
            } else {
                self.toggle_directory(&target_path, cx);
            }
        } else {
            self.select_file(target_path, cx);
        }
    }

    fn handle_row_right_click(
        &mut self,
        target_full_path: PathBuf,
        target_rel_path: String,
        is_dir: bool,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.select_on_right_click(&target_full_path);
        let selected_paths = self.selected_paths_roots();
        cx.emit(FileTreeEvent::ContextMenuRequested {
            target_path: Some(target_rel_path),
            target_is_dir: is_dir,
            selected_paths,
            position,
        });
        cx.notify();
    }

    fn handle_empty_space_right_click(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.clear_selection_inner();
        cx.emit(FileTreeEvent::ContextMenuRequested {
            target_path: None,
            target_is_dir: true,
            selected_paths: Vec::new(),
            position,
        });
        cx.notify();
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_tree_focused(window, cx) {
            return;
        }

        let ks = &event.keystroke;
        let m = ks.modifiers;
        if m.alt {
            return;
        }

        let cmd = m.platform || m.control;
        let key = ks.key.as_str();
        let mut handled = true;

        if cmd && !m.shift && key.eq_ignore_ascii_case("a") {
            if self.select_all_visible() {
                cx.notify();
            }
        } else if cmd
            && !m.shift
            && (key.eq_ignore_ascii_case("c") || key.eq_ignore_ascii_case("x"))
        {
            let paths = self.selected_paths_roots();
            if !paths.is_empty() {
                self.set_clipboard(paths, key.eq_ignore_ascii_case("x"), cx);
            }
        } else if cmd && !m.shift && key.eq_ignore_ascii_case("v") {
            let dest_dir_rel = self.active_paste_destination();
            if self.can_paste_files(&dest_dir_rel)
                && let Some((paths, cut)) = self.clipboard_info()
            {
                cx.emit(FileTreeEvent::PasteFiles {
                    paths,
                    dest_dir_rel,
                    cut,
                });
            }
        } else if !m.shift
            && ((cmd
                && (key.eq_ignore_ascii_case("backspace") || key.eq_ignore_ascii_case("delete")))
                || (!cmd && key.eq_ignore_ascii_case("delete")))
        {
            let paths = self.selected_paths_roots();
            if !paths.is_empty() {
                cx.emit(FileTreeEvent::RequestDelete { paths });
            }
        } else if !cmd
            && !m.shift
            && (key.eq_ignore_ascii_case("f2")
                || key.eq_ignore_ascii_case("enter")
                || key.eq_ignore_ascii_case("return"))
        {
            if self.visible_selected_count() == 1 {
                let paths = self.selected_paths_roots();
                if paths.len() == 1 {
                    cx.emit(FileTreeEvent::RequestRename {
                        path: paths[0].clone(),
                    });
                }
            }
        } else if !cmd
            && (key.eq_ignore_ascii_case("up")
                || key.eq_ignore_ascii_case("arrowup")
                || key.eq_ignore_ascii_case("down")
                || key.eq_ignore_ascii_case("arrowdown")
                || key.eq_ignore_ascii_case("home")
                || key.eq_ignore_ascii_case("end"))
        {
            let (step, boundary) = if key.eq_ignore_ascii_case("home") {
                (0, Some(false))
            } else if key.eq_ignore_ascii_case("end") {
                (0, Some(true))
            } else if key.eq_ignore_ascii_case("up") || key.eq_ignore_ascii_case("arrowup") {
                (-1, None)
            } else {
                (1, None)
            };
            if let Some(next_idx) = self.move_selection_by(step, boundary, m.shift) {
                self.scroll_handle
                    .scroll_to_item(next_idx, ScrollStrategy::Nearest);
                cx.notify();
            }
        } else if !cmd
            && !m.shift
            && (key.eq_ignore_ascii_case("left")
                || key.eq_ignore_ascii_case("arrowleft")
                || key.eq_ignore_ascii_case("right")
                || key.eq_ignore_ascii_case("arrowright"))
        {
            let expand =
                key.eq_ignore_ascii_case("right") || key.eq_ignore_ascii_case("arrowright");
            if self.set_selected_folder_expanded(expand) {
                cx.notify();
            }
        } else if !cmd && !m.shift && (key == " " || key.eq_ignore_ascii_case("space")) {
            if let Some(picked) = self.selected_path.clone()
                && let Some(rel) = self
                    .visible_cache
                    .iter()
                    .find(|n| n.path == picked)
                    .map(|n| n.rel_path.clone())
            {
                self.trigger_open_path(&rel, cx);
            }
        } else if !cmd
            && !m.shift
            && (key.eq_ignore_ascii_case("escape") || key.eq_ignore_ascii_case("esc"))
        {
            self.clear_selection(cx);
        } else {
            handled = false;
        }

        if handled {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    fn ensure_search_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(existing) = &self.search_input {
            return existing.clone();
        }

        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter files"));
        let sub = cx.subscribe(&input, |this, state, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let next_query = state.read(cx).value().to_string();
                if this.sync_search_query(&next_query) {
                    this.scroll_handle
                        .base_handle()
                        .set_offset(point(px(0.0), px(0.0)));
                }
                cx.notify();
            }
        });
        self._subscriptions.push(sub);
        self.search_input = Some(input.clone());
        input
    }
}

impl Render for FileTreePane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }

        let palette = BeepPalette::current(cx);
        let tree_focus = self.ensure_tree_focus(cx);
        let search_input = self.ensure_search_input(window, cx);
        {
            let current_query = search_input.read(cx).value();
            if self.cache_dirty || self.search_query != current_query.as_ref() {
                let owned = current_query.to_string();
                self.sync_search_query(&owned);
            }
        }

        let filter_bar = self.render_filter_bar(&search_input, &palette, cx);

        let has_rows = !(self.loading && self.nodes.is_empty())
            && !self.nodes.is_empty()
            && !self.visible_cache.is_empty();

        let inner_content = if self.loading && self.nodes.is_empty() {
            render_empty_state("Scanning files...", &palette)
        } else if self.nodes.is_empty() {
            render_empty_state("No project files", &palette)
        } else if self.visible_cache.is_empty() {
            render_empty_state("No matching files", &palette)
        } else {
            v_virtual_list(
                cx.entity(),
                "file-tree-virtual-list",
                Rc::clone(&self.item_sizes),
                move |this, range, _window, cx| this.render_visible_rows(range, &palette, cx),
            )
            .track_scroll(&self.scroll_handle)
            .into_any_element()
        };

        let interactive_canvas = div()
            .id("file-tree-canvas")
            .size_full()
            .on_click(cx.listener(|this, _, window, cx| {
                this.focus_tree(window, cx);
                this.clear_selection(cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.focus_tree(window, cx);
                    this.handle_empty_space_right_click(event.position, cx);
                }),
            )
            .child(inner_content);

        let mut body_box = div()
            .id("file-tree-body")
            .track_focus(&tree_focus)
            .on_key_down(cx.listener(Self::handle_key_down))
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(interactive_canvas);

        if has_rows {
            body_box = body_box.vertical_scrollbar(&self.scroll_handle);
        }

        let body = body_box.into_any_element();

        let footer = self.render_footer(&palette);

        div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(palette.sheet)
            .child(filter_bar)
            .child(body)
            .child(footer)
            .into_any_element()
    }
}

impl FileTreePane {
    fn render_filter_bar(
        &self,
        search_input: &Entity<InputState>,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let checked = self.show_ignored;

        let mut checkbox_box = div()
            .w(px(13.0))
            .h(px(13.0))
            .flex_shrink_0()
            .rounded(px(3.0))
            .border_1()
            .flex()
            .items_center()
            .justify_center();

        if checked {
            checkbox_box = checkbox_box
                .bg(palette.accent)
                .border_color(palette.accent)
                .child(icons::check(Hsla::white()));
        } else {
            checkbox_box = checkbox_box.border_color(palette.dark_tint(0.22, palette.dim));
        }

        let show_ignored_toggle = div()
            .id("file-tree-show-ignored")
            .h(px(24.0))
            .rounded(px(5.0))
            .cursor_pointer()
            .hover(move |s| s.bg(palette.hover))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(5.0))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_show_ignored(cx)))
            .child(checkbox_box)
            .child(
                div()
                    .font_family(sans_font())
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .child("Show ignored"),
            );

        let refresh_btn = div()
            .id("file-tree-refresh")
            .w(px(24.0))
            .h(px(24.0))
            .flex_shrink_0()
            .rounded(px(5.0))
            .cursor_pointer()
            .hover(move |s| s.bg(palette.hover))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
            .child(icons::refresh(palette.muted));

        div()
            .w_full()
            .flex_shrink_0()
            .h(px(FILE_TREE_TOOLBAR_HEIGHT_PX))
            .px(px(10.0))
            .py(px(7.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(search_input)
                        .cleanable(true)
                        .xsmall()
                        .h(px(28.0))
                        .px(px(8.0))
                        .font_family(sans_font())
                        .text_size(px(12.0))
                        .rounded(px(RADIUS_SM))
                        .bg(palette.dark_tint(0.035, palette.elevated))
                        .border_1()
                        .border_color(palette.dark_tint(0.075, palette.border)),
                ),
            )
            .child(show_ignored_toggle)
            .child(refresh_btn)
            .into_any_element()
    }

    fn render_footer(&self, palette: &BeepPalette) -> AnyElement {
        let root_label = self
            .root
            .as_deref()
            .map_or_else(|| "workspace".to_owned(), |root| root.display().to_string());
        let mut path_row = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.0))
            .font_family(mono_font())
            .text_size(px(11.0))
            .text_color(if palette.dark {
                rgb(0x727782).into()
            } else {
                palette.muted
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(root_label)),
            );

        if !self.nodes.is_empty() {
            let folder_count = self.nodes.iter().filter(|n| n.is_dir()).count();
            let file_count = self.nodes.len() - folder_count;
            let plus = if self.truncated { "+" } else { "" };
            let file_word = if file_count == 1 && !self.truncated {
                "file"
            } else {
                "files"
            };
            let folder_word = if folder_count == 1 {
                "folder"
            } else {
                "folders"
            };
            let counts_label =
                format!("{file_count}{plus} {file_word}, {folder_count} {folder_word}");
            path_row = path_row.child(
                div()
                    .flex_shrink_0()
                    .child(SharedString::from(counts_label)),
            );
        }

        let selected_count = self.visible_selected_count();
        let default_dim = if palette.dark {
            rgb(0x525762).into()
        } else {
            palette.dim
        };
        let active_meta_color = if palette.dark {
            rgb(0x9BA1AE).into()
        } else {
            palette.muted
        };

        let (secondary_text, secondary_color) = if let Some(ref note) = self.status_note {
            (SharedString::from(note.clone()), active_meta_color)
        } else if selected_count > 0 {
            (
                SharedString::from(format!("{selected_count} selected")),
                active_meta_color,
            )
        } else {
            (
                SharedString::from("Cmd-click to select, Shift-click for a range."),
                default_dim,
            )
        };

        div()
            .w_full()
            .flex_shrink_0()
            .px(px(12.0))
            .py(px(8.0))
            .border_t_1()
            .border_color(palette.dark_tint(0.06, palette.border))
            .flex()
            .flex_col()
            .child(path_row)
            .child(
                div()
                    .mt(px(2.0))
                    .truncate()
                    .font_family(sans_font())
                    .text_size(px(10.5))
                    .text_color(secondary_color)
                    .child(secondary_text),
            )
            .into_any_element()
    }

    fn render_visible_rows(
        &self,
        visible_range: Range<usize>,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let filtering = !self.search_query.trim().is_empty();
        let end = visible_range.end.min(self.visible_cache.len());
        let start = visible_range.start.min(end);
        let slice = &self.visible_cache[start..end];
        let mut rows = Vec::with_capacity(slice.len());

        for (offset, node) in slice.iter().enumerate() {
            let idx = start + offset;
            let is_collapsed = !filtering && self.collapsed_dirs.contains(&node.path);
            let is_selected = self.selected_paths.contains(&node.path);
            let is_cut = self.is_cut_in_clipboard(&node.rel_path);
            rows.push(self.render_row(
                idx,
                node,
                is_collapsed,
                is_selected,
                is_cut,
                filtering,
                palette,
                cx,
            ));
        }

        rows
    }

    #[allow(clippy::too_many_arguments)]
    fn render_row(
        &self,
        idx: usize,
        node: &FileNode,
        is_collapsed: bool,
        is_selected: bool,
        is_cut: bool,
        filtering: bool,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let indent_px = 10.0 + (node.depth.min(10) as f32) * 14.0;
        let row_id = ElementId::Name(SharedString::from(format!(
            "file-tree-row-{idx}-{}",
            node.rel_path
        )));

        let glyph_color = if is_selected {
            palette.accent
        } else if palette.dark {
            rgb(0x7B808A).into()
        } else {
            palette.muted
        };
        let mut twistie = div().size(px(11.0)).flex_shrink_0();
        if node.is_dir() {
            let arrow = if is_collapsed {
                UiGlyph::ChevronRight
            } else {
                UiGlyph::ChevronDown
            };
            twistie = twistie.child(icons::render_glyph(arrow, 11.0, glyph_color));
        }

        let glyph = if !node.is_dir() {
            UiGlyph::File
        } else if is_collapsed {
            UiGlyph::Folder
        } else {
            UiGlyph::FolderOpen
        };
        let icon_slot = icons::render_glyph(glyph, 13.5, glyph_color);
        let name_color = if palette.dark && !is_selected {
            rgb(0xD8DBE0).into()
        } else {
            palette.fg
        };

        let hover_bg = if is_selected {
            palette.active_pill
        } else {
            palette.hover
        };

        let mut row = div()
            .id(row_id)
            .size_full()
            .pl(px(indent_px))
            .pr(px(10.0))
            .rounded(px(5.0))
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .flex()
            .items_center()
            .gap(px(5.0));

        if is_selected {
            row = row.bg(palette.active_pill);
        }
        if is_cut {
            row = row.opacity(0.55);
        }

        row = row.child(twistie).child(icon_slot).child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.5))
                .text_color(name_color)
                .child(SharedString::from(node.name.clone())),
        );

        if let Some(badge) = node.badge
            && node.viewer_kind().is_rich_preview()
        {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .px(px(4.0))
                    .py(px(0.5))
                    .rounded(px(3.5))
                    .bg(palette.elevated)
                    .border_1()
                    .border_color(palette.border)
                    .font_family(mono_font())
                    .text_size(px(9.5))
                    .text_color(palette.muted)
                    .child(badge),
            );
        }

        let click_path = node.path.clone();
        let right_full_path = node.path.clone();
        let right_rel_path = node.rel_path.clone();
        let is_dir = node.is_dir();

        row = row
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.focus_tree(window, cx);
                this.handle_row_click(click_path.clone(), is_dir, filtering, event, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.focus_tree(window, cx);
                    this.handle_row_right_click(
                        right_full_path.clone(),
                        right_rel_path.clone(),
                        is_dir,
                        event.position,
                        cx,
                    );
                }),
            );

        div()
            .w_full()
            .h(px(FILE_TREE_ROW_HEIGHT_PX))
            .overflow_hidden()
            .child(row)
            .into_any_element()
    }
}

fn render_empty_state(label: &'static str, palette: &BeepPalette) -> AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .p(px(24.0))
        .child(
            div()
                .font_family(sans_font())
                .text_size(px(12.5))
                .text_color(palette.muted)
                .child(label),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::fs;
    use std::path::{Path, PathBuf};

    use beep_app::RemoteFileEntry;
    use tempfile::tempdir;

    use super::{
        DEFAULT_MAX_FILE_ENTRIES, FILE_TREE_ROW_HEIGHT_PX, FileNodeKind, FileTreePane,
        FileViewerKind, extension_badge, file_name_error, is_previewable_path, join_rel_path,
        parent_rel_path, remote_entries_to_file_nodes, scan_project_files,
        scan_project_files_inner, scan_project_files_with_ignored, selection_roots,
        visible_file_nodes,
    };

    fn touch(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(path, b"fixture").expect("write fixture file");
    }

    #[test]
    fn skips_git_target_node_modules_worktrees_and_firecrawl_unless_show_ignored() {
        let dir = tempdir().expect("tempdir");
        let root = dir.path();

        touch(&root.join(".git/HEAD"));
        touch(&root.join("target/debug/beep-gpui"));
        touch(&root.join("node_modules/react/index.js"));
        touch(&root.join(".worktrees/feature/src/lib.rs"));
        touch(&root.join(".firecrawl/cache.json"));

        touch(&root.join("src/main.rs"));
        touch(&root.join("Cargo.toml"));

        let nodes = scan_project_files(root, DEFAULT_MAX_FILE_ENTRIES);
        let rels: Vec<&str> = nodes.iter().map(|n| n.rel_path.as_str()).collect();
        assert_eq!(rels, vec!["src", "src/main.rs", "Cargo.toml"]);

        let with_ignored = scan_project_files_with_ignored(root, DEFAULT_MAX_FILE_ENTRIES, true);
        let ignored_rels: Vec<&str> = with_ignored.iter().map(|n| n.rel_path.as_str()).collect();
        assert!(ignored_rels.contains(&"target"));
        assert!(ignored_rels.contains(&"node_modules"));
        assert!(!ignored_rels.contains(&".git"));
    }

    #[test]
    fn sorts_directories_first_then_alphabetical_files_at_each_level() {
        let dir = tempdir().expect("tempdir");
        let root = dir.path();

        touch(&root.join("zebra.rs"));
        touch(&root.join("Alpha.toml"));
        touch(&root.join("beta.md"));
        touch(&root.join("crates/app/lib.rs"));
        touch(&root.join("apps/zed.svg"));
        touch(&root.join("apps/ark.pdf"));
        touch(&root.join("apps/models/mesh.glb"));

        let nodes = scan_project_files(root, DEFAULT_MAX_FILE_ENTRIES);
        let summary: Vec<(&str, FileNodeKind, usize)> = nodes
            .iter()
            .map(|n| (n.rel_path.as_str(), n.kind, n.depth))
            .collect();

        assert_eq!(
            summary,
            vec![
                ("apps", FileNodeKind::Directory, 0),
                ("apps/models", FileNodeKind::Directory, 1),
                ("apps/models/mesh.glb", FileNodeKind::File, 2),
                ("apps/ark.pdf", FileNodeKind::File, 1),
                ("apps/zed.svg", FileNodeKind::File, 1),
                ("crates", FileNodeKind::Directory, 0),
                ("crates/app", FileNodeKind::Directory, 1),
                ("crates/app/lib.rs", FileNodeKind::File, 2),
                ("Alpha.toml", FileNodeKind::File, 0),
                ("beta.md", FileNodeKind::File, 0),
                ("zebra.rs", FileNodeKind::File, 0),
            ]
        );
    }

    #[test]
    fn enforces_max_entries_cap_without_exceeding_limit() {
        let dir = tempdir().expect("tempdir");
        let root = dir.path();

        for i in 0..40 {
            touch(&root.join(format!("dir_{i:02}/file_{i:02}.rs")));
            touch(&root.join(format!("top_{i:02}.rs")));
        }

        assert!(scan_project_files(root, 0).is_empty());

        let capped = scan_project_files(root, 15);
        assert_eq!(capped.len(), 15);
        assert!(capped.iter().all(|n| n.kind == FileNodeKind::Directory));
    }

    #[test]
    fn classifies_extension_badges_native_viewers_and_parses_svgs() {
        assert_eq!(FILE_TREE_ROW_HEIGHT_PX, 25.0);
        assert_eq!(extension_badge(Path::new("spec.pdf")), Some("PDF"));
        assert_eq!(extension_badge(Path::new("part.GLB")), Some("3D"));
        assert_eq!(extension_badge(Path::new("diagram.svg")), Some("SVG"));
        assert_eq!(extension_badge(Path::new("report.html")), Some("HTML"));
        assert_eq!(extension_badge(Path::new("theme.rs")), Some("RS"));
        assert_eq!(extension_badge(Path::new("justfile")), Some("JUST"));

        assert_eq!(
            FileViewerKind::for_path(Path::new("doc.pdf")),
            FileViewerKind::Pdf
        );
        assert_eq!(
            FileViewerKind::for_path(Path::new("chair.stl")),
            FileViewerKind::Model3d
        );
        assert_eq!(
            FileViewerKind::for_path(Path::new("qr.svg")),
            FileViewerKind::Svg
        );
        assert_eq!(
            FileViewerKind::for_path(Path::new("index.htm")),
            FileViewerKind::Html
        );
        assert_eq!(
            FileViewerKind::for_path(Path::new("lib.rs")),
            FileViewerKind::Code
        );
    }

    #[test]
    fn collapses_subtrees_and_preserves_ancestors_during_search() {
        let dir = tempdir().expect("tempdir");
        let root = dir.path();

        touch(&root.join("apps/gpui/theme.rs"));
        touch(&root.join("apps/gpui/preview.pdf"));
        touch(&root.join("crates/app/state.rs"));

        let nodes = scan_project_files(root, DEFAULT_MAX_FILE_ENTRIES);

        let mut collapsed = HashSet::<PathBuf>::new();
        collapsed.insert(root.join("apps"));

        let collapsed_view: Vec<&str> = visible_file_nodes(&nodes, &collapsed, "")
            .into_iter()
            .map(|n| n.rel_path.as_str())
            .collect();
        assert_eq!(
            collapsed_view,
            vec!["apps", "crates", "crates/app", "crates/app/state.rs"]
        );

        let search_view: Vec<&str> = visible_file_nodes(&nodes, &collapsed, "pdf")
            .into_iter()
            .map(|n| n.rel_path.as_str())
            .collect();
        assert_eq!(
            search_view,
            vec!["apps", "apps/gpui", "apps/gpui/preview.pdf"]
        );
    }

    #[test]
    fn remote_entries_to_file_nodes_builds_sorted_tree_with_badges_and_skips_ignored() {
        let root = Path::new("/srv/project/.worktrees/native-gpui");
        let entries = vec![
            RemoteFileEntry {
                path: "zebra.rs".into(),
                is_dir: false,
            },
            RemoteFileEntry {
                path: ".git/HEAD".into(),
                is_dir: false,
            },
            RemoteFileEntry {
                path: "target/debug/beep-gpui".into(),
                is_dir: false,
            },
            RemoteFileEntry {
                path: "node_modules/pkg/index.js".into(),
                is_dir: false,
            },
            RemoteFileEntry {
                path: ".worktrees/nested/lib.rs".into(),
                is_dir: false,
            },
            RemoteFileEntry {
                path: ".firecrawl/cache.json".into(),
                is_dir: false,
            },
            RemoteFileEntry {
                path: "apps".into(),
                is_dir: true,
            },
            RemoteFileEntry {
                path: "apps/zed.svg".into(),
                is_dir: false,
            },
            RemoteFileEntry {
                path: "apps/ark.pdf".into(),
                is_dir: false,
            },
            RemoteFileEntry {
                path: "apps/models/part.glb".into(),
                is_dir: false,
            },
            RemoteFileEntry {
                path: "crates/app/lib.rs".into(),
                is_dir: false,
            },
            RemoteFileEntry {
                path: "justfile".into(),
                is_dir: false,
            },
        ];

        let nodes = remote_entries_to_file_nodes(root, &entries, DEFAULT_MAX_FILE_ENTRIES, false);
        let summary: Vec<(&str, FileNodeKind, usize, Option<&str>)> = nodes
            .iter()
            .map(|n| (n.rel_path.as_str(), n.kind, n.depth, n.badge))
            .collect();

        assert_eq!(
            summary,
            vec![
                ("apps", FileNodeKind::Directory, 0, None),
                ("apps/models", FileNodeKind::Directory, 1, None),
                ("apps/models/part.glb", FileNodeKind::File, 2, Some("3D")),
                ("apps/ark.pdf", FileNodeKind::File, 1, Some("PDF")),
                ("apps/zed.svg", FileNodeKind::File, 1, Some("SVG")),
                ("crates", FileNodeKind::Directory, 0, None),
                ("crates/app", FileNodeKind::Directory, 1, None),
                ("crates/app/lib.rs", FileNodeKind::File, 2, Some("RS")),
                ("justfile", FileNodeKind::File, 0, Some("JUST")),
                ("zebra.rs", FileNodeKind::File, 0, Some("RS")),
            ]
        );
        assert_eq!(
            nodes[2].path,
            root.join("apps/models/part.glb"),
            "full remote path should resolve under worktree root"
        );

        let with_ignored =
            remote_entries_to_file_nodes(root, &entries, DEFAULT_MAX_FILE_ENTRIES, true);
        let ignored_rels: Vec<&str> = with_ignored.iter().map(|n| n.rel_path.as_str()).collect();
        assert!(ignored_rels.contains(&"target"));
        assert!(ignored_rels.contains(&"node_modules"));
        assert!(ignored_rels.contains(&".worktrees"));
        assert!(!ignored_rels.contains(&".git"));

        let capped = remote_entries_to_file_nodes(root, &entries, 4, false);
        assert_eq!(capped.len(), 4);
    }

    #[test]
    fn caches_visible_nodes_and_uniform_item_sizes_across_frames_until_inputs_change() {
        use std::rc::Rc;

        use gpui_kit::px;

        let root = Path::new("/srv/project");
        let entries: Vec<RemoteFileEntry> = (0..120)
            .map(|idx| RemoteFileEntry {
                path: format!("crates/mod_{:02}/file_{idx:03}.rs", idx / 10),
                is_dir: false,
            })
            .collect();

        let mut pane = FileTreePane::new_idle();
        pane.apply_remote_entries(root.to_path_buf(), &entries);

        // Fresh load collapses every directory so only top-level `crates` is visible initially.
        assert_eq!(pane.visible_cache.len(), 1);
        assert_eq!(pane.visible_cache[0].rel_path, "crates");
        assert_eq!(pane.item_sizes.len(), 1);

        // Expanding `crates` reveals its 12 module folders, each still collapsed.
        pane.apply_toggle_directory(&root.join("crates"));
        assert_eq!(pane.visible_cache.len(), 1 + 12);
        assert_eq!(pane.item_sizes.len(), 1 + 12);
        assert!(
            pane.item_sizes
                .iter()
                .all(|sz| sz.height == px(FILE_TREE_ROW_HEIGHT_PX))
        );

        // Same-root remote refresh preserves the user's expanded `crates` folder.
        pane.apply_remote_entries(root.to_path_buf(), &entries);
        assert_eq!(pane.visible_cache.len(), 1 + 12);

        // Steady-state frame check with unchanged query does zero work and keeps `Rc` identity.
        let sizes_ptr_before = Rc::clone(&pane.item_sizes);
        assert!(!pane.sync_search_query(""));
        assert!(Rc::ptr_eq(&sizes_ptr_before, &pane.item_sizes));

        // Filtering rebuilds visible_cache and expands matching ancestors automatically.
        assert!(pane.sync_search_query("file_042"));
        assert_eq!(
            pane.visible_cache
                .iter()
                .map(|n| n.rel_path.as_str())
                .collect::<Vec<_>>(),
            vec!["crates", "crates/mod_04", "crates/mod_04/file_042.rs"]
        );
        assert_eq!(pane.item_sizes.len(), 3);
    }

    #[test]
    fn open_root_defaults_all_directories_collapsed_and_preserves_expanded_on_same_root_rescan() {
        let dir = tempdir().expect("tempdir");
        let root = dir.path();

        touch(&root.join(".agents/skills/report.md"));
        touch(&root.join("apps/gpui/src/file_tree.rs"));
        touch(&root.join("crates/node/src/lib.rs"));
        touch(&root.join("Cargo.toml"));

        let mut pane = FileTreePane::new_idle();
        pane.open_root_sync(root.to_path_buf());

        let initial_visible: Vec<&str> = pane
            .visible_cache
            .iter()
            .map(|n| n.rel_path.as_str())
            .collect();
        assert_eq!(
            initial_visible,
            vec![".agents", "apps", "crates", "Cargo.toml"]
        );

        pane.apply_toggle_directory(&root.join("apps"));
        let expanded_visible: Vec<String> = pane
            .visible_cache
            .iter()
            .map(|n| n.rel_path.clone())
            .collect();
        assert_eq!(
            expanded_visible,
            vec![".agents", "apps", "apps/gpui", "crates", "Cargo.toml"]
        );

        // Re-opening the same root preserves expanded `apps` while keeping nested `apps/gpui` collapsed.
        pane.open_root_sync(root.to_path_buf());
        let after_refresh: Vec<String> = pane
            .visible_cache
            .iter()
            .map(|n| n.rel_path.clone())
            .collect();
        assert_eq!(after_refresh, expanded_visible);
    }

    #[test]
    fn async_scan_generation_discards_stale_results_and_tracks_loading_state() {
        let dir_a = tempdir().expect("tempdir a");
        let dir_b = tempdir().expect("tempdir b");
        touch(&dir_a.path().join("alpha.rs"));
        touch(&dir_b.path().join("src/beta.rs"));

        let mut pane = FileTreePane::new_idle();
        assert!(!pane.is_loading());
        assert_eq!(pane.scan_generation(), 0);

        let gen_a = pane.begin_local_scan(dir_a.path().to_path_buf());
        assert_eq!(gen_a, 1);
        assert!(pane.is_open());
        assert!(pane.is_loading());
        assert!(pane.nodes().is_empty());

        // Switching roots before scan A completes bumps scan_generation and clears old nodes.
        let gen_b = pane.begin_local_scan(dir_b.path().to_path_buf());
        assert_eq!(gen_b, 2);
        assert!(pane.is_loading());
        assert_eq!(pane.root(), Some(dir_b.path()));

        let (nodes_a, trunc_a) =
            scan_project_files_inner(dir_a.path(), DEFAULT_MAX_FILE_ENTRIES, false);
        assert!(
            !pane.finish_local_scan(gen_a, nodes_a, trunc_a),
            "stale scan generation must be ignored"
        );
        assert!(pane.is_loading());
        assert!(pane.nodes().is_empty());

        let (nodes_b, trunc_b) =
            scan_project_files_inner(dir_b.path(), DEFAULT_MAX_FILE_ENTRIES, false);
        assert!(pane.finish_local_scan(gen_b, nodes_b, trunc_b));
        assert!(!pane.is_loading());
        assert_eq!(pane.nodes().len(), 2);
        assert_eq!(pane.visible_cache.len(), 1);
        assert_eq!(pane.visible_cache[0].rel_path, "src");
    }

    #[test]
    fn selection_roots_drops_descendants_and_preserves_siblings() {
        let input: Vec<String> = vec![
            "src/sub/deep.rs".into(),
            "src".into(),
            "src/main.rs".into(),
            "src_util/helper.rs".into(),
            "crates/app/lib.rs".into(),
            "crates/other/mod.rs".into(),
            "Cargo.toml".into(),
            "src".into(),
        ];

        assert_eq!(
            selection_roots(&input),
            vec![
                "src",
                "src_util/helper.rs",
                "crates/app/lib.rs",
                "crates/other/mod.rs",
                "Cargo.toml",
            ]
        );
        assert_eq!(
            FileTreePane::selection_roots(&input),
            selection_roots(&input)
        );
    }

    #[test]
    fn file_name_error_rejects_invalid_names_and_accepts_valid_names() {
        for invalid in [
            "",
            "   ",
            ".",
            "..",
            "/",
            "src/main.rs",
            "\\",
            "src\\main.rs",
            "bad:name",
            "bad\0name",
            "bad\nname",
            ".git",
            ".GIT",
        ] {
            assert!(
                file_name_error(invalid).is_some(),
                "expected error for invalid file name {invalid:?}"
            );
        }

        for valid in [
            "main.rs",
            ".gitignore",
            ".env.example",
            "file_tree-v2.tsx",
            "my notes.md",
        ] {
            assert_eq!(
                file_name_error(valid),
                None,
                "expected valid file name {valid:?}"
            );
        }
        assert_eq!(FileTreePane::file_name_error(".."), file_name_error(".."));
    }

    #[test]
    fn can_paste_files_guards_self_descendants_and_mismatched_roots() {
        let root_a = PathBuf::from("/srv/project-a");
        let root_b = PathBuf::from("/srv/project-b");
        let entries = vec![
            RemoteFileEntry {
                path: "src/sub/lib.rs".into(),
                is_dir: false,
            },
            RemoteFileEntry {
                path: "other/mod.rs".into(),
                is_dir: false,
            },
        ];

        let mut pane = FileTreePane::new_idle();
        pane.apply_remote_entries(root_a.clone(), &entries);
        assert_eq!(pane.root_path(), Some(root_a.as_path()));
        assert!(!pane.can_paste_files(""));
        assert_eq!(pane.clipboard_info(), None);

        for cut in [false, true] {
            pane.set_clipboard_inner(vec!["src".into(), "src/sub/lib.rs".into()], cut);
            assert_eq!(
                pane.clipboard_info(),
                Some((vec!["src".to_owned()], cut)),
                "clipboard should store deduplicated selection roots"
            );
            assert_eq!(
                pane.status_note(),
                Some(if cut { "Cut 1 item" } else { "Copied 1 item" })
            );

            assert!(!pane.can_paste_files("src"));
            assert!(!pane.can_paste_files("src/sub"));
            assert!(!pane.can_paste_files("src/sub/nested"));

            assert!(pane.can_paste_files(""));
            assert!(pane.can_paste_files("other"));
            assert!(pane.can_paste_files("src_other"));

            assert_eq!(pane.is_cut_in_clipboard("src"), cut);
            assert_eq!(pane.is_cut_in_clipboard("src/sub/lib.rs"), cut);
            assert!(!pane.is_cut_in_clipboard("other/mod.rs"));
            assert!(!pane.is_cut_in_clipboard("src_other"));
        }

        // Switching to a different root invalidates pasting until returning to the matching root.
        pane.apply_remote_entries(root_b, &entries);
        assert!(!pane.can_paste_files(""));
        assert!(!pane.can_paste_files("other"));
        assert_eq!(pane.clipboard_info(), None);
        assert!(!pane.is_cut_in_clipboard("src"));

        pane.apply_remote_entries(root_a, &entries);
        assert!(pane.can_paste_files("other"));
        assert!(pane.can_paste_files(""));
    }

    #[test]
    fn path_and_preview_helpers_handle_relative_paths_and_extensions() {
        assert_eq!(parent_rel_path(""), "");
        assert_eq!(parent_rel_path("Cargo.toml"), "");
        assert_eq!(parent_rel_path("src/main.rs"), "src");
        assert_eq!(
            parent_rel_path("apps/gpui/src/file_tree.rs"),
            "apps/gpui/src"
        );
        assert_eq!(parent_rel_path("src/sub/"), "src");

        assert_eq!(join_rel_path("", "Cargo.toml"), "Cargo.toml");
        assert_eq!(join_rel_path("src", "main.rs"), "src/main.rs");
        assert_eq!(join_rel_path("src/", "main.rs"), "src/main.rs");
        assert_eq!(
            FileTreePane::join_rel_path("apps/gpui", "lib.rs"),
            "apps/gpui/lib.rs"
        );

        for previewable in [
            "capture.png",
            "photo.JPG",
            "photo.jpeg",
            "hero.webp",
            "anim.gif",
            "page.html",
            "index.HTM",
            "icon.svg",
            "spec.PDF",
            "mesh.glb",
            "scene.gltf",
            "part.obj",
            "bracket.STL",
            "README.md",
            "notes.MARKDOWN",
        ] {
            assert!(
                is_previewable_path(previewable),
                "expected {previewable} to be previewable"
            );
        }

        for non_previewable in ["main.rs", "Cargo.toml", "index.ts", "justfile", ""] {
            assert!(
                !is_previewable_path(non_previewable),
                "expected {non_previewable} not to be previewable"
            );
        }

        let mut pane = FileTreePane::new_idle();
        pane.root = Some(PathBuf::from("/srv/project"));
        assert_eq!(pane.destination_dir_for(None, true), "");
        assert_eq!(pane.destination_dir_for(Some("src"), true), "src");
        assert_eq!(pane.destination_dir_for(Some("src/main.rs"), false), "src");
        assert_eq!(pane.destination_dir_for(Some("Cargo.toml"), false), "");
    }

    #[test]
    fn multi_select_right_click_and_keyboard_navigation_preserve_tree_invariants() {
        let root = Path::new("/srv/project");
        let entries = vec![
            RemoteFileEntry {
                path: "src/a.rs".into(),
                is_dir: false,
            },
            RemoteFileEntry {
                path: "src/b.rs".into(),
                is_dir: false,
            },
            RemoteFileEntry {
                path: "Cargo.toml".into(),
                is_dir: false,
            },
            RemoteFileEntry {
                path: "README.md".into(),
                is_dir: false,
            },
        ];

        let mut pane = FileTreePane::new_idle();
        pane.apply_remote_entries(root.to_path_buf(), &entries);

        // Expand `src` via keyboard folder-expand helper after selecting row 0 (`src`).
        assert_eq!(pane.move_selection_by(1, None, false), Some(0));
        assert_eq!(pane.selected_paths_roots(), vec!["src"]);
        assert!(pane.set_selected_folder_expanded(true));
        assert_eq!(
            pane.visible_cache
                .iter()
                .map(|n| n.rel_path.as_str())
                .collect::<Vec<_>>(),
            vec!["src", "src/a.rs", "src/b.rs", "Cargo.toml", "README.md"]
        );

        // Shift+Down twice selects `src`, `src/a.rs`, and `src/b.rs`; `selection_roots` collapses to `["src"]`.
        assert_eq!(pane.move_selection_by(1, None, true), Some(1));
        assert_eq!(pane.move_selection_by(1, None, true), Some(2));
        assert_eq!(pane.visible_selected_count(), 3);
        assert_eq!(pane.selected_paths_roots(), vec!["src"]);

        // Cmd+Click toggle adds `README.md`, and right-clicking an already-selected row preserves multi-selection.
        pane.toggle_select_path(root.join("README.md"));
        assert_eq!(pane.selected_paths_roots(), vec!["src", "README.md"]);
        pane.select_on_right_click(&root.join("src/a.rs"));
        assert_eq!(pane.selected_paths_roots(), vec!["src", "README.md"]);

        // Right-clicking an unselected row replaces selection with that single row.
        pane.select_on_right_click(&root.join("Cargo.toml"));
        assert_eq!(pane.selected_paths_roots(), vec!["Cargo.toml"]);
        assert_eq!(pane.active_paste_destination(), "");

        // Select-all selects every visible row and collapses descendants under `src`.
        assert!(pane.select_all_visible());
        assert_eq!(pane.visible_selected_count(), 5);
        assert_eq!(
            pane.selected_paths_roots(),
            vec!["src", "Cargo.toml", "README.md"]
        );
    }
}
