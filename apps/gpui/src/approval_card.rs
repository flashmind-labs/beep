//! Interactive approval and question card for sessions in the `NeedsYou` state.
//!
//! Renders a flat `#1F1F1F` (`palette.elevated`) card with a 2px `palette.needs_you`
//! left accent bar, plain sentence-case prompt prose, an optional recessed monospace
//! detail block, and crisp option buttons with one high-contrast primary choice.

use std::rc::Rc;

use beep_app::{PendingQuestion, QuestionOption, RowStatus};
use gpui_kit::{
    AnyElement, App, ElementId, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};
use serde::{Deserialize, Serialize};

use crate::status::render_status_indicator;
use crate::theme::{BeepPalette, RADIUS_MD, RADIUS_SM, mono_font, sans_font};

/// Maximum number of short, description-free options arranged on a single inline row.
pub const MAX_INLINE_OPTIONS: usize = 4;

/// Maximum combined label character budget before inline options switch to a vertical stack.
pub const MAX_INLINE_LABEL_CHARS: usize = 64;

/// Maximum character length of a single button label allowed in inline row mode.
pub const MAX_SINGLE_INLINE_LABEL_CHARS: usize = 28;

/// Callback invoked with `(card_id, option_id, window, cx)` when an option is selected.
pub type ApprovalAnswerCallback = Rc<dyn Fn(String, String, &mut Window, &mut App)>;

/// One selectable choice inside an [`ApprovalCardData`] prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalOption {
    pub id: String,
    pub label: String,
    pub description: Option<String>,
    pub primary: bool,
}

impl ApprovalOption {
    /// Creates an option with the given `id`, `label`, and `primary` prominence flag.
    pub fn new(id: impl Into<String>, label: impl Into<String>, primary: bool) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            description: None,
            primary,
        }
    }

    /// Attaches an optional explanatory line below the option label.
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }
}

/// Self-contained approval or multiple-choice question payload for a `NeedsYou` turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalCardData {
    pub id: String,
    pub title: String,
    pub detail: Option<String>,
    pub options: Vec<ApprovalOption>,
    pub allow_free_text: bool,
}

impl From<&QuestionOption> for ApprovalOption {
    fn from(option: &QuestionOption) -> Self {
        Self {
            id: option.id.clone(),
            label: option.label.clone(),
            description: option.description.clone(),
            primary: false,
        }
    }
}

impl From<QuestionOption> for ApprovalOption {
    fn from(option: QuestionOption) -> Self {
        Self::from(&option)
    }
}

impl From<&PendingQuestion> for ApprovalCardData {
    fn from(question: &PendingQuestion) -> Self {
        let preferred_primary = question.options.iter().position(|opt| {
            let id = opt.id.trim().to_ascii_lowercase();
            id.starts_with("allow") || id.starts_with("approve")
        });

        let options = question
            .options
            .iter()
            .enumerate()
            .map(|(idx, opt)| {
                let mut mapped = ApprovalOption::from(opt);
                mapped.primary = preferred_primary == Some(idx);
                mapped
            })
            .collect();

        Self {
            id: question.id.clone(),
            title: question.text.clone(),
            detail: question.detail.clone(),
            options,
            allow_free_text: question.allow_free_text,
        }
    }
}

impl From<PendingQuestion> for ApprovalCardData {
    fn from(question: PendingQuestion) -> Self {
        Self::from(&question)
    }
}

/// Visual button arrangement chosen from option count, label widths, and descriptions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalOptionLayout {
    /// Compact horizontal button row for short choices without descriptions.
    Inline,
    /// Full-width vertical stack when any option has a description or labels are wide.
    Stacked,
}

/// Normalized option ready for rendering with a guaranteed single-primary invariant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedApprovalOption {
    pub id: String,
    pub label: String,
    pub description: Option<String>,
    pub is_primary: bool,
}

/// Selects the index of the single primary option, falling back to index `0` when
/// no option is explicitly marked `primary`.
pub fn primary_option_index(options: &[ApprovalOption]) -> Option<usize> {
    if options.is_empty() {
        return None;
    }

    options.iter().position(|opt| opt.primary).or(Some(0))
}

/// Determines whether `options` fit cleanly on an inline button row or require a vertical stack.
pub fn option_layout_for(options: &[ApprovalOption]) -> ApprovalOptionLayout {
    if options.len() > MAX_INLINE_OPTIONS {
        return ApprovalOptionLayout::Stacked;
    }

    let mut total_chars = 0usize;
    for opt in options {
        if opt
            .description
            .as_deref()
            .is_some_and(|desc| !desc.trim().is_empty())
        {
            return ApprovalOptionLayout::Stacked;
        }

        let label_chars = opt.label.trim().chars().count();
        if label_chars > MAX_SINGLE_INLINE_LABEL_CHARS {
            return ApprovalOptionLayout::Stacked;
        }
        total_chars += label_chars;
    }

    if total_chars > MAX_INLINE_LABEL_CHARS {
        ApprovalOptionLayout::Stacked
    } else {
        ApprovalOptionLayout::Inline
    }
}

/// Resolves layout direction and normalizes options so at most one button is primary
/// (with fallback to the first option when none is marked `primary`).
pub fn resolve_approval_options(
    options: &[ApprovalOption],
) -> (ApprovalOptionLayout, Vec<ResolvedApprovalOption>) {
    let layout = option_layout_for(options);
    let primary_idx = primary_option_index(options);

    let resolved = options
        .iter()
        .enumerate()
        .map(|(idx, opt)| {
            let trimmed_label = opt.label.trim();
            let label = if trimmed_label.is_empty() {
                opt.id.trim().to_owned()
            } else {
                trimmed_label.to_owned()
            };

            let description = opt
                .description
                .as_deref()
                .map(str::trim)
                .filter(|desc| !desc.is_empty())
                .map(str::to_owned);

            ResolvedApprovalOption {
                id: opt.id.clone(),
                label,
                description,
                is_primary: primary_idx == Some(idx),
            }
        })
        .collect();

    (layout, resolved)
}

/// Renders a Calm + Diri `#1F1F1F` (`palette.elevated`) approval card with a 2px
/// `palette.needs_you` left accent bar, optional mono detail strip, and option buttons.
pub fn render_approval_card(
    data: &ApprovalCardData,
    palette: &BeepPalette,
    on_answer: ApprovalAnswerCallback,
) -> AnyElement {
    let palette = *palette;
    let prompt_text = {
        let trimmed = data.title.trim();
        if trimmed.is_empty() {
            "Approval needed"
        } else {
            trimmed
        }
    };

    let prompt_row = div()
        .w_full()
        .flex()
        .items_start()
        .gap(px(8.0))
        .child(
            div()
                .pt(px(3.0))
                .flex_shrink_0()
                .child(render_status_indicator(RowStatus::NeedsYou, &palette)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(13.5))
                .line_height(px(20.0))
                .text_color(palette.fg)
                .child(SharedString::from(prompt_text.to_owned())),
        );

    let mut body = div()
        .flex_1()
        .min_w_0()
        .px(px(14.0))
        .py(px(12.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(prompt_row);

    if let Some(detail) = data
        .detail
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        body = body.child(
            div()
                .w_full()
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(RADIUS_SM))
                .bg(palette.frame)
                .font_family(mono_font())
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(palette.fg)
                .child(SharedString::from(detail.to_owned())),
        );
    }

    let (layout, resolved_options) = resolve_approval_options(&data.options);
    if !resolved_options.is_empty() {
        body = body.child(render_options(
            &data.id,
            layout,
            &resolved_options,
            &palette,
            &on_answer,
        ));
    }

    if data.allow_free_text {
        let hint = if resolved_options.is_empty() {
            "Type a reply in the composer below."
        } else {
            "Or type a custom reply in the composer below."
        };
        body = body.child(
            div()
                .font_family(sans_font())
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(hint),
        );
    }

    let accent_bar = div().w(px(2.0)).flex_shrink_0().bg(palette.needs_you);

    div()
        .w_full()
        .rounded(px(RADIUS_MD))
        .bg(palette.elevated)
        .border_1()
        .border_color(palette.border)
        .overflow_hidden()
        .flex()
        .flex_row()
        .child(accent_bar)
        .child(body)
        .into_any_element()
}

fn render_options(
    card_id: &str,
    layout: ApprovalOptionLayout,
    options: &[ResolvedApprovalOption],
    palette: &BeepPalette,
    on_answer: &ApprovalAnswerCallback,
) -> AnyElement {
    let palette = *palette;

    match layout {
        ApprovalOptionLayout::Inline => {
            let mut row = div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.0));

            for (idx, opt) in options.iter().enumerate() {
                row = row.child(render_inline_button(card_id, idx, opt, &palette, on_answer));
            }

            row.into_any_element()
        }
        ApprovalOptionLayout::Stacked => {
            let mut stack = div().w_full().flex().flex_col().gap(px(6.0));

            for (idx, opt) in options.iter().enumerate() {
                stack = stack.child(render_stacked_button(
                    card_id, idx, opt, &palette, on_answer,
                ));
            }

            stack.into_any_element()
        }
    }
}

fn render_inline_button(
    card_id: &str,
    idx: usize,
    opt: &ResolvedApprovalOption,
    palette: &BeepPalette,
    on_answer: &ApprovalAnswerCallback,
) -> AnyElement {
    let palette = *palette;
    let (bg, hover_bg, border_color, fg) = button_colors(opt.is_primary, &palette);

    let btn_id = ElementId::Name(SharedString::from(format!(
        "approval-opt-{card_id}-{idx}-{}",
        opt.id
    )));
    let cb = Rc::clone(on_answer);
    let owned_card_id = card_id.to_owned();
    let owned_option_id = opt.id.clone();

    div()
        .id(btn_id)
        .h(px(28.0))
        .px(px(11.0))
        .rounded(px(RADIUS_SM))
        .bg(bg)
        .border_1()
        .border_color(border_color)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .flex()
        .items_center()
        .font_family(sans_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(12.5))
        .text_color(fg)
        .on_click(move |_, window, cx| {
            cb(owned_card_id.clone(), owned_option_id.clone(), window, cx);
        })
        .child(SharedString::from(opt.label.clone()))
        .into_any_element()
}

fn render_stacked_button(
    card_id: &str,
    idx: usize,
    opt: &ResolvedApprovalOption,
    palette: &BeepPalette,
    on_answer: &ApprovalAnswerCallback,
) -> AnyElement {
    let palette = *palette;
    let (bg, hover_bg, border_color, fg) = button_colors(opt.is_primary, &palette);
    let desc_color = if opt.is_primary {
        palette.frame.opacity(0.75)
    } else {
        palette.muted
    };

    let btn_id = ElementId::Name(SharedString::from(format!(
        "approval-opt-{card_id}-{idx}-{}",
        opt.id
    )));
    let cb = Rc::clone(on_answer);
    let owned_card_id = card_id.to_owned();
    let owned_option_id = opt.id.clone();

    let mut content = div().w_full().flex().flex_col().gap(px(2.0)).child(
        div()
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(12.5))
            .text_color(fg)
            .child(SharedString::from(opt.label.clone())),
    );

    if let Some(desc) = &opt.description {
        content = content.child(
            div()
                .font_family(sans_font())
                .text_size(px(11.5))
                .line_height(px(16.0))
                .text_color(desc_color)
                .child(SharedString::from(desc.clone())),
        );
    }

    div()
        .id(btn_id)
        .w_full()
        .px(px(11.0))
        .py(px(7.0))
        .rounded(px(RADIUS_SM))
        .bg(bg)
        .border_1()
        .border_color(border_color)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .on_click(move |_, window, cx| {
            cb(owned_card_id.clone(), owned_option_id.clone(), window, cx);
        })
        .child(content)
        .into_any_element()
}

fn button_colors(
    is_primary: bool,
    palette: &BeepPalette,
) -> (
    gpui_kit::Hsla,
    gpui_kit::Hsla,
    gpui_kit::Hsla,
    gpui_kit::Hsla,
) {
    if is_primary {
        (
            palette.fg,
            palette.fg.opacity(0.9),
            palette.fg,
            palette.frame,
        )
    } else {
        (
            palette.elevated,
            palette.active_pill,
            palette.border_strong,
            palette.fg,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ApprovalOption, ApprovalOptionLayout, option_layout_for, primary_option_index,
        resolve_approval_options,
    };

    #[test]
    fn primary_selection_falls_back_to_first_option_when_none_marked() {
        assert_eq!(primary_option_index(&[]), None);

        let unmarked = vec![
            ApprovalOption::new("allow_once", "Allow once", false),
            ApprovalOption::new("allow_session", "Allow for session", false),
            ApprovalOption::new("deny", "Deny", false),
        ];

        assert_eq!(primary_option_index(&unmarked), Some(0));

        let (layout, resolved) = resolve_approval_options(&unmarked);
        assert_eq!(layout, ApprovalOptionLayout::Inline);
        assert_eq!(resolved.len(), 3);
        assert!(resolved[0].is_primary);
        assert!(!resolved[1].is_primary);
        assert!(!resolved[2].is_primary);
    }

    #[test]
    fn primary_selection_honors_explicit_primary_and_demotes_duplicates() {
        let options = vec![
            ApprovalOption::new("deny", "Deny", false),
            ApprovalOption::new("approve", "Approve", true),
            ApprovalOption::new("always", "Always approve", true),
        ];

        assert_eq!(primary_option_index(&options), Some(1));

        let (_, resolved) = resolve_approval_options(&options);
        assert!(!resolved[0].is_primary);
        assert!(resolved[1].is_primary);
        assert!(!resolved[2].is_primary);
    }

    #[test]
    fn option_layout_switches_between_inline_and_stacked() {
        let compact = vec![
            ApprovalOption::new("yes", "Approve", true),
            ApprovalOption::new("no", "Decline", false),
        ];
        assert_eq!(option_layout_for(&compact), ApprovalOptionLayout::Inline);

        let blank_desc = vec![
            ApprovalOption::new("yes", "Approve", true).with_description("   "),
            ApprovalOption::new("no", "Decline", false),
        ];
        let (blank_layout, blank_resolved) = resolve_approval_options(&blank_desc);
        assert_eq!(blank_layout, ApprovalOptionLayout::Inline);
        assert_eq!(blank_resolved[0].description, None);

        let with_description = vec![
            ApprovalOption::new("fast", "Fast check", true)
                .with_description("Runs cargo check on the touched crate only."),
            ApprovalOption::new("full", "Full workspace suite", false)
                .with_description("Runs all unit and integration tests."),
        ];
        assert_eq!(
            option_layout_for(&with_description),
            ApprovalOptionLayout::Stacked
        );

        let five_choices = vec![
            ApprovalOption::new("1", "One", true),
            ApprovalOption::new("2", "Two", false),
            ApprovalOption::new("3", "Three", false),
            ApprovalOption::new("4", "Four", false),
            ApprovalOption::new("5", "Five", false),
        ];
        assert_eq!(
            option_layout_for(&five_choices),
            ApprovalOptionLayout::Stacked
        );

        let wide_single_label = vec![
            ApprovalOption::new(
                "long",
                "Approve and persist this rule for every workspace peer",
                true,
            ),
            ApprovalOption::new("no", "Cancel", false),
        ];
        assert_eq!(
            option_layout_for(&wide_single_label),
            ApprovalOptionLayout::Stacked
        );
    }

    #[test]
    fn converts_domain_pending_question_and_highlights_allow_choice() {
        let question = beep_app::PendingQuestion {
            id: "q-42".into(),
            text: "Run cargo test --workspace".into(),
            detail: Some("cargo test --workspace".into()),
            options: vec![
                beep_app::QuestionOption {
                    id: "reject_once".into(),
                    label: "Decline".into(),
                    description: None,
                },
                beep_app::QuestionOption {
                    id: "allow_once".into(),
                    label: "Allow once".into(),
                    description: None,
                },
            ],
            allow_free_text: true,
        };

        let card = super::ApprovalCardData::from(&question);
        assert_eq!(card.id, "q-42");
        assert_eq!(card.title, "Run cargo test --workspace");
        assert!(card.allow_free_text);
        assert!(!card.options[0].primary);
        assert!(card.options[1].primary);
    }
}
