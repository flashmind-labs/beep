//! Shared title bar controls and their workspace overlays.

use std::collections::HashSet;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use beep_app::RowStatus;
use beep_app::state::{
    ForgeNotice, ForgeNoticeKind, SessionRow, UsagePeriodDetail, UsagePill, UsagePlanDetail,
    UsageSnapshot, UsageTone, UsageWindowDetail,
};
use beep_app::usage::friendly_agent_label;
use gpui_kit::{
    AnyElement, App, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, StatefulInteractiveElement as _, Styled as _, Window, div, px,
    relative, rgb,
};

use crate::icons::{self, UiGlyph};
use crate::theme::{BeepPalette, mono_font, sans_font};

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
    fn period(self, usage: &UsageSnapshot) -> &UsagePeriodDetail {
        match self {
            Self::Today => &usage.today,
            Self::Week => &usage.week,
            Self::Month => &usage.month,
        }
    }
}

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
            .gap(px(11.0))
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
                pill = pill.child(amount(format!("${cost:.2}"), "today", p));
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
        .child(count.to_string())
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

fn row(gap: f32) -> Div {
    div().flex().items_center().gap(px(gap))
}

fn amount(value: String, suffix: &str, p: BeepPalette) -> Div {
    row(6.0)
        .flex_shrink_0()
        .font_family(mono_font())
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.fg)
                .child(value),
        )
        .child(div().text_color(quiet(p)).child(suffix.to_owned()))
}

fn usage_item(pill: &UsagePill, p: BeepPalette) -> Div {
    let item = row(5.0).flex_shrink_0();
    let mut parts = pill.id.split(':');
    match (parts.next(), parts.next()) {
        (Some("plan"), Some(agent)) => {
            let item = if parts.next() == Some("scope") {
                item.child(div().text_color(p.muted).child(pill.label.clone()))
            } else {
                item.child(icons::render_harness_icon_sized(agent, 13.5, &p))
            };
            let color = match pill.tone {
                UsageTone::Warn => p.warn,
                UsageTone::Err => p.err,
                UsageTone::Normal | UsageTone::Ok => p.fg,
            };
            let value = pill
                .percent
                .map_or_else(|| pill.value.clone(), |n| format!("{n}%"));
            item.child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color)
                    .child(value),
            )
        }
        (Some("credit"), Some(provider)) => {
            let value = pill.value.trim_end_matches(" left");
            item.child(icons::render_provider_credit_icon(provider, 13.5, &p))
                .child(amount(value.to_owned(), "left", p))
        }
        (Some("today-spend"), _) => {
            amount(pill.value.trim_end_matches(" today").to_owned(), "today", p)
        }
        _ => item.child(pill.value.clone()),
    }
}

#[derive(Clone)]
pub(crate) enum PopoverAction {
    Close,
    Refresh,
    Period(UsagePeriodTab),
    Home,
    Session {
        machine_id: String,
        session_id: String,
    },
}

pub(crate) type PopoverHandler = Rc<dyn Fn(PopoverAction, &mut Window, &mut App)>;

fn panel(width: f32, max_height: Pixels, p: BeepPalette) -> Div {
    div()
        .w(px(width))
        .max_h(max_height.min(px(620.0)))
        .rounded(px(10.0))
        .bg(if p.dark {
            Hsla::from(rgb(0x15161a))
        } else {
            p.bg_surface
        })
        .border_1()
        .border_color(p.border_strong)
        .shadow_lg()
        .occlude()
        .flex()
        .flex_col()
        .overflow_hidden()
        .font_family(sans_font())
        .text_color(p.fg)
        .text_size(px(12.0))
        .line_height(px(16.0))
}

fn header(count: Option<usize>, p: BeepPalette, dispatch: &PopoverHandler) -> Div {
    let action = dispatch.clone();
    let close = dispatch.clone();
    let mut title = row(8.0)
        .flex_1()
        .text_size(px(13.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(bright(p));
    let mut button = row(5.0)
        .id("popover-header-action")
        .debug_selector(|| "popover-header-action".into())
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(5.0))
        .border_1()
        .border_color(p.border_strong)
        .text_color(p.muted)
        .text_size(px(11.5))
        .cursor_pointer()
        .hover(move |s| s.bg(p.hover).text_color(p.fg));
    if let Some(n) = count {
        title = title.child("Notifications").child(count_badge(n));
        button = button
            .child("Go to Home")
            .on_click(move |_, window, cx| action(PopoverAction::Home, window, cx));
    } else {
        title = title.child("Usage & limits");
        button = button
            .child(icons::refresh(p.muted))
            .child("Refresh")
            .on_click(move |_, window, cx| action(PopoverAction::Refresh, window, cx));
    }
    row(6.0)
        .flex_shrink_0()
        .px(px(14.0))
        .py(px(10.0))
        .border_b_1()
        .border_color(p.border)
        .child(title)
        .child(button)
        .child(
            div()
                .id("popover-close")
                .debug_selector(|| "popover-close".into())
                .size(px(24.0))
                .rounded(px(5.0))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .hover(move |s| s.bg(p.hover))
                .on_click(move |_, window, cx| close(PopoverAction::Close, window, cx))
                .child(icons::close(p.muted)),
        )
}

pub(crate) fn render_usage_popover(
    usage: &UsageSnapshot,
    selected: UsagePeriodTab,
    max_height: Pixels,
    p: BeepPalette,
    dispatch: PopoverHandler,
) -> AnyElement {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let mut body = div()
        .id("usage-popover-body")
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .p(px(10.0))
        .gap(px(8.0));
    for plan in &usage.plans {
        if !plan.windows.is_empty() {
            body = body.child(plan_card(plan, now, p));
        }
    }
    if !usage.credits.is_empty() {
        let mut credits = card(p).child(div().font_weight(FontWeight::SEMIBOLD).child("Credits"));
        for credit in &usage.credits {
            credits = credits.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(
                        row(7.0)
                            .child(icons::render_provider_credit_icon(
                                &credit.provider,
                                14.0,
                                &p,
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(credit.display_name.clone()),
                            )
                            .child(amount(credit.value_label.clone(), &credit.suffix_label, p)),
                    )
                    .children(credit.detail.as_ref().map(|detail| {
                        div()
                            .ml(px(21.0))
                            .text_size(px(11.0))
                            .text_color(p.muted)
                            .child(detail.clone())
                    })),
            );
        }
        body = body.child(credits);
    }
    panel(400.0, max_height, p)
        .child(header(None, p, &dispatch))
        .child(body.child(spend_card(usage, selected, p, dispatch)))
        .into_any_element()
}

fn card(p: BeepPalette) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .gap(px(9.0))
        .p(px(10.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(p.border)
        .bg(p.dark_tint(0.025, p.bg_base))
}

fn tag(text: impl Into<gpui_kit::SharedString>, p: BeepPalette) -> Div {
    div()
        .min_w_0()
        .truncate()
        .px(px(6.0))
        .py(px(1.0))
        .rounded(px(4.0))
        .bg(p.active_pill)
        .text_size(px(11.0))
        .text_color(p.muted)
        .child(text.into())
}

fn plan_card(plan: &UsagePlanDetail, now: u64, p: BeepPalette) -> Div {
    let mut title = row(7.0)
        .child(icons::render_harness_icon_sized(&plan.agent, 14.0, &p))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(friendly_agent_label(&plan.agent)),
        );
    if let Some(tier) = plan.plan.as_deref().filter(|s| !s.is_empty()) {
        let mut tier = tier.to_owned();
        if let Some(first) = tier.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        title = title.child(tag(tier, p));
    }
    if let Some(account) = plan.account.as_deref().filter(|s| !s.is_empty()) {
        title = title.child(tag(account.to_owned(), p));
    }
    title = title.child(
        div()
            .flex_grow(1.0)
            .min_w_0()
            .truncate()
            .text_right()
            .font_family(mono_font())
            .text_size(px(11.0))
            .text_color(p.muted)
            .child(plan.machine_name.clone()),
    );
    card(p)
        .child(title)
        .children(plan.windows.iter().map(|w| window_limit(w, now, p)))
}

fn window_limit(w: &UsageWindowDetail, now: u64, p: BeepPalette) -> Div {
    let name = match w.scope.as_deref().filter(|s| !s.is_empty()) {
        Some(scope) => scope.to_owned(),
        None if w.minutes.is_multiple_of(1440) => format!("{}d window", w.minutes / 1440),
        None if w.minutes.is_multiple_of(60) => format!("{}h window", w.minutes / 60),
        None => format!("{}m window", w.minutes),
    };
    let used = w.used_percent.clamp(0.0, 100.0);
    let warning = if used >= 90.0 {
        Some(p.err)
    } else if used >= 70.0 {
        Some(p.warn)
    } else {
        None
    };
    let label = row(8.0)
        .child(div().flex_1().min_w_0().truncate().child(name))
        .child(
            div()
                .font_family(mono_font())
                .text_color(warning.unwrap_or(p.fg))
                .child(format!("{used:.0}%")),
        )
        .children(w.resets_at.map(|reset| {
            div()
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(p.muted)
                .child(format_resets_in(reset, now))
        }));
    div().flex().flex_col().gap(px(4.0)).child(label).child(
        div()
            .h(px(5.0))
            .rounded_full()
            .bg(p.dark_tint(0.08, p.active_pill))
            .child(
                div()
                    .h_full()
                    .rounded_full()
                    .w(relative(used as f32 / 100.0))
                    .bg(warning.unwrap_or(p.accent)),
            ),
    )
}

fn format_resets_in(reset_ms: i64, now_secs: u64) -> String {
    let reset_secs = u64::try_from(reset_ms).unwrap_or_default() / 1000;
    let minutes = reset_secs.saturating_sub(now_secs) / 60;
    match minutes {
        0 => "resets soon".to_owned(),
        1..60 => format!("resets in {minutes}m"),
        60..1440 => format!("resets in {}h {}m", minutes / 60, minutes % 60),
        _ => format!("resets in {}d {}h", minutes / 1440, minutes / 60 % 24),
    }
}

fn tokens(value: u64) -> String {
    let (scale, suffix) = match value {
        1_000_000_000.. => (1e9, "B"),
        1_000_000.. => (1e6, "M"),
        1_000.. => (1e3, "K"),
        _ => return value.to_string(),
    };
    let number = format!("{:.1}", value as f64 / scale);
    format!("{}{suffix}", number.trim_end_matches(".0"))
}

fn spend_card(
    usage: &UsageSnapshot,
    selected: UsagePeriodTab,
    p: BeepPalette,
    dispatch: PopoverHandler,
) -> Div {
    let mut tabs = row(2.0)
        .p(px(2.0))
        .rounded(px(6.0))
        .bg(p.hover)
        .font_family(mono_font())
        .text_size(px(11.5));
    for (tab, label) in [
        (UsagePeriodTab::Today, "Today"),
        (UsagePeriodTab::Week, "This week"),
        (UsagePeriodTab::Month, "This month"),
    ] {
        let pick = dispatch.clone();
        let mut button = div()
            .id(label)
            .debug_selector(move || label.into())
            .flex_1()
            .h(px(24.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.0))
            .cursor_pointer()
            .child(label)
            .on_click(move |_, window, cx| pick(PopoverAction::Period(tab), window, cx));
        if selected == tab {
            button = button.bg(p.active_pill).text_color(p.fg);
        } else {
            button = button.text_color(p.muted).hover(move |s| s.bg(p.hover));
        }
        tabs = tabs.child(button);
    }
    let period = selected.period(usage);
    let summary = row(10.0)
        .font_family(mono_font())
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(16.0))
                .line_height(px(21.0))
                .text_color(bright(p))
                .child(format!("${:.2}", period.cost_usd)),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(quiet(p))
                .child(format!("{} tokens", tokens(period.tokens))),
        );
    card(p)
        .child(tabs)
        .child(summary)
        .children(period.harnesses.iter().map(|spend| {
            let cost = if spend.subscription {
                tag("Included", p)
            } else {
                div().font_family(mono_font()).child(
                    spend
                        .cost_usd
                        .map_or_else(|| "N/A".to_owned(), |v| format!("${v:.2}")),
                )
            };
            row(7.0)
                .child(icons::render_harness_icon_sized(&spend.agent, 14.0, &p))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(friendly_agent_label(&spend.agent)),
                )
                .child(cost)
                .child(
                    div()
                        .w(px(65.0))
                        .text_right()
                        .font_family(mono_font())
                        .text_color(p.muted)
                        .child(tokens(spend.tokens)),
                )
        }))
}

#[derive(Clone, Copy)]
pub(crate) enum NotificationItem<'a> {
    Session(&'a SessionRow),
    Notice(&'a ForgeNotice),
}

fn linked_session(notice: &ForgeNotice) -> Option<(&str, &str)> {
    notice
        .machine_id
        .as_deref()
        .zip(notice.session_id.as_deref())
        .filter(|(machine, session)| !machine.is_empty() && !session.is_empty())
}

/// Keep distinct forge actions, but omit a waiting session already represented by a notice.
pub(crate) fn notification_items<'a>(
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

pub(crate) fn session_prompt(row: &SessionRow) -> &str {
    [row.doing.as_deref(), row.last_message_preview.as_deref()]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or("Waiting for approval")
}

pub(crate) fn render_notifications_popover(
    sessions: &[SessionRow],
    notices: &[ForgeNotice],
    max_height: Pixels,
    p: BeepPalette,
    dispatch: PopoverHandler,
) -> AnyElement {
    let mut items = notification_items(sessions, notices);
    items.sort_by_key(|item| {
        std::cmp::Reverse(match item {
            NotificationItem::Session(row) => row.updated_ms,
            NotificationItem::Notice(notice) => notice.updated_ms,
        })
    });
    let body = if items.is_empty() {
        div()
            .flex()
            .flex_col()
            .items_center()
            .py(px(28.0))
            .gap(px(8.0))
            .text_color(p.muted)
            .child(icons::render_glyph(UiGlyph::Bell, 20.0, p.muted))
            .child("All caught up")
            .into_any_element()
    } else {
        div()
            .id("notifications-list")
            .min_h_0()
            .overflow_y_scroll()
            .children(
                items
                    .iter()
                    .map(|&item| notification_row(item, p, dispatch.clone())),
            )
            .into_any_element()
    };
    panel(380.0, max_height.min(px(560.0)), p)
        .child(header(Some(items.len()), p, &dispatch))
        .child(body)
        .into_any_element()
}

fn notification_row(
    item: NotificationItem<'_>,
    p: BeepPalette,
    dispatch: PopoverHandler,
) -> AnyElement {
    struct Row<'a> {
        id: String,
        icon: AnyElement,
        title: &'a str,
        project: String,
        subtitle: &'a str,
        action: String,
        target: PopoverAction,
    }
    let item = match item {
        NotificationItem::Session(session) => Row {
            id: format!("notification-session-{}:{}", session.machine_id, session.id),
            icon: icons::render_harness_icon_sized(&session.agent, 15.0, &p),
            title: &session.title,
            project: match session.project_name.as_deref().filter(|s| !s.is_empty()) {
                Some(name) => format!("{name} · {}", session.machine_name),
                None => session.machine_name.clone(),
            },
            subtitle: session_prompt(session),
            action: "Open".to_owned(),
            target: PopoverAction::Session {
                machine_id: session.machine_id.clone(),
                session_id: session.id.clone(),
            },
        },
        NotificationItem::Notice(notice) => Row {
            id: format!("notification-forge-{}", notice.id),
            icon: render_notice_kind_glyph(notice.kind, &p),
            title: &notice.title,
            project: notice.project_name.clone(),
            subtitle: &notice.subtitle,
            action: notice_button_spec(notice).0,
            target: linked_session(notice).map_or(
                PopoverAction::Home,
                |(machine_id, session_id)| PopoverAction::Session {
                    machine_id: machine_id.to_owned(),
                    session_id: session_id.to_owned(),
                },
            ),
        },
    };
    let mut text = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .text_size(px(11.5))
        .text_color(p.muted)
        .child(
            div()
                .truncate()
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.fg)
                .child(item.title.to_owned()),
        );
    if !item.project.is_empty() {
        text = text.child(div().truncate().child(item.project));
    }
    if !item.subtitle.is_empty() {
        text = text.child(div().truncate().child(item.subtitle.replace('\n', " ")));
    }
    row(10.0)
        .id(gpui_kit::SharedString::from(item.id))
        .px(px(14.0))
        .py(px(9.0))
        .border_b_1()
        .border_color(p.border)
        .cursor_pointer()
        .hover(move |s| s.bg(p.hover))
        .on_click(move |_, window, cx| {
            dispatch(item.target.clone(), window, cx);
        })
        .child(
            div()
                .size(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(p.warn),
        )
        .child(item.icon)
        .child(text)
        .child(tag(item.action, p).max_w(px(112.0)))
        .into_any_element()
}

pub(crate) fn notice_button_spec(notice: &ForgeNotice) -> (String, bool) {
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

pub(crate) fn render_notice_kind_glyph(kind: ForgeNoticeKind, palette: &BeepPalette) -> AnyElement {
    match kind {
        ForgeNoticeKind::PullRequest => {
            icons::render_glyph(icons::UiGlyph::PullRequest, 13.0, palette.muted)
        }
        ForgeNoticeKind::Approval => icons::render_glyph(icons::UiGlyph::Bell, 13.0, palette.muted),
        ForgeNoticeKind::Issue => div()
            .w(px(13.0))
            .h(px(13.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(9.5))
                    .h(px(9.5))
                    .rounded_full()
                    .border_1()
                    .border_color(palette.muted)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().w(px(2.5)).h(px(2.5)).rounded_full().bg(palette.muted)),
            )
            .into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_time_compares_unix_milliseconds_with_current_seconds() {
        let now = 1_800_000_000;
        let reset = |seconds: i64| format_resets_in((1_800_000_000 + seconds) * 1000, now);
        assert_eq!(reset(-1), "resets soon");
        assert_eq!(reset(59), "resets soon");
        assert_eq!(reset(60), "resets in 1m");
        assert_eq!(reset(8040), "resets in 2h 14m");
        assert_eq!(reset(90000), "resets in 1d 1h");
    }

    #[test]
    fn switching_tabs_selects_each_period_without_changing_totals() {
        let mut usage = UsageSnapshot::default();
        usage.today.tokens = 501;
        usage.week.tokens = 1_200;
        usage.month.tokens = 24_400_000;
        let selected = |tab: UsagePeriodTab| tokens(tab.period(&usage).tokens);
        assert_eq!(selected(UsagePeriodTab::default()), "501");
        assert_eq!(selected(UsagePeriodTab::Week), "1.2K");
        assert_eq!(selected(UsagePeriodTab::Month), "24.4M");
        assert_eq!(selected(UsagePeriodTab::Today), "501");
    }

    #[test]
    fn notification_items_deduplicate_by_notice_and_machine_session_pair() {
        let mut sessions = vec![SessionRow {
            id: "s1".into(),
            machine_id: "m1".into(),
            machine_name: "build-box".into(),
            project_id: Some("p1".into()),
            project_name: Some("active-org/api".into()),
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
                id: "n-approval".into(),
                kind: ForgeNoticeKind::Approval,
                title: "Approval needed".into(),
                project_name: "active-org/api".into(),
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
                id: "n-pr".into(),
                kind: ForgeNoticeKind::PullRequest,
                title: "Review requested".into(),
                project_name: "active-org/api".into(),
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
            machine_id: "m2".into(),
            ..sessions[0].clone()
        });
        sessions.push(sessions[1].clone());
        sessions.push(SessionRow {
            id: "s2".into(),
            status: RowStatus::Failed,
            ..sessions[0].clone()
        });
        let items = notification_items(&sessions, &notices);
        assert!(
            matches!(items.as_slice(), [NotificationItem::Notice(a), NotificationItem::Notice(b), NotificationItem::Session(row)] if a.id == "n-approval" && b.id == "n-pr" && row.machine_id == "m2")
        );
    }
}
