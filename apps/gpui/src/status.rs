//! Single-slot 14x14 status indicator for sidebar and project rows.
//!
//! Each row reserves one 14x14 centered slot so titles stay vertically aligned
//! and a row never stacks two status marks side by side.

use beep_app::RowStatus;
use gpui_kit::{AnyElement, Hsla, IntoElement as _, ParentElement as _, Styled as _, div, px};

use crate::theme::BeepPalette;

/// Fixed width and height of the status indicator slot.
pub const STATUS_SLOT_PX: f32 = 14.0;

/// Diameter of solid status dots (`NeedsYou`, `Failed`, `Unread`).
pub const STATUS_DOT_PX: f32 = 7.0;

/// Outer diameter of the `Working` ring mark.
pub const STATUS_RING_PX: f32 = 9.0;

/// Inner core dot diameter inside the `Working` ring mark.
pub const STATUS_RING_CORE_PX: f32 = 3.0;

/// Visual geometry selected for a single `RowStatus` inside the 14px slot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StatusMark {
    Dot {
        color: Hsla,
        size_px: f32,
    },
    WorkingRing {
        color: Hsla,
        outer_px: f32,
        core_px: f32,
    },
    Spacer,
}

/// Maps a `RowStatus` to its single visual mark for the active palette.
pub fn status_mark(status: RowStatus, palette: &BeepPalette) -> StatusMark {
    match status {
        RowStatus::NeedsYou => StatusMark::Dot {
            color: palette.needs_you,
            size_px: STATUS_DOT_PX,
        },
        RowStatus::Working => StatusMark::WorkingRing {
            color: palette.ok,
            outer_px: STATUS_RING_PX,
            core_px: STATUS_RING_CORE_PX,
        },
        RowStatus::Failed => StatusMark::Dot {
            color: palette.err,
            size_px: STATUS_DOT_PX,
        },
        RowStatus::Unread => StatusMark::Dot {
            color: palette.ok,
            size_px: STATUS_DOT_PX,
        },
        RowStatus::Idle => StatusMark::Spacer,
    }
}

/// Renders the fixed `14px x 14px` centered single-slot status indicator.
pub fn render_status_indicator(status: RowStatus, palette: &BeepPalette) -> AnyElement {
    let slot = div()
        .w(px(STATUS_SLOT_PX))
        .h(px(STATUS_SLOT_PX))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center();

    match status_mark(status, palette) {
        StatusMark::Dot { color, size_px } => slot
            .child(div().w(px(size_px)).h(px(size_px)).rounded_full().bg(color))
            .into_any_element(),
        StatusMark::WorkingRing {
            color,
            outer_px,
            core_px,
        } => slot
            .child(
                div()
                    .w(px(outer_px))
                    .h(px(outer_px))
                    .rounded_full()
                    .border_1()
                    .border_color(color)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(px(core_px))
                            .h(px(core_px))
                            .rounded_full()
                            .bg(color.opacity(0.85)),
                    ),
            )
            .into_any_element(),
        StatusMark::Spacer => slot.into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        STATUS_DOT_PX, STATUS_RING_CORE_PX, STATUS_RING_PX, STATUS_SLOT_PX, StatusMark, status_mark,
    };
    use crate::theme::BeepPalette;
    use beep_app::RowStatus;

    #[test]
    fn maps_every_status_to_a_single_slot_mark() {
        let palette = BeepPalette::dark();

        assert_eq!(
            status_mark(RowStatus::NeedsYou, &palette),
            StatusMark::Dot {
                color: palette.needs_you,
                size_px: STATUS_DOT_PX,
            }
        );
        assert_eq!(
            status_mark(RowStatus::Working, &palette),
            StatusMark::WorkingRing {
                color: palette.ok,
                outer_px: STATUS_RING_PX,
                core_px: STATUS_RING_CORE_PX,
            }
        );
        assert_eq!(
            status_mark(RowStatus::Failed, &palette),
            StatusMark::Dot {
                color: palette.err,
                size_px: STATUS_DOT_PX,
            }
        );
        assert_eq!(
            status_mark(RowStatus::Unread, &palette),
            StatusMark::Dot {
                color: palette.ok,
                size_px: STATUS_DOT_PX,
            }
        );
        assert_eq!(status_mark(RowStatus::Idle, &palette), StatusMark::Spacer);
    }

    #[test]
    fn mark_dimensions_fit_inside_fixed_slot() {
        const {
            assert!(STATUS_SLOT_PX == 14.0);
            assert!(STATUS_DOT_PX == 7.0);
            assert!(STATUS_RING_PX < STATUS_SLOT_PX);
            assert!(STATUS_RING_CORE_PX < STATUS_RING_PX);
        }
    }
}
