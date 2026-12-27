//! Single-slot 14x14 status indicator and 1:1 Neural Spark 5x5 dot-matrix spinner.
//!
//! Each row reserves one 14x14 centered slot so titles stay vertically aligned
//! and a row never stacks two status marks side by side.

use std::time::Duration;

use beep_controller::RowStatus;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, Div, ElementId, Hsla, IntoElement as _,
    ParentElement as _, Styled as _, div, px,
};

use crate::theme::BeepPalette;

/// Fixed width and height of the status indicator slot.
pub const STATUS_SLOT_PX: f32 = 14.0;

/// Diameter of solid status dots (`NeedsYou`, `Failed`, `Unread`).
pub const STATUS_DOT_PX: f32 = 7.0;

/// Outer diameter of the `Working` ring mark.
pub const STATUS_RING_PX: f32 = 9.0;

/// Inner core dot diameter inside the `Working` ring mark.
pub const STATUS_RING_CORE_PX: f32 = 3.0;

/// Size of the compact `Working` Neural Spark inside the `14x14` status slot (`.drun` `10px`).
pub const STATUS_SPARK_PX: f32 = 10.0;

/// Dimension of the Neural Spark dot grid (`5x5`).
pub const NEURAL_SPARK_GRID: usize = 5;

/// Full cycle duration of `@keyframes dspark` (`1.8s` in `style.css`).
pub const NEURAL_SPARK_PERIOD_MS: u64 = 1_800;

/// Frame-rate cap for Neural Spark animations (`12 FPS`).
pub const NEURAL_SPARK_MAX_FPS: f32 = 12.0;

const SPARK_ALPHA_LIT: f32 = 0.85;
const SPARK_ALPHA_MID: f32 = 0.40;
const SPARK_ALPHA_OFF: f32 = 0.15;

const SPARK_BREATH_MIN: f32 = 0.42;
const SPARK_BREATH_MAX: f32 = 1.00;

/// Two counter-weaving braided spark walks across the `5x5` matrix, ported from `buildMatrix`
/// in `kit.tsx`. The second walk is the 180-degree rotational mirror of the first around `(2, 2)`.
const BRAIDED_PATHS_5X5: [[(usize, usize); 10]; 2] = [
    [
        (0, 1),
        (1, 1),
        (1, 2),
        (2, 2),
        (2, 3),
        (3, 3),
        (4, 2),
        (3, 1),
        (2, 1),
        (1, 0),
    ],
    [
        (4, 3),
        (3, 3),
        (3, 2),
        (2, 2),
        (2, 1),
        (1, 1),
        (0, 2),
        (1, 3),
        (2, 3),
        (3, 4),
    ],
];

const BRAIDED_PATH_OFFSET_5X5: usize = 5;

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

/// Returns `true` when `BEEP_STILL_ART` requests deterministic static rendering for tests and screenshots.
pub fn still_animations_enabled() -> bool {
    std::env::var_os("BEEP_STILL_ART").is_some()
}

/// Smooth `@keyframes dspark` breathing factor (`0.42` -> `1.0` -> `0.42`) for normalized `delta` in `0.0..1.0`.
pub fn neural_spark_breathing(delta: f32) -> f32 {
    let phase = delta.rem_euclid(1.0);
    let wave = 0.5 * (1.0 - (phase * std::f32::consts::TAU).cos());
    SPARK_BREATH_MIN + (SPARK_BREATH_MAX - SPARK_BREATH_MIN) * wave
}

/// Builds the `5x5` per-cell base opacities (`0.85` lit, `0.40` mid, `0.15` off) at normalized
/// spark travel `delta` (`0.0..1.0`), ported from `buildMatrix` in `kit.tsx`.
pub fn build_neural_spark_matrix(delta: f32) -> [[f32; NEURAL_SPARK_GRID]; NEURAL_SPARK_GRID] {
    let travel = delta.rem_euclid(1.0);
    let mut step_of = [None::<f32>; NEURAL_SPARK_GRID * NEURAL_SPARK_GRID];

    for (path_index, path) in BRAIDED_PATHS_5X5.iter().enumerate() {
        let len = path.len();
        for (step, &(x, y)) in path.iter().enumerate() {
            let idx = y * NEURAL_SPARK_GRID + x;
            if step_of[idx].is_none() {
                let base =
                    ((step + path_index * BRAIDED_PATH_OFFSET_5X5) % len) as f32 / len as f32;
                step_of[idx] = Some((base - travel).rem_euclid(1.0));
            }
        }
    }

    let mut cells = [[SPARK_ALPHA_OFF; NEURAL_SPARK_GRID]; NEURAL_SPARK_GRID];
    for (y, row) in cells.iter_mut().enumerate() {
        for (x, cell) in row.iter_mut().enumerate() {
            let idx = y * NEURAL_SPARK_GRID + x;
            if let Some(direct) = step_of[idx] {
                *cell = if direct < 0.28 {
                    SPARK_ALPHA_LIT
                } else {
                    SPARK_ALPHA_MID
                };
                continue;
            }

            let mut near: Option<f32> = None;
            for (dx, dy) in [(1_isize, 0_isize), (-1, 0), (0, 1), (0, -1)] {
                let nx = x as isize + dx;
                let ny = y as isize + dy;
                if nx >= 0
                    && nx < NEURAL_SPARK_GRID as isize
                    && ny >= 0
                    && ny < NEURAL_SPARK_GRID as isize
                    && let Some(hit) = step_of[(ny as usize) * NEURAL_SPARK_GRID + (nx as usize)]
                {
                    near = Some(near.map_or(hit, |prev| prev.min(hit)));
                }
            }

            if let Some(hit) = near {
                let phase = (hit + 0.04).rem_euclid(1.0);
                *cell = if phase < 0.25 {
                    SPARK_ALPHA_MID
                } else {
                    SPARK_ALPHA_OFF
                };
            }
        }
    }

    cells
}

fn populate_neural_spark_grid(
    container: Div,
    size_px: f32,
    accent: Hsla,
    delta: f32,
    breath: f32,
) -> Div {
    // 5 dots of 3 units + 4 gaps of 1 unit = 19 units, matching kit.tsx's 3:1 dot-to-gap ratio and rx=0.3*dot.
    let dot_px = (size_px * (3.0 / 19.0)).max(1.0);
    let corner_px = dot_px * 0.3;
    let matrix = build_neural_spark_matrix(delta);

    container.children(matrix.map(|row| {
        div()
            .w_full()
            .h(px(dot_px))
            .flex()
            .justify_between()
            .children(row.map(|cell_alpha| {
                div()
                    .w(px(dot_px))
                    .h(px(dot_px))
                    .rounded(px(corner_px))
                    .bg(accent.opacity((cell_alpha * breath).clamp(0.0, 1.0)))
            }))
    }))
}

/// Renders Beep's animated `5x5` Neural Spark dot-matrix spinner (`1.8s` period, `12 FPS` cap,
/// phase-synced across the window, static under `BEEP_STILL_ART` or reduced motion).
pub fn render_neural_spark(id: impl Into<ElementId>, size_px: f32, accent: Hsla) -> AnyElement {
    let base = div()
        .w(px(size_px))
        .h(px(size_px))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .justify_between();

    if still_animations_enabled() {
        return populate_neural_spark_grid(base, size_px, accent, 0.0, 1.0).into_any_element();
    }

    let mut anim = Animation::new(Duration::from_millis(NEURAL_SPARK_PERIOD_MS)).repeat();
    anim.max_fps = Some(NEURAL_SPARK_MAX_FPS);
    anim.synced = true;

    base.with_animation(id, anim, move |container, delta| {
        let breath = neural_spark_breathing(delta);
        populate_neural_spark_grid(container, size_px, accent, delta, breath)
    })
    .into_any_element()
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

/// Renders the fixed `14px x 14px` centered single-slot status indicator with an explicit
/// [`ElementId`] for animated `RowStatus::Working` rows.
pub fn render_status_indicator_with_id(
    id: impl Into<ElementId>,
    status: RowStatus,
    palette: &BeepPalette,
) -> AnyElement {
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
        StatusMark::WorkingRing { .. } => slot
            .child(render_neural_spark(id, STATUS_SPARK_PX, palette.accent))
            .into_any_element(),
        StatusMark::Spacer => slot.into_any_element(),
    }
}

/// Renders the fixed `14px x 14px` centered single-slot status indicator.
#[track_caller]
pub fn render_status_indicator(status: RowStatus, palette: &BeepPalette) -> AnyElement {
    render_status_indicator_with_id(
        ElementId::CodeLocation(*std::panic::Location::caller()),
        status,
        palette,
    )
}

/// Alias for [`render_status_indicator_with_id`] accepting a stable per-row [`ElementId`].
pub fn render_status_mark_with_id(
    id: impl Into<ElementId>,
    status: RowStatus,
    palette: &BeepPalette,
) -> AnyElement {
    render_status_indicator_with_id(id, status, palette)
}

/// Alias for [`render_status_indicator`].
#[track_caller]
pub fn render_status_mark(status: RowStatus, palette: &BeepPalette) -> AnyElement {
    render_status_indicator_with_id(
        ElementId::CodeLocation(*std::panic::Location::caller()),
        status,
        palette,
    )
}

#[cfg(test)]
mod tests {
    use super::{
        NEURAL_SPARK_GRID, SPARK_ALPHA_LIT, SPARK_ALPHA_MID, SPARK_ALPHA_OFF, STATUS_DOT_PX,
        STATUS_RING_CORE_PX, STATUS_RING_PX, STATUS_SLOT_PX, STATUS_SPARK_PX, StatusMark,
        build_neural_spark_matrix, neural_spark_breathing, status_mark,
    };
    use crate::theme::BeepPalette;
    use beep_controller::RowStatus;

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
            assert!(STATUS_SPARK_PX < STATUS_SLOT_PX);
            assert!(STATUS_RING_PX < STATUS_SLOT_PX);
            assert!(STATUS_RING_CORE_PX < STATUS_RING_PX);
        }
    }

    #[test]
    fn neural_spark_breathing_matches_dspark_keyframes_and_travels_braided_5x5_paths() {
        assert!((neural_spark_breathing(0.0) - 0.42).abs() < 1e-5);
        assert!((neural_spark_breathing(0.5) - 1.00).abs() < 1e-5);
        assert!((neural_spark_breathing(1.0) - 0.42).abs() < 1e-5);
        assert!(neural_spark_breathing(0.25) > 0.42 && neural_spark_breathing(0.25) < 1.00);

        let m0 = build_neural_spark_matrix(0.0);
        let m35 = build_neural_spark_matrix(0.35);
        let m70 = build_neural_spark_matrix(0.70);
        let m_wrap = build_neural_spark_matrix(1.0);

        assert_eq!(m0.len(), NEURAL_SPARK_GRID);
        assert_eq!(m0, m_wrap, "braided 5x5 matrix must wrap seamlessly at 1.0");
        assert_ne!(m0, m35, "travelling spark must advance across 5x5 dots");
        assert_ne!(m35, m70, "travelling spark must continue advancing");

        let mut lit_count = 0usize;
        let mut mid_count = 0usize;
        let mut off_count = 0usize;
        for row in m0 {
            for alpha in row {
                if (alpha - SPARK_ALPHA_LIT).abs() < 1e-5 {
                    lit_count += 1;
                } else if (alpha - SPARK_ALPHA_MID).abs() < 1e-5 {
                    mid_count += 1;
                } else if (alpha - SPARK_ALPHA_OFF).abs() < 1e-5 {
                    off_count += 1;
                } else {
                    panic!("unexpected dot alpha {alpha}");
                }
            }
        }
        assert!(lit_count >= 4, "expected lit spark head cells");
        assert!(mid_count >= 8, "expected mid braided trail/halo cells");
        assert!(off_count >= 4, "expected dim background grid cells");
    }
}
