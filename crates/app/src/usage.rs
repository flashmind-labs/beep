//! Converts `beep_proto::SpendReport` plan windows, provider credit balances, and daily spend
//! into UI-ready [`UsageSnapshot`] pills for the Beep top usage bar.

use crate::state::{UsagePill, UsageSnapshot, UsageTone};
use beep_proto::{CreditUnit, PlanLimits, PlanWindow, ProviderCredits, SpendReport};
use std::{fs, path::Path};

/// Loads a cached `usage.msgpack` file written by `beep_fleet::Session` if present on disk.
pub fn load_cached_usage_file(path: &Path) -> Option<UsageSnapshot> {
    let bytes = fs::read(path).ok()?;
    let report: SpendReport = rmp_serde::from_slice(&bytes).ok()?;
    let snapshot = snapshot_from_spend(&report);
    (!snapshot.pills.is_empty() || snapshot.today_cost_usd.is_some()).then_some(snapshot)
}

/// Maps a fleet [`SpendReport`] into top-bar [`UsagePill`] items and today's USD spend.
pub fn snapshot_from_spend(report: &SpendReport) -> UsageSnapshot {
    let mut pills = Vec::new();

    for plan in &report.limits {
        if let Some(pill) = plan_window_pill(plan) {
            pills.push(pill);
        }
        for (idx, credit) in plan.credits.iter().enumerate() {
            if let Some(pill) = credit_pill(plan, idx, credit) {
                pills.push(pill);
            }
        }
    }

    let has_activity = !pills.is_empty()
        || report.today.cost_usd > 0.0
        || report.week.cost_usd > 0.0
        || report.month.cost_usd > 0.0
        || report.today.metered_tokens > 0
        || report.today.subscription_tokens > 0;

    let today_cost_usd = has_activity.then_some(report.today.cost_usd);

    if has_activity {
        pills.push(UsagePill {
            id: "today-spend".to_owned(),
            label: "Today".to_owned(),
            value: format!("${:.2} today", report.today.cost_usd),
            detail: Some(format!(
                "Week ${:.2} · Month ${:.2}",
                report.week.cost_usd, report.month.cost_usd
            )),
            percent: None,
            tone: UsageTone::Normal,
        });
    }

    UsageSnapshot {
        pills,
        today_cost_usd,
    }
}

fn plan_window_pill(plan: &PlanLimits) -> Option<UsagePill> {
    let primary = select_primary_window(&plan.windows)?;
    let clamped = primary.used_percent.clamp(0.0, 100.0).round() as u8;
    let tone = tone_for_percent(clamped);

    let agent_slug = plan.agent.as_ref();
    let base_label = friendly_agent_label(agent_slug);
    let (id, label) = match plan.account.as_ref() {
        Some(account) if !account.as_ref().trim().is_empty() => (
            format!("plan:{agent_slug}:{}", account.as_ref().trim()),
            format!("{base_label} ({})", account.as_ref().trim()),
        ),
        _ => (format!("plan:{agent_slug}"), base_label),
    };

    let mut details = Vec::new();
    if let Some(tier) = plan
        .plan
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        details.push(tier.to_owned());
    }
    details.push(window_duration_label(primary.minutes));
    if !plan.machine_name.trim().is_empty() {
        details.push(plan.machine_name.clone());
    }

    Some(UsagePill {
        id,
        label,
        value: format!("{clamped}%"),
        detail: (!details.is_empty()).then(|| details.join(" · ")),
        percent: Some(clamped),
        tone,
    })
}

fn select_primary_window(windows: &[PlanWindow]) -> Option<&PlanWindow> {
    windows
        .iter()
        .filter(|w| w.scope.is_none())
        .min_by_key(|w| w.minutes)
        .or_else(|| windows.first())
}

fn credit_pill(plan: &PlanLimits, idx: usize, credit: &ProviderCredits) -> Option<UsagePill> {
    let raw_remaining = credit.remaining.as_deref()?.trim();
    if raw_remaining.is_empty() {
        return None;
    }

    let parsed = raw_remaining.parse::<f64>().ok();
    let (value, tone) = match (credit.unit, parsed) {
        (CreditUnit::Usd, Some(amount)) => {
            let formatted = if amount.abs() >= 100.0 {
                format!("${:.0} left", amount.round())
            } else {
                format!("${amount:.2} left")
            };
            let tone = if amount <= 10.0 {
                UsageTone::Err
            } else if amount <= 50.0 {
                UsageTone::Warn
            } else {
                UsageTone::Ok
            };
            (formatted, tone)
        }
        (CreditUnit::Credits | CreditUnit::Unknown, Some(amount)) => {
            let formatted = if amount.abs() >= 1_000_000.0 {
                format!("{:.1}M left", amount / 1_000_000.0)
            } else if amount.abs() >= 1_000.0 {
                format!("{:.1}K left", amount / 1_000.0)
            } else {
                format!("{:.0} left", amount.round())
            };
            let tone = if amount <= 0.0 {
                UsageTone::Err
            } else {
                UsageTone::Normal
            };
            (formatted, tone)
        }
        (CreditUnit::Usd, None) => (format!("${raw_remaining} left"), UsageTone::Normal),
        (_, None) => (format!("{raw_remaining} left"), UsageTone::Normal),
    };

    let provider = credit.provider.trim();
    let label = if provider.is_empty() {
        friendly_agent_label(plan.agent.as_ref())
    } else {
        provider.to_owned()
    };

    let mut detail_parts = Vec::new();
    if let Some(total) = credit
        .total
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        match credit.unit {
            CreditUnit::Usd => detail_parts.push(format!("of ${total}")),
            _ => detail_parts.push(format!("of {total}")),
        }
    }
    if let Some(resets) = credit
        .resets
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        detail_parts.push(format!("resets {resets}"));
    }

    Some(UsagePill {
        id: format!(
            "credit:{}:{idx}:{}",
            plan.agent.as_ref(),
            label.to_ascii_lowercase()
        ),
        label,
        value,
        detail: (!detail_parts.is_empty()).then(|| detail_parts.join(" · ")),
        percent: None,
        tone,
    })
}

pub fn tone_for_percent(percent: u8) -> UsageTone {
    if percent >= 90 {
        UsageTone::Err
    } else if percent >= 70 {
        UsageTone::Warn
    } else {
        UsageTone::Normal
    }
}

pub fn friendly_agent_label(slug: &str) -> String {
    match slug.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => "Claude".to_owned(),
        "codex" => "Codex".to_owned(),
        "gemini" | "agy" | "antigravity" => "Gemini".to_owned(),
        "flsh" => "Flsh".to_owned(),
        "hermes" => "Hermes".to_owned(),
        "pi" => "Pi".to_owned(),
        "opencode" => "OpenCode".to_owned(),
        "" => "Agent".to_owned(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
                None => "Agent".to_owned(),
            }
        }
    }
}

fn window_duration_label(minutes: u32) -> String {
    if minutes >= 10_080 && minutes.is_multiple_of(10_080) {
        let weeks = minutes / 10_080;
        if weeks == 1 {
            "7d window".to_owned()
        } else {
            format!("{weeks}w window")
        }
    } else if minutes >= 1_440 && minutes.is_multiple_of(1_440) {
        format!("{}d window", minutes / 1_440)
    } else if minutes >= 60 && minutes.is_multiple_of(60) {
        format!("{}h window", minutes / 60)
    } else {
        format!("{minutes}m window")
    }
}

#[cfg(test)]
#[path = "tests/usage.rs"]
mod tests;
