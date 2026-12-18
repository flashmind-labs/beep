//! Plan windows, provider balances and spend for the usage bar and popover.

use crate::{
    state::{
        UsageCreditDetail, UsageHarnessSpend, UsagePeriodDetail, UsagePill, UsagePlanDetail,
        UsageSnapshot, UsageTone, UsageWindowDetail,
    },
    transcript::system_time_ms,
};
use beep_proto::{
    CreditScope, CreditUnit, PlanLimits, PlanWindow, ProviderCredits, SpendPeriod, SpendReport,
};
use chrono::DateTime;
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;
use std::{fs, path::Path, time::Duration};

const FIVE_HOURS: u32 = 300;

/// Loads the last report written by the fleet session.
pub fn load_cached_usage_file(path: &Path) -> Option<UsageSnapshot> {
    let report = beep_proto::lenient::from_slice(&fs::read(path).ok()?).ok()?;
    let snapshot = snapshot_from_spend(&report);
    (snapshot != UsageSnapshot::default()).then_some(snapshot)
}

pub fn snapshot_from_spend(report: &SpendReport) -> UsageSnapshot {
    let mut pills = Vec::new();
    let mut plans = Vec::new();
    let mut credits = Vec::new();

    for plan in &report.limits {
        if !plan.windows.is_empty() || !plan.credits.is_empty() {
            plans.push(UsagePlanDetail::from(plan));
            plan_pills(plan, &mut pills);
        }
    }

    let has_plans = !pills.is_empty();
    for plan in &report.limits {
        for credit in &plan.credits {
            let row = credit_detail(credit, plan.agent.as_ref());
            if credit.remaining.is_some() {
                pills.push(credit_pill(&row, &credits));
            }
            credits.push(row);
        }
    }

    let today = UsagePeriodDetail::from(&report.today);
    let week = UsagePeriodDetail::from(&report.week);
    let month = UsagePeriodDetail::from(&report.month);

    if today.cost_usd > 0.0 || (!has_plans && today.tokens > 0) {
        let amount = if today.cost_usd > 0.0 {
            format!("${:.2}", today.cost_usd)
        } else {
            token_count(today.tokens)
        };
        pills.push(UsagePill {
            id: "today-spend".to_owned(),
            label: "Today".to_owned(),
            value: format!("{amount} today"),
            detail: Some(format!(
                "Week ${:.2} · Month ${:.2}",
                week.cost_usd, month.cost_usd
            )),
            percent: None,
            tone: UsageTone::Normal,
        });
    }

    UsageSnapshot {
        // Older clients render this value as a fallback whenever the strip is empty.
        today_cost_usd: (!pills.is_empty()).then_some(today.cost_usd),
        pills,
        plans,
        credits,
        today,
        week,
        month,
    }
}

fn clean_cost(cost: f64) -> f64 {
    if !cost.is_finite() || cost.abs() < 0.005 {
        0.0
    } else {
        cost
    }
}

fn token_count(tokens: u64) -> String {
    let (divisor, suffix) = match tokens {
        999_950_000_000.. => (1e12, "T"),
        999_950_000.. => (1e9, "B"),
        100_000.. => (1e6, "M"),
        1_000.. => return format!("{}K", (tokens + 500) / 1_000),
        _ => return tokens.to_string(),
    };
    let number = format!("{:.1}", tokens as f64 / divisor);
    format!("{}{suffix}", number.trim_end_matches(".0"))
}

impl From<&SpendPeriod> for UsagePeriodDetail {
    fn from(period: &SpendPeriod) -> Self {
        Self {
            cost_usd: clean_cost(period.cost_usd),
            tokens: period
                .metered_tokens
                .saturating_add(period.subscription_tokens),
            harnesses: period
                .harnesses
                .iter()
                .map(|bill| UsageHarnessSpend {
                    agent: bill.agent.to_string(),
                    cost_usd: bill.cost_usd.map(clean_cost),
                    tokens: bill.tokens,
                    subscription: bill.subscription,
                })
                .collect(),
        }
    }
}

impl From<&PlanLimits> for UsagePlanDetail {
    fn from(plan: &PlanLimits) -> Self {
        Self {
            agent: plan.agent.to_string(),
            account: plan.account.as_ref().map(ToString::to_string),
            plan: plan.plan.clone(),
            machine_name: plan.machine_name.clone(),
            as_of: system_time_ms(plan.as_of),
            windows: plan
                .windows
                .iter()
                .map(|w| UsageWindowDetail {
                    minutes: w.minutes,
                    used_percent: if w.used_percent.is_finite() {
                        w.used_percent
                    } else {
                        0.0
                    },
                    resets_at: w.resets_at.map(system_time_ms),
                    scope: w.scope.clone(),
                })
                .collect(),
        }
    }
}

fn window_used(window: &PlanWindow) -> u8 {
    if window.used_percent.is_finite() {
        window.used_percent.clamp(0.0, 100.0).round() as u8
    } else {
        0
    }
}

#[derive(Default)]
struct Readings<'a> {
    regular: Option<&'a PlanWindow>,
    five_hour: Option<&'a PlanWindow>,
}

impl<'a> Readings<'a> {
    fn add(&mut self, window: &'a PlanWindow) {
        let best = if window.minutes == FIVE_HOURS {
            if !window.used_percent.is_finite() || window.used_percent < 1.0 {
                return;
            }
            &mut self.five_hour
        } else {
            &mut self.regular
        };

        if best.is_none_or(|held| window_used(window) > window_used(held)) {
            *best = Some(window);
        }
    }

    fn pill(&self, plan: &PlanLimits, model: Option<&str>) -> Option<UsagePill> {
        let primary = self.regular.or(self.five_hour)?;
        let percent = window_used(primary);
        let mut id = format!("plan:{}", plan.agent);
        let mut label = friendly_agent_label(plan.agent.as_ref());
        if let Some(model) = model {
            id.push_str(&format!(":scope:{}", slug(model)));
            label = model.to_owned();
        }
        if let Some(account) = &plan.account {
            id.push_str(&format!(":{account}"));
            if model.is_none() {
                label.push_str(&format!(" ({account})"));
            }
        }

        let mut value = if primary.minutes == FIVE_HOURS {
            format!("5h {percent}%")
        } else {
            format!("{percent}%")
        };
        if let (Some(_), Some(five)) = (self.regular, self.five_hour) {
            value.push_str(&format!(" 5h {}%", window_used(five)));
        }

        let duration = window_duration_label(primary.minutes);
        let detail = [
            plan.plan.as_deref().unwrap_or_default(),
            &duration,
            &plan.machine_name,
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");

        Some(UsagePill {
            id,
            label,
            value,
            detail: Some(detail),
            percent: Some(percent),
            tone: tone_for_percent(percent),
        })
    }
}

fn plan_pills(plan: &PlanLimits, pills: &mut Vec<UsagePill>) {
    let scoped_only = plan
        .windows
        .iter()
        .all(|w| w.scope.as_deref().is_some_and(|s| !s.is_empty()));
    let mut primary = Readings::default();
    let mut models: Vec<(&str, Readings)> = Vec::new();

    for window in &plan.windows {
        let Some(scope) = window
            .scope
            .as_deref()
            .filter(|s| !scoped_only && !s.is_empty())
        else {
            primary.add(window);
            continue;
        };
        if let Some((_, readings)) = models.iter_mut().find(|(name, _)| *name == scope) {
            readings.add(window);
        } else {
            let mut readings = Readings::default();
            readings.add(window);
            models.push((scope, readings));
        }
    }

    pills.extend(primary.pill(plan, None));
    for (model, readings) in models {
        if [readings.regular, readings.five_hour]
            .into_iter()
            .flatten()
            .any(|w| window_used(w) > 1)
        {
            pills.extend(readings.pill(plan, Some(model)));
        }
    }
}

fn slug(name: &str) -> String {
    name.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("_")
        .to_lowercase()
}

fn amount(text: Option<&str>) -> Option<f64> {
    text?.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

#[derive(Deserialize)]
pub(crate) struct Subscription {
    pub(crate) tier: Option<String>,
    pub(crate) character_count: u64,
    pub(crate) character_limit: u64,
    pub(crate) next_character_count_reset_unix: Option<i64>,
}

/// Permission failures clear the balance. A transient failure keeps the last reading.
pub(crate) async fn voice_balance(key: &SecretString) -> anyhow::Result<Option<UsageCreditDetail>> {
    let client = beep_proto::https::client()
        .https_only(true)
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(60))
        .build()?;
    let response = client
        .get("https://api.elevenlabs.io/v1/user/subscription")
        .header("xi-api-key", key.expose_secret())
        .send()
        .await?;
    if matches!(response.status().as_u16(), 401 | 403) {
        return Ok(None);
    }

    let bytes = response.error_for_status()?.bytes().await?;
    Ok(Some(serde_json::from_slice::<Subscription>(&bytes)?.into()))
}

impl From<Subscription> for UsageCreditDetail {
    fn from(plan: Subscription) -> Self {
        let left = plan.character_limit.saturating_sub(plan.character_count);
        let percent = if plan.character_limit == 0 {
            0
        } else {
            (plan.character_count as f64 / plan.character_limit as f64 * 100.0)
                .min(100.0)
                .round() as u8
        };
        let mut detail = format!("{left} of {} characters left", plan.character_limit);
        if let Some(tier) = plan.tier {
            detail.push_str(&format!(" · {tier}"));
        }
        if let Some(at) = plan
            .next_character_count_reset_unix
            .and_then(|ts| DateTime::from_timestamp(ts, 0))
        {
            detail.push_str(&format!(" · resets {}", at.format("%b %d, %H:%M UTC")));
        }

        Self {
            provider: "elevenlabs".to_owned(),
            display_name: "ElevenLabs".to_owned(),
            value_label: compact_characters(left),
            suffix_label: "left".to_owned(),
            detail: Some(detail),
            percent_used: Some(percent),
            tone: UsageTone::Normal,
        }
    }
}

impl UsageSnapshot {
    /// Voice is read independently from fleet spend and follows the plan balances.
    pub(crate) fn set_voice_balance(&mut self, balance: Option<UsageCreditDetail>) {
        self.credits.retain(|row| row.provider != "elevenlabs");
        self.pills.retain(|pill| pill.id != "credit:elevenlabs");

        if let Some(row) = balance {
            let at = self
                .pills
                .iter()
                .position(|pill| pill.id == "today-spend")
                .unwrap_or(self.pills.len());
            self.pills.insert(at, credit_pill(&row, &self.credits));
            self.credits.push(row);
        }
    }
}

fn compact_characters(left: u64) -> String {
    if left < 1000 {
        return left.to_string();
    }

    // Round to three significant digits before choosing the unit (999,500 becomes 1M).
    let step = 10_u128.pow(left.ilog10() - 2);
    let rounded = (u128::from(left) + step / 2) / step * step;
    let (scale, suffix) = match rounded {
        1_000_000_000_000.. => (1e12, "T"),
        1_000_000_000.. => (1e9, "B"),
        1_000_000.. => (1e6, "M"),
        _ => (1e3, "K"),
    };

    format!("{}{suffix}", rounded as f64 / scale)
}

/// Keep decimal ties exact. Binary floating point can put 1.005 below the half-cent.
fn rounded_balance(text: &str, cents: bool) -> Option<u128> {
    let unsigned = text.trim_start_matches(['-', '+']);
    let (base, exponent) = match unsigned.split_once(['e', 'E']) {
        Some((base, power)) => (base, power.parse::<i32>().ok()?),
        None => (unsigned, 0),
    };
    let (whole, fraction) = base.split_once('.').unwrap_or((base, ""));
    let digits = format!("{whole}{fraction}").parse::<u128>().ok()?;
    let shift = exponent
        .checked_add(if cents { 2 } else { 0 })?
        .checked_sub(i32::try_from(fraction.len()).ok()?)?;
    let scale = 10_u128.checked_pow(shift.unsigned_abs())?;
    if shift >= 0 {
        return digits.checked_mul(scale);
    }

    Some(digits / scale + u128::from(digits % scale >= scale / 2))
}

fn balance_label(text: Option<&str>, usd: bool, cents: bool) -> String {
    let Some(text) = text.map(str::trim) else {
        return "unavailable".to_owned();
    };
    let prefix = if usd { "$" } else { "" };
    let Some(value) = rounded_balance(text, cents) else {
        return format!("{prefix}{text}");
    };
    let sign = if value != 0 && text.starts_with('-') {
        "-"
    } else {
        ""
    };
    if cents {
        format!("{sign}{prefix}{}.{:02}", value / 100, value % 100)
    } else {
        format!("{sign}{prefix}{value}")
    }
}

fn credit_detail(credit: &ProviderCredits, agent: &str) -> UsageCreditDetail {
    let name = credit.provider.trim();
    let provider = slug(if name.is_empty() { agent } else { name });
    let display_name = match provider.as_str() {
        "openrouter" => "OpenRouter".to_owned(),
        "ai_credits" => "AI Credits".to_owned(),
        "elevenlabs" => "ElevenLabs".to_owned(),
        "meshy" => "Meshy".to_owned(),
        _ if name.is_empty() => friendly_agent_label(agent),
        _ => name.to_owned(),
    };

    let usd = credit.unit == CreditUnit::Usd;
    let remaining = amount(credit.remaining.as_deref());
    let total = amount(credit.total.as_deref());
    let used = amount(credit.used.as_deref());
    let percent_used = total
        .filter(|&t| t > 0.0)
        .zip(used.or_else(|| Some(total? - remaining?)))
        .map(|(t, u)| (u / t * 100.0).clamp(0.0, 100.0).round() as u8);
    let value_label = match remaining {
        Some(n) if provider == "elevenlabs" => compact_characters(n as u64),
        _ => balance_label(credit.remaining.as_deref(), usd, false),
    };

    let mut parts = Vec::new();
    match credit.scope {
        CreditScope::Account => parts.push("Account".to_owned()),
        CreditScope::ApiKey => parts.push("API key limit".to_owned()),
        CreditScope::Budget => parts.push("Budget".to_owned()),
        CreditScope::Unknown => {}
    }
    for (number, label) in [
        (&credit.remaining, "remaining"),
        (&credit.used, "used"),
        (&credit.total, "total"),
    ] {
        let amount = balance_label(number.as_deref(), usd, true);
        parts.push(format!("{amount} {label}"));
    }
    if provider == "openrouter" && credit.scope == CreditScope::ApiKey && credit.remaining.is_none()
    {
        parts.push("Account balance unavailable.".to_owned());
    }
    if let Some(reset) = credit.resets.as_deref().filter(|s| !s.is_empty()) {
        parts.push(format!("resets {reset}"));
    }

    UsageCreditDetail {
        provider,
        display_name,
        value_label,
        suffix_label: if credit.remaining.is_some() {
            "left".to_owned()
        } else {
            String::new()
        },
        detail: Some(parts.join(" · ")),
        percent_used,
        tone: UsageTone::Normal,
    }
}

fn credit_pill(row: &UsageCreditDetail, previous: &[UsageCreditDetail]) -> UsagePill {
    let mut id = format!("credit:{}", row.provider);
    let count = previous
        .iter()
        .filter(|c| c.provider == row.provider)
        .count();
    if count > 0 {
        id.push_str(&format!(":{count}"));
    }
    UsagePill {
        id,
        label: row.display_name.clone(),
        value: format!("{} {}", row.value_label, row.suffix_label),
        detail: row.detail.clone(),
        percent: None,
        tone: row.tone,
    }
}

pub fn tone_for_percent(percent: u8) -> UsageTone {
    if percent > 70 {
        UsageTone::Warn
    } else {
        UsageTone::Normal
    }
}

pub fn friendly_agent_label(slug: &str) -> String {
    match slug.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => "Claude".to_owned(),
        "codex" => "Codex".to_owned(),
        "gemini" => "Gemini".to_owned(),
        "agy" | "antigravity" => "Antigravity".to_owned(),
        "flsh" => "Flsh".to_owned(),
        "hermes" => "Hermes".to_owned(),
        "pi" => "Pi".to_owned(),
        "opencode" => "OpenCode".to_owned(),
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
    match minutes {
        FIVE_HOURS => "5 hours".to_owned(),
        10_080 => "This week".to_owned(),
        n if n.is_multiple_of(1440) => format!("{} days", n / 1440),
        n if n.is_multiple_of(60) => format!("{} hours", n / 60),
        n => format!("{n} min"),
    }
}

#[cfg(test)]
#[path = "tests/usage.rs"]
mod tests;
