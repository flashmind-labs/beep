//! Interactive approval and question card for sessions in the `NeedsYou` state.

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

/// Compact horizontal `.bd-answers` option button height (`--ctl-h: 26px`).
pub const APPROVAL_BUTTON_HEIGHT_PX: f32 = 26.0;

/// Horizontal padding inside each compact `.bd-answers` option button (`10px`).
pub const APPROVAL_BUTTON_PAD_X_PX: f32 = 10.0;

/// Horizontal and wrapping gap between `.bd-answers` option buttons (`6px`).
pub const APPROVAL_BUTTON_GAP_PX: f32 = 6.0;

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

/// Render the pending prompt, optional command and answer buttons.
pub fn render_approval_card(
    data: &ApprovalCardData,
    palette: &BeepPalette,
    on_answer: ApprovalAnswerCallback,
) -> AnyElement {
    let palette = *palette;
    let (card_bg, card_border, command_bg) = card_surface_colors(&palette);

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
        .font_family(sans_font())
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(13.0))
        .line_height(px(18.5))
        .text_color(palette.fg)
        .child(SharedString::from(prompt_text.to_owned()));

    let mut card = div()
        .w_full()
        .rounded(px(RADIUS_SM))
        .bg(card_bg)
        .border_1()
        .border_color(card_border)
        .px(px(12.0))
        .py(px(11.0))
        .flex()
        .flex_col()
        .gap(px(7.0))
        .child(prompt_row);

    if let Some(detail) = data
        .detail
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        card = card.child(
            div()
                .w_full()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(RADIUS_XS))
                .bg(command_bg)
                .border_1()
                .border_color(palette.card_border())
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(palette.muted)
                .child(SharedString::from(detail.to_owned())),
        );
    }

    let (layout, resolved_options) = resolve_approval_options(&data.options);
    if !resolved_options.is_empty() {
        card = card.child(render_options(
            &data.id,
            layout,
            &resolved_options,
            &palette,
            &on_answer,
        ));
    }

    if data.allow_free_text {
        let hint = if resolved_options.is_empty() {
            "Type a reply in the composer below"
        } else {
            "Or type a custom reply in the composer below"
        };
        card = card.child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.0))
                .line_height(px(15.0))
                .text_color(palette.dim)
                .child(hint),
        );
    }

    card.into_any_element()
}

fn card_surface_colors(palette: &BeepPalette) -> (Hsla, Hsla, Hsla) {
    if palette.dark {
        (
            Hsla::from(rgb(0x161719)),
            Hsla::from(rgb(0xFFFFFF)).opacity(0.09),
            palette.bg_base,
        )
    } else {
        (palette.bg_surface, palette.border, palette.bg_sidebar)
    }
}

fn is_permission_prompt(options: &[ResolvedApprovalOption]) -> bool {
    options
        .iter()
        .any(|opt| is_allow_option(&opt.id, &opt.label) || is_deny_option(&opt.id, &opt.label))
}

fn is_allow_option(id: &str, label: &str) -> bool {
    is_allow_token(id) || is_allow_token(label)
}

fn is_allow_token(value: &str) -> bool {
    let lower = value.trim().to_ascii_lowercase();
    lower.starts_with("allow") || lower.starts_with("approve")
}

fn has_leading_choice_number(label: &str) -> bool {
    let trimmed = label.trim_start();
    let digit_len = trimmed
        .as_bytes()
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if digit_len == 0 {
        return false;
    }
    matches!(
        trimmed.as_bytes().get(digit_len),
        Some(b'.' | b')' | b':' | b'-')
    )
}

fn approve_shortcut_label(is_macos: bool) -> &'static str {
    if is_macos { "⌘↩" } else { "Ctrl+Enter" }
}

fn deny_shortcut_label(is_macos: bool) -> &'static str {
    if is_macos { "⌘D" } else { "Ctrl+D" }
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
    let subtle_border = if palette.dark {
        Hsla::transparent_black()
    } else {
        palette.border
    };
    let subtle_hover_border = if palette.dark {
        Hsla::transparent_black()
    } else {
        palette.border_strong
    };

    match tone {
        ApprovalButtonTone::Primary => ButtonPaint {
            bg: palette.accent,
            hover_bg: palette.accent.opacity(0.88),
            border: Hsla::transparent_black(),
            hover_border: Hsla::transparent_black(),
            fg: Hsla::from(rgb(0xFFFFFF)),
        },
        ApprovalButtonTone::Secondary => ButtonPaint {
            bg: palette.dark_tint(0.07, palette.bg_elevated),
            hover_bg: palette.dark_tint(0.13, palette.bg_hover),
            border: subtle_border,
            hover_border: subtle_hover_border,
            fg: palette.fg,
        },
        ApprovalButtonTone::Deny => ButtonPaint {
            bg: palette.dark_tint(0.07, palette.bg_elevated),
            hover_bg: palette.dark_tint(0.13, palette.bg_hover),
            border: subtle_border,
            hover_border: subtle_hover_border,
            fg: palette.err,
        },
    }
}

fn option_tooltip_text(
    opt: &ResolvedApprovalOption,
    layout: ApprovalOptionLayout,
) -> Option<String> {
    if layout == ApprovalOptionLayout::Inline {
        if let Some(desc) = &opt.description {
            return Some(desc.clone());
        }
        if opt.label.chars().count() > MAX_SINGLE_INLINE_LABEL_CHARS {
            return Some(opt.label.clone());
        }
    }
    None
}

fn render_kbd_chip(label: &'static str, on_primary: bool, palette: &BeepPalette) -> AnyElement {
    let (chip_bg, chip_fg) = if on_primary {
        (
            Hsla::from(rgb(0xFFFFFF)).opacity(0.18),
            Hsla::from(rgb(0xFFFFFF)).opacity(0.92),
        )
    } else {
        (palette.dark_tint(0.09, palette.bg_selected), palette.muted)
    };

    div()
        .px(px(4.0))
        .h(px(16.0))
        .rounded(px(3.0))
        .bg(chip_bg)
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .font_family(mono_font())
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(10.0))
        .line_height(px(14.0))
        .text_color(chip_fg)
        .child(label)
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
    let permission_mode = is_permission_prompt(options);
    let numbered_choices = !permission_mode && options.len() >= 2;
    let first_deny_idx = if permission_mode {
        options
            .iter()
            .position(|opt| !opt.is_primary && is_deny_option(&opt.id, &opt.label))
    } else {
        None
    };

    let mut container = div()
        .id(ElementId::Name(SharedString::from(format!(
            "approval-answers-{card_id}"
        ))))
        .w_full()
        .flex();

    container = match layout {
        ApprovalOptionLayout::Inline => container
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(APPROVAL_BUTTON_GAP_PX)),
        ApprovalOptionLayout::Stacked => container.flex_col().gap(px(5.0)),
    };

    for (idx, opt) in options.iter().enumerate() {
        let shortcut = if permission_mode && opt.is_primary && is_allow_option(&opt.id, &opt.label)
        {
            Some(approve_shortcut_label(cfg!(target_os = "macos")))
        } else if first_deny_idx == Some(idx) {
            Some(deny_shortcut_label(cfg!(target_os = "macos")))
        } else {
            None
        };
        let choice_number =
            (numbered_choices && !has_leading_choice_number(&opt.label)).then_some(idx + 1);

        container = container.child(render_option_button(
            card_id,
            idx,
            opt,
            layout,
            choice_number,
            shortcut,
            &palette,
            on_answer,
        ));
    }

    container.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_option_button(
    card_id: &str,
    idx: usize,
    opt: &ResolvedApprovalOption,
    layout: ApprovalOptionLayout,
    choice_number: Option<usize>,
    shortcut: Option<&'static str>,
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
        .min_w_0()
        .px(px(APPROVAL_BUTTON_PAD_X_PX))
        .rounded(px(3.5))
        .bg(paint.bg)
        .border_1()
        .border_color(paint.border)
        .cursor_pointer()
        .hover(move |s| s.bg(paint.hover_bg).border_color(paint.hover_border))
        .on_click(move |_, window, cx| {
            cb(owned_card_id.clone(), owned_option_id.clone(), window, cx);
        });

    match layout {
        ApprovalOptionLayout::Inline => {
            btn = btn
                .max_w_full()
                .h(px(APPROVAL_BUTTON_HEIGHT_PX))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(5.0))
                .whitespace_nowrap()
                .font_family(mono_font())
                .font_weight(if opt.is_primary {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_size(px(11.5))
                .text_color(paint.fg);

            if let Some(num) = choice_number {
                let num_color = if opt.is_primary {
                    Hsla::from(rgb(0xFFFFFF)).opacity(0.75)
                } else {
                    palette.dim
                };
                btn = btn.child(
                    div()
                        .flex_shrink_0()
                        .font_family(mono_font())
                        .text_size(px(10.5))
                        .text_color(num_color)
                        .child(SharedString::from(format!("{num}."))),
                );
            }

            btn = btn.child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(opt.label.clone())),
            );

            if let Some(key_hint) = shortcut {
                btn = btn.child(render_kbd_chip(key_hint, opt.is_primary, palette));
            }
        }
        ApprovalOptionLayout::Stacked => {
            let desc_color = if opt.is_primary {
                Hsla::from(rgb(0xFFFFFF)).opacity(0.82)
            } else {
                palette.muted
            };
            let num_color = if opt.is_primary {
                Hsla::from(rgb(0xFFFFFF)).opacity(0.78)
            } else {
                palette.dim
            };

            let mut top_line = div().w_full().min_w_0().flex().items_center().gap(px(6.0));

            if let Some(num) = choice_number {
                top_line = top_line.child(
                    div()
                        .flex_shrink_0()
                        .font_family(mono_font())
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(11.0))
                        .line_height(px(17.0))
                        .text_color(num_color)
                        .child(SharedString::from(format!("{num}."))),
                );
            }

            top_line = top_line.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_family(mono_font())
                    .font_weight(if opt.is_primary {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_size(px(11.5))
                    .line_height(px(17.0))
                    .text_color(paint.fg)
                    .child(SharedString::from(opt.label.clone())),
            );

            if let Some(key_hint) = shortcut {
                top_line = top_line.child(render_kbd_chip(key_hint, opt.is_primary, palette));
            }

            btn = btn
                .w_full()
                .min_h(px(APPROVAL_BUTTON_HEIGHT_PX))
                .py(px(5.0))
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(2.0))
                .child(top_line);

            if let Some(desc) = &opt.description {
                let mut desc_row = div()
                    .w_full()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.5))
                    .line_height(px(16.0))
                    .text_color(desc_color)
                    .child(SharedString::from(desc.clone()));
                if choice_number.is_some() {
                    desc_row = desc_row.pl(px(18.0));
                }
                btn = btn.child(desc_row);
            }
        }
    }

    if let Some(tip) = option_tooltip_text(opt, layout) {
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
        ApprovalButtonTone, ApprovalCardData, ApprovalOption, ApprovalOptionLayout,
        approve_shortcut_label, button_paint, card_surface_colors, classify_button_tone,
        deny_shortcut_label, has_leading_choice_number, is_permission_prompt, option_layout_for,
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
        assert_eq!(card_bg, Hsla::from(rgb(0x161719)));
        assert_eq!(card_border, Hsla::from(rgb(0xFFFFFF)).opacity(0.09));
        assert_eq!(command_bg, dark.bg_base);
        assert_eq!(CTL_HEIGHT_PX, 26.0);

        let options = vec![
            ApprovalOption::new("allow_once", "Allow once", true),
            ApprovalOption::new("allow_session", "Allow session", false),
            ApprovalOption::new("deny", "Deny", false),
        ];
        let (_, resolved) = resolve_approval_options(&options);
        assert!(is_permission_prompt(&resolved));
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
        assert_eq!(allow_paint.border, Hsla::transparent_black());
        assert_eq!(allow_paint.fg, Hsla::from(rgb(0xFFFFFF)));

        let secondary_paint = button_paint(ApprovalButtonTone::Secondary, &dark);
        assert_eq!(secondary_paint.bg, Hsla::from(rgb(0xFFFFFF)).opacity(0.07));
        assert_eq!(secondary_paint.border, Hsla::transparent_black());
        assert_eq!(secondary_paint.fg, dark.fg);

        let deny_paint = button_paint(ApprovalButtonTone::Deny, &dark);
        assert_eq!(deny_paint.bg, Hsla::from(rgb(0xFFFFFF)).opacity(0.07));
        assert_eq!(deny_paint.border, Hsla::transparent_black());
        assert_eq!(deny_paint.fg, Hsla::from(rgb(0xEB5757)));

        let multi_choice = vec![
            ApprovalOption::new("desktop", "Desktop", true),
            ApprovalOption::new("mobile", "Mobile", false),
        ];
        let (_, resolved_choices) = resolve_approval_options(&multi_choice);
        assert!(!is_permission_prompt(&resolved_choices));
        assert!(!has_leading_choice_number("Desktop"));
        assert!(has_leading_choice_number("1. Desktop"));
        assert!(has_leading_choice_number("2) Mobile"));
        assert_eq!(approve_shortcut_label(true), "⌘↩");
        assert_eq!(approve_shortcut_label(false), "Ctrl+Enter");
        assert_eq!(deny_shortcut_label(true), "⌘D");
        assert_eq!(deny_shortcut_label(false), "Ctrl+D");
    }

    #[test]
    fn compact_answer_row_metrics_and_hover_tooltips_match_beep_answers() {
        assert_eq!(
            (
                APPROVAL_BUTTON_HEIGHT_PX,
                APPROVAL_BUTTON_PAD_X_PX,
                APPROVAL_BUTTON_GAP_PX,
            ),
            (26.0, 10.0, 6.0)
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
        let (layout, resolved) = resolve_approval_options(&options);
        assert_eq!(layout, ApprovalOptionLayout::Stacked);
        assert_eq!(option_tooltip_text(&resolved[0], layout), None);
        assert_eq!(
            option_tooltip_text(&resolved[0], ApprovalOptionLayout::Inline).as_deref(),
            Some("Run this command once")
        );
        assert_eq!(
            option_tooltip_text(&resolved[1], ApprovalOptionLayout::Inline),
            None
        );
        assert_eq!(
            option_tooltip_text(&resolved[2], ApprovalOptionLayout::Inline).as_deref(),
            Some("Approve and persist this rule for every workspace peer")
        );
    }
}
