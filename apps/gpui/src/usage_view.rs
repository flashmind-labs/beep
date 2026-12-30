//! Settings -> Usage page: SQLite hourly spend across machines, past periods, zoom,
//! project/harness/model breakdown, and plan limits.

use crate::{
    icons::{self, UiGlyph},
    theme::{BeepPalette, RADIUS_SM, RADIUS_XS, chrome_font, mono_font, sans_font},
};
use anyhow::anyhow;
use beep_controller::{
    ControllerHandle, UsagePeriodDetail, UsageSpendCell,
    usage::{agent_label, token_count},
};
use chrono::{Days, Local, NaiveDate};
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px, relative,
};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum UsagePageTab {
    #[default]
    Usage,
    Limits,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum UsageSpan {
    #[default]
    Day,
    Week,
    Month,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum UsageSplit {
    #[default]
    Project,
    Harness,
    Model,
}

pub(crate) struct UsagePageView {
    controller: ControllerHandle,
    tab: UsagePageTab,
    span: UsageSpan,
    back: u32,
    split: UsageSplit,
    /// Inclusive local hour offset range `(start, end)` within the loaded period.
    zoom: Option<(u32, u32)>,
    loading: bool,
    period: Option<UsagePeriodDetail>,
    loaded_range: Option<(NaiveDate, NaiveDate)>,
    error: Option<String>,
}

impl UsagePageView {
    pub(crate) fn new(
        controller: ControllerHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self {
            controller,
            tab: UsagePageTab::Usage,
            span: UsageSpan::Week,
            back: 0,
            split: UsageSplit::Project,
            zoom: None,
            loading: false,
            period: None,
            loaded_range: None,
            error: None,
        };
        view.load_period(window, cx);
        view
    }

    fn current_range(&self) -> (NaiveDate, NaiveDate) {
        span_days(self.span, self.back, Local::now().date_naive())
    }

    fn load_period(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (first, last) = self.current_range();
        self.loading = true;
        self.error = None;
        let rx = self.controller.usage_period(first, last);
        cx.notify();
        cx.spawn_in(window, async move |weak, cx| {
            let result = rx
                .await
                .unwrap_or_else(|_| Err(anyhow!("Could not read usage for this period.")));
            let _ = weak.update(cx, |this, cx| {
                if this.current_range() != (first, last) {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(detail) => {
                        this.period = Some(detail);
                        this.loaded_range = Some((first, last));
                        this.error = None;
                    }
                    Err(err) => {
                        this.error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_span(&mut self, span: UsageSpan, window: &mut Window, cx: &mut Context<Self>) {
        if self.span == span && self.back == 0 && self.zoom.is_none() {
            return;
        }
        self.span = span;
        self.back = 0;
        self.zoom = None;
        self.load_period(window, cx);
    }

    fn step_back(&mut self, back: u32, window: &mut Window, cx: &mut Context<Self>) {
        if self.back == back {
            return;
        }
        self.back = back;
        self.zoom = None;
        self.load_period(window, cx);
    }
}

fn span_days(span: UsageSpan, back: u32, today: NaiveDate) -> (NaiveDate, NaiveDate) {
    let step = match span {
        UsageSpan::Day => 1u64,
        UsageSpan::Week => 7u64,
        UsageSpan::Month => 30u64,
    };
    let end_offset = u64::from(back).saturating_mul(step);
    let last = today
        .checked_sub_days(Days::new(end_offset))
        .unwrap_or(today);
    let first = last
        .checked_sub_days(Days::new(step.saturating_sub(1)))
        .unwrap_or(last);
    (first, last)
}

fn total_hours(first: NaiveDate, last: NaiveDate) -> u32 {
    let days = (last - first).num_days().max(0) as u32 + 1;
    days.saturating_mul(24)
}

fn format_range_label(span: UsageSpan, back: u32, first: NaiveDate, last: NaiveDate) -> String {
    if back == 0 {
        return match span {
            UsageSpan::Day => "Today".to_owned(),
            UsageSpan::Week => "Last 7 days".to_owned(),
            UsageSpan::Month => "Last 30 days".to_owned(),
        };
    }
    if first == last {
        first.format("%b %-d, %Y").to_string()
    } else {
        format!("{} - {}", first.format("%b %-d"), last.format("%b %-d"))
    }
}

fn format_zoom_label(first: NaiveDate, start: u32, end: u32) -> String {
    let day = first
        .checked_add_days(Days::new(u64::from(start / 24)))
        .unwrap_or(first);
    let h0 = start % 24;
    let h1 = (end % 24).saturating_add(1);
    format!("{} {:02}:00-{:02}:00", day.format("%b %-d"), h0, h1)
}

struct ShareRow {
    label: String,
    cost_usd: f64,
    tokens: u64,
    subscription: bool,
}

fn cell_totals_in(cell: &UsageSpendCell, zoom: Option<(u32, u32)>) -> (f64, u64) {
    let Some((start, end)) = zoom else {
        return (cell.cost_usd, cell.tokens);
    };
    if cell.hours.is_empty() {
        return (0.0, 0);
    }
    let mut cost = 0.0;
    let mut tokens = 0u64;
    for hour in &cell.hours {
        if hour.at >= start && hour.at <= end {
            cost += hour.cost_usd;
            tokens = tokens.saturating_add(hour.tokens);
        }
    }
    (cost, tokens)
}

fn aggregate_shares(
    cells: &[UsageSpendCell],
    split: UsageSplit,
    zoom: Option<(u32, u32)>,
) -> Vec<ShareRow> {
    let mut map: BTreeMap<String, (f64, u64, bool)> = BTreeMap::new();
    for cell in cells {
        let (cost, tokens) = cell_totals_in(cell, zoom);
        if cost <= 0.0 && tokens == 0 {
            continue;
        }
        let key = match split {
            UsageSplit::Project => cell
                .project
                .clone()
                .unwrap_or_else(|| "Other folders".to_owned()),
            UsageSplit::Harness => agent_label(&cell.agent),
            UsageSplit::Model => cell.model.clone(),
        };
        let entry = map.entry(key).or_insert((0.0, 0, true));
        entry.0 += cost;
        entry.1 = entry.1.saturating_add(tokens);
        entry.2 &= cell.subscription;
    }

    let mut rows: Vec<ShareRow> = map
        .into_iter()
        .map(|(label, (cost_usd, tokens, subscription))| ShareRow {
            label,
            cost_usd,
            tokens,
            subscription,
        })
        .collect();
    rows.sort_by(|a, b| {
        b.cost_usd
            .total_cmp(&a.cost_usd)
            .then_with(|| b.tokens.cmp(&a.tokens))
            .then_with(|| a.label.cmp(&b.label))
    });
    rows
}

struct ChartBar {
    label: String,
    start_hour: u32,
    end_hour: u32,
    cost_usd: f64,
    tokens: u64,
}

fn build_chart_bars(
    cells: &[UsageSpendCell],
    first: NaiveDate,
    last: NaiveDate,
    zoom: Option<(u32, u32)>,
) -> Vec<ChartBar> {
    let hours_total = total_hours(first, last);
    let (range_start, range_end) = zoom.unwrap_or((0, hours_total.saturating_sub(1)));
    let span_hours = range_end.saturating_sub(range_start) + 1;
    let bucket_hours: u32 = if span_hours <= 24 {
        1
    } else if span_hours <= 72 {
        3
    } else {
        24
    };
    let count = span_hours.div_ceil(bucket_hours) as usize;
    let mut bars: Vec<ChartBar> = (0..count)
        .map(|idx| {
            let start_hour = range_start + (idx as u32) * bucket_hours;
            let end_hour = (start_hour + bucket_hours - 1).min(range_end);
            let label = if bucket_hours >= 24 {
                first
                    .checked_add_days(Days::new(u64::from(start_hour / 24)))
                    .map(|d| d.format("%-m/%-d").to_string())
                    .unwrap_or_default()
            } else {
                format!("{:02}h", start_hour % 24)
            };
            ChartBar {
                label,
                start_hour,
                end_hour,
                cost_usd: 0.0,
                tokens: 0,
            }
        })
        .collect();

    for cell in cells {
        for hour in &cell.hours {
            if hour.at < range_start || hour.at > range_end {
                continue;
            }
            let idx = ((hour.at - range_start) / bucket_hours) as usize;
            if let Some(bar) = bars.get_mut(idx) {
                bar.cost_usd += hour.cost_usd;
                bar.tokens = bar.tokens.saturating_add(hour.tokens);
            }
        }
    }
    bars
}

impl Render for UsagePageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let (first, last) = self.current_range();
        let active_zoom = if self.loaded_range == Some((first, last)) {
            self.zoom
        } else {
            None
        };

        let tabs = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        Button::new("usage-tab-usage")
                            .xsmall()
                            .map(|b| {
                                if self.tab == UsagePageTab::Usage {
                                    b.primary()
                                } else {
                                    b.outline()
                                }
                            })
                            .label("Usage")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.tab = UsagePageTab::Usage;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("usage-tab-limits")
                            .xsmall()
                            .map(|b| {
                                if self.tab == UsagePageTab::Limits {
                                    b.primary()
                                } else {
                                    b.outline()
                                }
                            })
                            .label("Limits")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.tab = UsagePageTab::Limits;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                Button::new("usage-refresh")
                    .ghost()
                    .xsmall()
                    .label("Refresh")
                    .disabled(self.loading)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.controller.refresh_usage();
                        this.load_period(window, cx);
                    })),
            );

        let body: AnyElement = match self.tab {
            UsagePageTab::Limits => self.render_limits(&palette),
            UsagePageTab::Usage => {
                self.render_usage(first, last, active_zoom, &palette, window, cx)
            }
        };

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .font_family(sans_font())
            .child(tabs)
            .child(body)
    }
}

impl UsagePageView {
    fn render_usage(
        &self,
        first: NaiveDate,
        last: NaiveDate,
        zoom: Option<(u32, u32)>,
        palette: &BeepPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let range_label = format_range_label(self.span, self.back, first, last);
        let controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .children(
                        [
                            (UsageSpan::Day, "Day"),
                            (UsageSpan::Week, "Week"),
                            (UsageSpan::Month, "Month"),
                        ]
                        .into_iter()
                        .map(|(span, label)| {
                            Button::new(SharedString::from(format!("usage-span-{label}")))
                                .xsmall()
                                .map(|b| {
                                    if self.span == span {
                                        b.primary()
                                    } else {
                                        b.outline()
                                    }
                                })
                                .label(label)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.set_span(span, window, cx);
                                }))
                        }),
                    )
                    .child(
                        Button::new("usage-prev-period")
                            .ghost()
                            .xsmall()
                            .label("<")
                            .on_click(cx.listener(|this, _, window, cx| {
                                let next = this.back.saturating_add(1);
                                this.step_back(next, window, cx);
                            })),
                    )
                    .child(
                        Button::new("usage-next-period")
                            .ghost()
                            .xsmall()
                            .label(">")
                            .disabled(self.back == 0)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let next = this.back.saturating_sub(1);
                                this.step_back(next, window, cx);
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.fg)
                            .child(range_label),
                    )
                    .when_some(zoom, |row, (start, end)| {
                        row.child(
                            Button::new("usage-reset-zoom")
                                .outline()
                                .xsmall()
                                .label(format!("{} ×", format_zoom_label(first, start, end)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.zoom = None;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(
                div().flex().items_center().gap(px(4.0)).children(
                    [
                        (UsageSplit::Project, "Project"),
                        (UsageSplit::Harness, "Harness"),
                        (UsageSplit::Model, "Model"),
                    ]
                    .into_iter()
                    .map(|(split, label)| {
                        Button::new(SharedString::from(format!("usage-split-{label}")))
                            .xsmall()
                            .map(|b| {
                                if self.split == split {
                                    b.primary()
                                } else {
                                    b.outline()
                                }
                            })
                            .label(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.split = split;
                                cx.notify();
                            }))
                    }),
                ),
            );

        let Some(period) = &self.period else {
            let text = if let Some(err) = &self.error {
                format!("Could not read usage: {err}")
            } else {
                "Reading usage…".to_owned()
            };
            return div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(controls)
                .child(
                    div()
                        .rounded(px(RADIUS_SM))
                        .border_1()
                        .border_color(palette.border)
                        .p(px(16.0))
                        .text_size(px(13.0))
                        .text_color(if self.error.is_some() {
                            palette.err
                        } else {
                            palette.dim
                        })
                        .child(text),
                )
                .into_any_element();
        };

        let shares = aggregate_shares(&period.cells, self.split, zoom);
        let total_cost: f64 = shares.iter().map(|s| s.cost_usd).sum();
        let total_tokens: u64 = shares.iter().map(|s| s.tokens).sum();
        let bars = build_chart_bars(&period.cells, first, last, zoom);
        let max_cost = bars.iter().map(|b| b.cost_usd).fold(0.0f64, f64::max);
        let max_tokens = bars.iter().map(|b| b.tokens).max().unwrap_or(0);
        let use_cost_scale = max_cost > 0.0;

        let summary_strip = div()
            .rounded(px(RADIUS_SM))
            .border_1()
            .border_color(palette.border)
            .p(px(12.0))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .font_family(chrome_font())
                            .text_size(px(11.0))
                            .text_color(palette.dim)
                            .child("Period spend"),
                    )
                    .child(
                        div()
                            .font_family(mono_font())
                            .text_size(px(18.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.fg)
                            .child(format!("${total_cost:.2}")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(2.0))
                    .child(
                        div()
                            .font_family(chrome_font())
                            .text_size(px(11.0))
                            .text_color(palette.dim)
                            .child("Total tokens"),
                    )
                    .child(
                        div()
                            .font_family(mono_font())
                            .text_size(px(15.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.muted)
                            .child(token_count(total_tokens)),
                    ),
            );

        let bar_count = bars.len().max(1);
        let label_step = (bar_count / 8).max(1);
        let chart = div()
            .rounded(px(RADIUS_SM))
            .border_1()
            .border_color(palette.border)
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_family(chrome_font())
                            .text_size(px(11.0))
                            .text_color(palette.dim)
                            .child(if zoom.is_some() {
                                "Hourly usage (zoomed)"
                            } else {
                                "Usage over time (click a bar to zoom)"
                            }),
                    )
                    .when(self.loading, |row| {
                        row.child(
                            div()
                                .text_size(px(11.0))
                                .text_color(palette.dim)
                                .child("Updating…"),
                        )
                    }),
            )
            .child(
                div()
                    .h(px(120.0))
                    .w_full()
                    .flex()
                    .items_end()
                    .gap(px(3.0))
                    .children(bars.iter().enumerate().map(|(idx, bar)| {
                        let ratio = if use_cost_scale && max_cost > 0.0 {
                            (bar.cost_usd / max_cost).clamp(0.0, 1.0)
                        } else if max_tokens > 0 {
                            (bar.tokens as f64 / max_tokens as f64).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        let height = if ratio > 0.0 {
                            (ratio * 100.0).max(4.0) as f32
                        } else {
                            2.0
                        };
                        let z_start = bar.start_hour;
                        let z_end = if bar.end_hour > bar.start_hour {
                            bar.end_hour
                        } else {
                            bar.start_hour
                                .saturating_add(5)
                                .min(total_hours(first, last).saturating_sub(1))
                        };
                        let show_label = idx % label_step == 0 || idx + 1 == bar_count;
                        div()
                            .id(SharedString::from(format!("usage-bar-{idx}")))
                            .flex_1()
                            .min_w(px(4.0))
                            .h_full()
                            .flex()
                            .flex_col()
                            .justify_end()
                            .items_center()
                            .gap(px(4.0))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.zoom = Some((z_start, z_end));
                                cx.notify();
                            }))
                            .child(div().w_full().h(px(height)).rounded(px(RADIUS_XS)).bg(
                                if ratio > 0.0 {
                                    palette.accent
                                } else {
                                    palette.border
                                },
                            ))
                            .child(
                                div()
                                    .h(px(12.0))
                                    .font_family(mono_font())
                                    .text_size(px(9.5))
                                    .text_color(palette.dim)
                                    .child(if show_label {
                                        bar.label.clone()
                                    } else {
                                        String::new()
                                    }),
                            )
                    })),
            );

        let max_share = shares
            .iter()
            .map(|s| {
                if total_cost > 0.0 {
                    s.cost_usd
                } else {
                    s.tokens as f64
                }
            })
            .fold(0.0f64, f64::max);

        let table = div()
            .rounded(px(RADIUS_SM))
            .border_1()
            .border_color(palette.border)
            .flex()
            .flex_col()
            .children(if shares.is_empty() {
                vec![
                    div()
                        .p(px(14.0))
                        .text_size(px(12.5))
                        .text_color(palette.dim)
                        .child("No recorded usage in this range.")
                        .into_any_element(),
                ]
            } else {
                shares
                    .iter()
                    .enumerate()
                    .map(|(idx, row)| {
                        let frac = if max_share > 0.0 {
                            let v = if total_cost > 0.0 {
                                row.cost_usd
                            } else {
                                row.tokens as f64
                            };
                            (v / max_share).clamp(0.0, 1.0) as f32
                        } else {
                            0.0
                        };
                        div()
                            .px(px(12.0))
                            .py(px(8.0))
                            .when(idx > 0, |d| d.border_t_1().border_color(palette.border))
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(12.5))
                                            .text_color(palette.fg)
                                            .child(row.label.clone()),
                                    )
                                    .child(
                                        div()
                                            .font_family(mono_font())
                                            .text_size(px(12.0))
                                            .text_color(palette.muted)
                                            .child(format!(
                                                "{}${:.2} · {}",
                                                if row.subscription && row.cost_usd > 0.0 {
                                                    "~"
                                                } else {
                                                    ""
                                                },
                                                row.cost_usd,
                                                token_count(row.tokens),
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .h(px(4.0))
                                    .w_full()
                                    .rounded_full()
                                    .bg(palette.border)
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(frac))
                                            .rounded_full()
                                            .bg(palette.accent),
                                    ),
                            )
                            .into_any_element()
                    })
                    .collect()
            });

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(controls)
            .child(summary_strip)
            .child(chart)
            .child(table)
            .into_any_element()
    }

    fn render_limits(&self, palette: &BeepPalette) -> AnyElement {
        let usage = self.controller.usage_arc();
        let mut cards: Vec<AnyElement> = Vec::new();

        for plan in &usage.plans {
            let mut card = div()
                .rounded(px(RADIUS_SM))
                .border_1()
                .border_color(palette.border)
                .p(px(12.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(palette.fg)
                                .child(if plan.agent_label.is_empty() {
                                    plan.agent.clone()
                                } else {
                                    plan.agent_label.clone()
                                }),
                        )
                        .when_some(
                            plan.plan_display.clone().or_else(|| plan.plan.clone()),
                            |row, label| {
                                row.child(
                                    div()
                                        .font_family(chrome_font())
                                        .text_size(px(11.0))
                                        .text_color(palette.dim)
                                        .child(label),
                                )
                            },
                        ),
                );

            for win in &plan.windows {
                let pct = (win.used_percent / 100.0) as f32;
                card = card.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(px(12.0))
                                .child(div().text_color(palette.muted).child(win.label.clone()))
                                .child(
                                    div().font_family(mono_font()).text_color(palette.fg).child(
                                        match &win.reset_label {
                                            Some(reset) => {
                                                format!("{}% · {}", win.used_pct, reset)
                                            }
                                            None => format!("{}%", win.used_pct),
                                        },
                                    ),
                                ),
                        )
                        .child(
                            div()
                                .h(px(5.0))
                                .w_full()
                                .rounded_full()
                                .bg(palette.border)
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(pct.clamp(0.0, 1.0)))
                                        .rounded_full()
                                        .bg(if win.used_percent >= 85.0 {
                                            palette.warn
                                        } else {
                                            palette.accent
                                        }),
                                ),
                        ),
                );
            }
            cards.push(card.into_any_element());
        }

        for credit in &usage.credits {
            cards.push(
                div()
                    .rounded(px(RADIUS_SM))
                    .border_1()
                    .border_color(palette.border)
                    .p(px(12.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(icons::render_glyph(UiGlyph::Key, 12.0, palette.dim))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(palette.fg)
                                    .child(credit.display_name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .font_family(mono_font())
                            .text_size(px(12.5))
                            .text_color(palette.muted)
                            .child(credit.value_label.clone()),
                    )
                    .into_any_element(),
            );
        }

        if cards.is_empty() {
            cards.push(
                div()
                    .rounded(px(RADIUS_SM))
                    .border_1()
                    .border_color(palette.border)
                    .p(px(16.0))
                    .text_size(px(12.5))
                    .text_color(palette.dim)
                    .child("No plan limits or provider balances reported yet.")
                    .into_any_element(),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .children(cards)
            .into_any_element()
    }
}
