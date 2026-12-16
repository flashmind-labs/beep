//! Scrollable side-pane unified diff viewer for worktree changes, ported 1:1
//! from original Beep (`diff.css`, `diff-summary.tsx`, `diff-file-header.tsx`,
//! `diff-chunk.tsx`, and `diff-status.tsx`).

use std::rc::Rc;

use beep_app::{DiffFile, DiffLine, DiffLineKind, DiffScope, WorktreeDiff};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, FontWeight, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px, rgb,
};

use crate::icons::{self, UiGlyph};
use crate::theme::{BeepPalette, RADIUS_XS, mono_font, sans_font};

/// Height of the top Changes summary strip (`32px`).
const SUMMARY_HEADER_HEIGHT_PX: f32 = 32.0;

/// Height of the quiet segmented scope toggle and hairline Refresh icon button (`22px`).
const TOOLBAR_CONTROL_HEIGHT_PX: f32 = 22.0;

/// Height of the empty-state hairline Refresh button (`24px`).
const EMPTY_ACTION_HEIGHT_PX: f32 = 24.0;

/// Height of each per-file header strip (`32px`).
const FILE_HEADER_HEIGHT_PX: f32 = 32.0;

/// Height of each `@@ ... @@` hunk separator strip (`22px`).
const HUNK_ROW_HEIGHT_PX: f32 = 22.0;

/// Crisp single-line height for unified diff code rows (`20px`).
const DIFF_ROW_HEIGHT_PX: f32 = 20.0;

/// Base width of each (`old` and `new`) line-number gutter column (`38px`).
const BASE_GUTTER_CELL_WIDTH_PX: f32 = 38.0;

/// Extra width added per digit beyond 4 digits so 10,000+ line files never clip.
const EXTRA_DIGIT_WIDTH_PX: f32 = 7.5;

/// Width of the `+` / `-` / ` ` diff sign column (`18px`).
const SIGN_COLUMN_WIDTH_PX: f32 = 18.0;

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
    let has_files = file_count > 0;
    let icon_color = if has_files {
        palette.muted
    } else {
        palette.dim
    };

    let summary_text = format_changed_files_label(file_count);
    let summary_color = if has_files { palette.fg } else { palette.muted };
    let summary_weight = if has_files {
        FontWeight::MEDIUM
    } else {
        FontWeight::NORMAL
    };

    let mut left = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .child(icons::changes(icon_color))
        .child(
            div()
                .flex_shrink_0()
                .font_family(sans_font())
                .text_size(px(12.5))
                .font_weight(summary_weight)
                .text_color(summary_color)
                .child(SharedString::from(summary_text)),
        );

    if let Some(label) = comparison_label {
        left = left
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(sans_font())
                    .text_size(px(12.5))
                    .text_color(palette.dim)
                    .child("·"),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(mono_font())
                    .text_size(px(11.5))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(palette.muted)
                    .child(SharedString::from(label.to_owned())),
            );
    }

    let mut right = div().flex().items_center().gap(px(6.0)).flex_shrink_0();
    if has_files {
        right = right.child(render_stat_counts(additions, deletions, true, palette));
    }
    right = right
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
        .px(px(12.0))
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
    let rail_bg = if palette.dark {
        palette.bg_sidebar
    } else {
        palette.bg_elevated
    };

    div()
        .id("diff-scope-toggle")
        .h(px(TOOLBAR_CONTROL_HEIGHT_PX))
        .p(px(1.0))
        .rounded(px(RADIUS_XS))
        .bg(rail_bg)
        .border_1()
        .border_color(palette.border)
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(1.0))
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

    let mut seg = div()
        .id(id)
        .h_full()
        .px(px(6.5))
        .rounded(px(3.5))
        .flex()
        .items_center()
        .justify_center()
        .font_family(sans_font())
        .text_size(px(11.0))
        .font_weight(FontWeight::NORMAL)
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            callback(target_scope, window, cx);
        });

    if selected {
        seg = seg.bg(palette.bg_selected).text_color(palette.fg);
    } else {
        seg = seg
            .text_color(palette.muted)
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

    div()
        .id("diff-toolbar-refresh")
        .w(px(TOOLBAR_CONTROL_HEIGHT_PX))
        .h(px(TOOLBAR_CONTROL_HEIGHT_PX))
        .rounded(px(RADIUS_XS))
        .border_1()
        .border_color(palette.border)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |s| {
            s.bg(palette_copy.bg_hover)
                .border_color(palette_copy.border_strong)
        })
        .on_click(move |_, window, cx| {
            callback(window, cx);
        })
        .child(icons::render_glyph(UiGlyph::Refresh, 11.5, palette.muted))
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

fn render_empty_state(
    scope: DiffScope,
    base: Option<&str>,
    on_refresh: &RefreshDiffHandler,
    palette: &BeepPalette,
) -> AnyElement {
    let subtitle = format_empty_state_subtitle(scope, base);
    let palette_copy = *palette;
    let callback = Rc::clone(on_refresh);

    let refresh_btn = div()
        .id("diff-empty-refresh")
        .mt(px(4.0))
        .h(px(EMPTY_ACTION_HEIGHT_PX))
        .px(px(8.0))
        .rounded(px(RADIUS_XS))
        .border_1()
        .border_color(palette.border)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.5))
        .cursor_pointer()
        .hover(move |s| {
            s.bg(palette_copy.bg_hover)
                .border_color(palette_copy.border_strong)
        })
        .on_click(move |_, window, cx| {
            callback(window, cx);
        })
        .child(icons::render_glyph(UiGlyph::Refresh, 11.5, palette.muted))
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(palette.fg)
                .child("Refresh"),
        );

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
                .max_w(px(300.0))
                .child(icons::render_glyph(UiGlyph::Changes, 16.0, palette.dim))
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
                .child(refresh_btn),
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
        let note = match status {
            FileChangeStatus::Renamed => "Renamed without line changes.",
            _ => "No line changes shown.",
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
                .child(note),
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
        .overflow_hidden()
        .whitespace_nowrap()
        .child(expand_tabs(&line.text));

    let mut row = div()
        .w_full()
        .h(px(DIFF_ROW_HEIGHT_PX))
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

/// Formats the summary strip file count (`"No changes"`, `"1 file changed"`, `"12 files changed"`).
fn format_changed_files_label(file_count: usize) -> String {
    match file_count {
        0 => "No changes".to_owned(),
        1 => "1 file changed".to_owned(),
        n => format!("{} files changed", format_grouped_usize(n)),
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
        assert_eq!(format_changed_files_label(1), "1 file changed");
        assert_eq!(format_changed_files_label(14), "14 files changed");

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
}
