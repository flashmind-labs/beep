//! Native project file explorer panel (`FileTreePane`) and bounded directory scanner.
//!
//! Scans project trees without polling or file watchers, skipping heavy build and VCS
//! directories (`.git`, `target`, `node_modules`, `.worktrees`, `.firecrawl`) and capping
//! results to `DEFAULT_MAX_FILE_ENTRIES` (`500`) so huge repositories open immediately.

use std::cmp::Ordering;
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};

use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, ElementId, Entity, EventEmitter, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

use crate::theme::{BeepPalette, RADIUS_SM, mono_font, sans_font};

/// Default entry cap for project file scans so monorepos stay instant.
pub const DEFAULT_MAX_FILE_ENTRIES: usize = 500;

/// Fixed Calm + Diri toolbar height matching right-dock preview panes.
pub const FILE_TREE_TOOLBAR_HEIGHT_PX: f32 = 36.0;

/// Compact single-line height for each file or directory row.
pub const FILE_TREE_ROW_HEIGHT_PX: f32 = 26.0;

/// Safety bound on raw directory entries inspected in a single folder.
const MAX_RAW_DIRENTS_PER_DIR: usize = 4_096;

/// Directory and worktree metadata names skipped during project scans.
pub const IGNORED_DIR_NAMES: &[&str] =
    &[".git", "target", "node_modules", ".worktrees", ".firecrawl"];

/// Events emitted by [`FileTreePane`] to the parent workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileTreeEvent {
    /// User clicked a file row to open in the appropriate native GPUI viewer or code pane.
    OpenFile(PathBuf),
    /// User clicked the pane Close control.
    Close,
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
    scan_project_files_inner(root, max_entries).0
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

fn scan_project_files_inner(root: &Path, max_entries: usize) -> (Vec<FileNode>, bool) {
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

        let (entries, dir_overflowed) = read_sorted_dir_entries(&dir_path);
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

        for (entry_pos, entry) in entries.into_iter().enumerate() {
            if arena.len() >= max_entries {
                let _ = entry_pos;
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
            let (entries, _) = read_sorted_dir_entries(&arena[dir_idx].path);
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

fn read_sorted_dir_entries(dir: &Path) -> (Vec<RawDirEntry>, bool) {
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

        // In linked Git worktrees `.git` is a regular file; skip metadata names unconditionally.
        if is_ignored_dir_name(&name) {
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
            // Include symlinked files without recursing into symlinked directories.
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

/// Native GPUI project file explorer pane for the right dock or sidebar split.
pub struct FileTreePane {
    open: bool,
    root: Option<PathBuf>,
    nodes: Vec<FileNode>,
    truncated: bool,
    max_entries: usize,
    collapsed_dirs: HashSet<PathBuf>,
    selected_path: Option<PathBuf>,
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
    /// Creates a closed `FileTreePane` with its search input ready.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut pane = Self::new_idle();
        pane.ensure_search_input(window, cx);
        pane
    }

    /// Creates a closed `FileTreePane` without requiring a `Window` upfront.
    /// The search input is initialized lazily on first render.
    pub fn new_idle() -> Self {
        Self {
            open: false,
            root: None,
            nodes: Vec::new(),
            truncated: false,
            max_entries: DEFAULT_MAX_FILE_ENTRIES,
            collapsed_dirs: HashSet::new(),
            selected_path: None,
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

    /// Scans `root` (bounded to `DEFAULT_MAX_FILE_ENTRIES = 500`), marks the pane open,
    /// and notifies GPUI to render.
    pub fn open_root(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        let same_root = self.root.as_ref() == Some(&root);
        if !same_root {
            self.collapsed_dirs.clear();
            self.selected_path = None;
        }

        let (nodes, truncated) = scan_project_files_inner(&root, self.max_entries);
        self.open = true;
        self.root = Some(root);
        self.nodes = nodes;
        self.truncated = truncated;
        cx.notify();
    }

    /// Re-scans the current project root while preserving collapsed directory state.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let (nodes, truncated) = scan_project_files_inner(&root, self.max_entries);
        self.nodes = nodes;
        self.truncated = truncated;
        cx.notify();
    }

    /// Closes the file tree pane, clears cached entries, and emits [`FileTreeEvent::Close`].
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.nodes.clear();
        self.truncated = false;
        cx.emit(FileTreeEvent::Close);
        cx.notify();
    }

    /// True while the file tree pane is open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Currently opened project root directory, if any.
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// Bounded pre-order slice of scanned directories and files.
    pub fn nodes(&self) -> &[FileNode] {
        &self.nodes
    }

    /// True when the directory scan hit the `max_entries` ceiling.
    pub fn is_truncated(&self) -> bool {
        self.truncated
    }

    /// Currently selected file path, if any.
    pub fn selected_path(&self) -> Option<&Path> {
        self.selected_path.as_deref()
    }

    /// Overrides the maximum number of scanned entries (defaults to `500`).
    pub fn set_max_entries(&mut self, max_entries: usize) {
        self.max_entries = max_entries.max(1);
    }

    /// Toggles the collapsed/expanded state of a directory path.
    pub fn toggle_directory(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !self.collapsed_dirs.remove(path) {
            self.collapsed_dirs.insert(path.to_path_buf());
        }
        cx.notify();
    }

    /// Expands all directories in the tree.
    pub fn expand_all(&mut self, cx: &mut Context<Self>) {
        if !self.collapsed_dirs.is_empty() {
            self.collapsed_dirs.clear();
            cx.notify();
        }
    }

    /// Collapses every directory in the scanned tree.
    pub fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.collapsed_dirs = self
            .nodes
            .iter()
            .filter(|node| node.is_dir())
            .map(|node| node.path.clone())
            .collect();
        cx.notify();
    }

    /// Marks `path` as selected and emits [`FileTreeEvent::OpenFile`].
    pub fn select_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.selected_path = Some(path.clone());
        cx.emit(FileTreeEvent::OpenFile(path));
        cx.notify();
    }

    fn ensure_search_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(existing) = &self.search_input {
            return existing.clone();
        }

        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter files..."));
        let sub = cx.subscribe(&input, |_this, _state, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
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
        let search_input = self.ensure_search_input(window, cx);
        let query = search_input.read(cx).value().to_string();
        let filtering = !query.trim().is_empty();

        let header = self.render_toolbar(&palette, cx);

        let search_bar = div()
            .w_full()
            .flex_shrink_0()
            .px(px(10.0))
            .py(px(8.0))
            .bg(palette.sheet)
            .border_b_1()
            .border_color(palette.border)
            .child(
                Input::new(&search_input)
                    .cleanable(true)
                    .xsmall()
                    .bg(palette.elevated)
                    .border_color(palette.border),
            );

        let visible = visible_file_nodes(&self.nodes, &self.collapsed_dirs, &query);
        let body = if self.nodes.is_empty() {
            render_empty_state("No project files", &palette)
        } else if visible.is_empty() {
            render_empty_state("No matching files", &palette)
        } else {
            let mut list = div()
                .w_full()
                .px(px(6.0))
                .py(px(6.0))
                .flex()
                .flex_col()
                .gap(px(1.0));

            for (idx, node) in visible.into_iter().enumerate() {
                let is_collapsed = !filtering && self.collapsed_dirs.contains(&node.path);
                let is_selected =
                    node.is_file() && self.selected_path.as_deref() == Some(node.path.as_path());
                list = list.child(self.render_row(
                    idx,
                    node,
                    is_collapsed,
                    is_selected,
                    filtering,
                    &palette,
                    cx,
                ));
            }

            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .id("file-tree-scroll")
                .child(list)
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(palette.sheet)
            .border_l_1()
            .border_color(palette.border)
            .child(header)
            .child(search_bar)
            .child(body)
            .into_any_element()
    }
}

impl FileTreePane {
    fn render_toolbar(&self, palette: &BeepPalette, cx: &mut Context<Self>) -> AnyElement {
        let root_label = self
            .root
            .as_deref()
            .and_then(|p| {
                p.file_name()
                    .or_else(|| p.as_os_str().to_str().map(std::ffi::OsStr::new))
            })
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty());

        let mut left = div().flex().items_center().gap(px(8.0)).min_w_0().child(
            div()
                .font_family(sans_font())
                .text_size(px(12.5))
                .text_color(palette.fg)
                .child("Files"),
        );

        if let Some(folder_name) = root_label {
            left = left.child(
                div()
                    .min_w_0()
                    .truncate()
                    .px(px(6.0))
                    .py(px(1.5))
                    .rounded(px(RADIUS_SM))
                    .bg(palette.elevated)
                    .border_1()
                    .border_color(palette.border)
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(folder_name.to_owned())),
            );
        }

        let count_text = if self.truncated {
            format!("{}+", self.nodes.len())
        } else {
            self.nodes.len().to_string()
        };

        let right = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .flex_shrink_0()
            .child(
                div()
                    .pr(px(4.0))
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child(SharedString::from(count_text)),
            )
            .child(
                Button::new("file-tree-refresh")
                    .ghost()
                    .xsmall()
                    .label("Refresh")
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
            .child(
                Button::new("file-tree-close")
                    .ghost()
                    .xsmall()
                    .label("Close")
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            );

        div()
            .h(px(FILE_TREE_TOOLBAR_HEIGHT_PX))
            .flex_shrink_0()
            .w_full()
            .px(px(12.0))
            .bg(palette.frame)
            .border_b_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(left)
            .child(right)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_row(
        &self,
        idx: usize,
        node: &FileNode,
        is_collapsed: bool,
        is_selected: bool,
        filtering: bool,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let indent_px = 8.0 + (node.depth.min(10) as f32) * 14.0;
        let row_id = ElementId::Name(SharedString::from(format!(
            "file-tree-row-{idx}-{}",
            node.rel_path
        )));

        let twistie = if node.is_dir() {
            if is_collapsed { ">" } else { "v" }
        } else {
            ""
        };

        let display_name = if node.is_dir() {
            format!("{}/", node.name)
        } else {
            node.name.clone()
        };

        let name_color = if node.is_dir() {
            palette.muted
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
            .w_full()
            .h(px(FILE_TREE_ROW_HEIGHT_PX))
            .pl(px(indent_px))
            .pr(px(8.0))
            .rounded(px(RADIUS_SM))
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .flex()
            .items_center()
            .gap(px(4.0));

        if is_selected {
            row = row.bg(palette.active_pill);
        }

        row = row
            .child(
                div()
                    .w(px(12.0))
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child(twistie),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.0))
                    .text_color(name_color)
                    .child(SharedString::from(display_name)),
            );

        if let Some(badge) = node.badge {
            let rich = node.viewer_kind().is_rich_preview();
            let mut badge_el = div()
                .flex_shrink_0()
                .px(px(5.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .font_family(mono_font())
                .text_size(px(10.0))
                .text_color(if rich { palette.muted } else { palette.dim })
                .child(badge);

            if rich {
                badge_el = badge_el
                    .bg(palette.elevated)
                    .border_1()
                    .border_color(palette.border);
            }

            row = row.child(badge_el);
        }

        let target_path = node.path.clone();
        if node.is_dir() {
            row = row.on_click(cx.listener(move |this, _, _, cx| {
                if filtering {
                    this.collapsed_dirs.remove(&target_path);
                    cx.notify();
                } else {
                    this.toggle_directory(&target_path, cx);
                }
            }));
        } else {
            row = row.on_click(cx.listener(move |this, _, _, cx| {
                this.select_file(target_path.clone(), cx);
            }));
        }

        row.into_any_element()
    }
}

fn render_empty_state(label: &'static str, palette: &BeepPalette) -> AnyElement {
    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .p(px(24.0))
        .child(
            div()
                .font_family(sans_font())
                .text_size(px(13.0))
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

    use tempfile::tempdir;

    use super::{
        DEFAULT_MAX_FILE_ENTRIES, FileNodeKind, FileViewerKind, extension_badge,
        scan_project_files, visible_file_nodes,
    };

    fn touch(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(path, b"fixture").expect("write fixture file");
    }

    #[test]
    fn skips_git_target_node_modules_worktrees_and_firecrawl() {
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
    fn classifies_extension_badges_and_native_viewers() {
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

        // Searching pierces collapsed folders and retains ancestor directories.
        let search_view: Vec<&str> = visible_file_nodes(&nodes, &collapsed, "pdf")
            .into_iter()
            .map(|n| n.rel_path.as_str())
            .collect();
        assert_eq!(
            search_view,
            vec!["apps", "apps/gpui", "apps/gpui/preview.pdf"]
        );
    }
}
