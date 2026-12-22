//! Shared title bar controls and their workspace overlays.

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use beep_app::RowStatus;
use beep_app::state::{
    ForgeNotice, ForgeNoticeKind, SessionRow, UsageCreditDetail, UsageDailyRow, UsageHarnessSpend,
    UsageModelSpend, UsagePeriodDetail, UsagePill, UsagePlanDetail, UsageSnapshot, UsageSpendCell,
    UsageTone, UsageVoiceDetail, UsageWindowDetail,
};
use beep_app::usage::{
    agent_label, as_of_label_at, plan_name, reset_label_at, token_count, window_name,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, Div, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, ease_out_quint, px, relative, rgb,
};

use crate::icons::{self, HarnessKind, UiGlyph};
use crate::theme::{BeepPalette, mono_font, sans_font};

/// Above this percentage used, a limit reading or progress bar turns amber.
const WARN_USED_PCT: u8 = 70;

/// Maximum number of daily usage rows shown before expanding.
const DAILY_PREVIEW_LIMIT: usize = 5;

/// Popover entrance fade duration matching `--dur-pop` (`140ms`) in `skins.css`.
const POPOVER_ENTER_DURATION_MS: u64 = 140;

fn popover_animations_disabled() -> bool {
    std::env::var_os("BEEP_STILL_ART").is_some()
}

fn with_popover_enter_animation<E>(element: E, id: &'static str) -> AnyElement
where
    E: IntoElement + gpui_kit::Styled + 'static,
{
    if popover_animations_disabled() {
        element.into_any_element()
    } else {
        element
            .with_animation(
                id,
                Animation::new(Duration::from_millis(POPOVER_ENTER_DURATION_MS))
                    .with_easing(ease_out_quint()),
                |el, delta| el.opacity(delta.clamp(0.0, 1.0)),
            )
            .into_any_element()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopBarPopover {
    Usage,
    Notifications,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum UsagePeriodTab {
    #[default]
    Today,
    Week,
    Month,
}

impl UsagePeriodTab {
    pub fn period(self, usage: &UsageSnapshot) -> &UsagePeriodDetail {
        match self {
            Self::Today => &usage.today,
            Self::Week => &usage.week,
            Self::Month => &usage.month,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsagePopoverState {
    pub period: UsagePeriodTab,
    pub harness: Option<String>,
    pub project: Option<String>,
    pub show_all_daily: bool,
    pub show_all_history: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PopoverAction {
    Close,
    RefreshUsage,
    SetUsagePeriod(UsagePeriodTab),
    SetUsageHarness(Option<String>),
    SetUsageProject(Option<String>),
    ToggleUsageDailyExpanded,
    ToggleUsageHistoryExpanded,
    DismissNotification(String),
    ClearNotifications,
    OpenSession {
        machine_id: String,
        session_id: String,
    },
    OpenNotice(String),
    OpenHome,
}

pub type PopoverHandler = Rc<dyn Fn(PopoverAction, &mut Window, &mut App)>;

pub type TopBarAction = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone)]
pub struct TopBarCluster<'a> {
    pub usage: Option<&'a UsageSnapshot>,
    pub bell_count: usize,
    pub usage_open: bool,
    pub notifications_open: bool,
    pub on_toggle_usage: TopBarAction,
    pub on_toggle_notifications: TopBarAction,
}

pub fn render_top_bar_right_cluster(
    props: &TopBarCluster<'_>,
    palette: &BeepPalette,
) -> AnyElement {
    let p = *palette;
    let mut cluster = div().flex().min_w_0().items_center();

    if let Some(usage) = props.usage {
        let toggle = props.on_toggle_usage.clone();
        let mut pill = div()
            .id("top-bar-usage-pill")
            .debug_selector(|| "top-bar-usage-pill".into())
            .h(px(28.0))
            .px(px(10.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(p.dark_tint(0.085, p.border))
            .bg(p.dark_tint(0.02, p.bg_surface))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(10.0))
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .font_family(mono_font())
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(p.fg)
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                toggle(window, cx);
            });

        if props.usage_open {
            pill = pill.bg(p.active_pill);
        } else {
            pill = pill.hover(move |s| {
                s.bg(p.dark_tint(0.055, p.hover))
                    .border_color(p.dark_tint(0.14, p.border_strong))
            });
        }

        if usage.pills.is_empty() {
            if let Some(cost) = usage.today_cost_usd {
                pill = pill.child(amount(format_money(cost), "today", p));
            } else {
                pill = pill.child("Usage");
            }
        } else {
            pill = pill.children(usage.pills.iter().map(|item| usage_item(item, p)));
        }
        cluster = cluster.child(pill);
    }

    let toggle = props.on_toggle_notifications.clone();
    let mut bell = div()
        .id("top-bar-notifications-btn")
        .debug_selector(|| "top-bar-notifications-btn".into())
        .relative()
        .ml(px(8.0))
        .size(px(28.0))
        .flex_shrink_0()
        .rounded(px(6.0))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            toggle(window, cx);
        })
        .child(icons::render_glyph(
            UiGlyph::Bell,
            15.0,
            if props.notifications_open {
                p.fg
            } else {
                p.muted
            },
        ));

    bell = if props.notifications_open {
        bell.bg(p.active_pill)
    } else {
        bell.hover(move |s| s.bg(p.hover))
    };

    if props.bell_count > 0 {
        bell = bell.child(
            count_badge(props.bell_count)
                .debug_selector(|| "top-bar-notifications-count".into())
                .absolute()
                .top(px(-2.0))
                .right(px(-3.0)),
        );
    }

    let cluster = cluster.child(bell);

    // Keep both triggers clickable above the backdrop. Scrollable panels stay in the root.
    if props.usage_open || props.notifications_open {
        gpui_kit::deferred(cluster).into_any_element()
    } else {
        cluster.into_any_element()
    }
}

fn count_badge(count: usize) -> Div {
    let label = if count > 9 {
        "9+".to_owned()
    } else {
        count.to_string()
    };
    div()
        .min_w(px(16.0))
        .h(px(16.0))
        .px(px(4.0))
        .rounded(px(4.0))
        .bg(rgb(0xEA8C3E))
        .text_color(rgb(0xffffff))
        .flex()
        .items_center()
        .justify_center()
        .font_family(sans_font())
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(10.0))
        .line_height(px(16.0))
        .child(label)
}

fn quiet(p: BeepPalette) -> Hsla {
    if p.dark {
        rgb(0x787d88).into()
    } else {
        p.muted
    }
}

fn bright(p: BeepPalette) -> Hsla {
    if p.dark { rgb(0xeceef1).into() } else { p.fg }
}

fn reading_text(p: BeepPalette) -> Hsla {
    if p.dark { rgb(0xd8dce3).into() } else { p.fg }
}

fn row(gap: f32) -> Div {
    div().flex().items_center().gap(px(gap))
}

fn amount(value: String, suffix: &str, p: BeepPalette) -> Div {
    let mut item = row(5.0).flex_shrink_0().font_family(mono_font()).child(
        div()
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.fg)
            .child(value),
    );
    if !suffix.is_empty() {
        item = item.child(div().text_color(quiet(p)).child(suffix.to_owned()));
    }
    item
}

fn pill_percent_color(pct: u8, tone: UsageTone, p: BeepPalette) -> Hsla {
    if pct > WARN_USED_PCT || tone == UsageTone::Warn {
        p.warn
    } else if tone == UsageTone::Err {
        p.err
    } else {
        p.fg
    }
}

fn usage_item(pill: &UsagePill, p: BeepPalette) -> Div {
    let item = row(5.0).flex_shrink_0();
    let mut parts = pill.id.split(':');
    match (parts.next(), parts.next()) {
        (Some("plan"), Some(agent)) => {
            let third = parts.next();
            let mut item = if third == Some("scope") {
                item.child(div().text_color(p.muted).child(pill.label.clone()))
            } else {
                let with_mark = if icons::classify_harness(agent) != HarnessKind::Other {
                    item.child(icons::render_harness_icon_sized(agent, 14.0, &p))
                } else {
                    item.child(div().text_color(p.muted).child(short_harness_name(agent)))
                };
                if let Some(account) = third.filter(|s| !s.is_empty()) {
                    with_mark.child(
                        div()
                            .max_w(px(64.0))
                            .truncate()
                            .text_size(px(11.0))
                            .text_color(p.muted)
                            .child(account.to_owned()),
                    )
                } else {
                    with_mark
                }
            };

            let primary_is_five_hour =
                pill.five_hour_pct.is_none() && pill.value.trim_start().starts_with("5h ");
            if primary_is_five_hour {
                item = item.child(div().text_color(p.muted).child("5h"));
            }

            let primary_color = match pill.percent {
                Some(pct) => pill_percent_color(pct, pill.tone, p),
                None => pill_percent_color(0, pill.tone, p),
            };
            let primary_value = pill.percent.map_or_else(
                || {
                    pill.value
                        .trim_start()
                        .strip_prefix("5h ")
                        .unwrap_or(&pill.value)
                        .to_owned()
                },
                |n| format!("{n}%"),
            );

            item = item.child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(primary_color)
                    .child(primary_value),
            );

            if let Some(five_h) = pill.five_hour_pct.filter(|&h| h >= 1) {
                let five_color = if five_h > WARN_USED_PCT { p.warn } else { p.fg };
                item = item.child(div().text_color(p.muted).child("5h")).child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(five_color)
                        .child(format!("{five_h}%")),
                );
            }

            item
        }
        (Some("credit"), Some(provider)) => {
            let raw = pill.value.trim();
            let (val, suffix) = raw.strip_suffix(" left").map_or((raw, ""), |n| (n, "left"));
            item.child(icons::render_provider_credit_icon(provider, 14.0, &p))
                .child(amount(val.to_owned(), suffix, p))
        }
        (Some("today-spend"), _) => {
            let raw = pill.value.trim();
            let (val, suffix) = raw
                .strip_suffix(" today")
                .map_or((raw, ""), |n| (n, "today"));
            amount(val.to_owned(), suffix, p)
        }
        _ => item.child(pill.value.clone()),
    }
}

fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

pub fn render_usage_popover(
    usage: &UsageSnapshot,
    state: &UsagePopoverState,
    max_height: Pixels,
    palette: BeepPalette,
    dispatch: PopoverHandler,
) -> AnyElement {
    let p = palette;
    let now_ms = now_epoch_ms();
    let bounded_height = max_height.max(px(140.0));

    let mut stack = div().w_full().flex().flex_col().p(px(10.0)).gap(px(8.0));

    let has_voice = usage.voice.is_some();
    for plan in &usage.plans {
        if plan.windows.is_empty() && plan.credits.is_empty() {
            continue;
        }
        let voice_only = has_voice
            && plan.windows.is_empty()
            && plan
                .credits
                .iter()
                .all(|c| c.provider.eq_ignore_ascii_case("elevenlabs"));
        if voice_only {
            continue;
        }
        stack = stack.child(render_plan_card(plan, now_ms, p));
    }

    for credit in standalone_credits(usage) {
        stack = stack.child(render_standalone_credit_card(credit, p));
    }

    if let Some(voice) = &usage.voice {
        stack = stack.child(render_voice_card(voice, p));
    }

    let (spend_card_el, shows_dollars) = render_spend_card(usage, state, p, dispatch);
    stack = stack.child(spend_card_el);

    if shows_dollars {
        stack = stack.child(
            div()
                .px(px(4.0))
                .text_size(px(11.0))
                .line_height(px(15.0))
                .text_color(p.muted)
                .child(
                    "Dollars are API spend. ~ is what plan use would cost on the API, not in the total.",
                ),
        );
    }

    let panel = div()
        .id("usage-popover")
        .debug_selector(|| "usage-popover".into())
        .w(px(460.0))
        .max_h(bounded_height)
        .rounded(px(10.0))
        .bg(if p.dark {
            Hsla::from(rgb(0x121316))
        } else {
            p.bg_surface
        })
        .border_1()
        .border_color(p.dark_tint(0.09, p.border_strong))
        .shadow_lg()
        .occlude()
        .flex()
        .flex_col()
        .overflow_hidden()
        .font_family(sans_font())
        .text_color(p.fg)
        .text_size(px(12.5))
        .line_height(px(17.0))
        .child(
            div()
                .id("usage-popover-scroll")
                .w_full()
                .max_h(bounded_height)
                .overflow_y_scrollbar()
                .child(stack),
        );

    with_popover_enter_animation(panel, "usage-popover-pop-in")
}

fn usage_card(p: BeepPalette) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .gap(px(4.0))
        .px(px(12.0))
        .py(px(10.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(p.dark_tint(0.065, p.border))
        .bg(if p.dark {
            Hsla::from(rgb(0xffffff)).opacity(0.03)
        } else {
            p.bg_elevated.opacity(0.55)
        })
}

fn render_plan_card(plan: &UsagePlanDetail, now_ms: i64, p: BeepPalette) -> Div {
    let single_credit = plan.windows.is_empty() && plan.credits.len() == 1;
    let base_agent = if plan.agent_label.trim().is_empty() {
        agent_label(&plan.agent)
    } else {
        plan.agent_label.clone()
    };

    let resolved_plan = plan
        .plan_display
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| plan_name(&plan.agent, plan.plan.as_deref()));

    let single_credit_suffix =
        single_credit.then(|| format!("{} credits", plan.credits[0].display_name));

    let mut suffix_parts = Vec::new();
    if let Some(account) = plan
        .account
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        suffix_parts.push(account);
    }
    if let Some(ref tier) = resolved_plan {
        suffix_parts.push(tier.as_str());
    }
    if let Some(ref cred) = single_credit_suffix {
        suffix_parts.push(cred.as_str());
    }

    let mut left = div().flex().items_center().gap(px(6.0)).min_w_0().flex_1();
    if icons::classify_harness(&plan.agent) != HarnessKind::Other {
        left = left.child(icons::render_harness_icon_sized(&plan.agent, 14.0, &p));
    }

    let mut title_line = div()
        .flex()
        .items_center()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_size(px(12.5))
        .child(
            div()
                .flex_shrink_0()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(bright(p))
                .child(base_agent),
        );

    if !suffix_parts.is_empty() {
        title_line = title_line.child(
            div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::NORMAL)
                .text_color(p.muted)
                .child(format!(" · {}", suffix_parts.join(" · "))),
        );
    }
    left = left.child(title_line);

    let as_of = if plan.as_of_label.trim().is_empty() {
        as_of_label_at(plan.as_of, now_ms)
    } else {
        plan.as_of_label.clone()
    };

    let header = div()
        .flex()
        .justify_between()
        .items_center()
        .gap(px(8.0))
        .child(left)
        .child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(p.dim)
                .child(as_of),
        );

    let mut card = usage_card(p).child(header);

    for window in &plan.windows {
        card = card.child(render_window_row(window, now_ms, p));
    }

    for credit in &plan.credits {
        card = card.child(render_inline_credit_rows(credit, single_credit, p));
    }

    card
}

fn normalize_reset_clause(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        String::new()
    } else if trimmed.starts_with("resets ") {
        trimmed.to_owned()
    } else {
        format!("resets {trimmed}")
    }
}

fn render_window_row(w: &UsageWindowDetail, now_ms: i64, p: BeepPalette) -> Div {
    let label = if w.label.trim().is_empty() {
        window_name(w.minutes, w.scope.as_deref())
    } else {
        w.label.clone()
    };

    let used_pct = if w.used_pct > 0 || w.used_percent <= 0.0 || !w.used_percent.is_finite() {
        w.used_pct.min(100)
    } else {
        w.used_percent.clamp(0.0, 100.0).round() as u8
    };

    let reset_clause = w
        .reset_label
        .as_deref()
        .map(normalize_reset_clause)
        .filter(|s| !s.is_empty())
        .or_else(|| w.resets_at.map(|at| reset_label_at(at, now_ms)));

    let right_text = match reset_clause {
        Some(reset) => format!("{used_pct}% used · {reset}"),
        None => format!("{used_pct}% used"),
    };

    render_limit_meter_row(label, right_text, used_pct, p)
}

fn render_limit_meter_row(
    left_label: String,
    right_summary: String,
    used_pct: u8,
    p: BeepPalette,
) -> Div {
    let clamped = used_pct.min(100);
    let fill_color: Hsla = if clamped > WARN_USED_PCT {
        if p.dark { rgb(0xf2c94c).into() } else { p.warn }
    } else if p.dark {
        rgb(0x4cb782).into()
    } else {
        p.ok
    };

    let track_color: Hsla = if p.dark {
        Hsla::from(rgb(0xffffff)).opacity(0.08)
    } else {
        p.active_pill
    };

    div()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(
            div()
                .flex()
                .justify_between()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(reading_text(p))
                        .child(left_label),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(mono_font())
                        .text_size(px(11.0))
                        .text_color(p.muted)
                        .child(right_summary),
                ),
        )
        .child(
            div()
                .w_full()
                .h(px(3.0))
                .rounded_full()
                .bg(track_color)
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .rounded_full()
                        .w(relative(f32::from(clamped) / 100.0))
                        .bg(fill_color),
                ),
        )
}

fn render_inline_credit_rows(
    credit: &UsageCreditDetail,
    single_credit_plan: bool,
    p: BeepPalette,
) -> Div {
    let scope = credit
        .scope_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let left_label = match (single_credit_plan, scope) {
        (true, Some(s)) => s.to_owned(),
        (true, None) => "Account".to_owned(),
        (false, Some(s)) if !s.eq_ignore_ascii_case(&credit.display_name) => {
            format!("{} · {s}", credit.display_name)
        }
        (false, _) => credit.display_name.clone(),
    };

    let remaining = if !credit.remaining_label.trim().is_empty() {
        credit.remaining_label.trim()
    } else {
        credit.value_label.trim()
    };

    let mut block = div().flex().flex_col().gap(px(4.0)).child(
        div()
            .flex()
            .justify_between()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(reading_text(p))
                    .child(left_label),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .text_size(px(12.0))
                    .text_color(bright(p))
                    .child(format!("{remaining} remaining")),
            ),
    );

    let has_used_total =
        !credit.used_label.trim().is_empty() && !credit.total_label.trim().is_empty();
    let resets = credit
        .resets_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("");

    if has_used_total || !resets.is_empty() {
        let right_sub = if has_used_total {
            format!(
                "{} used · {} total",
                credit.used_label.trim(),
                credit.total_label.trim()
            )
        } else {
            String::new()
        };

        block = block.child(
            div()
                .flex()
                .justify_between()
                .items_center()
                .gap(px(10.0))
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(p.muted)
                .child(div().flex_1().min_w_0().truncate().child(resets.to_owned()))
                .child(div().flex_shrink_0().child(right_sub)),
        );
    }

    if let Some(note) = credit
        .unavailable_note
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        block = block.child(
            div()
                .text_size(px(11.0))
                .line_height(px(15.0))
                .text_color(p.muted)
                .child(note.to_owned()),
        );
    }

    block
}

fn standalone_credits(usage: &UsageSnapshot) -> Vec<&UsageCreditDetail> {
    let mut covered_providers: HashSet<String> = HashSet::new();
    for plan in &usage.plans {
        for credit in &plan.credits {
            covered_providers.insert(credit.provider.to_ascii_lowercase());
        }
    }
    if let Some(voice) = &usage.voice {
        covered_providers.insert(voice.provider.to_ascii_lowercase());
        covered_providers.insert("elevenlabs".to_owned());
    }

    usage
        .credits
        .iter()
        .filter(|c| !covered_providers.contains(&c.provider.to_ascii_lowercase()))
        .collect()
}

fn render_standalone_credit_card(credit: &UsageCreditDetail, p: BeepPalette) -> Div {
    let header = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(icons::render_provider_credit_icon(
            &credit.provider,
            14.0,
            &p,
        ))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(12.5))
                .text_color(bright(p))
                .child(credit.display_name.clone()),
        );

    usage_card(p)
        .child(header)
        .child(render_inline_credit_rows(credit, true, p))
}

fn render_voice_card(voice: &UsageVoiceDetail, p: BeepPalette) -> Div {
    let provider_label = if voice.provider_label.trim().is_empty() {
        "ElevenLabs"
    } else {
        voice.provider_label.trim()
    };

    let mut title_line = div()
        .flex()
        .items_center()
        .min_w_0()
        .flex_1()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_size(px(12.5))
        .child(
            div()
                .flex_shrink_0()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(bright(p))
                .child(provider_label.to_owned()),
        );

    if let Some(tier) = voice
        .tier_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        title_line = title_line.child(
            div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::NORMAL)
                .text_color(p.muted)
                .child(format!(" · {tier}")),
        );
    }

    let mut header = div()
        .flex()
        .justify_between()
        .items_center()
        .gap(px(8.0))
        .child(title_line);

    if let Some(as_of) = voice
        .as_of_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        header = header.child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(p.dim)
                .child(as_of.to_owned()),
        );
    }

    let mut card = usage_card(p).child(header);

    if let Some(used) = voice.used_percent {
        let reset = voice
            .reset_label
            .as_deref()
            .map(normalize_reset_clause)
            .filter(|s| !s.is_empty());
        let right = match reset {
            Some(r) => format!("{used}% used · {r}"),
            None => format!("{used}% used"),
        };
        card = card.child(render_limit_meter_row(
            "Characters".to_owned(),
            right,
            used,
            p,
        ));
    }

    if voice.dictated_today_ms > 0 || voice.dictated_month_ms > 0 {
        let mut dict_rows = div().flex().flex_col().gap(px(5.0));
        for (label, ms) in [
            ("Dictated today", voice.dictated_today_ms),
            ("Dictated this month", voice.dictated_month_ms),
        ] {
            dict_rows = dict_rows.child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(reading_text(p))
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_family(mono_font())
                            .text_size(px(12.0))
                            .text_color(bright(p))
                            .child(format_duration_ms(ms)),
                    ),
            );
        }
        dict_rows = dict_rows.child(
            div()
                .text_size(px(11.0))
                .line_height(px(15.0))
                .text_color(p.muted)
                .child("Counted on this device"),
        );
        card = card.child(dict_rows);
    }

    card
}

/// Formats a millisecond duration matching `duration(ms)` in original Beep `format.ts`
/// (`"48s"`, `"2m 26s"`, `"1h 2m"`).
pub fn format_duration_ms(ms: u64) -> String {
    let secs = ms / 1_000;
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3_600 {
        format!("{}m {}s", secs / 60, secs % 60)
    } else {
        format!("{}h {}m", secs / 3_600, (secs / 60) % 60)
    }
}

/// Formats a token count matching `tokenCount(n)` in original Beep `format.ts`
/// (`"501"`, `"60K"`, `"54.9M"`, `"1.1B"`).
pub fn format_tokens(tokens: u64) -> String {
    token_count(tokens)
}

fn format_money(usd: f64) -> String {
    let clean = if usd.is_finite() && usd.abs() >= 0.005 {
        usd
    } else {
        0.0
    };
    format!("${clean:.2}")
}

/// Short harness filter pill name matching `shortName(agent)` in `usage-state.ts`
/// (`"Claude"` for `claude`, `"flsh"`, `"Codex"`, `"Antigravity"`).
fn short_harness_name(agent: &str) -> String {
    let trimmed = agent.trim();
    if trimmed.eq_ignore_ascii_case("claude") || trimmed.eq_ignore_ascii_case("claude-code") {
        "Claude".to_owned()
    } else {
        agent_label(trimmed)
    }
}

fn harness_table_name(spend: &UsageHarnessSpend) -> String {
    let base = if spend.agent_label.trim().is_empty() {
        agent_label(&spend.agent)
    } else {
        spend.agent_label.clone()
    };
    if spend.subscription {
        format!("{base}, subscription")
    } else {
        base
    }
}

fn harness_cost_label(spend: &UsageHarnessSpend) -> String {
    if spend.subscription {
        let est = spend.estimated_cost_usd.or(spend.cost_usd);
        match est {
            Some(v) if v.is_finite() && v >= 0.5 => format!("~${}", v.round() as u64),
            _ => String::new(),
        }
    } else {
        match spend.cost_usd {
            Some(v) if v.is_finite() => format_money(v),
            _ => String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FilteredProjectSpend {
    pub project: String,
    pub cost_usd: f64,
    pub tokens: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PeriodBreakdown {
    pub agents: Vec<String>,
    pub projects: Vec<String>,
    pub settled_harness: Option<String>,
    pub settled_project: Option<String>,
    pub daily: Vec<UsageDailyRow>,
    pub harnesses: Vec<UsageHarnessSpend>,
    pub models: Vec<UsageModelSpend>,
    pub filtered_projects: Vec<FilteredProjectSpend>,
    pub total_cost_usd: f64,
    pub total_tokens: u64,
}

fn cell_matches(cell: &UsageSpendCell, harness: Option<&str>, project: Option<&str>) -> bool {
    harness.is_none_or(|a| cell.agent == a)
        && project.is_none_or(|p| cell.project.as_deref() == Some(p))
}

fn aggregate_models_from_harnesses(harnesses: &[UsageHarnessSpend]) -> Vec<UsageModelSpend> {
    let mut totals: BTreeMap<String, u64> = BTreeMap::new();
    for h in harnesses {
        for m in &h.models {
            if m.tokens > 0 && !m.name.trim().is_empty() {
                let entry = totals.entry(m.name.clone()).or_default();
                *entry = entry.saturating_add(m.tokens);
            }
        }
    }
    let mut list: Vec<UsageModelSpend> = totals
        .into_iter()
        .map(|(name, tokens)| UsageModelSpend { name, tokens })
        .collect();
    list.sort_by(|a, b| b.tokens.cmp(&a.tokens).then_with(|| a.name.cmp(&b.name)));
    list
}

/// Computes filter options and filtered tables matching `filterOptions`, `settleFilter`,
/// and `breakdown` in original Beep `usage-state.ts`, falling back to pre-aggregated
/// `period.daily` / `period.harnesses` / `period.models` when `period.cells` is empty.
pub(crate) fn compute_period_breakdown(
    period: &UsagePeriodDetail,
    harness_filter: Option<&str>,
    project_filter: Option<&str>,
) -> PeriodBreakdown {
    if period.cells.is_empty() {
        let settled_project = project_filter
            .filter(|&proj| period.daily.iter().any(|r| r.project == proj))
            .map(str::to_owned);
        let daily: Vec<UsageDailyRow> = match settled_project.as_deref() {
            Some(proj) => period
                .daily
                .iter()
                .filter(|r| r.project == proj)
                .cloned()
                .collect(),
            None => period.daily.clone(),
        };
        let models = if period.models.is_empty() {
            aggregate_models_from_harnesses(&period.harnesses)
        } else {
            let mut m = period.models.clone();
            m.sort_by(|a, b| b.tokens.cmp(&a.tokens).then_with(|| a.name.cmp(&b.name)));
            m
        };
        let total_cost_usd = if period.cost_usd > 0.0 {
            period.cost_usd
        } else {
            period
                .harnesses
                .iter()
                .filter(|h| !h.subscription)
                .filter_map(|h| h.cost_usd)
                .filter(|v| v.is_finite() && *v > 0.0)
                .sum()
        };
        let total_tokens = if period.tokens > 0 {
            period.tokens
        } else {
            period.harnesses.iter().map(|h| h.tokens).sum()
        };

        return PeriodBreakdown {
            agents: Vec::new(),
            projects: Vec::new(),
            settled_harness: None,
            settled_project,
            daily,
            harnesses: period.harnesses.clone(),
            models,
            filtered_projects: Vec::new(),
            total_cost_usd,
            total_tokens,
        };
    }

    let settled_harness = harness_filter
        .filter(|&a| period.cells.iter().any(|c| c.agent == a))
        .map(str::to_owned);
    let settled_project = project_filter
        .filter(|&p| {
            period.cells.iter().any(|c| {
                c.project.as_deref() == Some(p)
                    && settled_harness.as_deref().is_none_or(|a| c.agent == a)
            })
        })
        .map(str::to_owned);

    let mut agents = Vec::new();
    let mut seen_agents = HashSet::new();
    for cell in &period.cells {
        if cell_matches(cell, None, settled_project.as_deref())
            && seen_agents.insert(cell.agent.clone())
        {
            agents.push(cell.agent.clone());
        }
    }

    let mut projects = Vec::new();
    let mut seen_projects = HashSet::new();
    for cell in &period.cells {
        if cell_matches(cell, settled_harness.as_deref(), None)
            && let Some(proj) = cell.project.as_deref().filter(|s| !s.is_empty())
            && seen_projects.insert(proj.to_owned())
        {
            projects.push(proj.to_owned());
        }
    }

    let is_filtered = settled_harness.is_some() || settled_project.is_some();

    let daily: Vec<UsageDailyRow> = if settled_harness.is_some() {
        Vec::new()
    } else if let Some(ref proj) = settled_project {
        period
            .daily
            .iter()
            .filter(|row| &row.project == proj)
            .cloned()
            .collect()
    } else {
        period.daily.clone()
    };

    if !is_filtered && !period.harnesses.is_empty() {
        let models = if period.models.is_empty() {
            aggregate_models_from_harnesses(&period.harnesses)
        } else {
            let mut m = period.models.clone();
            m.sort_by(|a, b| b.tokens.cmp(&a.tokens).then_with(|| a.name.cmp(&b.name)));
            m
        };
        return PeriodBreakdown {
            agents,
            projects,
            settled_harness,
            settled_project,
            daily,
            harnesses: period.harnesses.clone(),
            models,
            filtered_projects: Vec::new(),
            total_cost_usd: period.cost_usd,
            total_tokens: period.tokens,
        };
    }

    #[derive(Default)]
    struct HarnessAccum {
        raw_cost_usd: f64,
        tokens: u64,
        models: BTreeMap<String, u64>,
    }

    let mut harness_order: Vec<(String, bool)> = Vec::new();
    let mut harness_map: BTreeMap<(String, bool), HarnessAccum> = BTreeMap::new();
    let mut project_map: BTreeMap<String, (f64, u64)> = BTreeMap::new();
    let mut total_cost_usd = 0.0;
    let mut total_tokens: u64 = 0;

    for cell in &period.cells {
        if !cell_matches(cell, settled_harness.as_deref(), settled_project.as_deref()) {
            continue;
        }

        let clean_cell_cost = if cell.cost_usd.is_finite() && cell.cost_usd > 0.0 {
            cell.cost_usd
        } else {
            0.0
        };
        let paid = if cell.subscription {
            0.0
        } else {
            clean_cell_cost
        };

        let key = (cell.agent.clone(), cell.subscription);
        if !harness_map.contains_key(&key) {
            harness_order.push(key.clone());
        }
        let entry = harness_map.entry(key).or_default();
        entry.raw_cost_usd += clean_cell_cost;
        entry.tokens = entry.tokens.saturating_add(cell.tokens);
        if cell.tokens > 0 && !cell.model.trim().is_empty() {
            let m = entry.models.entry(cell.model.clone()).or_default();
            *m = m.saturating_add(cell.tokens);
        }

        let proj_name = cell
            .project
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Other projects")
            .to_owned();
        let proj_entry = project_map.entry(proj_name).or_default();
        proj_entry.0 += paid;
        proj_entry.1 = proj_entry.1.saturating_add(cell.tokens);

        total_cost_usd += paid;
        total_tokens = total_tokens.saturating_add(cell.tokens);
    }

    let mut harnesses: Vec<UsageHarnessSpend> = harness_order
        .into_iter()
        .filter_map(|key| {
            let accum = harness_map.remove(&key)?;
            let (agent, subscription) = key;
            let mut models: Vec<UsageModelSpend> = accum
                .models
                .into_iter()
                .map(|(name, tokens)| UsageModelSpend { name, tokens })
                .collect();
            models.sort_by(|a, b| b.tokens.cmp(&a.tokens).then_with(|| a.name.cmp(&b.name)));
            let positive_cost = (accum.raw_cost_usd > 0.0).then_some(accum.raw_cost_usd);
            let (cost_usd, estimated_cost_usd) = if subscription {
                (None, positive_cost)
            } else {
                (positive_cost, None)
            };
            Some(UsageHarnessSpend {
                agent_label: agent_label(&agent),
                agent,
                cost_usd,
                estimated_cost_usd,
                tokens: accum.tokens,
                subscription,
                models,
            })
        })
        .collect();

    harnesses.sort_by(|a, b| {
        let spent_a = if a.subscription {
            0.0
        } else {
            a.cost_usd.unwrap_or(0.0)
        };
        let spent_b = if b.subscription {
            0.0
        } else {
            b.cost_usd.unwrap_or(0.0)
        };
        spent_b
            .partial_cmp(&spent_a)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.tokens.cmp(&a.tokens))
    });

    let models = aggregate_models_from_harnesses(&harnesses);

    let mut filtered_projects: Vec<FilteredProjectSpend> = if is_filtered {
        project_map
            .into_iter()
            .map(|(project, (cost_usd, tokens))| FilteredProjectSpend {
                project,
                cost_usd,
                tokens,
            })
            .collect()
    } else {
        Vec::new()
    };
    filtered_projects.sort_by(|a, b| {
        b.cost_usd
            .partial_cmp(&a.cost_usd)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.tokens.cmp(&a.tokens))
    });

    PeriodBreakdown {
        agents,
        projects,
        settled_harness,
        settled_project,
        daily,
        harnesses,
        models,
        filtered_projects,
        total_cost_usd,
        total_tokens,
    }
}

fn segmented_track_bg(p: BeepPalette) -> Hsla {
    if p.dark {
        rgb(0x18191d).into()
    } else {
        p.bg_elevated
    }
}

fn segmented_active_bg(p: BeepPalette) -> Hsla {
    if p.dark {
        rgb(0x26282e).into()
    } else {
        p.bg_surface
    }
}

fn render_spend_card(
    usage: &UsageSnapshot,
    state: &UsagePopoverState,
    p: BeepPalette,
    dispatch: PopoverHandler,
) -> (Div, bool) {
    let period = state.period.period(usage);
    let data = compute_period_breakdown(period, state.harness.as_deref(), state.project.as_deref());

    let mut period_tabs = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(p.dark_tint(0.06, p.border))
        .bg(segmented_track_bg(p))
        .font_family(mono_font())
        .text_size(px(11.5));

    for (tab, label) in [
        (UsagePeriodTab::Today, "Today"),
        (UsagePeriodTab::Week, "This week"),
        (UsagePeriodTab::Month, "This month"),
    ] {
        let pick = dispatch.clone();
        let active = state.period == tab;
        let mut btn = div()
            .id(label)
            .debug_selector(move || label.into())
            .flex_1()
            .h(px(24.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.5))
            .cursor_pointer()
            .child(label)
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                pick(PopoverAction::SetUsagePeriod(tab), window, cx);
            });
        btn = if active {
            btn.bg(segmented_active_bg(p))
                .font_weight(FontWeight::MEDIUM)
                .text_color(bright(p))
        } else {
            btn.text_color(p.muted).hover(move |s| s.text_color(p.fg))
        };
        period_tabs = period_tabs.child(btn);
    }

    let mut card = usage_card(p).gap(px(12.0)).child(period_tabs);

    let show_harness_filter = data.agents.len() >= 2 || data.settled_harness.is_some();
    let show_project_filter = data.projects.len() >= 2 || data.settled_project.is_some();

    if show_harness_filter || show_project_filter {
        let mut filters_stack = div().w_full().flex().flex_col().gap(px(6.0));

        if show_harness_filter {
            let options: Vec<(String, String)> = data
                .agents
                .iter()
                .map(|id| (id.clone(), short_harness_name(id)))
                .collect();
            filters_stack = filters_stack.child(render_filter_pills_row(
                "usage-filter-harness",
                "All harnesses",
                &options,
                data.settled_harness.as_deref(),
                p,
                {
                    let dispatch = dispatch.clone();
                    Rc::new(move |choice, window, cx| {
                        dispatch(PopoverAction::SetUsageHarness(choice), window, cx);
                    })
                },
            ));
        }

        if show_project_filter {
            let options: Vec<(String, String)> = data
                .projects
                .iter()
                .map(|proj| (proj.clone(), proj.clone()))
                .collect();
            filters_stack = filters_stack.child(render_filter_pills_row(
                "usage-filter-project",
                "All projects",
                &options,
                data.settled_project.as_deref(),
                p,
                {
                    let dispatch = dispatch.clone();
                    Rc::new(move |choice, window, cx| {
                        dispatch(PopoverAction::SetUsageProject(choice), window, cx);
                    })
                },
            ));
        }

        card = card.child(filters_stack);
    }

    let is_filtered = data.settled_harness.is_some() || data.settled_project.is_some();
    let has_period_spend = period.tokens > 0 || period.cost_usd > 0.0;

    if !data.daily.is_empty() {
        card = card.child(render_daily_table(
            &data.daily,
            state.show_all_daily,
            SpendTable::Daily,
            p,
            dispatch.clone(),
        ));
    } else if state.period == UsagePeriodTab::Today && !is_filtered {
        let fallback = if has_period_spend {
            "Daily breakdown unavailable"
        } else {
            "Nothing yet today"
        };
        card = card.child(
            div()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(p.muted)
                .child(fallback),
        );
    }

    let show_harnesses = if is_filtered {
        !data.harnesses.is_empty()
    } else {
        !data.harnesses.is_empty() || has_period_spend
    };
    if show_harnesses {
        card = card.child(render_by_harness_table(
            &data.harnesses,
            data.total_cost_usd,
            data.total_tokens,
            p,
        ));
    }

    if !data.models.is_empty() {
        card = card.child(render_by_model_table(&data.models, p));
    }

    if is_filtered && data.daily.is_empty() && !data.filtered_projects.is_empty() {
        card = card.child(render_by_project_table(&data.filtered_projects, p));
    }

    let historical: Vec<_> = usage
        .historical
        .iter()
        .filter(|row| {
            data.settled_harness
                .as_ref()
                .is_none_or(|agent| row.agent.as_ref() == Some(agent))
                && data
                    .settled_project
                    .as_ref()
                    .is_none_or(|project| row.project == *project)
        })
        .cloned()
        .collect();
    if !historical.is_empty() {
        card = card.child(render_daily_table(
            &historical,
            state.show_all_history,
            SpendTable::Historical,
            p,
            dispatch,
        ));
    }
    let shows_dollars = historical.iter().any(|r| r.cost_usd > 0.)
        || data.total_cost_usd > 0.0
        || data.daily.iter().any(|r| r.cost_usd > 0.0)
        || data
            .harnesses
            .iter()
            .any(|h| !harness_cost_label(h).is_empty());

    (card, shows_dollars)
}

type FilterPickHandler = Rc<dyn Fn(Option<String>, &mut Window, &mut App)>;

fn render_filter_pills_row(
    id_prefix: &'static str,
    all_label: &'static str,
    options: &[(String, String)],
    selected: Option<&str>,
    p: BeepPalette,
    on_pick: FilterPickHandler,
) -> Div {
    let mut bar = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(p.dark_tint(0.055, p.border))
        .bg(segmented_track_bg(p))
        .font_family(mono_font())
        .text_size(px(11.5));

    let all_active = selected.is_none();
    let pick_all = on_pick.clone();
    let mut all_btn = div()
        .id(SharedString::from(format!("{id_prefix}-all")))
        .h(px(22.0))
        .px(px(8.0))
        .rounded(px(4.5))
        .cursor_pointer()
        .flex()
        .items_center()
        .child(all_label)
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            pick_all(None, window, cx);
        });
    all_btn = if all_active {
        all_btn
            .bg(segmented_active_bg(p))
            .font_weight(FontWeight::MEDIUM)
            .text_color(bright(p))
    } else {
        all_btn
            .text_color(p.muted)
            .hover(move |s| s.text_color(p.fg))
    };
    bar = bar.child(all_btn);

    for (id, label) in options {
        let active = selected == Some(id.as_str());
        let pick_one = on_pick.clone();
        let value_id = id.clone();
        let el_id = SharedString::from(format!("{id_prefix}-{id}"));
        let mut pill = div()
            .id(el_id)
            .max_w_full()
            .h(px(22.0))
            .px(px(8.0))
            .rounded(px(4.5))
            .cursor_pointer()
            .flex()
            .items_center()
            .overflow_hidden()
            .child(div().truncate().child(label.clone()))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                pick_one(Some(value_id.clone()), window, cx);
            });
        pill = if active {
            pill.bg(segmented_active_bg(p))
                .font_weight(FontWeight::MEDIUM)
                .text_color(bright(p))
        } else {
            pill.text_color(p.muted).hover(move |s| s.text_color(p.fg))
        };
        bar = bar.child(pill);
    }

    bar
}

fn section_caption(title: &'static str, p: BeepPalette) -> Div {
    div()
        .font_family(mono_font())
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(10.5))
        .line_height(px(14.0))
        .text_color(p.dim)
        .child(title)
}

fn table_row_border(p: BeepPalette) -> Hsla {
    if p.dark {
        Hsla::from(rgb(0xffffff)).opacity(0.038)
    } else {
        p.border.opacity(0.6)
    }
}

#[derive(Clone, Copy)]
enum SpendTable {
    Daily,
    Historical,
}
fn render_daily_table(
    rows: &[UsageDailyRow],
    expanded: bool,
    kind: SpendTable,
    p: BeepPalette,
    dispatch: PopoverHandler,
) -> Div {
    let (caption, toggle, action) = match kind {
        SpendTable::Daily => (
            "DAILY USAGE",
            "usage-daily-toggle",
            PopoverAction::ToggleUsageDailyExpanded,
        ),
        SpendTable::Historical => (
            "HISTORICAL SPEND · DAILY SPLIT UNKNOWN",
            "usage-history-toggle",
            PopoverAction::ToggleUsageHistoryExpanded,
        ),
    };
    let shown = if expanded || rows.len() <= DAILY_PREVIEW_LIMIT {
        rows
    } else {
        &rows[..DAILY_PREVIEW_LIMIT]
    };

    let header = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .pb(px(4.0))
        .border_b_1()
        .border_color(p.border)
        .font_family(mono_font())
        .text_size(px(11.5))
        .text_color(p.dim)
        .child(div().w(px(74.0)).flex_shrink_0().child("Date"))
        .child(div().flex_1().min_w_0().child("Project"))
        .child(
            div()
                .w(px(62.0))
                .flex_shrink_0()
                .text_right()
                .child("Spend"),
        )
        .child(
            div()
                .w(px(60.0))
                .flex_shrink_0()
                .text_right()
                .child("Tokens"),
        );

    let mut table = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(section_caption(caption, p))
        .child(header);

    let mut body = div().w_full().flex().flex_col();
    for (idx, item) in shown.iter().enumerate() {
        let mut tr = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .py(px(4.5))
            .font_family(mono_font())
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(reading_text(p))
            .child(
                div()
                    .w(px(74.0))
                    .flex_shrink_0()
                    .truncate()
                    .child(item.date_label.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(match (kind, &item.agent) {
                        (SpendTable::Historical, Some(agent)) => {
                            format!("{} · {}", agent_label(agent), item.project)
                        }
                        _ => item.project.clone(),
                    }),
            )
            .child(
                div()
                    .w(px(62.0))
                    .flex_shrink_0()
                    .text_right()
                    .child(format_money(item.cost_usd)),
            )
            .child(
                div()
                    .w(px(60.0))
                    .flex_shrink_0()
                    .text_right()
                    .child(format_tokens(item.tokens)),
            );
        if idx > 0 {
            tr = tr.border_t_1().border_color(table_row_border(p));
        }
        body = body.child(tr);
    }
    table = table.child(body);

    if rows.len() > DAILY_PREVIEW_LIMIT {
        let label = if expanded {
            "Show less".to_owned()
        } else {
            format!("Show {} more", rows.len() - DAILY_PREVIEW_LIMIT)
        };
        table = table.child(
            div()
                .id(toggle)
                .debug_selector(move || toggle.into())
                .pt(px(2.0))
                .cursor_pointer()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(p.muted)
                .hover(move |s| s.text_color(p.fg))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    dispatch(action.clone(), window, cx);
                })
                .child(label),
        );
    }

    table
}

fn render_by_harness_table(
    harnesses: &[UsageHarnessSpend],
    total_cost_usd: f64,
    total_tokens: u64,
    p: BeepPalette,
) -> Div {
    let header = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .pb(px(4.0))
        .border_b_1()
        .border_color(p.border)
        .font_family(mono_font())
        .text_size(px(11.5))
        .text_color(p.dim)
        .child(div().flex_1().min_w_0().child("Harness"))
        .child(
            div()
                .w(px(64.0))
                .flex_shrink_0()
                .text_right()
                .child("Spend"),
        )
        .child(
            div()
                .w(px(64.0))
                .flex_shrink_0()
                .text_right()
                .child("Tokens"),
        );

    let mut body = div().w_full().flex().flex_col();
    for (idx, spend) in harnesses.iter().enumerate() {
        let mut tr = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .py(px(4.5))
            .font_family(mono_font())
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(reading_text(p))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(harness_table_name(spend)),
            )
            .child(
                div()
                    .w(px(64.0))
                    .flex_shrink_0()
                    .text_right()
                    .child(harness_cost_label(spend)),
            )
            .child(
                div()
                    .w(px(64.0))
                    .flex_shrink_0()
                    .text_right()
                    .child(format_tokens(spend.tokens)),
            );
        if idx > 0 {
            tr = tr.border_t_1().border_color(table_row_border(p));
        }
        body = body.child(tr);
    }

    let footer = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .pt(px(5.0))
        .border_t_1()
        .border_color(p.border)
        .font_family(mono_font())
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(12.0))
        .line_height(px(16.0))
        .text_color(bright(p))
        .child(div().flex_1().min_w_0().child("Total"))
        .child(
            div()
                .w(px(64.0))
                .flex_shrink_0()
                .text_right()
                .child(format_money(total_cost_usd)),
        )
        .child(
            div()
                .w(px(64.0))
                .flex_shrink_0()
                .text_right()
                .child(format_tokens(total_tokens)),
        );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(section_caption("BY HARNESS", p))
        .child(header)
        .child(body)
        .child(footer)
}

fn render_by_model_table(models: &[UsageModelSpend], p: BeepPalette) -> Div {
    let header = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .pb(px(4.0))
        .border_b_1()
        .border_color(p.border)
        .font_family(mono_font())
        .text_size(px(11.5))
        .text_color(p.dim)
        .child(div().flex_1().min_w_0().child("Model"))
        .child(
            div()
                .w(px(68.0))
                .flex_shrink_0()
                .text_right()
                .child("Tokens"),
        );

    let mut body = div().w_full().flex().flex_col();
    for (idx, model) in models.iter().enumerate() {
        let mut tr = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .py(px(4.5))
            .font_family(mono_font())
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(reading_text(p))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(model.name.clone()),
            )
            .child(
                div()
                    .w(px(68.0))
                    .flex_shrink_0()
                    .text_right()
                    .child(format_tokens(model.tokens)),
            );
        if idx > 0 {
            tr = tr.border_t_1().border_color(table_row_border(p));
        }
        body = body.child(tr);
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(section_caption("BY MODEL", p))
        .child(header)
        .child(body)
}

fn render_by_project_table(projects: &[FilteredProjectSpend], p: BeepPalette) -> Div {
    let header = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .pb(px(4.0))
        .border_b_1()
        .border_color(p.border)
        .font_family(mono_font())
        .text_size(px(11.5))
        .text_color(p.dim)
        .child(div().flex_1().min_w_0().child("Project"))
        .child(
            div()
                .w(px(64.0))
                .flex_shrink_0()
                .text_right()
                .child("Spend"),
        )
        .child(
            div()
                .w(px(64.0))
                .flex_shrink_0()
                .text_right()
                .child("Tokens"),
        );

    let mut body = div().w_full().flex().flex_col();
    for (idx, item) in projects.iter().enumerate() {
        let mut tr = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .py(px(4.5))
            .font_family(mono_font())
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(reading_text(p))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(item.project.clone()),
            )
            .child(
                div()
                    .w(px(64.0))
                    .flex_shrink_0()
                    .text_right()
                    .child(format_money(item.cost_usd)),
            )
            .child(
                div()
                    .w(px(64.0))
                    .flex_shrink_0()
                    .text_right()
                    .child(format_tokens(item.tokens)),
            );
        if idx > 0 {
            tr = tr.border_t_1().border_color(table_row_border(p));
        }
        body = body.child(tr);
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(section_caption("BY PROJECT", p))
        .child(header)
        .child(body)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationItem<'a> {
    Session(&'a SessionRow),
    Notice(&'a ForgeNotice),
}

/// Stable dismiss identifier for a notification row.
pub fn notification_item_id(item: NotificationItem<'_>) -> String {
    match item {
        NotificationItem::Session(session) => {
            format!("session:{}:{}", session.machine_id, session.id)
        }
        NotificationItem::Notice(notice) => format!("forge:{}:{}", notice.id, notice.updated_ms),
    }
}

fn is_notification_dismissed(item: NotificationItem<'_>, dismissed_ids: &HashSet<String>) -> bool {
    if dismissed_ids.is_empty() {
        return false;
    }
    let id = notification_item_id(item);
    if dismissed_ids.contains(&id) {
        return true;
    }
    match item {
        NotificationItem::Session(s) => dismissed_ids.contains(&s.id),
        NotificationItem::Notice(_) => false,
    }
}

fn linked_session(notice: &ForgeNotice) -> Option<(&str, &str)> {
    notice
        .machine_id
        .as_deref()
        .zip(notice.session_id.as_deref())
        .filter(|(machine, session)| !machine.is_empty() && !session.is_empty())
}

/// Keep distinct forge actions, omitting a waiting session already represented by a notice.
pub fn notification_items<'a>(
    sessions: &'a [SessionRow],
    notices: &'a [ForgeNotice],
) -> Vec<NotificationItem<'a>> {
    let mut items = Vec::new();
    let mut covered = HashSet::new();
    let mut seen = HashSet::new();
    for notice in notices {
        if notice.needs_you && seen.insert(&notice.id) {
            if let Some(key) = linked_session(notice) {
                covered.insert(key);
            }
            items.push(NotificationItem::Notice(notice));
        }
    }
    for session in sessions {
        if session.status == RowStatus::NeedsYou
            && covered.insert((&session.machine_id, &session.id))
        {
            items.push(NotificationItem::Session(session));
        }
    }
    items
}

/// Returns active notification items filtered by `dismissed_ids` and sorted newest-first.
pub fn visible_notification_items<'a>(
    sessions: &'a [SessionRow],
    notices: &'a [ForgeNotice],
    dismissed_ids: &HashSet<String>,
) -> Vec<NotificationItem<'a>> {
    let mut items: Vec<NotificationItem<'a>> = notification_items(sessions, notices)
        .into_iter()
        .filter(|&item| !is_notification_dismissed(item, dismissed_ids))
        .collect();
    items.sort_by_key(|item| {
        std::cmp::Reverse(match item {
            NotificationItem::Session(row) => row.updated_ms,
            NotificationItem::Notice(notice) => notice.updated_ms,
        })
    });
    items
}

pub fn session_prompt(row: &SessionRow) -> &str {
    [row.doing.as_deref(), row.last_message_preview.as_deref()]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or("Waiting for approval")
}

/// Formats relative notification age matching `formatAgo(ms, "since")` in original Beep `format.ts`
/// (`"just now"`, `"12 min ago"`, `"4 h ago"`, `"2 d ago"`).
pub fn format_notification_age(updated_ms: i64, now_ms: i64) -> String {
    if updated_ms <= 0 || now_ms <= updated_ms {
        return "just now".to_owned();
    }
    let secs = ((now_ms - updated_ms) as f64 / 1_000.0).round() as i64;
    if secs < 60 {
        "just now".to_owned()
    } else if secs < 3_600 {
        format!("{} min ago", ((secs as f64) / 60.0).round() as i64)
    } else if secs < 86_400 {
        format!("{} h ago", ((secs as f64) / 3_600.0).round() as i64)
    } else {
        format!("{} d ago", ((secs as f64) / 86_400.0).round() as i64)
    }
}

pub fn render_notifications_popover(
    sessions: &[SessionRow],
    notices: &[ForgeNotice],
    dismissed_ids: &HashSet<String>,
    max_height: Pixels,
    palette: BeepPalette,
    dispatch: PopoverHandler,
) -> AnyElement {
    let p = palette;
    let now_ms = now_epoch_ms();
    let bounded_height = max_height.min(px(560.0)).max(px(140.0));
    let items = visible_notification_items(sessions, notices, dismissed_ids);

    let mut header = div()
        .flex_shrink_0()
        .px(px(16.0))
        .py(px(12.0))
        .border_b_1()
        .border_color(p.border)
        .flex()
        .justify_between()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(15.0))
                .line_height(px(20.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(bright(p))
                .child("Notifications"),
        );

    if !items.is_empty() {
        let clear = dispatch.clone();
        let clear_color: Hsla = if p.dark {
            rgb(0x9aa0aa).into()
        } else {
            p.muted
        };
        header = header.child(
            div()
                .id("notifications-clear-btn")
                .debug_selector(|| "notifications-clear-btn".into())
                .cursor_pointer()
                .font_family(mono_font())
                .text_size(px(12.5))
                .line_height(px(16.0))
                .text_color(clear_color)
                .hover(move |s| s.text_color(bright(p)))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    clear(PopoverAction::ClearNotifications, window, cx);
                })
                .child("Clear"),
        );
    }

    let body = if items.is_empty() {
        div()
            .w_full()
            .py(px(28.0))
            .px(px(16.0))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(13.0))
            .text_color(p.muted)
            .child("No notifications")
            .into_any_element()
    } else {
        let len = items.len();
        let rows = div()
            .w_full()
            .flex()
            .flex_col()
            .children(items.into_iter().enumerate().map(|(idx, item)| {
                render_notification_row(item, sessions, idx + 1 < len, now_ms, p, dispatch.clone())
            }));

        let list_max_h = (bounded_height - px(46.0)).max(px(120.0));
        div()
            .id("notifications-list")
            .w_full()
            .max_h(list_max_h)
            .overflow_y_scrollbar()
            .child(rows)
            .into_any_element()
    };

    let panel = div()
        .id("notifications-popover")
        .debug_selector(|| "notifications-popover".into())
        .w(px(420.0))
        .max_h(bounded_height)
        .rounded(px(10.0))
        .bg(if p.dark {
            Hsla::from(rgb(0x141518))
        } else {
            p.bg_surface
        })
        .border_1()
        .border_color(p.dark_tint(0.09, p.border_strong))
        .shadow_lg()
        .occlude()
        .flex()
        .flex_col()
        .overflow_hidden()
        .font_family(sans_font())
        .text_color(p.fg)
        .text_size(px(13.0))
        .line_height(px(17.0))
        .child(header)
        .child(body);

    with_popover_enter_animation(panel, "notifications-popover-pop-in")
}

fn format_project_prefixed_title(project: &str, title: &str) -> String {
    let proj = project.trim();
    let head = title.trim();
    if proj.is_empty() {
        return head.to_owned();
    }
    let prefix = format!("{proj}: ");
    if head.starts_with(&prefix) {
        head.to_owned()
    } else {
        format!("{proj}: {head}")
    }
}

fn collapse_snippet_lines(raw: &str) -> String {
    raw.lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

fn render_notification_row(
    item: NotificationItem<'_>,
    sessions: &[SessionRow],
    show_bottom_border: bool,
    now_ms: i64,
    p: BeepPalette,
    dispatch: PopoverHandler,
) -> AnyElement {
    let dismiss_id = notification_item_id(item);
    let (row_id, icon, headline, snippet, updated_ms, target) = match item {
        NotificationItem::Session(session) => {
            let project = session
                .project_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&session.machine_name);
            (
                format!("notification-session-{}:{}", session.machine_id, session.id),
                icons::render_harness_icon(&session.agent, &p),
                format_project_prefixed_title(project, &session.title),
                collapse_snippet_lines(session_prompt(session)),
                session.updated_ms,
                PopoverAction::OpenSession {
                    machine_id: session.machine_id.clone(),
                    session_id: session.id.clone(),
                },
            )
        }
        NotificationItem::Notice(notice) => {
            let linked = linked_session(notice);
            let linked_agent = linked.and_then(|(m_id, s_id)| {
                sessions
                    .iter()
                    .find(|s| s.machine_id == m_id && s.id == s_id)
                    .map(|s| s.agent.as_str())
            });
            let icon = if let Some(agent) = linked_agent {
                icons::render_harness_icon(agent, &p)
            } else {
                render_notice_kind_glyph_sized(notice.kind, 16.0, &p)
            };
            let target = linked.map_or_else(
                || PopoverAction::OpenNotice(notice.id.clone()),
                |(machine_id, session_id)| PopoverAction::OpenSession {
                    machine_id: machine_id.to_owned(),
                    session_id: session_id.to_owned(),
                },
            );
            (
                format!("notification-forge-{}", notice.id),
                icon,
                format_project_prefixed_title(&notice.project_name, &notice.title),
                collapse_snippet_lines(&notice.subtitle),
                notice.updated_ms,
                target,
            )
        }
    };

    let title_color: Hsla = if p.dark { rgb(0xd0d4dc).into() } else { p.fg };
    let snippet_color: Hsla = if p.dark {
        rgb(0x8a8f98).into()
    } else {
        p.muted
    };
    let age_color: Hsla = if p.dark { rgb(0x6e737e).into() } else { p.dim };

    let mut middle = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(
            div()
                .truncate()
                .text_size(px(13.0))
                .line_height(px(17.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(title_color)
                .child(headline),
        );

    if !snippet.is_empty() {
        middle = middle.child(
            div()
                .line_clamp(2)
                .text_ellipsis()
                .text_size(px(12.5))
                .line_height(px(17.0))
                .text_color(snippet_color)
                .child(snippet),
        );
    }

    middle = middle.child(
        div()
            .text_size(px(11.5))
            .line_height(px(15.0))
            .text_color(age_color)
            .child(format_notification_age(updated_ms, now_ms)),
    );

    let dismiss_dispatch = dispatch.clone();
    let dismiss_el_id = SharedString::from(format!("{row_id}-dismiss"));
    let close_btn = div()
        .id(dismiss_el_id)
        .size(px(24.0))
        .flex_shrink_0()
        .rounded(px(5.0))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .hover(move |s| s.bg(p.hover))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            dismiss_dispatch(
                PopoverAction::DismissNotification(dismiss_id.clone()),
                window,
                cx,
            );
        })
        .child(icons::render_glyph(UiGlyph::Close, 12.0, p.muted));

    let mut row_el = div()
        .id(SharedString::from(row_id))
        .w_full()
        .px(px(14.0))
        .py(px(12.0))
        .flex()
        .items_center()
        .gap(px(12.0))
        .cursor_pointer()
        .hover(move |s| s.bg(p.hover))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            dispatch(target.clone(), window, cx);
        })
        .child(icon)
        .child(middle)
        .child(close_btn);

    if show_bottom_border {
        row_el = row_el.border_b_1().border_color(p.border);
    }

    row_el.into_any_element()
}

pub fn notice_button_spec(notice: &ForgeNotice) -> (String, bool) {
    let trimmed = notice.action_label.trim();
    let cleaned = trimmed.trim_end_matches(" v").trim_end_matches(" ⌄").trim();
    if cleaned.is_empty() {
        return match notice.kind {
            ForgeNoticeKind::PullRequest => ("Review".to_owned(), true),
            ForgeNoticeKind::Issue => ("Open".to_owned(), false),
            ForgeNoticeKind::Approval => ("Allow once".to_owned(), false),
        };
    }
    let has_menu = notice.kind == ForgeNoticeKind::PullRequest
        && (notice.secondary_action.is_some()
            || trimmed.ends_with(" v")
            || trimmed.ends_with(" ⌄"));
    (cleaned.to_owned(), has_menu)
}

fn render_notice_kind_glyph_sized(
    kind: ForgeNoticeKind,
    size_px: f32,
    palette: &BeepPalette,
) -> AnyElement {
    match kind {
        ForgeNoticeKind::PullRequest => {
            icons::render_glyph(UiGlyph::PullRequest, size_px, palette.muted)
        }
        ForgeNoticeKind::Approval => icons::render_glyph(UiGlyph::Bell, size_px, palette.muted),
        ForgeNoticeKind::Issue => {
            let ring = (size_px * 0.73).round().max(9.0);
            let dot = (size_px * 0.2).round().max(2.5);
            div()
                .w(px(size_px))
                .h(px(size_px))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .w(px(ring))
                        .h(px(ring))
                        .rounded_full()
                        .border_1()
                        .border_color(palette.muted)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(div().w(px(dot)).h(px(dot)).rounded_full().bg(palette.muted)),
                )
                .into_any_element()
        }
    }
}

pub fn render_notice_kind_glyph(kind: ForgeNoticeKind, palette: &BeepPalette) -> AnyElement {
    render_notice_kind_glyph_sized(kind, 13.0, palette)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_cell(
        project: Option<&str>,
        agent: &str,
        model: &str,
        subscription: bool,
        cost_usd: f64,
        tokens: u64,
    ) -> UsageSpendCell {
        UsageSpendCell {
            project: project.map(str::to_owned),
            agent: agent.to_owned(),
            model: model.to_owned(),
            subscription,
            cost_usd,
            tokens,
        }
    }

    #[test]
    fn formats_durations_matching_original_beep() {
        assert_eq!(format_duration_ms(0), "0s");
        assert_eq!(format_duration_ms(48_000), "48s");
        assert_eq!(format_duration_ms(146_000), "2m 26s");
        assert_eq!(format_duration_ms(3_720_000), "1h 2m");
        assert_eq!(format_duration_ms(7_500_000), "2h 5m");
    }

    #[test]
    fn formats_token_counts_matching_original_beep() {
        assert_eq!(format_tokens(501), "501");
        assert_eq!(format_tokens(1_200), "1K");
        assert_eq!(format_tokens(60_000), "60K");
        assert_eq!(format_tokens(60_400), "60K");
        assert_eq!(format_tokens(54_900_000), "54.9M");
        assert_eq!(format_tokens(161_300_000), "161.3M");
        assert_eq!(format_tokens(1_100_000_000), "1.1B");
    }

    #[test]
    fn switching_tabs_selects_each_period_without_changing_totals() {
        let mut usage = UsageSnapshot::default();
        usage.today.tokens = 501;
        usage.week.tokens = 60_000;
        usage.month.tokens = 54_900_000;
        let selected = |tab: UsagePeriodTab| format_tokens(tab.period(&usage).tokens);
        assert_eq!(selected(UsagePeriodTab::default()), "501");
        assert_eq!(selected(UsagePeriodTab::Week), "60K");
        assert_eq!(selected(UsagePeriodTab::Month), "54.9M");
        assert_eq!(selected(UsagePeriodTab::Today), "501");
    }

    #[test]
    fn breakdown_filters_by_harness_and_project_excluding_subscriptions_from_total() {
        let period = UsagePeriodDetail {
            cost_usd: 0.19,
            tokens: 161_300_000,
            harnesses: Vec::new(),
            cells: vec![
                sample_cell(
                    Some("acme/api"),
                    "flsh",
                    "qwen-3-coder",
                    false,
                    0.19,
                    3_300_000,
                ),
                sample_cell(
                    Some("acme/api"),
                    "claude",
                    "claude-opus-4-6",
                    true,
                    38.9,
                    93_700_000,
                ),
                sample_cell(
                    Some("acme/web"),
                    "agy",
                    "gemini-3.1-pro",
                    true,
                    0.2,
                    40_500_000,
                ),
                sample_cell(Some("acme/cli"), "codex", "gpt-5.4", true, 0.0, 23_800_000),
            ],
            daily: vec![
                UsageDailyRow {
                    agent: None,
                    date_label: "Dec 18".to_owned(),
                    project: "acme/api".to_owned(),
                    cost_usd: 0.19,
                    tokens: 97_000_000,
                },
                UsageDailyRow {
                    agent: None,
                    date_label: "Dec 18".to_owned(),
                    project: "acme/web".to_owned(),
                    cost_usd: 0.0,
                    tokens: 40_500_000,
                },
            ],
            models: Vec::new(),
        };

        // Unfiltered breakdown computes metered total ($0.19) and full token sum (161.3M).
        let all = compute_period_breakdown(&period, None, None);
        assert_eq!(all.agents, vec!["flsh", "claude", "agy", "codex"]);
        assert_eq!(all.projects, vec!["acme/api", "acme/web", "acme/cli"]);
        assert_eq!(format_money(all.total_cost_usd), "$0.19");
        assert_eq!(format_tokens(all.total_tokens), "161.3M");
        assert_eq!(all.daily.len(), 2);
        assert_eq!(all.harnesses.len(), 4);
        assert_eq!(harness_table_name(&all.harnesses[0]), "flsh");
        assert_eq!(harness_cost_label(&all.harnesses[0]), "$0.19");
        assert_eq!(
            harness_table_name(&all.harnesses[1]),
            "Claude Code, subscription"
        );
        assert_eq!(harness_cost_label(&all.harnesses[1]), "~$39");
        assert_eq!(
            harness_table_name(&all.harnesses[2]),
            "Antigravity, subscription"
        );
        assert_eq!(harness_cost_label(&all.harnesses[2]), "");
        assert_eq!(all.models[0].name, "claude-opus-4-6");

        // Filtering by project narrows daily rows, agents, harnesses, and models.
        let by_proj = compute_period_breakdown(&period, None, Some("acme/api"));
        assert_eq!(by_proj.agents, vec!["flsh", "claude"]);
        assert_eq!(by_proj.daily.len(), 1);
        assert_eq!(by_proj.daily[0].project, "acme/api");
        assert_eq!(format_money(by_proj.total_cost_usd), "$0.19");
        assert_eq!(format_tokens(by_proj.total_tokens), "97M");

        // Filtering by subscription harness hides unsplit daily rows and keeps paid total at $0.00.
        let by_claude = compute_period_breakdown(&period, Some("claude"), None);
        assert!(by_claude.daily.is_empty());
        assert_eq!(by_claude.projects, vec!["acme/api"]);
        assert_eq!(format_money(by_claude.total_cost_usd), "$0.00");
        assert_eq!(format_tokens(by_claude.total_tokens), "93.7M");
        assert_eq!(by_claude.filtered_projects.len(), 1);
        assert_eq!(by_claude.filtered_projects[0].project, "acme/api");

        // Stale harness filter not present in cells settles cleanly to None.
        let stale = compute_period_breakdown(&period, Some("hermes"), None);
        assert_eq!(stale.settled_harness, None);
        assert_eq!(stale.harnesses.len(), 4);
    }

    #[test]
    fn standalone_credits_omit_providers_already_rendered_in_plans_or_voice() {
        let mk_credit = |provider: &str, name: &str| UsageCreditDetail {
            provider: provider.to_owned(),
            display_name: name.to_owned(),
            value_label: "$10".to_owned(),
            suffix_label: "left".to_owned(),
            detail: None,
            percent_used: None,
            tone: UsageTone::Normal,
            scope_label: Some("Account".to_owned()),
            remaining_label: "$10.00".to_owned(),
            used_label: "$5.00".to_owned(),
            total_label: "$15.00".to_owned(),
            resets_label: None,
            unavailable_note: None,
        };

        let mut usage = UsageSnapshot::default();
        usage.plans.push(UsagePlanDetail {
            agent: "flsh".to_owned(),
            agent_label: "flsh".to_owned(),
            account: None,
            plan: None,
            plan_display: None,
            machine_name: "build-box".to_owned(),
            as_of: 0,
            as_of_label: "as of just now".to_owned(),
            windows: Vec::new(),
            credits: vec![mk_credit("openrouter", "OpenRouter")],
        });
        usage.voice = Some(UsageVoiceDetail {
            provider: "elevenlabs".to_owned(),
            provider_label: "ElevenLabs".to_owned(),
            tier_label: Some("Payg".to_owned()),
            as_of_label: Some("as of just now".to_owned()),
            characters_used: Some(10_000),
            characters_limit: Some(100_000),
            used_percent: Some(10),
            reset_label: Some("resets in 9d 1h".to_owned()),
            dictated_today_ms: 146_000,
            dictated_month_ms: 3_720_000,
        });
        usage.credits = vec![
            mk_credit("openrouter", "OpenRouter"),
            mk_credit("elevenlabs", "ElevenLabs"),
            mk_credit("meshy", "Meshy"),
        ];

        let standalone = standalone_credits(&usage);
        assert_eq!(standalone.len(), 1);
        assert_eq!(standalone[0].provider, "meshy");
    }

    #[test]
    fn notification_items_deduplicate_and_filter_dismissed_ids() {
        let mut sessions = vec![SessionRow {
            is_idle: false,
            manager: false,
            id: "s1".into(),
            machine_id: "m1".into(),
            machine_name: "build-box".into(),
            project_id: Some("p1".into()),
            project_name: Some("acme/api".into()),
            parent_id: None,
            title: "Approval needed".into(),
            agent: "claude".into(),
            model: None,
            status: RowStatus::NeedsYou,
            doing: None,
            updated_label: "now".into(),
            updated_ms: 100,
            changed_files: 0,
            cwd: None,
            branch: None,
            last_message_preview: None,
            last_command: None,
            is_running: false,
        }];
        let mut notices = vec![
            ForgeNotice {
                item_number: None,
                labels: vec![],
                id: "n-approval".into(),
                kind: ForgeNoticeKind::Approval,
                title: "Approval needed".into(),
                project_name: "acme/api".into(),
                project_color_index: 0,
                subtitle: "build-box".into(),
                action_label: "Review".into(),
                secondary_action: None,
                url: None,
                needs_you: true,
                machine_id: Some("m1".into()),
                session_id: Some("s1".into()),
                updated_ms: 100,
            },
            ForgeNotice {
                item_number: None,
                labels: vec![],
                id: "n-pr".into(),
                kind: ForgeNoticeKind::PullRequest,
                title: "Review requested".into(),
                project_name: "acme/api".into(),
                project_color_index: 0,
                subtitle: "#42".into(),
                action_label: "Open PR".into(),
                secondary_action: None,
                url: Some("https://example.invalid/pr/42".into()),
                needs_you: true,
                machine_id: None,
                session_id: None,
                updated_ms: 90,
            },
        ];

        assert_eq!(notification_items(&sessions, &notices).len(), 2);
        notices.push(notices[0].clone());
        notices.push(ForgeNotice {
            id: "resolved".into(),
            needs_you: false,
            ..notices[1].clone()
        });
        sessions.push(SessionRow {
            is_idle: false,
            manager: false,
            machine_id: "m2".into(),
            updated_ms: 120,
            ..sessions[0].clone()
        });
        sessions.push(sessions[1].clone());
        sessions.push(SessionRow {
            is_idle: false,
            manager: false,
            id: "s2".into(),
            status: RowStatus::Failed,
            ..sessions[0].clone()
        });

        let items = notification_items(&sessions, &notices);
        assert!(matches!(
            items.as_slice(),
            [
                NotificationItem::Notice(a),
                NotificationItem::Notice(b),
                NotificationItem::Session(row)
            ] if a.id == "n-approval" && b.id == "n-pr" && row.machine_id == "m2"
        ));

        // Newest-first ordering and dismissed-id filtering.
        let mut dismissed = HashSet::new();
        let visible_all = visible_notification_items(&sessions, &notices, &dismissed);
        assert_eq!(visible_all.len(), 3);
        assert_eq!(notification_item_id(visible_all[0]), "session:m2:s1");
        assert_eq!(notification_item_id(visible_all[1]), "forge:n-approval:100");
        assert_eq!(notification_item_id(visible_all[2]), "forge:n-pr:90");

        dismissed.insert("forge:n-pr:89".to_owned());
        assert_eq!(
            visible_notification_items(&sessions, &notices, &dismissed).len(),
            3
        );
        dismissed.insert("forge:n-pr:90".to_owned());
        dismissed.insert("session:m2:s1".to_owned());
        let visible_filtered = visible_notification_items(&sessions, &notices, &dismissed);
        assert_eq!(visible_filtered.len(), 1);
        assert_eq!(
            notification_item_id(visible_filtered[0]),
            "forge:n-approval:100"
        );

        // Relative age formatter matches original Beep `formatAgo(..., "since")`.
        let now_ms = 1_800_000_000_000;
        assert_eq!(format_notification_age(now_ms - 15_000, now_ms), "just now");
        assert_eq!(
            format_notification_age(now_ms - 4 * 3_600_000, now_ms),
            "4 h ago"
        );
    }
}
