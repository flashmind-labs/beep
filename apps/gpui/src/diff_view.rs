//! Scrollable side-pane unified diff viewer for worktree changes, ported 1:1
//! from original Beep (`diff.css`, `diff-summary.tsx`, `diff-file-header.tsx`,
//! `diff-chunk.tsx`, and `diff-status.tsx`).

use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use beep_app::{DiffFile, DiffLine, DiffLineKind, DiffScope, WorktreeDiff};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{VirtualListScrollHandle, v_virtual_list};
use gpui_kit::{
    AnyElement, App, Context, ElementId, EventEmitter, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, ScrollStrategy, SharedString, Size,
    StatefulInteractiveElement as _, Styled as _, Window, div, point, px, rgb, size,
};

use crate::icons::{self, UiGlyph};
use crate::theme::{BeepPalette, mono_font, sans_font};

/// Height of the top Changes summary strip (`32px`).
const SUMMARY_HEADER_HEIGHT_PX: f32 = 32.0;

/// Height of the flat borderless scope switches and bare Refresh icon button (`20px`).
const TOOLBAR_CONTROL_HEIGHT_PX: f32 = 20.0;

/// Height of each per-file header strip (`32px`).
const FILE_HEADER_HEIGHT_PX: f32 = 32.0;

/// Height of each `@@ ... @@` hunk separator strip (`24px`).
const HUNK_ROW_HEIGHT_PX: f32 = 24.0;

/// Crisp single-line height for unified diff code rows (`20px`).
const DIFF_ROW_HEIGHT_PX: f32 = 20.0;

/// Height of a folded-file or empty-file notice row (`24px`).
const FOLDED_NOTICE_HEIGHT_PX: f32 = 24.0;

/// Vertical gap row inserted between consecutive files in the virtualized diff list (`10px`).
const FILE_SPACER_HEIGHT_PX: f32 = 10.0;

/// Base width of each (`old` and `new`) line-number gutter column (`38px`).
const BASE_GUTTER_CELL_WIDTH_PX: f32 = 38.0;

/// Extra width added per digit beyond 4 digits so 10,000+ line files never clip.
const EXTRA_DIGIT_WIDTH_PX: f32 = 7.5;

/// Width of the `+` / `-` / ` ` diff sign column (`18px`).
const SIGN_COLUMN_WIDTH_PX: f32 = 18.0;

/// Width of the subtle left accent indicator on a keyboard-focused file header (`2px`).
const FOCUSED_FILE_BORDER_WIDTH_PX: f32 = 2.0;

/// Tab stop width matching `diff.css` (`tab-size: 4`).
const TAB_STOP_SPACES: usize = 4;

/// Number of proportional blocks in each file header's mini diffstat bar.
const DIFFSTAT_BLOCK_COUNT: usize = 5;

/// Single-letter git status badge inferred for a [`DiffFile`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileChangeStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
}

impl FileChangeStatus {
    /// Infers `A` / `D` / `R` / `M` from unified diff path and hunk coordinates.
    fn for_file(file: &DiffFile) -> Self {
        if file.path.contains(" => ") {
            return Self::Renamed;
        }

        let mut saw_hunk = false;
        let mut all_zero_old = true;
        let mut all_zero_new = true;
        let mut has_old_numbered_line = false;
        let mut has_new_numbered_line = false;

        for line in &file.lines {
            match line.kind {
                DiffLineKind::HunkHeader => {
                    saw_hunk = true;
                    let (zero_old, zero_new) = hunk_zero_sides(&line.text);
                    all_zero_old &= zero_old;
                    all_zero_new &= zero_new;
                }
                DiffLineKind::Context | DiffLineKind::Removed => {
                    if line.old_line.is_some() {
                        has_old_numbered_line = true;
                    }
                    if line.new_line.is_some() {
                        has_new_numbered_line = true;
                    }
                }
                DiffLineKind::Added => {
                    if line.new_line.is_some() {
                        has_new_numbered_line = true;
                    }
                }
            }
        }

        if saw_hunk && all_zero_old && file.deletions == 0 && !has_old_numbered_line {
            Self::Added
        } else if saw_hunk && all_zero_new && file.additions == 0 && !has_new_numbered_line {
            Self::Deleted
        } else {
            Self::Modified
        }
    }

    const fn letter(self) -> &'static str {
        match self {
            Self::Modified => "M",
            Self::Added => "A",
            Self::Deleted => "D",
            Self::Renamed => "R",
        }
    }

    /// Semantic status color matching `diff.css` (`.dv-st.A/D/M/R`).
    fn color(self, palette: &BeepPalette) -> Hsla {
        match self {
            Self::Added => palette.ok,
            Self::Deleted => palette.err,
            Self::Modified => palette.warn,
            Self::Renamed => palette.link,
        }
    }
}

/// One cell in a file header's 5-block proportional diffstat bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiffStatBlock {
    Added,
    Removed,
    Neutral,
}

/// Events emitted by [`DiffPane`] when the user changes scope, clicks Refresh, or loads an omitted file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffPaneEvent {
    SetScope(DiffScope),
    Refresh,
    LoadFile(String),
}

/// Cached file and line totals precomputed once per diff revision.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiffSummary {
    pub file_count: usize,
    pub added: usize,
    pub removed: usize,
}

impl DiffSummary {
    fn from_diff(diff: Option<&WorktreeDiff>) -> Self {
        let Some(worktree) = diff else {
            return Self::default();
        };
        let sum_added: usize = worktree.files.iter().map(|f| f.additions).sum();
        let sum_removed: usize = worktree.files.iter().map(|f| f.deletions).sum();
        Self {
            file_count: worktree.files.len(),
            added: worktree.total_additions.max(sum_added),
            removed: worktree.total_deletions.max(sum_removed),
        }
    }
}

/// Flattened row inside [`DiffPane`]'s virtualized list, each with an exact pixel height.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffRow {
    FileHeader { file_idx: usize },
    HunkHeader { file_idx: usize, line_idx: usize },
    CodeLine { file_idx: usize, line_idx: usize },
    FoldedNotice { file_idx: usize, line_count: usize },
    FileSpacer,
}

impl DiffRow {
    /// Fixed layout height in pixels matching `item_sizes` passed to `v_virtual_list`.
    pub const fn height_px(self) -> f32 {
        match self {
            Self::FileHeader { .. } => FILE_HEADER_HEIGHT_PX,
            Self::HunkHeader { .. } => HUNK_ROW_HEIGHT_PX,
            Self::CodeLine { .. } => DIFF_ROW_HEIGHT_PX,
            Self::FoldedNotice { .. } => FOLDED_NOTICE_HEIGHT_PX,
            Self::FileSpacer => FILE_SPACER_HEIGHT_PX,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct CachedFileMeta {
    status: FileChangeStatus,
    gutter_cell_px: f32,
}

impl CachedFileMeta {
    fn for_file(file: &DiffFile) -> Self {
        Self {
            status: FileChangeStatus::for_file(file),
            gutter_cell_px: gutter_cell_width_px(file),
        }
    }
}

/// Flattens a [`WorktreeDiff`] into virtualized [`DiffRow`] entries and their fixed `Size<Pixels>`.
pub fn flatten_diff_rows(
    diff: &WorktreeDiff,
    folded_files: &HashSet<String>,
) -> (Vec<DiffRow>, Rc<Vec<Size<Pixels>>>) {
    if diff.files.is_empty() {
        return (Vec::new(), Rc::new(Vec::new()));
    }

    let estimated_rows: usize = diff
        .files
        .iter()
        .map(|f| {
            if folded_files.contains(&f.path) || f.lines.is_empty() {
                2
            } else {
                1 + f.lines.len()
            }
        })
        .sum::<usize>()
        + diff.files.len().saturating_sub(1);

    let mut rows = Vec::with_capacity(estimated_rows);
    let mut sizes = Vec::with_capacity(estimated_rows);
    let push_row = |row: DiffRow, rows: &mut Vec<DiffRow>, sizes: &mut Vec<Size<Pixels>>| {
        rows.push(row);
        sizes.push(size(px(0.0), px(row.height_px())));
    };

    for (file_idx, file) in diff.files.iter().enumerate() {
        if file_idx > 0 {
            push_row(DiffRow::FileSpacer, &mut rows, &mut sizes);
        }

        push_row(DiffRow::FileHeader { file_idx }, &mut rows, &mut sizes);

        if folded_files.contains(&file.path) {
            push_row(
                DiffRow::FoldedNotice {
                    file_idx,
                    line_count: file.lines.len(),
                },
                &mut rows,
                &mut sizes,
            );
        } else if file.lines.is_empty() {
            push_row(
                DiffRow::FoldedNotice {
                    file_idx,
                    line_count: 0,
                },
                &mut rows,
                &mut sizes,
            );
        } else {
            for (line_idx, line) in file.lines.iter().enumerate() {
                let row = if line.kind == DiffLineKind::HunkHeader {
                    DiffRow::HunkHeader { file_idx, line_idx }
                } else {
                    DiffRow::CodeLine { file_idx, line_idx }
                };
                push_row(row, &mut rows, &mut sizes);
            }
        }
    }

    (rows, Rc::new(sizes))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum FocusedFoldOutcome {
    Toggled,
    LoadFile(String),
    Noop,
}

/// Virtualized Changes diff viewer entity rendering only visible rows via `v_virtual_list`.
pub struct DiffPane {
    has_synced: bool,
    diff: Option<Arc<WorktreeDiff>>,
    revision: u64,
    loading: bool,
    scope: DiffScope,
    fallback_branch: Option<String>,
    summary: DiffSummary,
    file_metas: Vec<CachedFileMeta>,
    folded_files: HashSet<String>,
    focused_file_idx: Option<usize>,
    rows: Vec<DiffRow>,
    item_sizes: Rc<Vec<Size<Pixels>>>,
    scroll_handle: VirtualListScrollHandle,
}

impl EventEmitter<DiffPaneEvent> for DiffPane {}

impl Default for DiffPane {
    fn default() -> Self {
        Self::new_idle()
    }
}

impl DiffPane {
    /// Creates an empty virtualized `DiffPane`.
    pub fn new(_window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self::new_idle()
    }

    /// Creates an empty `DiffPane` without requiring a `Window` upfront.
    pub fn new_idle() -> Self {
        Self {
            has_synced: false,
            diff: None,
            revision: 0,
            loading: false,
            scope: DiffScope::Branch,
            fallback_branch: None,
            summary: DiffSummary::default(),
            file_metas: Vec::new(),
            folded_files: HashSet::new(),
            focused_file_idx: None,
            rows: Vec::new(),
            item_sizes: Rc::new(Vec::new()),
            scroll_handle: VirtualListScrollHandle::new(),
        }
    }

    /// Synchronizes the pane with the latest worktree diff snapshot.
    ///
    /// Returns immediately in O(1) with zero work and zero `cx.notify()` when
    /// `(revision, loading, scope, fallback_branch)` match the already-synced state.
    pub fn sync(
        &mut self,
        diff: Option<Arc<WorktreeDiff>>,
        revision: u64,
        loading: bool,
        scope: DiffScope,
        fallback_branch: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.apply_sync(diff, revision, loading, scope, fallback_branch) {
            cx.notify();
        }
    }

    /// Current diff scope (`Branch` or `Uncommitted`).
    pub const fn scope(&self) -> DiffScope {
        self.scope
    }

    /// True while a diff refresh RPC/command is in flight.
    pub const fn loading(&self) -> bool {
        self.loading
    }

    /// Last synced diff revision number.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Cached summary counts for the active diff snapshot.
    pub const fn summary(&self) -> DiffSummary {
        self.summary
    }

    /// Total number of flattened virtual rows currently active.
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// Flattened virtual row slice for O(1) indexing.
    pub fn rows(&self) -> &[DiffRow] {
        &self.rows
    }

    /// True when `path` is currently collapsed in the diff list.
    pub fn is_file_folded(&self, path: &str) -> bool {
        self.folded_files.contains(path)
    }

    /// Toggles the folded state of `path` and rebuilds the virtualized row table.
    pub fn toggle_file_fold(&mut self, path: &str, cx: &mut Context<Self>) {
        self.apply_toggle_file_fold(path);
        cx.notify();
    }

    /// Currently keyboard-focused file index (`j`/`k` review navigation), if any.
    pub fn focused_file_index(&self) -> Option<usize> {
        self.focused_file_idx
    }

    /// Advances `focused_file_idx` (starting at `0`, clamping at `files.len() - 1`),
    /// scrolls its `DiffRow::FileHeader` to the top of the viewport, and notifies GPUI.
    pub fn focus_next_file(&mut self, cx: &mut Context<Self>) {
        if let Some(row_idx) = self.apply_focus_next_file() {
            self.scroll_handle
                .scroll_to_item(row_idx, ScrollStrategy::Top);
            cx.notify();
        }
    }

    /// Steps `focused_file_idx` backward (starting at `0`, clamping at `0`),
    /// scrolls its `DiffRow::FileHeader` to the top of the viewport, and notifies GPUI.
    pub fn focus_prev_file(&mut self, cx: &mut Context<Self>) {
        if let Some(row_idx) = self.apply_focus_prev_file() {
            self.scroll_handle
                .scroll_to_item(row_idx, ScrollStrategy::Top);
            cx.notify();
        }
    }

    /// Folds or unfolds `focused_file_idx.unwrap_or(0)` (or emits [`DiffPaneEvent::LoadFile`]
    /// when the focused file is a loadable `left_out` file).
    pub fn toggle_focused_file_fold(&mut self, cx: &mut Context<Self>) {
        match self.apply_toggle_focused_file_fold() {
            FocusedFoldOutcome::Toggled => {
                cx.notify();
            }
            FocusedFoldOutcome::LoadFile(path) => {
                cx.emit(DiffPaneEvent::LoadFile(path));
                cx.notify();
            }
            FocusedFoldOutcome::Noop => {}
        }
    }

    fn apply_sync(
        &mut self,
        diff: Option<Arc<WorktreeDiff>>,
        revision: u64,
        loading: bool,
        scope: DiffScope,
        fallback_branch: Option<String>,
    ) -> bool {
        if self.has_synced
            && self.diff.is_some() == diff.is_some()
            && revision == self.revision
            && loading == self.loading
            && scope == self.scope
            && fallback_branch == self.fallback_branch
        {
            return false;
        }

        let scope_changed = self.has_synced && self.scope != scope;
        let same_arc = match (&self.diff, &diff) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        let diff_changed = !self.has_synced || revision != self.revision || !same_arc;

        self.has_synced = true;
        self.revision = revision;
        self.loading = loading;
        self.scope = scope;
        self.fallback_branch = fallback_branch;

        if scope_changed {
            self.scroll_handle
                .base_handle()
                .set_offset(point(px(0.0), px(0.0)));
        }

        if diff_changed {
            self.diff = diff;
            self.focused_file_idx = None;
            if let Some(worktree) = self.diff.as_deref() {
                if !self.folded_files.is_empty() && !worktree.files.is_empty() {
                    self.folded_files
                        .retain(|path| worktree.files.iter().any(|f| &f.path == path));
                }
                self.summary = DiffSummary::from_diff(Some(worktree));
                self.file_metas = worktree
                    .files
                    .iter()
                    .map(CachedFileMeta::for_file)
                    .collect();
                let (rows, sizes) = flatten_diff_rows(worktree, &self.folded_files);
                self.rows = rows;
                self.item_sizes = sizes;
            } else {
                self.summary = DiffSummary::default();
                self.file_metas.clear();
                self.rows.clear();
                self.item_sizes = Rc::new(Vec::new());
            }
        }

        true
    }

    fn apply_toggle_file_fold(&mut self, path: &str) {
        if !self.folded_files.remove(path) {
            self.folded_files.insert(path.to_owned());
        }
        self.rebuild_rows();
    }

    fn file_header_row_index(&self, target_file_idx: usize) -> Option<usize> {
        self.rows.iter().position(
            |row| matches!(row, DiffRow::FileHeader { file_idx } if *file_idx == target_file_idx),
        )
    }

    fn apply_focus_next_file(&mut self) -> Option<usize> {
        let file_count = self.diff.as_deref().map_or(0, |d| d.files.len());
        if file_count == 0 {
            self.focused_file_idx = None;
            return None;
        }
        let next_idx = match self.focused_file_idx {
            Some(cur) => (cur + 1).min(file_count - 1),
            None => 0,
        };
        self.focused_file_idx = Some(next_idx);
        self.file_header_row_index(next_idx)
    }

    fn apply_focus_prev_file(&mut self) -> Option<usize> {
        let file_count = self.diff.as_deref().map_or(0, |d| d.files.len());
        if file_count == 0 {
            self.focused_file_idx = None;
            return None;
        }
        let prev_idx = match self.focused_file_idx {
            Some(cur) => cur.saturating_sub(1),
            None => 0,
        };
        self.focused_file_idx = Some(prev_idx);
        self.file_header_row_index(prev_idx)
    }

    fn apply_toggle_focused_file_fold(&mut self) -> FocusedFoldOutcome {
        let target_idx = self.focused_file_idx.unwrap_or(0);
        let Some((path, loadable_left_out, binary_left_out)) = self
            .diff
            .as_deref()
            .and_then(|d| d.files.get(target_idx))
            .map(|file| {
                (
                    file.path.clone(),
                    is_loadable_left_out(file),
                    is_binary_left_out(file),
                )
            })
        else {
            return FocusedFoldOutcome::Noop;
        };

        self.focused_file_idx = Some(target_idx);

        if loadable_left_out {
            self.folded_files.remove(&path);
            return FocusedFoldOutcome::LoadFile(path);
        }
        if binary_left_out {
            return FocusedFoldOutcome::Toggled;
        }
        self.apply_toggle_file_fold(&path);
        FocusedFoldOutcome::Toggled
    }

    fn toggle_fold_by_index(&mut self, file_idx: usize, cx: &mut Context<Self>) {
        let Some(path) = self
            .diff
            .as_ref()
            .and_then(|d| d.files.get(file_idx))
            .map(|f| f.path.clone())
        else {
            return;
        };
        self.apply_toggle_file_fold(&path);
        cx.notify();
    }

    fn on_file_header_click(&mut self, file_idx: usize, cx: &mut Context<Self>) {
        let Some(file) = self.diff.as_deref().and_then(|d| d.files.get(file_idx)) else {
            return;
        };
        if is_loadable_left_out(file) {
            let path = file.path.clone();
            self.folded_files.remove(&path);
            cx.emit(DiffPaneEvent::LoadFile(path));
            return;
        }
        if is_binary_left_out(file) {
            return;
        }
        self.toggle_fold_by_index(file_idx, cx);
    }

    fn request_load_file_by_index(&mut self, file_idx: usize, cx: &mut Context<Self>) {
        let Some(file) = self.diff.as_deref().and_then(|d| d.files.get(file_idx)) else {
            return;
        };
        if !is_loadable_left_out(file) {
            return;
        }
        let path = file.path.clone();
        self.folded_files.remove(&path);
        cx.emit(DiffPaneEvent::LoadFile(path));
    }

    fn rebuild_rows(&mut self) {
        if let Some(worktree) = self.diff.as_deref() {
            let (rows, sizes) = flatten_diff_rows(worktree, &self.folded_files);
            self.rows = rows;
            self.item_sizes = sizes;
        } else {
            self.rows.clear();
            self.item_sizes = Rc::new(Vec::new());
        }
    }

    fn render_visible_rows(
        &self,
        visible_range: Range<usize>,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(worktree) = self.diff.as_deref() else {
            return Vec::new();
        };

        let end = visible_range.end.min(self.rows.len());
        let start = visible_range.start.min(end);
        let slice = &self.rows[start..end];
        let mut elements = Vec::with_capacity(slice.len());

        for &row in slice {
            let element = match row {
                DiffRow::FileHeader { file_idx } => {
                    let Some(file) = worktree.files.get(file_idx) else {
                        elements.push(div().h(px(FILE_HEADER_HEIGHT_PX)).into_any_element());
                        continue;
                    };
                    let meta = self
                        .file_metas
                        .get(file_idx)
                        .copied()
                        .unwrap_or_else(|| CachedFileMeta::for_file(file));
                    let is_folded = self.folded_files.contains(&file.path);
                    self.render_virtual_file_header(
                        file,
                        file_idx,
                        meta.status,
                        is_folded,
                        palette,
                        cx,
                    )
                }
                DiffRow::HunkHeader { file_idx, line_idx } => {
                    let Some(file) = worktree.files.get(file_idx) else {
                        elements.push(div().h(px(HUNK_ROW_HEIGHT_PX)).into_any_element());
                        continue;
                    };
                    let Some(line) = file.lines.get(line_idx) else {
                        elements.push(div().h(px(HUNK_ROW_HEIGHT_PX)).into_any_element());
                        continue;
                    };
                    let gutter_px = self
                        .file_metas
                        .get(file_idx)
                        .map_or(BASE_GUTTER_CELL_WIDTH_PX, |m| m.gutter_cell_px);
                    render_hunk_header_row(&line.text, gutter_px, palette)
                }
                DiffRow::CodeLine { file_idx, line_idx } => {
                    let Some(file) = worktree.files.get(file_idx) else {
                        elements.push(div().h(px(DIFF_ROW_HEIGHT_PX)).into_any_element());
                        continue;
                    };
                    let Some(line) = file.lines.get(line_idx) else {
                        elements.push(div().h(px(DIFF_ROW_HEIGHT_PX)).into_any_element());
                        continue;
                    };
                    let gutter_px = self
                        .file_metas
                        .get(file_idx)
                        .map_or(BASE_GUTTER_CELL_WIDTH_PX, |m| m.gutter_cell_px);
                    render_diff_line(line, gutter_px, palette)
                }
                DiffRow::FoldedNotice {
                    file_idx,
                    line_count,
                } => {
                    let status = self
                        .file_metas
                        .get(file_idx)
                        .map_or(FileChangeStatus::Modified, |m| m.status);
                    let is_folded = worktree
                        .files
                        .get(file_idx)
                        .is_some_and(|f| self.folded_files.contains(&f.path));
                    self.render_virtual_folded_notice(
                        file_idx, line_count, status, is_folded, palette, cx,
                    )
                }
                DiffRow::FileSpacer => div()
                    .w_full()
                    .h(px(FILE_SPACER_HEIGHT_PX))
                    .bg(palette.bg_base)
                    .into_any_element(),
            };
            elements.push(element);
        }

        elements
    }

    fn render_virtual_file_header(
        &self,
        file: &DiffFile,
        file_idx: usize,
        status: FileChangeStatus,
        is_folded: bool,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette_copy = *palette;
        let loadable_left_out = is_loadable_left_out(file);
        let binary_left_out = is_binary_left_out(file);
        let header_bg = if palette.dark {
            palette.bg_surface
        } else {
            Hsla::from(rgb(0xF4F5F8))
        };
        let (dir_prefix, basename) = split_file_path(&file.path);

        let mut path_row = div()
            .flex()
            .items_center()
            .min_w_0()
            .overflow_hidden()
            .font_family(mono_font())
            .text_size(px(12.5))
            .font_weight(FontWeight::NORMAL);

        if dir_prefix.is_empty() {
            path_row = path_row.child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::NORMAL)
                    .text_color(palette.fg)
                    .child(SharedString::from(basename.to_owned())),
            );
        } else {
            path_row = path_row
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::NORMAL)
                        .text_color(palette.muted)
                        .child(SharedString::from(dir_prefix.to_owned())),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_weight(FontWeight::NORMAL)
                        .text_color(palette.fg)
                        .child(SharedString::from(basename.to_owned())),
                );
        }

        let left = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .child(
                div()
                    .w(px(12.0))
                    .h(px(12.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icons::chevron(
                        !(is_folded || loadable_left_out),
                        palette.dim,
                    )),
            )
            .child(
                div()
                    .w(px(13.0))
                    .flex_shrink_0()
                    .text_center()
                    .font_family(mono_font())
                    .text_size(px(10.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(status.color(palette))
                    .child(status.letter()),
            )
            .child(path_row);

        let right = div()
            .flex()
            .items_center()
            .gap(px(7.0))
            .flex_shrink_0()
            .child(render_stat_counts(
                file.additions,
                file.deletions,
                false,
                palette,
            ))
            .child(render_diffstat_bar(file.additions, file.deletions, palette));

        let is_focused = self.focused_file_idx == Some(file_idx);

        let mut header = div()
            .id(ElementId::Name(SharedString::from(format!(
                "diff-file-header-{file_idx}"
            ))))
            .relative()
            .h(px(FILE_HEADER_HEIGHT_PX))
            .w_full()
            .px(px(10.0))
            .bg(header_bg)
            .border_b_1()
            .border_color(palette.border)
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(left)
            .child(right);

        if is_focused {
            header = header.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(FOCUSED_FILE_BORDER_WIDTH_PX))
                    .bg(palette.accent),
            );
        }

        if !binary_left_out {
            header = header
                .cursor_pointer()
                .hover(move |s| s.bg(palette_copy.bg_hover))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.on_file_header_click(file_idx, cx);
                }));
        }

        if file_idx > 0 {
            header = header.border_t_1();
        }

        header.into_any_element()
    }

    fn render_virtual_folded_notice(
        &self,
        file_idx: usize,
        line_count: usize,
        status: FileChangeStatus,
        is_folded: bool,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette_copy = *palette;
        let file_opt = self.diff.as_deref().and_then(|d| d.files.get(file_idx));
        let left_out_reason = file_opt
            .filter(|f| f.lines.is_empty())
            .and_then(|f| f.left_out_reason.as_deref());
        let loadable_left_out = file_opt.is_some_and(is_loadable_left_out);

        let note = if is_folded && line_count > 0 {
            let noun = if line_count == 1 { "line" } else { "lines" };
            format!(
                "{} diff {noun} collapsed, click to expand",
                format_grouped_usize(line_count)
            )
        } else if let Some(reason) = left_out_reason {
            reason.to_owned()
        } else if status == FileChangeStatus::Renamed {
            "Renamed without line changes.".to_owned()
        } else {
            "No line changes shown.".to_owned()
        };

        let text_color = if loadable_left_out {
            palette.link
        } else {
            palette.muted
        };

        let mut row = div()
            .id(ElementId::Name(SharedString::from(format!(
                "diff-folded-notice-{file_idx}"
            ))))
            .w_full()
            .h(px(FOLDED_NOTICE_HEIGHT_PX))
            .px(px(12.0))
            .bg(palette.bg_base)
            .overflow_hidden()
            .flex()
            .items_center()
            .font_family(sans_font())
            .text_size(px(11.5))
            .text_color(text_color)
            .child(SharedString::from(note));

        if loadable_left_out {
            row = row
                .cursor_pointer()
                .hover(move |s| s.bg(palette_copy.bg_hover).text_color(palette_copy.fg))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.request_load_file_by_index(file_idx, cx);
                }));
        } else if is_folded {
            row = row
                .cursor_pointer()
                .hover(move |s| s.bg(palette_copy.bg_hover).text_color(palette_copy.fg))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_fold_by_index(file_idx, cx);
                }));
        }

        row.into_any_element()
    }
}

impl Render for DiffPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let worktree = self.diff.as_deref();

        let branch = worktree
            .and_then(|d| d.branch.as_deref())
            .map(str::trim)
            .filter(|b| !b.is_empty())
            .or_else(|| {
                self.fallback_branch
                    .as_deref()
                    .map(str::trim)
                    .filter(|b| !b.is_empty())
            });
        let base = worktree
            .and_then(|d| d.base.as_deref())
            .map(str::trim)
            .filter(|b| !b.is_empty());
        let comparison_label = format_branch_comparison_label(branch, base);

        let entity_for_scope = cx.entity().downgrade();
        let entity_for_refresh = entity_for_scope.clone();
        let on_select_scope: SelectDiffScopeHandler = Rc::new(move |next_scope, _window, cx| {
            let _ = entity_for_scope.update(cx, |_this, cx| {
                cx.emit(DiffPaneEvent::SetScope(next_scope));
            });
        });
        let on_refresh: RefreshDiffHandler = Rc::new(move |_window, cx| {
            let _ = entity_for_refresh.update(cx, |_this, cx| {
                cx.emit(DiffPaneEvent::Refresh);
            });
        });

        let summary = self.summary;
        let header = render_summary_header_with_loading(
            summary.file_count,
            summary.added,
            summary.removed,
            comparison_label.as_deref(),
            self.scope,
            self.loading,
            &on_select_scope,
            &on_refresh,
            &palette,
        );

        let has_files = worktree.is_some_and(|d| !d.files.is_empty());
        let body = if has_files && !self.rows.is_empty() {
            let list = v_virtual_list(
                cx.entity(),
                "diff-virtual-list",
                Rc::clone(&self.item_sizes),
                move |this, range, _window, cx| this.render_visible_rows(range, &palette, cx),
            )
            .track_scroll(&self.scroll_handle);

            div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(list)
                .vertical_scrollbar(&self.scroll_handle)
                .into_any_element()
        } else if self.loading {
            render_loading_state(&palette)
        } else {
            render_empty_state(self.scope, base, &on_refresh, &palette)
        };

        div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(palette.bg_base)
            .child(header)
            .child(body)
    }
}

/// Callback invoked when the user switches between [`DiffScope::Branch`] and [`DiffScope::Uncommitted`].
pub type SelectDiffScopeHandler = Rc<dyn Fn(DiffScope, &mut Window, &mut App)>;

/// Callback invoked when the user clicks the Changes Refresh button.
pub type RefreshDiffHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Properties and callbacks for rendering the Changes diff pane.
pub struct DiffPaneProps<'a> {
    pub diff: Option<&'a WorktreeDiff>,
    pub scope: DiffScope,
    pub fallback_branch: Option<&'a str>,
    pub palette: &'a BeepPalette,
    pub on_select_scope: SelectDiffScopeHandler,
    pub on_refresh: RefreshDiffHandler,
}

/// Renders the Changes pane header, scrollable file sections, or an empty state.
pub fn render_diff_pane(props: DiffPaneProps<'_>) -> AnyElement {
    let DiffPaneProps {
        diff,
        scope,
        fallback_branch,
        palette,
        on_select_scope,
        on_refresh,
    } = props;

    let branch = diff
        .and_then(|d| d.branch.as_deref())
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .or_else(|| fallback_branch.map(str::trim).filter(|b| !b.is_empty()));
    let base = diff
        .and_then(|d| d.base.as_deref())
        .map(str::trim)
        .filter(|b| !b.is_empty());
    let comparison_label = format_branch_comparison_label(branch, base);

    let file_count = diff.map_or(0, |d| d.files.len());
    let additions = diff.map_or(0, |d| d.total_additions);
    let deletions = diff.map_or(0, |d| d.total_deletions);

    let mut root = div()
        .flex()
        .flex_col()
        .size_full()
        .min_w_0()
        .bg(palette.bg_base)
        .child(render_summary_header(
            file_count,
            additions,
            deletions,
            comparison_label.as_deref(),
            scope,
            &on_select_scope,
            &on_refresh,
            palette,
        ));

    if let Some(worktree) = diff.filter(|d| !d.files.is_empty()) {
        let mut list = div().flex().flex_col().w_full().pb(px(12.0));

        for (index, file) in worktree.files.iter().enumerate() {
            list = list.child(render_file_section(file, index, palette));
        }

        let scroll_area = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .id("diff-pane-scroll")
            .child(list);

        root = root.child(scroll_area);
    } else {
        root = root.child(render_empty_state(scope, base, &on_refresh, palette));
    }

    root.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_summary_header(
    file_count: usize,
    additions: usize,
    deletions: usize,
    comparison_label: Option<&str>,
    scope: DiffScope,
    on_select_scope: &SelectDiffScopeHandler,
    on_refresh: &RefreshDiffHandler,
    palette: &BeepPalette,
) -> AnyElement {
    render_summary_header_with_loading(
        file_count,
        additions,
        deletions,
        comparison_label,
        scope,
        false,
        on_select_scope,
        on_refresh,
        palette,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_summary_header_with_loading(
    file_count: usize,
    additions: usize,
    deletions: usize,
    comparison_label: Option<&str>,
    scope: DiffScope,
    loading: bool,
    on_select_scope: &SelectDiffScopeHandler,
    on_refresh: &RefreshDiffHandler,
    palette: &BeepPalette,
) -> AnyElement {
    let has_files = file_count > 0;
    let icon_color = if has_files {
        palette.muted
    } else {
        palette.dim
    };

    let summary_text = if !has_files && loading {
        "Loading...".to_owned()
    } else {
        format_changed_files_label(file_count)
    };
    let summary_color = if has_files { palette.fg } else { palette.muted };
    let summary_weight = if has_files {
        FontWeight::MEDIUM
    } else {
        FontWeight::NORMAL
    };

    let mut left = div()
        .flex()
        .items_center()
        .gap(px(5.5))
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .child(icons::render_glyph(UiGlyph::Changes, 12.0, icon_color))
        .child(
            div()
                .flex_shrink_0()
                .font_family(sans_font())
                .text_size(px(12.0))
                .font_weight(summary_weight)
                .text_color(summary_color)
                .child(SharedString::from(summary_text)),
        );

    if has_files {
        left = left
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(sans_font())
                    .text_size(px(12.0))
                    .text_color(palette.dim)
                    .child("·"),
            )
            .child(render_stat_counts(additions, deletions, true, palette));
    }

    if let Some(label) = comparison_label {
        left = left
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(sans_font())
                    .text_size(px(12.0))
                    .text_color(palette.dim)
                    .child("·"),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(palette.muted)
                    .child(SharedString::from(label.to_owned())),
            );
    }

    let right = div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .flex_shrink_0()
        .child(render_scope_segmented_toggle(
            scope,
            on_select_scope,
            palette,
        ))
        .child(render_refresh_icon_button(on_refresh, palette));

    div()
        .h(px(SUMMARY_HEADER_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(10.0))
        .bg(palette.bg_base)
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

fn render_scope_segmented_toggle(
    active_scope: DiffScope,
    on_select_scope: &SelectDiffScopeHandler,
    palette: &BeepPalette,
) -> AnyElement {
    div()
        .id("diff-scope-toggle")
        .h(px(TOOLBAR_CONTROL_HEIGHT_PX))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(2.0))
        .child(render_scope_segment(
            "diff-scope-branch",
            "Branch",
            DiffScope::Branch,
            active_scope == DiffScope::Branch,
            on_select_scope,
            palette,
        ))
        .child(render_scope_segment(
            "diff-scope-uncommitted",
            "Uncommitted",
            DiffScope::Uncommitted,
            active_scope == DiffScope::Uncommitted,
            on_select_scope,
            palette,
        ))
        .into_any_element()
}

fn render_scope_segment(
    id: &'static str,
    label: &'static str,
    target_scope: DiffScope,
    selected: bool,
    on_select_scope: &SelectDiffScopeHandler,
    palette: &BeepPalette,
) -> AnyElement {
    let palette_copy = *palette;
    let callback = Rc::clone(on_select_scope);

    let active_bg = if palette.dark {
        Hsla::from(rgb(0x1F2127))
    } else {
        palette.bg_selected
    };
    let inactive_fg = if palette.dark {
        Hsla::from(rgb(0x6E737D))
    } else {
        palette.muted
    };

    let mut seg = div()
        .id(id)
        .h_full()
        .px(px(6.0))
        .rounded(px(3.5))
        .flex()
        .items_center()
        .justify_center()
        .font_family(mono_font())
        .text_size(px(11.0))
        .font_weight(FontWeight::NORMAL)
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            callback(target_scope, window, cx);
        });

    if selected {
        seg = seg.bg(active_bg).text_color(palette.fg);
    } else {
        seg = seg
            .text_color(inactive_fg)
            .hover(move |s| s.bg(palette_copy.bg_hover).text_color(palette_copy.fg));
    }

    seg.child(label).into_any_element()
}

fn render_refresh_icon_button(
    on_refresh: &RefreshDiffHandler,
    palette: &BeepPalette,
) -> AnyElement {
    let palette_copy = *palette;
    let callback = Rc::clone(on_refresh);
    let icon_color = if palette.dark {
        Hsla::from(rgb(0x6E737D))
    } else {
        palette.muted
    };

    div()
        .id("diff-toolbar-refresh")
        .w(px(TOOLBAR_CONTROL_HEIGHT_PX))
        .h(px(TOOLBAR_CONTROL_HEIGHT_PX))
        .rounded(px(3.5))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |s| s.bg(palette_copy.bg_hover))
        .on_click(move |_, window, cx| {
            callback(window, cx);
        })
        .child(icons::render_glyph(UiGlyph::Refresh, 12.0, icon_color))
        .into_any_element()
}

fn render_stat_counts(
    additions: usize,
    deletions: usize,
    always_show_both: bool,
    palette: &BeepPalette,
) -> AnyElement {
    let mut row = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0()
        .font_family(mono_font())
        .text_size(px(11.5))
        .font_weight(FontWeight::NORMAL);

    if additions == 0 && deletions == 0 && !always_show_both {
        row = row.child(div().text_color(palette.dim).child("0"));
        return row.into_any_element();
    }

    if always_show_both || additions > 0 {
        let add_color = if additions > 0 {
            palette.ok
        } else {
            palette.dim
        };
        row = row.child(
            div()
                .text_color(add_color)
                .child(SharedString::from(format!(
                    "+{}",
                    format_grouped_usize(additions)
                ))),
        );
    }

    if always_show_both || deletions > 0 {
        let del_color = if deletions > 0 {
            palette.err
        } else {
            palette.dim
        };
        row = row.child(
            div()
                .text_color(del_color)
                .child(SharedString::from(format!(
                    "-{}",
                    format_grouped_usize(deletions)
                ))),
        );
    }

    row.into_any_element()
}

fn render_diffstat_bar(additions: usize, deletions: usize, palette: &BeepPalette) -> AnyElement {
    let neutral_bg = if palette.dark {
        Hsla::from(rgb(0x25272C))
    } else {
        Hsla::from(rgb(0xDFE2E8))
    };

    let blocks = compute_diffstat_blocks(additions, deletions);
    let mut bar = div().flex().items_center().gap(px(1.5)).flex_shrink_0();

    for block in blocks {
        let color = match block {
            DiffStatBlock::Added => palette.ok,
            DiffStatBlock::Removed => palette.err,
            DiffStatBlock::Neutral => neutral_bg,
        };
        bar = bar.child(div().w(px(6.0)).h(px(6.0)).rounded(px(1.0)).bg(color));
    }

    bar.into_any_element()
}

fn render_loading_state(palette: &BeepPalette) -> AnyElement {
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
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.0))
                .child(icons::changes(palette.dim))
                .child(
                    div()
                        .font_family(sans_font())
                        .text_size(px(12.5))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(palette.muted)
                        .child("Loading changes..."),
                ),
        )
        .into_any_element()
}

fn render_empty_state(
    scope: DiffScope,
    base: Option<&str>,
    on_refresh: &RefreshDiffHandler,
    palette: &BeepPalette,
) -> AnyElement {
    let subtitle = format_empty_state_subtitle(scope, base);
    let palette_copy = *palette;
    let callback = Rc::clone(on_refresh);

    let refresh_link = div()
        .id("diff-empty-refresh")
        .mt(px(2.0))
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(3.5))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .cursor_pointer()
        .font_family(sans_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(11.5))
        .text_color(palette.muted)
        .hover(move |s| s.text_color(palette_copy.fg))
        .on_click(move |_, window, cx| {
            callback(window, cx);
        })
        .child(icons::render_glyph(UiGlyph::Refresh, 12.0, palette.dim))
        .child("Refresh");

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
                .flex()
                .flex_col()
                .items_center()
                .gap(px(5.0))
                .max_w(px(280.0))
                .child(icons::changes(palette.dim))
                .child(
                    div()
                        .font_family(sans_font())
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.fg.opacity(0.92))
                        .child("Nothing changed"),
                )
                .child(
                    div()
                        .font_family(sans_font())
                        .text_size(px(12.0))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(palette.muted)
                        .text_center()
                        .child(SharedString::from(subtitle)),
                )
                .child(refresh_link),
        )
        .into_any_element()
}

fn render_file_section(file: &DiffFile, index: usize, palette: &BeepPalette) -> AnyElement {
    let status = FileChangeStatus::for_file(file);
    let header_bg = if palette.dark {
        palette.bg_surface
    } else {
        Hsla::from(rgb(0xF4F5F8))
    };

    let (dir_prefix, basename) = split_file_path(&file.path);

    let mut path_row = div()
        .flex()
        .items_center()
        .min_w_0()
        .overflow_hidden()
        .font_family(mono_font())
        .text_size(px(12.5))
        .font_weight(FontWeight::NORMAL);

    if dir_prefix.is_empty() {
        path_row = path_row.child(
            div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::NORMAL)
                .text_color(palette.fg)
                .child(SharedString::from(basename.to_owned())),
        );
    } else {
        path_row = path_row
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::NORMAL)
                    .text_color(palette.muted)
                    .child(SharedString::from(dir_prefix.to_owned())),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::NORMAL)
                    .text_color(palette.fg)
                    .child(SharedString::from(basename.to_owned())),
            );
    }

    let left = div()
        .flex()
        .items_center()
        .gap(px(7.0))
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .child(
            div()
                .w(px(13.0))
                .flex_shrink_0()
                .text_center()
                .font_family(mono_font())
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(status.color(palette))
                .child(status.letter()),
        )
        .child(path_row);

    let right = div()
        .flex()
        .items_center()
        .gap(px(7.0))
        .flex_shrink_0()
        .child(render_stat_counts(
            file.additions,
            file.deletions,
            false,
            palette,
        ))
        .child(render_diffstat_bar(file.additions, file.deletions, palette));

    let mut header = div()
        .h(px(FILE_HEADER_HEIGHT_PX))
        .w_full()
        .px(px(10.0))
        .bg(header_bg)
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(left)
        .child(right);

    if index > 0 {
        header = header.border_t_1();
    }

    let cell_width_px = gutter_cell_width_px(file);
    let mut body = div().flex().flex_col().w_full();

    if file.lines.is_empty() {
        let note = if let Some(reason) = file.left_out_reason.as_deref() {
            reason
        } else {
            match status {
                FileChangeStatus::Renamed => "Renamed without line changes.",
                _ => "No line changes shown.",
            }
        };
        body = body.child(
            div()
                .h(px(28.0))
                .w_full()
                .px(px(12.0))
                .flex()
                .items_center()
                .font_family(sans_font())
                .text_size(px(12.0))
                .text_color(palette.muted)
                .child(SharedString::from(note.to_owned())),
        );
    } else {
        for line in &file.lines {
            body = body.child(render_diff_line(line, cell_width_px, palette));
        }
    }

    let mut section = div()
        .w_full()
        .bg(palette.bg_base)
        .flex()
        .flex_col()
        .child(header)
        .child(body);

    if index > 0 {
        section = section.mt(px(8.0));
    }

    section.into_any_element()
}

fn render_diff_line(line: &DiffLine, gutter_cell_px: f32, palette: &BeepPalette) -> AnyElement {
    if line.kind == DiffLineKind::HunkHeader {
        return render_hunk_header_row(&line.text, gutter_cell_px, palette);
    }

    let default_gutter_bg = if palette.dark {
        Hsla::from(rgb(0x121315))
    } else {
        Hsla::from(rgb(0xF5F6F8))
    };
    let default_gutter_fg = if palette.dark {
        Hsla::from(rgb(0x4E535D))
    } else {
        palette.dim
    };

    let (row_bg, gutter_bg, gutter_fg, sign, sign_color, code_color) = match line.kind {
        DiffLineKind::Added => (
            Some(palette.diff_add_bg),
            palette.ok.opacity(if palette.dark { 0.22 } else { 0.18 }),
            palette.ok.opacity(if palette.dark { 0.85 } else { 0.9 }),
            "+",
            palette.ok,
            palette.fg,
        ),
        DiffLineKind::Removed => (
            Some(palette.diff_del_bg),
            palette.err.opacity(if palette.dark { 0.22 } else { 0.17 }),
            palette.err.opacity(if palette.dark { 0.85 } else { 0.9 }),
            "-",
            palette.err,
            palette.fg,
        ),
        DiffLineKind::Context => (
            None,
            default_gutter_bg,
            default_gutter_fg,
            " ",
            palette.dim,
            palette.fg.opacity(0.88),
        ),
        DiffLineKind::HunkHeader => unreachable!(),
    };

    let gutter = div()
        .h_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .bg(gutter_bg)
        .border_r_1()
        .border_color(palette.border)
        .child(render_line_number_cell(
            line.old_line,
            gutter_cell_px,
            gutter_fg,
        ))
        .child(render_line_number_cell(
            line.new_line,
            gutter_cell_px,
            gutter_fg,
        ));

    let sign_cell = div()
        .w(px(SIGN_COLUMN_WIDTH_PX))
        .flex_shrink_0()
        .line_height(px(DIFF_ROW_HEIGHT_PX))
        .text_center()
        .text_color(sign_color)
        .child(sign);

    let code_cell = div()
        .flex_1()
        .min_w_0()
        .pr(px(12.0))
        .line_height(px(DIFF_ROW_HEIGHT_PX))
        .text_color(code_color)
        .overflow_x_hidden()
        .whitespace_nowrap()
        .child(expand_tabs(&line.text));

    let mut row = div()
        .w_full()
        .h(px(DIFF_ROW_HEIGHT_PX))
        .overflow_hidden()
        .flex()
        .items_center()
        .font_family(mono_font())
        .text_size(px(12.0))
        .line_height(px(DIFF_ROW_HEIGHT_PX))
        .font_weight(FontWeight::NORMAL);

    if let Some(bg) = row_bg {
        row = row.bg(bg);
    }

    row.child(gutter)
        .child(sign_cell)
        .child(code_cell)
        .into_any_element()
}

fn render_hunk_header_row(text: &str, gutter_cell_px: f32, palette: &BeepPalette) -> AnyElement {
    let (hunk_bg, hunk_gutter_bg, hunk_fg) = if palette.dark {
        (
            Hsla::from(rgb(0x141720)),
            Hsla::from(rgb(0x161A24)),
            Hsla::from(rgb(0x6F7A92)),
        )
    } else {
        (
            Hsla::from(rgb(0xEAF2FB)),
            Hsla::from(rgb(0xE1ECF9)),
            Hsla::from(rgb(0x2F6CA8)),
        )
    };

    let (coords, section_tail) = split_hunk_header(text);

    let gutter = div()
        .w(px(gutter_cell_px * 2.0))
        .h_full()
        .flex_shrink_0()
        .bg(hunk_gutter_bg)
        .border_r_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .justify_center()
        .font_family(mono_font())
        .text_size(px(11.0))
        .text_color(hunk_fg.opacity(0.7))
        .child("⋯");

    let mut content = div()
        .flex_1()
        .min_w_0()
        .pl(px(8.0))
        .pr(px(12.0))
        .flex()
        .items_center()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(
            div()
                .flex_shrink_0()
                .line_height(px(DIFF_ROW_HEIGHT_PX))
                .text_color(hunk_fg)
                .child(SharedString::from(coords.to_owned())),
        );

    if !section_tail.is_empty() {
        content = content.child(
            div()
                .min_w_0()
                .truncate()
                .line_height(px(DIFF_ROW_HEIGHT_PX))
                .text_color(palette.muted)
                .child(expand_tabs(section_tail)),
        );
    }

    div()
        .w_full()
        .h(px(HUNK_ROW_HEIGHT_PX))
        .bg(hunk_bg)
        .overflow_hidden()
        .flex()
        .items_center()
        .font_family(mono_font())
        .text_size(px(11.5))
        .line_height(px(DIFF_ROW_HEIGHT_PX))
        .font_weight(FontWeight::NORMAL)
        .child(gutter)
        .child(content)
        .into_any_element()
}

fn render_line_number_cell(number: Option<u32>, width_px: f32, color: Hsla) -> AnyElement {
    div()
        .w(px(width_px))
        .flex_shrink_0()
        .pr(px(7.0))
        .font_family(mono_font())
        .text_size(px(11.0))
        .line_height(px(DIFF_ROW_HEIGHT_PX))
        .text_right()
        .text_color(color)
        .child(SharedString::from(format_line_number(number)))
        .into_any_element()
}

/// True when `file` has omitted diff lines that can be fetched on demand via [`DiffPaneEvent::LoadFile`].
fn is_loadable_left_out(file: &DiffFile) -> bool {
    file.lines.is_empty()
        && file
            .left_out_reason
            .as_deref()
            .is_some_and(|reason| reason != "Binary file")
}

/// True when `file` is marked as a non-expandable binary file without text hunks.
fn is_binary_left_out(file: &DiffFile) -> bool {
    file.lines.is_empty() && file.left_out_reason.as_deref() == Some("Binary file")
}

/// Formats an optional line number for fixed-width diff gutter alignment.
pub fn format_line_number(number: Option<u32>) -> String {
    match number {
        Some(n) => n.to_string(),
        None => String::new(),
    }
}

/// Splits a relative file path into `(directory_with_trailing_slash, basename)`.
fn split_file_path(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(idx) => (&path[..=idx], &path[idx + 1..]),
        None => ("", path),
    }
}

/// Splits `@@ -a,b +c,d @@ optional_context` into `("@@ -a,b +c,d @@", " optional_context")`.
fn split_hunk_header(text: &str) -> (&str, &str) {
    if let Some(rest) = text.strip_prefix("@@")
        && let Some(close_offset) = rest.find("@@")
    {
        let split_idx = 2 + close_offset + 2;
        return text.split_at(split_idx);
    }
    (text, "")
}

/// Checks whether a `@@ -old +new @@` hunk header starts at `0,0` (or `0`) on either side.
fn hunk_zero_sides(header: &str) -> (bool, bool) {
    let (coords, _) = split_hunk_header(header);
    let inner = coords
        .strip_prefix("@@")
        .and_then(|s| s.strip_suffix("@@"))
        .unwrap_or(coords);

    let mut zero_old = false;
    let mut zero_new = false;

    for token in inner.split_whitespace() {
        if let Some(old_spec) = token.strip_prefix('-') {
            zero_old = old_spec == "0,0" || old_spec == "0";
        } else if let Some(new_spec) = token.strip_prefix('+') {
            zero_new = new_spec == "0,0" || new_spec == "0";
        }
    }

    (zero_old, zero_new)
}

/// Computes per-side gutter column width (`38px` up to 4 digits, growing for 10,000+ line files).
fn gutter_cell_width_px(file: &DiffFile) -> f32 {
    let max_line = file
        .lines
        .iter()
        .flat_map(|line| [line.old_line, line.new_line])
        .flatten()
        .max()
        .unwrap_or(1);

    let digits = decimal_digits(max_line);
    if digits <= 4 {
        BASE_GUTTER_CELL_WIDTH_PX
    } else {
        BASE_GUTTER_CELL_WIDTH_PX + ((digits - 4) as f32 * EXTRA_DIGIT_WIDTH_PX)
    }
}

const fn decimal_digits(mut n: u32) -> usize {
    if n == 0 {
        return 1;
    }
    let mut count = 0;
    while n > 0 {
        count += 1;
        n /= 10;
    }
    count
}

/// Formats `usize` counts with ASCII thousands separators (`1,234`).
fn format_grouped_usize(n: usize) -> String {
    let raw = n.to_string();
    if raw.len() <= 3 {
        return raw;
    }

    let mut out = String::with_capacity(raw.len() + (raw.len() - 1) / 3);
    for (idx, ch) in raw.chars().enumerate() {
        if idx > 0 && (raw.len() - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Formats the summary strip file count (`"No changes"`, `"1 file"`, `"12 files"`).
fn format_changed_files_label(file_count: usize) -> String {
    match file_count {
        0 => "No changes".to_owned(),
        1 => "1 file".to_owned(),
        n => format!("{} files", format_grouped_usize(n)),
    }
}

fn normalize_base_label(base: &str) -> &str {
    let trimmed = base.trim();
    if trimmed == "@" { "HEAD" } else { trimmed }
}

/// Formats the summary strip branch comparison (`"native-gpui vs main"`, `"native-gpui"`, `"vs main"`).
fn format_branch_comparison_label(branch: Option<&str>, base: Option<&str>) -> Option<String> {
    let branch = branch.map(str::trim).filter(|b| !b.is_empty());
    let base = base.map(normalize_base_label).filter(|b| !b.is_empty());

    match (branch, base) {
        (Some(br), Some(bs)) if br != bs => Some(format!("{br} vs {bs}")),
        (Some(br), _) => Some(br.to_owned()),
        (None, Some(bs)) => Some(format!("vs {bs}")),
        (None, None) => None,
    }
}

/// Formats the empty-state explanation according to the active [`DiffScope`].
fn format_empty_state_subtitle(scope: DiffScope, base: Option<&str>) -> String {
    match scope {
        DiffScope::Branch => {
            let target = base
                .map(normalize_base_label)
                .filter(|b| !b.is_empty())
                .unwrap_or("HEAD");
            format!("No changes compared to {target}.")
        }
        DiffScope::Uncommitted => "Working tree has no uncommitted changes.".to_owned(),
    }
}

/// Computes the 5-block proportional GitHub/Beep diffstat bar for `(additions, deletions)`.
fn compute_diffstat_blocks(
    additions: usize,
    deletions: usize,
) -> [DiffStatBlock; DIFFSTAT_BLOCK_COUNT] {
    let total = additions.saturating_add(deletions);
    if total == 0 {
        return [DiffStatBlock::Neutral; DIFFSTAT_BLOCK_COUNT];
    }

    let (green_count, red_count) = if total < DIFFSTAT_BLOCK_COUNT {
        (additions, deletions)
    } else if additions == 0 {
        (0, DIFFSTAT_BLOCK_COUNT)
    } else if deletions == 0 {
        (DIFFSTAT_BLOCK_COUNT, 0)
    } else {
        let mut green =
            ((additions as f64 / total as f64) * DIFFSTAT_BLOCK_COUNT as f64).round() as usize;
        green = green.clamp(1, DIFFSTAT_BLOCK_COUNT - 1);
        (green, DIFFSTAT_BLOCK_COUNT - green)
    };

    let mut blocks = [DiffStatBlock::Neutral; DIFFSTAT_BLOCK_COUNT];
    for slot in blocks.iter_mut().take(green_count) {
        *slot = DiffStatBlock::Added;
    }
    for slot in blocks.iter_mut().skip(green_count).take(red_count) {
        *slot = DiffStatBlock::Removed;
    }
    blocks
}

/// Expands `\t` characters to 4-column tab stops (`tab-size: 4` from `diff.css`).
fn expand_tabs(text: &str) -> SharedString {
    if !text.contains('\t') {
        return SharedString::from(text.to_owned());
    }

    let mut out = String::with_capacity(text.len() + 8);
    let mut col = 0usize;

    for ch in text.chars() {
        if ch == '\t' {
            let spaces = TAB_STOP_SPACES - (col % TAB_STOP_SPACES);
            for _ in 0..spaces {
                out.push(' ');
            }
            col += spaces;
        } else {
            out.push(ch);
            col += 1;
        }
    }

    SharedString::from(out)
}

#[cfg(test)]
mod tests {
    use beep_app::diff::parse_unified_diff;

    use super::{
        BASE_GUTTER_CELL_WIDTH_PX, DiffStatBlock, FileChangeStatus, compute_diffstat_blocks,
        expand_tabs, format_branch_comparison_label, format_changed_files_label,
        format_empty_state_subtitle, format_grouped_usize, format_line_number,
        gutter_cell_width_px, split_file_path, split_hunk_header,
    };
    use beep_app::{DiffFile, DiffLine, DiffLineKind, DiffScope};

    #[test]
    fn formats_present_and_absent_line_numbers() {
        assert_eq!(format_line_number(Some(42)), "42");
        assert_eq!(format_line_number(None), "");
    }

    #[test]
    fn splits_directory_prefix_and_basename() {
        assert_eq!(
            split_file_path("apps/gpui/src/diff_view.rs"),
            ("apps/gpui/src/", "diff_view.rs")
        );
        assert_eq!(split_file_path("Cargo.toml"), ("", "Cargo.toml"));
    }

    #[test]
    fn splits_hunk_header_coordinates_and_section_context() {
        assert_eq!(
            split_hunk_header("@@ -38,7 +38,9 @@ pub fn parse_unified_diff(raw: &str)"),
            ("@@ -38,7 +38,9 @@", " pub fn parse_unified_diff(raw: &str)")
        );
        assert_eq!(
            split_hunk_header("@@ -1,4 +1,6 @@"),
            ("@@ -1,4 +1,6 @@", "")
        );
    }

    #[test]
    fn infers_added_deleted_renamed_and_modified_file_statuses() {
        let raw = "\
diff --git a/src/new.rs b/src/new.rs
new file mode 100644
--- /dev/null
+++ b/src/new.rs
@@ -0,0 +1,2 @@
+pub fn added() {}
+pub fn second() {}
diff --git a/src/old.rs b/src/old.rs
deleted file mode 100644
--- a/src/old.rs
+++ /dev/null
@@ -1,2 +0,0 @@
-pub fn gone() {}
-pub fn gone_two() {}
diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -10,2 +10,3 @@
 pub mod existing;
+pub mod new;
 pub mod keep;
";
        let parsed = parse_unified_diff(raw, Some("native-gpui".to_owned()));
        assert_eq!(parsed.files.len(), 3);
        assert_eq!(
            FileChangeStatus::for_file(&parsed.files[0]),
            FileChangeStatus::Added
        );
        assert_eq!(
            FileChangeStatus::for_file(&parsed.files[1]),
            FileChangeStatus::Deleted
        );
        // Insertion-only edit inside an existing file stays Modified (`M`), not Added (`A`).
        assert_eq!(
            FileChangeStatus::for_file(&parsed.files[2]),
            FileChangeStatus::Modified
        );

        let renamed = DiffFile {
            path: "src/{old_view.rs => diff_view.rs}".to_owned(),
            additions: 0,
            deletions: 0,
            lines: Vec::new(),
            left_out_reason: None,
        };
        assert_eq!(
            FileChangeStatus::for_file(&renamed),
            FileChangeStatus::Renamed
        );
    }

    #[test]
    fn computes_proportional_five_block_diffstat_bars() {
        use DiffStatBlock::{Added, Neutral, Removed};

        assert_eq!(compute_diffstat_blocks(0, 0), [Neutral; 5]);
        assert_eq!(
            compute_diffstat_blocks(2, 1),
            [Added, Added, Removed, Neutral, Neutral]
        );
        assert_eq!(compute_diffstat_blocks(18, 0), [Added; 5]);
        assert_eq!(compute_diffstat_blocks(0, 9), [Removed; 5]);
        assert_eq!(
            compute_diffstat_blocks(12, 3),
            [Added, Added, Added, Added, Removed]
        );
        // Extreme ratios still keep 1 visible block for the minority non-zero side.
        assert_eq!(
            compute_diffstat_blocks(99, 1),
            [Added, Added, Added, Added, Removed]
        );
        assert_eq!(
            compute_diffstat_blocks(1, 99),
            [Added, Removed, Removed, Removed, Removed]
        );
    }

    #[test]
    fn formats_grouped_counts_labels_tabs_and_wide_gutters() {
        assert_eq!(format_grouped_usize(0), "0");
        assert_eq!(format_grouped_usize(942), "942");
        assert_eq!(format_grouped_usize(1_284), "1,284");
        assert_eq!(format_grouped_usize(1_234_567), "1,234,567");

        assert_eq!(format_changed_files_label(0), "No changes");
        assert_eq!(format_changed_files_label(1), "1 file");
        assert_eq!(format_changed_files_label(14), "14 files");

        assert_eq!(expand_tabs("\tfn a()\t{}").as_ref(), "    fn a()  {}");

        let normal_file = DiffFile {
            path: "src/main.rs".to_owned(),
            additions: 1,
            deletions: 0,
            lines: vec![DiffLine {
                kind: DiffLineKind::Added,
                old_line: None,
                new_line: Some(9_999),
                text: "ok".to_owned(),
            }],
            left_out_reason: None,
        };
        assert_eq!(
            gutter_cell_width_px(&normal_file),
            BASE_GUTTER_CELL_WIDTH_PX
        );

        let huge_file = DiffFile {
            path: "src/huge.rs".to_owned(),
            additions: 1,
            deletions: 0,
            lines: vec![DiffLine {
                kind: DiffLineKind::Added,
                old_line: None,
                new_line: Some(14_250),
                text: "ok".to_owned(),
            }],
            left_out_reason: None,
        };
        assert!(gutter_cell_width_px(&huge_file) > BASE_GUTTER_CELL_WIDTH_PX);
    }

    #[test]
    fn formats_branch_vs_base_and_scoped_empty_state_copy() {
        assert_eq!(
            format_branch_comparison_label(Some("native-gpui"), Some("main")).as_deref(),
            Some("native-gpui vs main")
        );
        assert_eq!(
            format_branch_comparison_label(Some("native-gpui"), Some("@")).as_deref(),
            Some("native-gpui vs HEAD")
        );
        assert_eq!(
            format_branch_comparison_label(Some("main"), Some("main")).as_deref(),
            Some("main")
        );
        assert_eq!(
            format_branch_comparison_label(Some("native-gpui"), None).as_deref(),
            Some("native-gpui")
        );
        assert_eq!(format_branch_comparison_label(None, None), None);

        assert_eq!(
            format_empty_state_subtitle(DiffScope::Branch, Some("main")),
            "No changes compared to main."
        );
        assert_eq!(
            format_empty_state_subtitle(DiffScope::Branch, None),
            "No changes compared to HEAD."
        );
        assert_eq!(
            format_empty_state_subtitle(DiffScope::Uncommitted, Some("HEAD")),
            "Working tree has no uncommitted changes."
        );
    }

    #[test]
    fn flattens_100k_line_diff_with_cached_summary_fold_toggle_and_o1_slice_indexing() {
        use std::sync::Arc;
        use std::time::Instant;

        use super::{
            DIFF_ROW_HEIGHT_PX, DiffPane, DiffRow, DiffSummary, FILE_HEADER_HEIGHT_PX,
            FILE_SPACER_HEIGHT_PX, FOLDED_NOTICE_HEIGHT_PX, HUNK_ROW_HEIGHT_PX,
        };
        use beep_app::WorktreeDiff;
        use gpui_kit::px;

        const FILE_COUNT: usize = 200;
        const LINES_PER_FILE: usize = 500;
        const ADDITIONS_PER_FILE: usize = 250;
        const DELETIONS_PER_FILE: usize = 249;

        let mut files = Vec::with_capacity(FILE_COUNT);
        for file_idx in 0..FILE_COUNT {
            let mut lines = Vec::with_capacity(LINES_PER_FILE);
            lines.push(DiffLine {
                kind: DiffLineKind::HunkHeader,
                old_line: None,
                new_line: None,
                text: "@@ -1,249 +1,250 @@ fn hot_loop()".to_owned(),
            });
            for line_idx in 1..LINES_PER_FILE {
                if line_idx <= ADDITIONS_PER_FILE {
                    lines.push(DiffLine {
                        kind: DiffLineKind::Added,
                        old_line: None,
                        new_line: Some(line_idx as u32),
                        text: format!("let added_{line_idx} = {file_idx};"),
                    });
                } else {
                    let old_ln = (line_idx - ADDITIONS_PER_FILE) as u32;
                    lines.push(DiffLine {
                        kind: DiffLineKind::Removed,
                        old_line: Some(old_ln),
                        new_line: None,
                        text: format!("let removed_{old_ln} = {file_idx};"),
                    });
                }
            }
            files.push(DiffFile {
                path: format!(
                    "crates/module_{:03}/src/file_{file_idx:03}.rs",
                    file_idx % 20
                ),
                additions: ADDITIONS_PER_FILE,
                deletions: DELETIONS_PER_FILE,
                lines,
                left_out_reason: None,
            });
        }

        let total_additions = FILE_COUNT * ADDITIONS_PER_FILE;
        let total_deletions = FILE_COUNT * DELETIONS_PER_FILE;
        let worktree = Arc::new(WorktreeDiff {
            branch: Some("native-gpui".to_owned()),
            base: Some("main".to_owned()),
            files,
            total_additions,
            total_deletions,
        });

        let mut pane = DiffPane::new_idle();

        let sync_start = Instant::now();
        let did_update = pane.apply_sync(
            Some(Arc::clone(&worktree)),
            1,
            false,
            DiffScope::Branch,
            Some("native-gpui".to_owned()),
        );
        let sync_elapsed = sync_start.elapsed();
        assert!(did_update);
        assert!(
            sync_elapsed.as_millis() < 250,
            "100k-line diff sync should finish in milliseconds, took {sync_elapsed:?}"
        );

        assert_eq!(
            pane.summary(),
            DiffSummary {
                file_count: FILE_COUNT,
                added: total_additions,
                removed: total_deletions,
            }
        );

        // 200 headers + 100,000 lines + 199 inter-file spacers = 100,399 rows.
        let expected_unfolded_rows = FILE_COUNT * (1 + LINES_PER_FILE) + (FILE_COUNT - 1);
        assert_eq!(pane.row_count(), expected_unfolded_rows);
        assert_eq!(pane.item_sizes.len(), expected_unfolded_rows);

        assert_eq!(pane.rows()[0], DiffRow::FileHeader { file_idx: 0 });
        assert_eq!(pane.item_sizes[0].height, px(FILE_HEADER_HEIGHT_PX));
        assert_eq!(
            pane.rows()[1],
            DiffRow::HunkHeader {
                file_idx: 0,
                line_idx: 0,
            }
        );
        assert_eq!(pane.item_sizes[1].height, px(HUNK_ROW_HEIGHT_PX));
        assert_eq!(
            pane.rows()[2],
            DiffRow::CodeLine {
                file_idx: 0,
                line_idx: 1,
            }
        );
        assert_eq!(pane.item_sizes[2].height, px(DIFF_ROW_HEIGHT_PX));
        assert_eq!(pane.rows()[1 + LINES_PER_FILE], DiffRow::FileSpacer);
        assert_eq!(
            pane.item_sizes[1 + LINES_PER_FILE].height,
            px(FILE_SPACER_HEIGHT_PX)
        );

        // O(1) fast-path repeat sync does zero work and skips notification.
        let noop_start = Instant::now();
        let noop_update = pane.apply_sync(
            Some(Arc::clone(&worktree)),
            1,
            false,
            DiffScope::Branch,
            Some("native-gpui".to_owned()),
        );
        assert!(!noop_update);
        assert!(noop_start.elapsed().as_micros() < 1_000);

        // O(1) visible-window slice indexing for a 50-row viewport deep inside the 100k diff.
        let viewport_start = Instant::now();
        let viewport_slice = &pane.rows()[50_000..50_050];
        assert_eq!(viewport_slice.len(), 50);
        assert!(viewport_start.elapsed().as_micros() < 500);

        // Folding file 0 replaces its 500 lines with 1 FoldedNotice (net -499 rows).
        let first_path = worktree.files[0].path.clone();
        let fold_start = Instant::now();
        pane.apply_toggle_file_fold(&first_path);
        let fold_elapsed = fold_start.elapsed();
        assert!(pane.is_file_folded(&first_path));
        assert_eq!(
            pane.row_count(),
            expected_unfolded_rows - (LINES_PER_FILE - 1)
        );
        assert_eq!(
            pane.rows()[1],
            DiffRow::FoldedNotice {
                file_idx: 0,
                line_count: LINES_PER_FILE,
            }
        );
        assert_eq!(pane.item_sizes[1].height, px(FOLDED_NOTICE_HEIGHT_PX));
        assert!(
            fold_elapsed.as_millis() < 250,
            "folding 100k diff should finish in milliseconds, took {fold_elapsed:?}"
        );

        // Unfolding restores all 100,399 rows.
        pane.apply_toggle_file_fold(&first_path);
        assert!(!pane.is_file_folded(&first_path));
        assert_eq!(pane.row_count(), expected_unfolded_rows);
    }

    #[test]
    fn flattens_1000_file_capped_diff_with_hydrated_and_left_out_files() {
        use std::sync::Arc;

        use super::{
            DiffPane, DiffRow, DiffSummary, FILE_HEADER_HEIGHT_PX, FILE_SPACER_HEIGHT_PX,
            FOLDED_NOTICE_HEIGHT_PX, is_binary_left_out, is_loadable_left_out,
        };
        use beep_app::WorktreeDiff;
        use gpui_kit::px;

        const TOTAL_FILES: usize = 1_000;
        const HYDRATED_FILES: usize = 41;
        const OMITTED_FILES: usize = TOTAL_FILES - HYDRATED_FILES;
        const LINES_PER_HYDRATED: usize = 11; // 1 hunk header + 6 added + 4 removed

        let mut files = Vec::with_capacity(TOTAL_FILES);
        let mut expected_added = 0usize;
        let mut expected_removed = 0usize;

        for file_idx in 0..HYDRATED_FILES {
            let mut lines = Vec::with_capacity(LINES_PER_HYDRATED);
            lines.push(DiffLine {
                kind: DiffLineKind::HunkHeader,
                old_line: None,
                new_line: None,
                text: "@@ -1,4 +1,6 @@ fn apply()".to_owned(),
            });
            for ln in 1..=6 {
                lines.push(DiffLine {
                    kind: DiffLineKind::Added,
                    old_line: None,
                    new_line: Some(ln),
                    text: format!("let add_{ln} = {file_idx};"),
                });
            }
            for ln in 1..=4 {
                lines.push(DiffLine {
                    kind: DiffLineKind::Removed,
                    old_line: Some(ln),
                    new_line: None,
                    text: format!("let del_{ln} = {file_idx};"),
                });
            }
            expected_added += 6;
            expected_removed += 4;
            files.push(DiffFile {
                path: format!("crates/core/src/hydrated_{file_idx:03}.rs"),
                additions: 6,
                deletions: 4,
                lines,
                left_out_reason: None,
            });
        }

        for offset in 0..OMITTED_FILES {
            let file_idx = HYDRATED_FILES + offset;
            let (reason, add, del) = if file_idx + 1 == TOTAL_FILES {
                ("Binary file", 0, 0)
            } else if offset % 10 == 0 {
                ("Lockfile hidden, click to load", 120, 40)
            } else if offset % 7 == 0 {
                ("Large file hidden, click to load", 2_400, 150)
            } else {
                ("Collapsed in large diff, click to load", 15, 5)
            };
            expected_added += add;
            expected_removed += del;
            files.push(DiffFile {
                path: format!("crates/extra/src/omitted_{file_idx:04}.rs"),
                additions: add,
                deletions: del,
                lines: Vec::new(),
                left_out_reason: Some(reason.to_owned()),
            });
        }

        assert_eq!(files.len(), 1_000);
        assert_eq!(OMITTED_FILES, 959);
        assert!(!is_loadable_left_out(&files[0]));
        assert!(is_loadable_left_out(&files[HYDRATED_FILES]));
        assert!(!is_loadable_left_out(&files[TOTAL_FILES - 1]));
        assert!(is_binary_left_out(&files[TOTAL_FILES - 1]));

        let worktree = Arc::new(WorktreeDiff {
            branch: Some("native-gpui".to_owned()),
            base: Some("main".to_owned()),
            files,
            total_additions: expected_added,
            total_deletions: expected_removed,
        });

        let mut pane = DiffPane::new_idle();
        assert!(pane.apply_sync(
            Some(Arc::clone(&worktree)),
            1,
            false,
            DiffScope::Branch,
            Some("native-gpui".to_owned()),
        ));

        assert_eq!(
            pane.summary(),
            DiffSummary {
                file_count: 1_000,
                added: expected_added,
                removed: expected_removed,
            }
        );

        let expected_rows =
            HYDRATED_FILES * (1 + LINES_PER_HYDRATED) + OMITTED_FILES * 2 + (TOTAL_FILES - 1);
        assert_eq!(expected_rows, 3_409);
        assert_eq!(pane.row_count(), expected_rows);
        assert_eq!(pane.item_sizes.len(), expected_rows);

        for (row, sz) in pane.rows().iter().zip(pane.item_sizes.iter()) {
            assert_eq!(sz.height, px(row.height_px()));
        }

        // First omitted file (`file_idx == 41`) sits right after the 41 hydrated files + 41 spacers.
        let first_omitted_spacer = HYDRATED_FILES * (1 + LINES_PER_HYDRATED) + (HYDRATED_FILES - 1);
        assert_eq!(pane.rows()[first_omitted_spacer], DiffRow::FileSpacer);
        assert_eq!(
            pane.item_sizes[first_omitted_spacer].height,
            px(FILE_SPACER_HEIGHT_PX)
        );
        assert_eq!(
            pane.rows()[first_omitted_spacer + 1],
            DiffRow::FileHeader { file_idx: 41 }
        );
        assert_eq!(
            pane.item_sizes[first_omitted_spacer + 1].height,
            px(FILE_HEADER_HEIGHT_PX)
        );
        assert_eq!(
            pane.rows()[first_omitted_spacer + 2],
            DiffRow::FoldedNotice {
                file_idx: 41,
                line_count: 0,
            }
        );
        assert_eq!(
            pane.item_sizes[first_omitted_spacer + 2].height,
            px(FOLDED_NOTICE_HEIGHT_PX)
        );
    }

    #[test]
    fn keyboard_review_j_k_x_steps_files_toggles_folds_and_resets_on_diff_change() {
        use std::sync::Arc;

        use super::{DiffPane, DiffRow, FocusedFoldOutcome};
        use beep_app::WorktreeDiff;

        let make_hydrated = |path: &str| DiffFile {
            path: path.to_owned(),
            additions: 2,
            deletions: 1,
            lines: vec![
                DiffLine {
                    kind: DiffLineKind::HunkHeader,
                    old_line: None,
                    new_line: None,
                    text: "@@ -1,1 +1,2 @@".to_owned(),
                },
                DiffLine {
                    kind: DiffLineKind::Removed,
                    old_line: Some(1),
                    new_line: None,
                    text: "old()".to_owned(),
                },
                DiffLine {
                    kind: DiffLineKind::Added,
                    old_line: None,
                    new_line: Some(1),
                    text: "new_one()".to_owned(),
                },
                DiffLine {
                    kind: DiffLineKind::Added,
                    old_line: None,
                    new_line: Some(2),
                    text: "new_two()".to_owned(),
                },
            ],
            left_out_reason: None,
        };

        let omitted = DiffFile {
            path: "src/large_omitted.rs".to_owned(),
            additions: 400,
            deletions: 20,
            lines: Vec::new(),
            left_out_reason: Some("Large file hidden, click to load".to_owned()),
        };

        let worktree = Arc::new(WorktreeDiff {
            branch: Some("native-gpui".to_owned()),
            base: Some("main".to_owned()),
            files: vec![
                make_hydrated("src/first.rs"),
                make_hydrated("src/second.rs"),
                omitted,
            ],
            total_additions: 404,
            total_deletions: 22,
        });

        let mut pane = DiffPane::new_idle();
        assert_eq!(pane.focused_file_index(), None);

        pane.apply_sync(
            Some(Arc::clone(&worktree)),
            1,
            false,
            DiffScope::Branch,
            None,
        );
        assert_eq!(pane.focused_file_index(), None);

        // First `j` focuses file 0 at row 0 (`DiffRow::FileHeader { file_idx: 0 }`).
        let row_0 = pane.apply_focus_next_file();
        assert_eq!(pane.focused_file_index(), Some(0));
        assert_eq!(row_0, Some(0));
        assert_eq!(pane.rows()[0], DiffRow::FileHeader { file_idx: 0 });

        // `k` at file 0 clamps cleanly at 0.
        let clamped_top = pane.apply_focus_prev_file();
        assert_eq!(pane.focused_file_index(), Some(0));
        assert_eq!(clamped_top, Some(0));

        // Next `j` steps to file 1 (after file 0's header + 4 lines + 1 spacer = row 6).
        let row_1 = pane.apply_focus_next_file();
        assert_eq!(pane.focused_file_index(), Some(1));
        assert_eq!(row_1, Some(6));
        assert_eq!(pane.rows()[6], DiffRow::FileHeader { file_idx: 1 });

        // `x` folds focused file 1, shrinking file 1's 4 lines to 1 `FoldedNotice`.
        assert_eq!(
            pane.apply_toggle_focused_file_fold(),
            FocusedFoldOutcome::Toggled
        );
        assert!(pane.is_file_folded("src/second.rs"));

        // Next `j` steps to file 2 (now at row 6 + header + folded notice + spacer = row 9) and clamps there.
        let row_2 = pane.apply_focus_next_file();
        assert_eq!(pane.focused_file_index(), Some(2));
        assert_eq!(row_2, Some(9));
        assert_eq!(pane.rows()[9], DiffRow::FileHeader { file_idx: 2 });

        let clamped_end = pane.apply_focus_next_file();
        assert_eq!(pane.focused_file_index(), Some(2));
        assert_eq!(clamped_end, Some(9));

        // `x` on a loadable `left_out` file requests on-demand loading via `LoadFile`.
        assert_eq!(
            pane.apply_toggle_focused_file_fold(),
            FocusedFoldOutcome::LoadFile("src/large_omitted.rs".to_owned())
        );

        // `k` steps back to file 1, and `x` unfolds it.
        assert_eq!(pane.apply_focus_prev_file(), Some(6));
        assert_eq!(pane.focused_file_index(), Some(1));
        assert_eq!(
            pane.apply_toggle_focused_file_fold(),
            FocusedFoldOutcome::Toggled
        );
        assert!(!pane.is_file_folded("src/second.rs"));

        // Syncing a new diff revision resets `focused_file_idx` cleanly to `None`.
        let next_worktree = Arc::new(WorktreeDiff {
            branch: Some("native-gpui".to_owned()),
            base: Some("main".to_owned()),
            files: vec![make_hydrated("src/only.rs")],
            total_additions: 2,
            total_deletions: 1,
        });
        pane.apply_sync(Some(next_worktree), 2, false, DiffScope::Branch, None);
        assert_eq!(pane.focused_file_index(), None);
    }
}
