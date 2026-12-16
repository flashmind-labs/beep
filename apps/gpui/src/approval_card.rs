//! Interactive approval and question card for sessions in the `NeedsYou` state.
//!
//! Renders a quiet `#151617` (`palette.bg_surface`) card with a `1px` `#212226` hairline
//! border, `2px` amber `palette.needs_you` left accent, bare `10px` uppercase mono header,
//! `FontWeight::NORMAL` prompt prose, optional `#0b0c0e` hairline mono command block, and a
//! compact horizontal `.bd-answers` button row (`28px` height, `12px` horizontal padding)
//! with `#5e6ad2` primary allow, `#1b1c1f` hairline secondary, and `#eb5757` hairline deny tones.

use std::rc::Rc;

use beep_app::{PendingQuestion, QuestionOption};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    AnyElement, App, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px, rgb,
};
use serde::{Deserialize, Serialize};

use crate::theme::{BeepPalette, RADIUS_SM, RADIUS_XS, mono_font, sans_font};

/// Compact horizontal `.bd-answers` option button height (`28px`).
pub const APPROVAL_BUTTON_HEIGHT_PX: f32 = 28.0;

/// Horizontal padding inside each compact `.bd-answers` option button (`12px`).
pub const APPROVAL_BUTTON_PAD_X_PX: f32 = 12.0;

/// Horizontal and wrapping gap between `.bd-answers` option buttons (`8px`).
pub const APPROVAL_BUTTON_GAP_PX: f32 = 8.0;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ApprovalButtonTone {
    Primary,
    Secondary,
    Deny,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct ButtonPaint {
    bg: Hsla,
    hover_bg: Hsla,
    border: Hsla,
    hover_border: Hsla,
    fg: Hsla,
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

/// Renders a quiet `#151617` (`palette.bg_surface`) Linear-dark approval card with a `1px`
/// `#212226` border, `2px` amber left accent (`palette.needs_you`), `10px` uppercase mono
/// header, `#0b0c0e` hairline command block, and compact `28px` `.bd-answers` option buttons.
pub fn render_approval_card(
    data: &ApprovalCardData,
    palette: &BeepPalette,
    on_answer: ApprovalAnswerCallback,
) -> AnyElement {
    let palette = *palette;
    let (card_bg, card_border, command_bg) = card_surface_colors(&palette);
    let header_label = card_header_label(data);

    let prompt_text = {
        let trimmed = data.title.trim();
        if trimmed.is_empty() {
            "Approval needed"
        } else {
            trimmed
        }
    };

    let header_row = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .w(px(5.5))
                .h(px(5.5))
                .rounded_full()
                .flex_shrink_0()
                .bg(palette.needs_you),
        )
        .child(
            div()
                .font_family(mono_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(10.0))
                .line_height(px(14.0))
                .text_color(palette.muted)
                .child(header_label),
        );

    let prompt_row = div()
        .w_full()
        .font_family(sans_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(13.0))
        .line_height(px(19.5))
        .text_color(palette.fg)
        .child(SharedString::from(prompt_text.to_owned()));

    let mut body = div()
        .flex_1()
        .min_w_0()
        .px(px(12.0))
        .py(px(10.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(header_row)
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
                .rounded(px(RADIUS_XS))
                .bg(command_bg)
                .border_1()
                .border_color(card_border)
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(palette.fg)
                .child(SharedString::from(detail.to_owned())),
        );
    }

    let (_layout, resolved_options) = resolve_approval_options(&data.options);
    if !resolved_options.is_empty() {
        body = body.child(render_options(
            &data.id,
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
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child(hint),
        );
    }

    let accent_bar = div().w(px(2.0)).flex_shrink_0().bg(palette.needs_you);

    div()
        .w_full()
        .rounded(px(RADIUS_SM))
        .bg(card_bg)
        .border_1()
        .border_color(card_border)
        .overflow_hidden()
        .flex()
        .flex_row()
        .child(accent_bar)
        .child(body)
        .into_any_element()
}

fn card_surface_colors(palette: &BeepPalette) -> (Hsla, Hsla, Hsla) {
    if palette.dark {
        (
            Hsla::from(rgb(0x151617)),
            Hsla::from(rgb(0x212226)),
            Hsla::from(rgb(0x0B0C0E)),
        )
    } else {
        (palette.bg_surface, palette.border, palette.bg_sidebar)
    }
}

fn card_header_label(data: &ApprovalCardData) -> &'static str {
    let has_command = data
        .detail
        .as_deref()
        .is_some_and(|detail| !detail.trim().is_empty());
    let has_permission_choice = data
        .options
        .iter()
        .any(|opt| is_allow_token(&opt.id) || is_deny_option(&opt.id, &opt.label));

    if has_command || has_permission_choice {
        "APPROVAL"
    } else {
        "NEEDS YOU"
    }
}

fn is_allow_token(value: &str) -> bool {
    let lower = value.trim().to_ascii_lowercase();
    lower.starts_with("allow") || lower.starts_with("approve")
}

fn is_deny_option(id: &str, label: &str) -> bool {
    has_deny_prefix(id) || has_deny_prefix(label)
}

fn has_deny_prefix(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }

    lower == "no"
        || lower.starts_with("no_")
        || lower.starts_with("no-")
        || lower.starts_with("no ")
        || lower.starts_with("deny")
        || lower.starts_with("reject")
        || lower.starts_with("decline")
        || lower.starts_with("cancel")
        || lower.starts_with("abort")
        || lower.starts_with("refuse")
        || lower.starts_with("disallow")
        || lower.starts_with("block")
        || lower.starts_with("never")
        || lower.starts_with("don't")
        || lower.starts_with("dont")
}

fn classify_button_tone(opt: &ResolvedApprovalOption) -> ApprovalButtonTone {
    if opt.is_primary {
        ApprovalButtonTone::Primary
    } else if is_deny_option(&opt.id, &opt.label) {
        ApprovalButtonTone::Deny
    } else {
        ApprovalButtonTone::Secondary
    }
}

fn button_paint(tone: ApprovalButtonTone, palette: &BeepPalette) -> ButtonPaint {
    let on_accent = Hsla::from(rgb(0xFFFFFF));
    let quiet_bg = if palette.dark {
        Hsla::from(rgb(0x1B1C1F))
    } else {
        palette.bg_elevated
    };
    let hairline = if palette.dark {
        Hsla::from(rgb(0x212226))
    } else {
        palette.border
    };

    match tone {
        ApprovalButtonTone::Primary => {
            let primary_bg = if palette.dark {
                Hsla::from(rgb(0x5E6AD2))
            } else {
                palette.accent
            };
            ButtonPaint {
                bg: primary_bg,
                hover_bg: primary_bg.opacity(0.9),
                border: primary_bg,
                hover_border: primary_bg,
                fg: on_accent,
            }
        }
        ApprovalButtonTone::Secondary => ButtonPaint {
            bg: quiet_bg,
            hover_bg: palette.bg_hover,
            border: hairline,
            hover_border: palette.border_strong,
            fg: palette.fg,
        },
        ApprovalButtonTone::Deny => {
            let deny_fg = if palette.dark {
                Hsla::from(rgb(0xEB5757))
            } else {
                palette.err
            };
            ButtonPaint {
                bg: quiet_bg,
                hover_bg: palette.bg_hover,
                border: hairline,
                hover_border: deny_fg.opacity(0.42),
                fg: deny_fg,
            }
        }
    }
}

fn option_tooltip_text(opt: &ResolvedApprovalOption) -> Option<String> {
    if let Some(desc) = &opt.description {
        return Some(desc.clone());
    }
    if opt.label.chars().count() > MAX_SINGLE_INLINE_LABEL_CHARS {
        return Some(opt.label.clone());
    }
    None
}

fn render_options(
    card_id: &str,
    options: &[ResolvedApprovalOption],
    palette: &BeepPalette,
    on_answer: &ApprovalAnswerCallback,
) -> AnyElement {
    let palette = *palette;

    let mut row = div()
        .id(ElementId::Name(SharedString::from(format!(
            "approval-answers-{card_id}"
        ))))
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(APPROVAL_BUTTON_GAP_PX));

    for (idx, opt) in options.iter().enumerate() {
        row = row.child(render_option_button(card_id, idx, opt, &palette, on_answer));
    }

    row.into_any_element()
}

fn render_option_button(
    card_id: &str,
    idx: usize,
    opt: &ResolvedApprovalOption,
    palette: &BeepPalette,
    on_answer: &ApprovalAnswerCallback,
) -> AnyElement {
    let paint = button_paint(classify_button_tone(opt), palette);

    let btn_id = ElementId::Name(SharedString::from(format!(
        "approval-opt-{card_id}-{idx}-{}",
        opt.id
    )));
    let cb = Rc::clone(on_answer);
    let owned_card_id = card_id.to_owned();
    let owned_option_id = opt.id.clone();

    let mut btn = div()
        .id(btn_id)
        .h(px(APPROVAL_BUTTON_HEIGHT_PX))
        .px(px(APPROVAL_BUTTON_PAD_X_PX))
        .rounded(px(RADIUS_XS))
        .bg(paint.bg)
        .border_1()
        .border_color(paint.border)
        .cursor_pointer()
        .hover(move |s| s.bg(paint.hover_bg).border_color(paint.hover_border))
        .flex()
        .items_center()
        .justify_center()
        .whitespace_nowrap()
        .font_family(sans_font())
        .font_weight(if opt.is_primary {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .text_size(px(12.0))
        .text_color(paint.fg)
        .on_click(move |_, window, cx| {
            cb(owned_card_id.clone(), owned_option_id.clone(), window, cx);
        })
        .child(SharedString::from(opt.label.clone()));

    if let Some(tip) = option_tooltip_text(opt) {
        let tip_str = SharedString::from(tip);
        btn = btn
            .aria_description(tip_str.clone())
            .tooltip(move |window, cx| Tooltip::new(tip_str.clone()).build(window, cx));
    }

    btn.into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Hsla, rgb};

    use super::{
        APPROVAL_BUTTON_GAP_PX, APPROVAL_BUTTON_HEIGHT_PX, APPROVAL_BUTTON_PAD_X_PX,
        ApprovalButtonTone, ApprovalCardData, ApprovalOption, ApprovalOptionLayout, button_paint,
        card_header_label, card_surface_colors, classify_button_tone, option_layout_for,
        option_tooltip_text, primary_option_index, resolve_approval_options,
    };
    use crate::theme::{BeepPalette, CTL_HEIGHT_PX};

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

        let card = ApprovalCardData::from(&question);
        assert_eq!(card.id, "q-42");
        assert_eq!(card.title, "Run cargo test --workspace");
        assert!(card.allow_free_text);
        assert!(!card.options[0].primary);
        assert!(card.options[1].primary);
    }

    #[test]
    fn linear_dark_surfaces_and_button_tones_match_original_beep_spec() {
        let dark = BeepPalette::dark();
        let (card_bg, card_border, command_bg) = card_surface_colors(&dark);
        assert_eq!(card_bg, Hsla::from(rgb(0x151617)));
        assert_eq!(card_border, Hsla::from(rgb(0x212226)));
        assert_eq!(command_bg, Hsla::from(rgb(0x0B0C0E)));
        assert_eq!(CTL_HEIGHT_PX, 26.0);

        let options = vec![
            ApprovalOption::new("allow_once", "Allow once", true),
            ApprovalOption::new("allow_session", "Allow for session", false),
            ApprovalOption::new("deny", "Deny", false),
        ];
        let (_, resolved) = resolve_approval_options(&options);
        assert_eq!(
            classify_button_tone(&resolved[0]),
            ApprovalButtonTone::Primary
        );
        assert_eq!(
            classify_button_tone(&resolved[1]),
            ApprovalButtonTone::Secondary
        );
        assert_eq!(classify_button_tone(&resolved[2]), ApprovalButtonTone::Deny);

        let allow_paint = button_paint(ApprovalButtonTone::Primary, &dark);
        assert_eq!(allow_paint.bg, Hsla::from(rgb(0x5E6AD2)));
        assert_eq!(allow_paint.fg, Hsla::from(rgb(0xFFFFFF)));

        let secondary_paint = button_paint(ApprovalButtonTone::Secondary, &dark);
        assert_eq!(secondary_paint.bg, Hsla::from(rgb(0x1B1C1F)));
        assert_eq!(secondary_paint.border, Hsla::from(rgb(0x212226)));
        assert_eq!(secondary_paint.fg, dark.fg);

        let deny_paint = button_paint(ApprovalButtonTone::Deny, &dark);
        assert_eq!(deny_paint.bg, Hsla::from(rgb(0x1B1C1F)));
        assert_eq!(deny_paint.border, Hsla::from(rgb(0x212226)));
        assert_eq!(deny_paint.fg, Hsla::from(rgb(0xEB5757)));

        let approval_card = ApprovalCardData {
            id: "c-1".into(),
            title: "Run cargo test".into(),
            detail: Some("cargo test -p beep-gpui".into()),
            options,
            allow_free_text: false,
        };
        assert_eq!(card_header_label(&approval_card), "APPROVAL");

        let question_card = ApprovalCardData {
            id: "c-2".into(),
            title: "Which target should we check first?".into(),
            detail: None,
            options: vec![
                ApprovalOption::new("desktop", "Desktop", true),
                ApprovalOption::new("mobile", "Mobile", false),
            ],
            allow_free_text: true,
        };
        assert_eq!(card_header_label(&question_card), "NEEDS YOU");
    }

    #[test]
    fn compact_answer_row_metrics_and_hover_tooltips_match_beep_answers() {
        assert_eq!(
            (
                APPROVAL_BUTTON_HEIGHT_PX,
                APPROVAL_BUTTON_PAD_X_PX,
                APPROVAL_BUTTON_GAP_PX,
            ),
            (28.0, 12.0, 8.0)
        );

        let options = vec![
            ApprovalOption::new("allow_once", "Allow once", true)
                .with_description("Run this command once"),
            ApprovalOption::new("allow_always", "Always allow", false),
            ApprovalOption::new(
                "long_choice",
                "Approve and persist this rule for every workspace peer",
                false,
            ),
        ];
        let (_, resolved) = resolve_approval_options(&options);
        assert_eq!(
            option_tooltip_text(&resolved[0]).as_deref(),
            Some("Run this command once")
        );
        assert_eq!(option_tooltip_text(&resolved[1]), None);
        assert_eq!(
            option_tooltip_text(&resolved[2]).as_deref(),
            Some("Approve and persist this rule for every workspace peer")
        );
    }
}
