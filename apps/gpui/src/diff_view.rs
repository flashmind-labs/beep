//! Scrollable side-pane unified diff viewer for worktree changes, ported 1:1
//! from original Beep (`diff.css`, `diff-summary.tsx`, `diff-file-header.tsx`,
//! `diff-chunk.tsx`, and `diff-status.tsx`).

use std::collections::{BTreeMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use beep_controller::{DiffFile, DiffLine, DiffLineKind, DiffScope, WorktreeDiff};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{VirtualListScrollHandle, v_virtual_list};
use gpui_kit::{
    AnyElement, App, Context, ElementId, EventEmitter, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, ScrollStrategy, SharedString, Size,
    StatefulInteractiveElement as _, Styled as _, Window, div, point, px, rgb, size,
};
use gpui_kit::{AppContext as _, Entity, Focusable};

use crate::chat_pane::render_dot_matrix_5x5;
use crate::icons::{self, UiGlyph};
use crate::theme::{BeepPalette, RADIUS_SM, mono_font, sans_font};

/// Height of the top Changes toolbar strip (`36px`, `.dv-head`).
const SUMMARY_HEADER_HEIGHT_PX: f32 = 36.0;

/// Height of the segmented scope control and Refresh icon button (`24px`).
const TOOLBAR_CONTROL_HEIGHT_PX: f32 = 24.0;

/// Height of each per-file header strip (`30px`, `.dv-fh`).
const FILE_HEADER_HEIGHT_PX: f32 = 30.0;

/// Height of each `@@ ... @@` hunk separator strip (`23px`, `.dv-l.hunk`).
const HUNK_ROW_HEIGHT_PX: f32 = 23.0;

/// Crisp single-line height for unified diff code rows (`20px`, `.dv-l`).
const DIFF_ROW_HEIGHT_PX: f32 = 20.0;

/// Height of a folded-file or omitted-file `Load diff` notice row (`28px`, `.dv-note`).
const FOLDED_NOTICE_HEIGHT_PX: f32 = 28.0;

/// Vertical separator row inserted between consecutive files in the virtualized diff list (`6px`).
const FILE_SPACER_HEIGHT_PX: f32 = 6.0;

/// Base width of each (`old` and `new`) line-number gutter column (`34px`).
const BASE_GUTTER_CELL_WIDTH_PX: f32 = 34.0;

/// Extra width added per digit beyond 4 digits so 10,000+ line files never clip.
const EXTRA_DIGIT_WIDTH_PX: f32 = 7.5;

/// Width of the `+` / `-` / ` ` diff sign column (`16px`).
const SIGN_COLUMN_WIDTH_PX: f32 = 16.0;

/// Width of the subtle left accent indicator on a keyboard-focused file header (`2px`).
const FOCUSED_FILE_BORDER_WIDTH_PX: f32 = 2.0;

/// Height of the `.dv-keys` keyboard review hint bar at the bottom of the Changes pane (`24px`).
const KEYS_FOOTER_HEIGHT_PX: f32 = 24.0;

/// Tab stop width matching `diff.css` (`tab-size: 4`).
const TAB_STOP_SPACES: usize = 4;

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

/// Precomputed vertical pixel span `[header_top_y, file_bottom_y)` for sticky header lookup.
#[derive(Debug, Clone, Copy)]
struct FileVerticalSpan {
    file_idx: usize,
    header_top_y: f32,
    file_bottom_y: f32,
}

#[derive(Default)]
struct Review {
    comments: BTreeMap<String, Entity<InputState>>,
    active: String,
}

fn review_location(path: &str, line: &DiffLine) -> Option<String> {
    if let Some(number) = line.new_line {
        Some(format!("{path}:{number}"))
    } else {
        line.old_line
            .map(|number| format!("{path}:{number} (removed)"))
    }
}

/// Events emitted by [`DiffPane`] when the user changes scope, clicks Refresh, or loads an omitted file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffPaneEvent {
    SetScope(DiffScope),
    Refresh,
    LoadFile(String),
    SendReview {
        machine: String,
        session: String,
        text: String,
    },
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
            file_count: worktree.file_count(),
            added: worktree.total_additions.max(sum_added),
            removed: worktree.total_deletions.max(sum_removed),
        }
    }
}

/// Flattened row inside [`DiffPane`]'s virtualized list, each with an exact pixel height.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffRow {
    FileHeader {
        file_idx: usize,
    },
    HunkHeader {
        file_idx: usize,
        line_idx: usize,
    },
    CodeLine {
        file_idx: usize,
        line_idx: usize,
    },
    Replacement {
        file_idx: usize,
        old: usize,
        new: usize,
    },
    FoldedNotice {
        file_idx: usize,
        line_count: usize,
    },
    FileSpacer,
}

fn pair_replacements(rows: &[DiffRow], diff: &WorktreeDiff) -> Vec<DiffRow> {
    let mut output = Vec::with_capacity(rows.len());
    let mut cursor = 0;
    while cursor < rows.len() {
        let DiffRow::CodeLine { file_idx, .. } = rows[cursor] else {
            output.push(rows[cursor]);
            cursor += 1;
            continue;
        };
        let line_at = |index: usize, kind: DiffLineKind| {
            let DiffRow::CodeLine {
                file_idx: file,
                line_idx,
            } = *rows.get(index)?
            else {
                return None;
            };
            (file == file_idx && diff.files[file].lines[line_idx].kind == kind).then_some(line_idx)
        };
        let start = cursor;
        while line_at(cursor, DiffLineKind::Removed).is_some() {
            cursor += 1;
        }
        if cursor == start {
            output.push(rows[cursor]);
            cursor += 1;
            continue;
        }
        let middle = cursor;
        while line_at(cursor, DiffLineKind::Added).is_some() {
            cursor += 1;
        }
        for index in 0..(middle - start).max(cursor - middle) {
            match (
                line_at(start + index, DiffLineKind::Removed),
                line_at(middle + index, DiffLineKind::Added),
            ) {
                (Some(old), Some(new)) => output.push(DiffRow::Replacement { file_idx, old, new }),
                (Some(line_idx), None) | (None, Some(line_idx)) => {
                    output.push(DiffRow::CodeLine { file_idx, line_idx })
                }
                _ => {}
            }
        }
    }
    output
}

impl DiffRow {
    /// Fixed layout height in pixels matching `item_sizes` passed to `v_virtual_list`.
    pub const fn height_px(self) -> f32 {
        match self {
            Self::FileHeader { .. } => FILE_HEADER_HEIGHT_PX,
            Self::HunkHeader { .. } => HUNK_ROW_HEIGHT_PX,
            Self::CodeLine { .. } | Self::Replacement { .. } => DIFF_ROW_HEIGHT_PX,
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
    review_target: Option<(String, String)>,
    reviews: BTreeMap<(String, String), Review>,
    search: Option<Entity<InputState>>,
    query: String,
    matches: Vec<usize>,
    current_match: usize,
    split: bool,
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
    file_spans: Vec<FileVerticalSpan>,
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
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter files or lines"));
        cx.subscribe(&input, |this, state, event: &InputEvent, cx| {
            match event {
                InputEvent::Change => {
                    this.query = state.read(cx).value().trim().to_lowercase();
                    this.rebuild_rows();
                    this.reveal_match();
                }
                InputEvent::PressEnter { shift, .. } if !this.matches.is_empty() => {
                    let count = this.matches.len();
                    this.current_match =
                        (this.current_match + if *shift { count - 1 } else { 1 }) % count;
                    this.reveal_match();
                }
                _ => return,
            }
            cx.notify();
        })
        .detach();
        Self {
            search: Some(input),
            ..Self::new_idle()
        }
    }

    /// Creates an empty `DiffPane` without requiring a `Window` upfront.
    pub fn new_idle() -> Self {
        Self {
            review_target: None,
            reviews: BTreeMap::new(),
            search: None,
            query: String::new(),
            matches: Vec::new(),
            current_match: 0,
            split: false,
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
            file_spans: Vec::new(),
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
                self.rebuild_rows();
            } else {
                self.matches.clear();
                self.summary = DiffSummary::default();
                self.file_metas.clear();
                self.rows.clear();
                self.item_sizes = Rc::new(Vec::new());
                self.file_spans.clear();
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

    pub fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.search {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    pub(crate) fn set_review_target(
        &mut self,
        target: Option<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        if target != self.review_target {
            self.review_target = target;
            cx.notify();
        }
    }

    pub(crate) fn clear_review(
        &mut self,
        machine: String,
        session: String,
        cx: &mut Context<Self>,
    ) {
        self.reviews.remove(&(machine, session));
        cx.notify();
    }

    fn edit_comment(&mut self, location: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.review_target.clone() else {
            return;
        };
        let review = self.reviews.entry(target).or_default();
        review.active = location.clone();
        let input = review.comments.entry(location).or_insert_with(|| {
            cx.new(|cx| InputState::new(window, cx).placeholder("Review comment"))
        });
        input.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    fn review_editor(&self, palette: &BeepPalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let target = self.review_target.as_ref()?;
        let review = self.reviews.get(target)?;
        let input = review.comments.get(&review.active)?;
        let mut tabs = div()
            .id("review-lines")
            .flex()
            .gap(px(12.))
            .overflow_x_scroll();
        for location in review.comments.keys() {
            let key = location.clone();
            tabs = tabs.child(
                div()
                    .id(SharedString::from(key.clone()))
                    .cursor_pointer()
                    .flex_shrink_0()
                    .text_color(if *location == review.active {
                        palette.accent
                    } else {
                        palette.muted
                    })
                    .child(key.clone())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.edit_comment(key.clone(), window, cx)
                    })),
            );
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(8.))
                .text_size(px(12.))
                .text_color(palette.fg)
                .child(tabs)
                .child(Input::new(input).w_full())
                .child(
                    div()
                        .flex()
                        .gap(px(14.))
                        .justify_end()
                        .child(
                            div()
                                .id("remove-comment")
                                .cursor_pointer()
                                .child("Remove comment")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(review) = this
                                        .review_target
                                        .as_ref()
                                        .and_then(|t| this.reviews.get_mut(t))
                                    {
                                        review.comments.remove(&review.active);
                                        review.active = review
                                            .comments
                                            .keys()
                                            .next()
                                            .cloned()
                                            .unwrap_or_default();
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            div()
                                .id("send-review")
                                .cursor_pointer()
                                .text_color(palette.accent)
                                .child("Send review")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let Some(target) = &this.review_target else {
                                        return;
                                    };
                                    let Some(review) = this.reviews.get(target) else {
                                        return;
                                    };
                                    let lines = review
                                        .comments
                                        .iter()
                                        .filter_map(|(location, input)| {
                                            let value = input.read(cx).value();
                                            let text = value.trim();
                                            (!text.is_empty())
                                                .then(|| format!("- {location}: {text}"))
                                        })
                                        .collect::<Vec<_>>();
                                    if !lines.is_empty() {
                                        cx.emit(DiffPaneEvent::SendReview {
                                            machine: target.0.clone(),
                                            session: target.1.clone(),
                                            text: format!(
                                                "Please address these review comments.\n{}",
                                                lines.join("\n")
                                            ),
                                        });
                                    }
                                })),
                        ),
                )
                .into_any_element(),
        )
    }

    pub fn search_focused(&self, window: &Window, cx: &App) -> bool {
        self.search
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
    }

    fn reveal_match(&mut self) {
        if let Some(&row) = self.matches.get(self.current_match) {
            self.scroll_handle.scroll_to_item(row, ScrollStrategy::Top);
        } else {
            self.scroll_handle
                .base_handle()
                .set_offset(point(px(0.), px(0.)));
        }
    }

    fn rebuild_rows(&mut self) {
        if let Some(worktree) = self.diff.as_deref() {
            let (mut rows, mut sizes) = flatten_diff_rows(worktree, &self.folded_files);
            if self.split {
                rows = pair_replacements(&rows, worktree);
            }
            self.matches.clear();
            self.current_match = 0;
            if !self.query.is_empty() {
                let paths: Vec<_> = worktree
                    .files
                    .iter()
                    .map(|file| file.path.to_lowercase().contains(&self.query))
                    .collect();
                let mut visible = paths.clone();
                let mut keep = vec![false; rows.len()];
                for (idx, row) in rows.iter().enumerate() {
                    if let DiffRow::Replacement { file_idx, old, new } = *row {
                        keep[idx] = [old, new].iter().any(|&index| {
                            worktree.files[file_idx].lines[index]
                                .text
                                .to_lowercase()
                                .contains(&self.query)
                        });
                        visible[file_idx] |= keep[idx];
                    }
                    if let DiffRow::CodeLine { file_idx, line_idx }
                    | DiffRow::HunkHeader { file_idx, line_idx } = *row
                    {
                        keep[idx] = worktree.files[file_idx].lines[line_idx]
                            .text
                            .to_lowercase()
                            .contains(&self.query);
                        visible[file_idx] |= keep[idx];
                    }
                }
                let mut retained = Vec::new();
                for (idx, row) in rows.into_iter().enumerate() {
                    let (show, hit) = match row {
                        DiffRow::FileHeader { file_idx } => (visible[file_idx], paths[file_idx]),
                        DiffRow::FoldedNotice { file_idx, .. } => (paths[file_idx], false),
                        DiffRow::CodeLine { file_idx, .. }
                        | DiffRow::Replacement { file_idx, .. }
                        | DiffRow::HunkHeader { file_idx, .. } => {
                            (paths[file_idx] || keep[idx], keep[idx])
                        }
                        DiffRow::FileSpacer => (false, false),
                    };
                    if hit {
                        self.matches.push(retained.len());
                    }
                    if show {
                        retained.push(row);
                    }
                }
                rows = retained;
            }
            if self.split || !self.query.is_empty() {
                sizes = Rc::new(
                    rows.iter()
                        .map(|row| size(px(0.), px(row.height_px())))
                        .collect(),
                );
            }
            self.file_spans = compute_file_vertical_spans(&rows);
            self.rows = rows;
            self.item_sizes = sizes;
        } else {
            self.rows.clear();
            self.item_sizes = Rc::new(Vec::new());
            self.file_spans.clear();
        }
    }

    fn active_sticky_file_index(&self) -> Option<usize> {
        let scroll_top = (-f32::from(self.scroll_handle.base_handle().offset().y)).max(0.0);
        if scroll_top <= 0.5 || self.file_spans.is_empty() {
            return None;
        }
        let pos = self
            .file_spans
            .partition_point(|span| span.file_bottom_y <= scroll_top);
        let span = self.file_spans.get(pos)?;
        if scroll_top > span.header_top_y + 1.0
            && scroll_top + FILE_HEADER_HEIGHT_PX <= span.file_bottom_y
        {
            Some(span.file_idx)
        } else {
            None
        }
    }

    fn review_gutter(
        &self,
        file: &DiffFile,
        file_idx: usize,
        index: (usize, usize),
        gutter: gpui_kit::Div,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (line_idx, side) = index;
        if let Some(target) = &self.review_target
            && let Some(location) = review_location(&file.path, &file.lines[line_idx])
        {
            let pending = self
                .reviews
                .get(target)
                .is_some_and(|r| r.comments.contains_key(&location));
            let mut gutter = gutter
                .id(SharedString::from(format!(
                    "review-{file_idx}-{line_idx}-{side}"
                )))
                .cursor_pointer()
                .hover(|style| style.bg(palette.hover))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.edit_comment(location.clone(), window, cx)
                }));
            if pending {
                gutter = gutter.child(
                    div()
                        .absolute()
                        .right_0()
                        .top_0()
                        .bottom_0()
                        .w(px(3.))
                        .bg(palette.accent),
                );
            }
            gutter.into_any_element()
        } else {
            gutter.into_any_element()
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
                    if self.split {
                        let mut pair = div().flex().w_full().h(px(DIFF_ROW_HEIGHT_PX));
                        for (side_idx, hidden) in [DiffLineKind::Added, DiffLineKind::Removed]
                            .into_iter()
                            .enumerate()
                        {
                            let mut side = div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .border_r_1()
                                .border_color(palette.border);
                            if line.kind != hidden {
                                side =
                                    side.child(render_diff_line(line, gutter_px, palette, |g| {
                                        self.review_gutter(
                                            file,
                                            file_idx,
                                            (line_idx, side_idx),
                                            g,
                                            palette,
                                            cx,
                                        )
                                    }));
                            }
                            pair = pair.child(side);
                        }
                        pair.into_any_element()
                    } else {
                        render_diff_line(line, gutter_px, palette, |g| {
                            self.review_gutter(file, file_idx, (line_idx, 0), g, palette, cx)
                        })
                    }
                }
                DiffRow::Replacement { file_idx, old, new } => {
                    let file = &worktree.files[file_idx];
                    let gutter = self.file_metas[file_idx].gutter_cell_px;
                    let mut pair = div().flex().w_full().h(px(DIFF_ROW_HEIGHT_PX));
                    for idx in [old, new] {
                        let line = render_diff_line(&file.lines[idx], gutter, palette, |g| {
                            self.review_gutter(file, file_idx, (idx, 0), g, palette, cx)
                        });
                        pair = pair.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .border_r_1()
                                .border_color(palette.border)
                                .child(line),
                        );
                    }
                    pair.into_any_element()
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
                    .border_t_1()
                    .border_color(diff_border(palette))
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
        self.render_interactive_file_header(file, file_idx, status, is_folded, false, palette, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_interactive_file_header(
        &self,
        file: &DiffFile,
        file_idx: usize,
        status: FileChangeStatus,
        is_folded: bool,
        sticky_overlay: bool,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette_copy = *palette;
        let loadable_left_out = is_loadable_left_out(file);
        let binary_left_out = is_binary_left_out(file);
        let expanded = !(is_folded || loadable_left_out);
        let is_focused = self.focused_file_idx == Some(file_idx);

        let load_btn = loadable_left_out.then(|| {
            let btn_id = ElementId::Name(SharedString::from(format!(
                "diff-header-load-btn-{}{file_idx}",
                if sticky_overlay { "sticky-" } else { "" }
            )));
            render_compact_diff_button(
                btn_id,
                "Load diff",
                &palette_copy,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.request_load_file_by_index(file_idx, cx);
                }),
            )
        });

        let id_str = if sticky_overlay {
            format!("diff-sticky-file-header-{file_idx}")
        } else {
            format!("diff-file-header-{file_idx}")
        };
        let mut header = file_header(
            file,
            status,
            (!binary_left_out).then_some(expanded),
            is_focused,
            sticky_overlay,
            load_btn,
            palette,
        )
        .id(ElementId::Name(SharedString::from(id_str)));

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
            let hover_bg = if palette_copy.dark {
                palette.bg_elevated
            } else {
                palette_copy.bg_hover
            };
            header = header
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.on_file_header_click(file_idx, cx);
                }));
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
            format!("{} diff {noun} folded", format_grouped_usize(line_count))
        } else if let Some(reason) = left_out_reason {
            clean_omitted_reason(reason).to_owned()
        } else if status == FileChangeStatus::Renamed {
            "Renamed without line changes".to_owned()
        } else {
            "No line changes shown".to_owned()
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
            .gap(px(8.0))
            .font_family(sans_font())
            .text_size(px(12.0))
            .text_color(palette.muted)
            .child(div().min_w_0().truncate().child(SharedString::from(note)));

        if loadable_left_out {
            let btn_id = ElementId::Name(SharedString::from(format!(
                "diff-notice-load-btn-{file_idx}"
            )));
            row = row
                .cursor_pointer()
                .hover(move |s| s.bg(palette_copy.bg_hover))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.request_load_file_by_index(file_idx, cx);
                }))
                .child(render_compact_diff_button(
                    btn_id,
                    "Load diff",
                    &palette_copy,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.request_load_file_by_index(file_idx, cx);
                    }),
                ));
        } else if is_folded && line_count > 0 {
            let btn_id = ElementId::Name(SharedString::from(format!(
                "diff-notice-expand-btn-{file_idx}"
            )));
            row = row
                .cursor_pointer()
                .hover(move |s| s.bg(palette_copy.bg_hover))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_fold_by_index(file_idx, cx);
                }))
                .child(render_compact_diff_button(
                    btn_id,
                    "Show diff",
                    &palette_copy,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_fold_by_index(file_idx, cx);
                    }),
                ));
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
        let sticky_overlay = if has_files {
            self.active_sticky_file_index().and_then(|sticky_idx| {
                let wt = worktree?;
                let file = wt.files.get(sticky_idx)?;
                let meta = self
                    .file_metas
                    .get(sticky_idx)
                    .copied()
                    .unwrap_or_else(|| CachedFileMeta::for_file(file));
                let is_folded = self.folded_files.contains(&file.path);
                Some(self.render_interactive_file_header(
                    file,
                    sticky_idx,
                    meta.status,
                    is_folded,
                    true,
                    &palette,
                    cx,
                ))
            })
        } else {
            None
        };

        let body = if has_files && !self.rows.is_empty() {
            let list = v_virtual_list(
                cx.entity(),
                "diff-virtual-list",
                Rc::clone(&self.item_sizes),
                move |this, range, _window, cx| this.render_visible_rows(range, &palette, cx),
            )
            .track_scroll(&self.scroll_handle);

            let mut viewport = div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(list);

            if let Some(sticky) = sticky_overlay {
                viewport =
                    viewport.child(div().absolute().top_0().left_0().right_0().child(sticky));
            }

            viewport
                .vertical_scrollbar(&self.scroll_handle)
                .into_any_element()
        } else if self.loading {
            render_loading_state(&palette)
        } else {
            render_empty_state(self.scope, base, &on_refresh, &palette)
        };

        let mut root = div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(palette.bg_base)
            .child(header);
        if let Some(input) = &self.search {
            let count = if self.query.is_empty() {
                String::new()
            } else if self.matches.is_empty() {
                "No matches".into()
            } else {
                format!("{}/{}", self.current_match + 1, self.matches.len())
            };
            root = root.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(10.))
                    .py(px(4.))
                    .text_size(px(11.))
                    .text_color(palette.muted)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(input).appearance(false).w_full()),
                    )
                    .child(count)
                    .child(
                        div()
                            .id("toggle-diff-split")
                            .cursor_pointer()
                            .child(if self.split {
                                "Unified"
                            } else {
                                "Side by side"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.split = !this.split;
                                this.rebuild_rows();
                                cx.notify();
                            })),
                    ),
            );
        }
        root = root.child(body);
        if let Some(editor) = self.review_editor(&palette, cx) {
            root = root.child(editor);
        }

        if has_files {
            root = root.child(render_keys_footer(&palette, worktree));
        }

        root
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

    let file_count = diff.map_or(0, WorktreeDiff::file_count);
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
        let mut list = div().flex().flex_col().w_full();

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

        root = root
            .child(scroll_area)
            .child(render_keys_footer(palette, diff));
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

    let summary_text = if !has_files && loading {
        "Changes".to_owned()
    } else {
        format_changed_files_label(file_count)
    };
    let summary_color = if has_files { palette.fg } else { palette.muted };

    let mut left = div()
        .flex()
        .items_center()
        .gap(px(7.0))
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .child(
            div()
                .flex_shrink_0()
                .font_family(sans_font())
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(summary_color)
                .child(SharedString::from(summary_text)),
        );

    if has_files {
        left = left.child(render_stat_counts(additions, deletions, false, palette));
    }

    if let Some(label) = comparison_label {
        left = left.child(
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
        .gap(px(5.0))
        .flex_shrink_0()
        .child(render_scope_segmented_toggle(
            scope,
            on_select_scope,
            palette,
        ))
        .child(render_refresh_icon_button(loading, on_refresh, palette));

    div()
        .h(px(SUMMARY_HEADER_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(10.0))
        .bg(palette.bg_base)
        .border_b_1()
        .border_color(diff_border(palette))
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
    let mut track = div()
        .id("diff-scope-toggle")
        .h(px(TOOLBAR_CONTROL_HEIGHT_PX))
        .p(px(2.0))
        .rounded(px(RADIUS_SM))
        .bg(palette.dark_tint(0.06, palette.bg_elevated))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(2.0));

    if !palette.dark {
        track = track.border_1().border_color(palette.border);
    }

    track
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

    let active_bg = palette.dark_tint(0.13, palette.bg_surface);
    let active_border = palette.dark_tint(0.18, palette.border_strong);

    let mut seg = div()
        .id(id)
        .h_full()
        .px(px(7.0))
        .rounded(px(2.5))
        .flex()
        .items_center()
        .justify_center()
        .font_family(mono_font())
        .text_size(px(11.0))
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            callback(target_scope, window, cx);
        });

    if selected {
        seg = seg
            .bg(active_bg)
            .border_1()
            .border_color(active_border)
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.fg);
    } else {
        seg = seg
            .font_weight(FontWeight::NORMAL)
            .text_color(palette.muted)
            .hover(move |s| s.text_color(palette_copy.fg));
    }

    seg.child(label).into_any_element()
}

fn render_refresh_icon_button(
    loading: bool,
    on_refresh: &RefreshDiffHandler,
    palette: &BeepPalette,
) -> AnyElement {
    let palette_copy = *palette;
    let callback = Rc::clone(on_refresh);
    let icon_color = if loading {
        palette.dim.opacity(0.6)
    } else {
        palette.muted
    };

    div()
        .id("diff-toolbar-refresh")
        .w(px(TOOLBAR_CONTROL_HEIGHT_PX))
        .h(px(TOOLBAR_CONTROL_HEIGHT_PX))
        .rounded(px(RADIUS_SM))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |s| s.bg(palette_copy.dark_tint(0.07, palette_copy.bg_hover)))
        .on_click(move |_, window, cx| {
            callback(window, cx);
        })
        .child(icons::render_glyph(UiGlyph::Refresh, 12.5, icon_color))
        .into_any_element()
}

fn diff_add_fg(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        palette.ok
    } else {
        Hsla::from(rgb(0x1E7A55))
    }
}

fn diff_del_fg(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        palette.err
    } else {
        Hsla::from(rgb(0xB23A2B))
    }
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
        .gap(px(5.0))
        .flex_shrink_0()
        .font_family(mono_font())
        .text_size(px(11.5))
        .font_weight(FontWeight::NORMAL);

    if additions == 0 && deletions == 0 && !always_show_both {
        return row.into_any_element();
    }

    if always_show_both || additions > 0 {
        let add_color = if additions > 0 {
            diff_add_fg(palette)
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
            diff_del_fg(palette)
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

fn render_compact_diff_button(
    id: ElementId,
    label: &'static str,
    palette: &BeepPalette,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let bg = palette.dark_tint(0.08, palette.bg_elevated);
    let hover_bg = palette.dark_tint(0.15, palette.bg_hover);
    let mut btn = div()
        .id(id)
        .h(px(20.0))
        .px(px(7.0))
        .rounded(px(RADIUS_SM))
        .bg(bg)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .font_family(mono_font())
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(11.0))
        .text_color(palette.fg)
        .on_click(on_click)
        .child(label);

    if !palette.dark {
        btn = btn.border_1().border_color(palette.border);
    }

    btn.into_any_element()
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
                .items_center()
                .gap(px(8.0))
                .child(render_dot_matrix_5x5(palette.accent, 0))
                .child(
                    div()
                        .font_family(sans_font())
                        .text_size(px(12.5))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(palette.muted)
                        .child("Reading the changes..."),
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
        .mt(px(4.0))
        .h(px(24.0))
        .px(px(9.0))
        .rounded(px(RADIUS_SM))
        .bg(palette.dark_tint(0.07, palette.bg_elevated))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.0))
        .cursor_pointer()
        .font_family(mono_font())
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(11.0))
        .text_color(palette.fg)
        .hover(move |s| s.bg(palette_copy.dark_tint(0.13, palette_copy.bg_hover)))
        .on_click(move |_, window, cx| {
            callback(window, cx);
        })
        .child(icons::render_glyph(UiGlyph::Refresh, 11.5, palette.muted))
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
                .gap(px(4.0))
                .max_w(px(280.0))
                .child(
                    div()
                        .font_family(sans_font())
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.fg)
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

fn render_keys_footer(palette: &BeepPalette, diff: Option<&WorktreeDiff>) -> AnyElement {
    let render_kbd = |key: &'static str| {
        div()
            .px(px(4.0))
            .h(px(15.0))
            .rounded(px(2.5))
            .bg(palette.dark_tint(0.08, palette.bg_elevated))
            .flex()
            .items_center()
            .justify_center()
            .font_family(mono_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(10.0))
            .text_color(palette.muted)
            .child(key)
    };

    div()
        .w_full()
        .h(px(KEYS_FOOTER_HEIGHT_PX))
        .flex_shrink_0()
        .px(px(10.0))
        .bg(palette.bg_base)
        .border_t_1()
        .border_color(diff_border(palette))
        .flex()
        .items_center()
        .gap(px(14.0))
        .children(diff.filter(|d| d.omitted_files > 0).map(|d| {
            format!(
                "Showing {} of {} files",
                format_grouped_usize(d.files.len()),
                format_grouped_usize(d.file_count())
            )
        }))
        .font_family(sans_font())
        .text_size(px(11.0))
        .text_color(palette.dim)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(3.5))
                .child(render_kbd("j"))
                .child(render_kbd("k"))
                .child(div().ml(px(2.0)).child("next, previous file")),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.5))
                .child(render_kbd("x"))
                .child("fold file"),
        )
        .into_any_element()
}

fn diff_border(palette: &BeepPalette) -> Hsla {
    palette.dark_tint(0.06, palette.border)
}

fn file_header(
    file: &DiffFile,
    status: FileChangeStatus,
    expanded: Option<bool>,
    is_focused: bool,
    sticky_overlay: bool,
    trailing_action: Option<AnyElement>,
    palette: &BeepPalette,
) -> gpui_kit::Div {
    let status_color = status.color(palette);
    let base_bg = if palette.dark {
        if is_focused {
            palette.bg_surface
        } else {
            palette.bg_elevated
        }
    } else if is_focused {
        Hsla::from(rgb(0xECEFFA))
    } else {
        Hsla::from(rgb(0xF4F6F8))
    };

    let border_col = if sticky_overlay {
        palette.border_strong
    } else {
        diff_border(palette)
    };

    let mut header = div()
        .relative()
        .h(px(FILE_HEADER_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(10.0))
        .bg(base_bg)
        .border_b_1()
        .border_color(border_col)
        .overflow_hidden()
        .flex()
        .items_center()
        .gap(px(7.0));

    if let Some(open) = expanded {
        header = header.child(
            div()
                .w(px(12.0))
                .h(px(12.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(icons::chevron(open, palette.muted)),
        );
    } else {
        header = header.child(div().w(px(12.0)).h(px(12.0)).flex_shrink_0());
    }

    let path = render_file_header_path(&file.path, palette);

    header = header
        .child(
            div()
                .px(px(5.0))
                .h(px(16.0))
                .flex_shrink_0()
                .rounded(px(RADIUS_SM))
                .bg(status_color.opacity(0.14))
                .flex()
                .items_center()
                .justify_center()
                .font_family(mono_font())
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(status_color)
                .child(status.letter()),
        )
        .child(path)
        .child(render_stat_counts(
            file.additions,
            file.deletions,
            false,
            palette,
        ));

    if let Some(action_el) = trailing_action {
        header = header.child(action_el);
    }

    header
}

fn render_file_header_path(raw_path: &str, palette: &BeepPalette) -> gpui_kit::Div {
    let mut path = div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .overflow_hidden()
        .font_family(mono_font())
        .text_size(px(12.0))
        .whitespace_nowrap();

    if let Some((old_disp, new_disp)) = parse_rename_display(raw_path) {
        return path
            .gap(px(5.0))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(palette.muted)
                    .child(SharedString::from(old_disp)),
            )
            .child(div().flex_shrink_0().text_color(palette.dim).child("->"))
            .child(
                div()
                    .max_w_full()
                    .flex_shrink_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.fg)
                    .child(SharedString::from(new_disp)),
            );
    }

    let (dir, basename) = split_file_path(raw_path);
    if !dir.is_empty() {
        path = path.child(
            div()
                .min_w_0()
                .truncate()
                .text_color(palette.muted)
                .child(SharedString::from(dir.to_owned())),
        );
    }
    path.child(
        div()
            .max_w_full()
            .flex_shrink_0()
            .truncate()
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.fg)
            .child(SharedString::from(basename.to_owned())),
    )
}

pub(crate) fn render_file_section(
    file: &DiffFile,
    index: usize,
    palette: &BeepPalette,
) -> AnyElement {
    let status = FileChangeStatus::for_file(file);
    let header = file_header(file, status, None, false, false, None, palette);
    let cell_width_px = gutter_cell_width_px(file);
    let mut body = div().flex().flex_col().w_full();

    if file.lines.is_empty() {
        let note = if let Some(reason) = file.left_out_reason.as_deref() {
            clean_omitted_reason(reason)
        } else {
            match status {
                FileChangeStatus::Renamed => "Renamed without line changes",
                _ => "No line changes shown",
            }
        };
        body = body.child(
            div()
                .h(px(FOLDED_NOTICE_HEIGHT_PX))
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
            body = body.child(render_diff_line(
                line,
                cell_width_px,
                palette,
                IntoElement::into_any_element,
            ));
        }
    }

    let mut section = div()
        .w_full()
        .bg(palette.bg_base)
        .border_b_1()
        .border_color(diff_border(palette))
        .flex()
        .flex_col()
        .child(header)
        .child(body);

    if index > 0 {
        section = section.mt(px(FILE_SPACER_HEIGHT_PX));
    }

    section.into_any_element()
}

struct DiffLinePaint {
    edge_bar: Option<Hsla>,
    row_bg: Option<Hsla>,
    gutter_bg: Hsla,
    gutter_fg: Hsla,
    sign: &'static str,
    sign_color: Hsla,
    code_color: Hsla,
}

fn diff_line_paint(kind: DiffLineKind, palette: &BeepPalette) -> DiffLinePaint {
    match (palette.dark, kind) {
        (true, DiffLineKind::Added) => DiffLinePaint {
            edge_bar: Some(palette.ok),
            row_bg: Some(palette.ok.opacity(0.075)),
            gutter_bg: Hsla::from(rgb(0x141D18)),
            gutter_fg: palette.ok.opacity(0.82),
            sign: "+",
            sign_color: palette.ok.opacity(0.90),
            code_color: palette.fg,
        },
        (true, DiffLineKind::Removed) => DiffLinePaint {
            edge_bar: Some(palette.err),
            row_bg: Some(palette.err.opacity(0.075)),
            gutter_bg: Hsla::from(rgb(0x1E1516)),
            gutter_fg: palette.err.opacity(0.82),
            sign: "-",
            sign_color: palette.err.opacity(0.90),
            code_color: palette.fg,
        },
        (true, DiffLineKind::Context) => DiffLinePaint {
            edge_bar: None,
            row_bg: None,
            gutter_bg: palette.bg_surface,
            gutter_fg: palette.dim,
            sign: " ",
            sign_color: palette.dim,
            code_color: palette.fg.opacity(0.88),
        },
        (false, DiffLineKind::Added) => {
            let fg = Hsla::from(rgb(0x1E7A55));
            DiffLinePaint {
                edge_bar: Some(fg),
                row_bg: Some(Hsla::from(rgb(0xEAF6EF))),
                gutter_bg: Hsla::from(rgb(0xD8EFE2)),
                gutter_fg: fg,
                sign: "+",
                sign_color: fg,
                code_color: palette.fg,
            }
        }
        (false, DiffLineKind::Removed) => {
            let fg = Hsla::from(rgb(0xB23A2B));
            DiffLinePaint {
                edge_bar: Some(fg),
                row_bg: Some(Hsla::from(rgb(0xFCEEEB))),
                gutter_bg: Hsla::from(rgb(0xF7DCD7)),
                gutter_fg: fg,
                sign: "-",
                sign_color: fg,
                code_color: palette.fg,
            }
        }
        (false, DiffLineKind::Context) => DiffLinePaint {
            edge_bar: None,
            row_bg: None,
            gutter_bg: Hsla::from(rgb(0xF7F8FA)),
            gutter_fg: palette.dim,
            sign: " ",
            sign_color: palette.dim,
            code_color: palette.fg.opacity(0.90),
        },
        (_, DiffLineKind::HunkHeader) => unreachable!(),
    }
}

fn render_diff_line(
    line: &DiffLine,
    gutter_cell_px: f32,
    palette: &BeepPalette,
    decorate: impl FnOnce(gpui_kit::Div) -> AnyElement,
) -> AnyElement {
    if line.kind == DiffLineKind::HunkHeader {
        return render_hunk_header_row(&line.text, gutter_cell_px, palette);
    }

    let paint = diff_line_paint(line.kind, palette);

    let mut gutter = div()
        .relative()
        .h_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .bg(paint.gutter_bg)
        .border_r_1()
        .border_color(diff_border(palette))
        .child(render_line_number_cell(
            line.old_line,
            gutter_cell_px,
            paint.gutter_fg,
        ))
        .child(render_line_number_cell(
            line.new_line,
            gutter_cell_px,
            paint.gutter_fg,
        ));

    if let Some(edge_color) = paint.edge_bar {
        gutter = gutter.child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(2.0))
                .bg(edge_color),
        );
    }

    let sign_cell = div()
        .w(px(SIGN_COLUMN_WIDTH_PX))
        .flex_shrink_0()
        .line_height(px(DIFF_ROW_HEIGHT_PX))
        .text_center()
        .text_color(paint.sign_color)
        .child(paint.sign);

    let code_cell = div()
        .flex_1()
        .min_w_0()
        .pr(px(12.0))
        .line_height(px(DIFF_ROW_HEIGHT_PX))
        .text_color(paint.code_color)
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

    if let Some(bg) = paint.row_bg {
        row = row.bg(bg);
    }

    row.child(decorate(gutter))
        .child(sign_cell)
        .child(code_cell)
        .into_any_element()
}

fn render_hunk_header_row(text: &str, gutter_cell_px: f32, palette: &BeepPalette) -> AnyElement {
    let (hunk_bg, hunk_gutter_bg, hunk_fg) = if palette.dark {
        (
            palette.link.opacity(0.05),
            palette.bg_surface,
            palette.link.opacity(0.88),
        )
    } else {
        (
            Hsla::from(rgb(0xF1F5FB)),
            Hsla::from(rgb(0xEEF2F7)),
            Hsla::from(rgb(0x2F5EA8)),
        )
    };

    let (coords, section_tail) = split_hunk_header(text);

    let gutter = div()
        .w(px(gutter_cell_px * 2.0 + 1.0))
        .h_full()
        .flex_shrink_0()
        .bg(hunk_gutter_bg)
        .border_r_1()
        .border_color(diff_border(palette));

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
                .line_height(px(HUNK_ROW_HEIGHT_PX))
                .text_color(hunk_fg)
                .child(SharedString::from(coords.to_owned())),
        );

    if !section_tail.is_empty() {
        content = content.child(
            div()
                .min_w_0()
                .truncate()
                .line_height(px(HUNK_ROW_HEIGHT_PX))
                .text_color(palette.muted)
                .child(expand_tabs(section_tail)),
        );
    }

    div()
        .w_full()
        .h(px(HUNK_ROW_HEIGHT_PX))
        .bg(hunk_bg)
        .border_y_1()
        .border_color(diff_border(palette))
        .overflow_hidden()
        .flex()
        .items_center()
        .font_family(mono_font())
        .text_size(px(11.5))
        .line_height(px(HUNK_ROW_HEIGHT_PX))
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

fn compute_file_vertical_spans(rows: &[DiffRow]) -> Vec<FileVerticalSpan> {
    let mut spans: Vec<FileVerticalSpan> = Vec::new();
    let mut y = 0.0f32;

    for &row in rows {
        let h = row.height_px();
        match row {
            DiffRow::FileHeader { file_idx } => {
                spans.push(FileVerticalSpan {
                    file_idx,
                    header_top_y: y,
                    file_bottom_y: y + h,
                });
            }
            DiffRow::HunkHeader { file_idx, .. }
            | DiffRow::CodeLine { file_idx, .. }
            | DiffRow::Replacement { file_idx, .. }
            | DiffRow::FoldedNotice { file_idx, .. } => {
                if let Some(last) = spans.last_mut()
                    && last.file_idx == file_idx
                {
                    last.file_bottom_y = y + h;
                }
            }
            DiffRow::FileSpacer => {}
        }
        y += h;
    }

    spans
}

fn clean_omitted_reason(reason: &str) -> &str {
    let trimmed = reason.trim();
    trimmed
        .strip_suffix(", click to load")
        .or_else(|| trimmed.strip_suffix(" - click to load"))
        .unwrap_or(trimmed)
}

/// Parses Git rename notation (`src/{old.rs => new.rs}` or `old/a.rs => new/b.rs`) into `(old, new)`.
fn parse_rename_display(raw_path: &str) -> Option<(String, String)> {
    if !raw_path.contains(" => ") {
        return None;
    }
    if let Some(open_brace) = raw_path.find('{')
        && let Some(rel_close) = raw_path[open_brace + 1..].find('}')
    {
        let close_brace = open_brace + 1 + rel_close;
        let inner = &raw_path[open_brace + 1..close_brace];
        if let Some((old_mid, new_mid)) = inner.split_once(" => ") {
            let prefix = &raw_path[..open_brace];
            let suffix = &raw_path[close_brace + 1..];
            let old_full = normalize_double_slashes(&format!("{prefix}{old_mid}{suffix}"));
            let new_full = normalize_double_slashes(&format!("{prefix}{new_mid}{suffix}"));
            return Some((old_full, new_full));
        }
    }
    let (old_p, new_p) = raw_path.split_once(" => ")?;
    Some((old_p.trim().to_owned(), new_p.trim().to_owned()))
}

fn normalize_double_slashes(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut prev_slash = false;
    for ch in path.chars() {
        if ch == '/' {
            if !prev_slash {
                out.push('/');
            }
            prev_slash = true;
        } else {
            prev_slash = false;
            out.push(ch);
        }
    }
    out.trim_start_matches('/').to_owned()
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
    use beep_controller::diff::parse_unified_diff;

    use super::{
        BASE_GUTTER_CELL_WIDTH_PX, FileChangeStatus, clean_omitted_reason,
        compute_file_vertical_spans, diff_line_paint, expand_tabs, format_branch_comparison_label,
        format_changed_files_label, format_empty_state_subtitle, format_grouped_usize,
        format_line_number, gutter_cell_width_px, parse_rename_display, split_file_path,
        split_hunk_header,
    };
    use crate::theme::BeepPalette;
    use beep_controller::{DiffFile, DiffLine, DiffLineKind, DiffScope};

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
    fn parses_rename_paths_omitted_reasons_sticky_spans_and_subtle_diff_tints() {
        use super::{
            DIFF_ROW_HEIGHT_PX, DiffRow, FILE_HEADER_HEIGHT_PX, FILE_SPACER_HEIGHT_PX,
            HUNK_ROW_HEIGHT_PX,
        };

        assert_eq!(
            parse_rename_display("src/{old_view.rs => diff_view.rs}"),
            Some(("src/old_view.rs".to_owned(), "src/diff_view.rs".to_owned()))
        );
        assert_eq!(
            parse_rename_display("crates/old/lib.rs => crates/new/lib.rs"),
            Some((
                "crates/old/lib.rs".to_owned(),
                "crates/new/lib.rs".to_owned()
            ))
        );
        assert_eq!(parse_rename_display("src/plain.rs"), None);

        assert_eq!(
            clean_omitted_reason("Lockfile hidden, click to load"),
            "Lockfile hidden"
        );
        assert_eq!(clean_omitted_reason("Binary file"), "Binary file");

        let rows = [
            DiffRow::FileHeader { file_idx: 0 },
            DiffRow::HunkHeader {
                file_idx: 0,
                line_idx: 0,
            },
            DiffRow::CodeLine {
                file_idx: 0,
                line_idx: 1,
            },
            DiffRow::FileSpacer,
            DiffRow::FileHeader { file_idx: 1 },
            DiffRow::CodeLine {
                file_idx: 1,
                line_idx: 0,
            },
        ];
        let spans = compute_file_vertical_spans(&rows);
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].file_idx, 0);
        assert_eq!(spans[0].header_top_y, 0.0);
        assert_eq!(
            spans[0].file_bottom_y,
            FILE_HEADER_HEIGHT_PX + HUNK_ROW_HEIGHT_PX + DIFF_ROW_HEIGHT_PX
        );
        assert_eq!(spans[1].file_idx, 1);
        assert_eq!(
            spans[1].header_top_y,
            spans[0].file_bottom_y + FILE_SPACER_HEIGHT_PX
        );

        let dark = BeepPalette::dark();
        let dark_add = diff_line_paint(DiffLineKind::Added, &dark);
        let dark_del = diff_line_paint(DiffLineKind::Removed, &dark);
        assert_eq!(dark_add.edge_bar, Some(dark.ok));
        assert_eq!(dark_del.edge_bar, Some(dark.err));
        assert_eq!(dark_add.row_bg, Some(dark.ok.opacity(0.075)));
        assert_eq!(dark_del.row_bg, Some(dark.err.opacity(0.075)));

        let light = BeepPalette::light();
        let light_add = diff_line_paint(DiffLineKind::Added, &light);
        let light_del = diff_line_paint(DiffLineKind::Removed, &light);
        assert!(light_add.edge_bar.is_some());
        assert!(light_del.edge_bar.is_some());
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
        use beep_controller::WorktreeDiff;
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
            omitted_files: 0,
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
        use beep_controller::WorktreeDiff;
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
            omitted_files: 608,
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
                file_count: 1_608,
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
    fn split_view_aligns_replacements_without_losing_context_or_extra_lines() {
        use super::{DiffPane, DiffRow};
        let mut pane = DiffPane::new_idle();
        pane.diff = Some(std::sync::Arc::new(parse_unified_diff(
            "diff --git a/test b/test\n--- a/test\n+++ b/test\n@@ -1,4 +1,4 @@\n-old\n-removed\n+new\n context\n-before\n+after\n+extra\n",
            None,
        )));
        pane.split = true;
        pane.rebuild_rows();
        assert_eq!(
            pane.rows
                .iter()
                .filter(|row| matches!(row, DiffRow::Replacement { .. }))
                .count(),
            2
        );
        assert_eq!(
            pane.rows
                .iter()
                .filter(|row| matches!(row, DiffRow::CodeLine { .. }))
                .count(),
            3
        );
        assert_eq!(pane.rows.len(), pane.item_sizes.len());
        for needle in ["old", "new", "after"] {
            pane.query = needle.to_owned();
            pane.rebuild_rows();
            assert!(matches!(
                pane.rows.as_slice(),
                [DiffRow::FileHeader { .. }, DiffRow::Replacement { .. }]
            ));
            assert_eq!(pane.matches, [1]);
        }
    }

    #[test]
    fn search_keeps_matching_lines_and_their_file_headers() {
        use super::{DiffPane, DiffRow};
        use std::sync::Arc;
        let mut pane = DiffPane::new_idle();
        pane.diff = Some(Arc::new(parse_unified_diff(
            "diff --git a/example.rs b/example.rs\n--- a/example.rs\n+++ b/example.rs\n@@ -1 +1 @@\n-old\n+Needle\n",
            None,
        )));
        pane.query = "needle".into();
        pane.rebuild_rows();
        assert_eq!(pane.matches, vec![1]);
        assert_eq!(pane.rows.len(), 2);
        assert!(matches!(pane.rows[0], DiffRow::FileHeader { file_idx: 0 }));
        pane.query = "missing".into();
        pane.rebuild_rows();
        assert!(pane.rows.is_empty() && pane.matches.is_empty());
        pane.query = "example.rs".into();
        pane.rebuild_rows();
        assert_eq!(pane.matches, vec![0]);
        assert_eq!(pane.rows.len(), pane.item_sizes.len());
    }

    #[test]
    fn keyboard_review_j_k_x_steps_files_toggles_folds_and_resets_on_diff_change() {
        use std::sync::Arc;

        use super::{DiffPane, DiffRow, FocusedFoldOutcome};
        use beep_controller::WorktreeDiff;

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
            omitted_files: 0,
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
            omitted_files: 0,
            total_additions: 2,
            total_deletions: 1,
        });
        pane.apply_sync(Some(next_worktree), 2, false, DiffScope::Branch, None);
        assert_eq!(pane.focused_file_index(), None);
    }
}

#[cfg(test)]
mod review_tests {
    use super::*;
    #[test]
    fn distinguishes_removed_and_new_lines_at_the_same_number() {
        let mut line = DiffLine {
            kind: DiffLineKind::Removed,
            old_line: Some(3),
            new_line: None,
            text: String::new(),
        };
        assert_eq!(
            review_location("lib.rs", &line).as_deref(),
            Some("lib.rs:3 (removed)")
        );
        line.new_line = Some(3);
        line.kind = DiffLineKind::Context;
        assert_eq!(
            review_location("lib.rs", &line).as_deref(),
            Some("lib.rs:3")
        );
    }
}
