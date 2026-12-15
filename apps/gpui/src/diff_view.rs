//! Scrollable side-pane unified diff viewer for worktree changes.

use beep_app::{DiffFile, DiffLine, DiffLineKind, WorktreeDiff};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, IntoElement as _, ParentElement as _, SharedString, Styled as _, div, px,
};

use crate::theme::{BeepPalette, RADIUS_MD, RADIUS_SM, mono_font, sans_font};

/// Renders the Changes pane header, scrollable file sections, or an empty state.
pub fn render_diff_pane(diff: Option<&WorktreeDiff>, palette: &BeepPalette) -> AnyElement {
    let branch = diff.and_then(|d| d.branch.as_deref());
    let additions = diff.map_or(0, |d| d.total_additions);
    let deletions = diff.map_or(0, |d| d.total_deletions);
    let has_files = diff.is_some_and(|d| !d.files.is_empty());

    let mut root = div()
        .flex()
        .flex_col()
        .size_full()
        .min_w_0()
        .bg(palette.sheet)
        .border_l_1()
        .border_color(palette.border)
        .child(render_header(
            branch, additions, deletions, has_files, palette,
        ));

    if let Some(worktree) = diff.filter(|d| !d.files.is_empty()) {
        let mut list = div().flex().flex_col().w_full().p(px(12.0)).gap(px(12.0));

        for file in &worktree.files {
            list = list.child(render_file_section(file, palette));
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
        root = root.child(render_empty_state(palette));
    }

    root.into_any_element()
}

fn render_header(
    branch: Option<&str>,
    additions: usize,
    deletions: usize,
    show_counts: bool,
    palette: &BeepPalette,
) -> AnyElement {
    let mut left = div().flex().items_center().gap(px(8.0)).min_w_0().child(
        div()
            .font_family(sans_font())
            .text_size(px(12.5))
            .text_color(palette.fg)
            .child("Changes"),
    );

    if let Some(branch_name) = branch.filter(|b| !b.is_empty()) {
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
                .child(SharedString::from(branch_name.to_owned())),
        );
    }

    let mut header = div()
        .h(px(36.0))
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
        .child(left);

    if show_counts {
        header = header.child(render_stat_counts(additions, deletions, palette));
    }

    header.into_any_element()
}

fn render_stat_counts(additions: usize, deletions: usize, palette: &BeepPalette) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0()
        .font_family(mono_font())
        .text_size(px(11.5))
        .child(
            div()
                .text_color(palette.ok)
                .child(SharedString::from(format!("+{additions}"))),
        )
        .child(
            div()
                .text_color(palette.err)
                .child(SharedString::from(format!("-{deletions}"))),
        )
        .into_any_element()
}

fn render_empty_state(palette: &BeepPalette) -> AnyElement {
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
                .child("No uncommitted changes"),
        )
        .into_any_element()
}

fn render_file_section(file: &DiffFile, palette: &BeepPalette) -> AnyElement {
    let header = div()
        .w_full()
        .px(px(10.0))
        .py(px(6.0))
        .bg(palette.elevated)
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_family(mono_font())
                .text_size(px(12.0))
                .text_color(palette.fg)
                .child(SharedString::from(file.path.clone())),
        )
        .child(render_stat_counts(file.additions, file.deletions, palette));

    let mut body = div().flex().flex_col().w_full().py(px(4.0));
    for line in &file.lines {
        body = body.child(render_diff_line(line, palette));
    }

    div()
        .w_full()
        .rounded(px(RADIUS_MD))
        .border_1()
        .border_color(palette.border)
        .bg(palette.sheet)
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(header)
        .child(body)
        .into_any_element()
}

fn render_diff_line(line: &DiffLine, palette: &BeepPalette) -> AnyElement {
    if line.kind == DiffLineKind::HunkHeader {
        return div()
            .w_full()
            .px(px(10.0))
            .py(px(3.0))
            .bg(palette.frame)
            .font_family(mono_font())
            .text_size(px(11.5))
            .line_height(px(17.0))
            .text_color(palette.dim)
            .overflow_hidden()
            .whitespace_nowrap()
            .child(SharedString::from(line.text.clone()))
            .into_any_element();
    }

    let (row_bg, marker, marker_color, text_color) = match line.kind {
        DiffLineKind::Added => (Some(palette.diff_add_bg), "+", palette.ok, palette.fg),
        DiffLineKind::Removed => (Some(palette.diff_del_bg), "-", palette.err, palette.fg),
        DiffLineKind::Context => (None, " ", palette.dim, palette.fg.opacity(0.85)),
        DiffLineKind::HunkHeader => unreachable!(),
    };

    let mut row = div()
        .w_full()
        .px(px(6.0))
        .flex()
        .items_start()
        .font_family(mono_font())
        .text_size(px(12.0))
        .line_height(px(18.0));

    if let Some(bg) = row_bg {
        row = row.bg(bg);
    }

    row.child(render_line_number_cell(line.old_line, palette))
        .child(render_line_number_cell(line.new_line, palette))
        .child(
            div()
                .w(px(16.0))
                .flex_shrink_0()
                .text_center()
                .text_color(marker_color)
                .child(marker),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(text_color)
                .overflow_hidden()
                .whitespace_nowrap()
                .child(SharedString::from(line.text.clone())),
        )
        .into_any_element()
}

fn render_line_number_cell(number: Option<u32>, palette: &BeepPalette) -> AnyElement {
    div()
        .w(px(34.0))
        .flex_shrink_0()
        .pr(px(6.0))
        .text_right()
        .text_color(palette.dim)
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

#[cfg(test)]
mod tests {
    use super::format_line_number;

    #[test]
    fn formats_present_and_absent_line_numbers() {
        assert_eq!(format_line_number(Some(42)), "42");
        assert_eq!(format_line_number(None), "");
    }
}
