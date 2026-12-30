//! Plan windows, provider balances and spend for the usage bar and popover.

use crate::{
    state::{
        UsageCreditDetail, UsageDailyRow, UsageHarnessSpend, UsageHourSpend, UsageModelSpend,
        UsagePeriodDetail, UsagePill, UsagePlanDetail, UsageSnapshot, UsageSpendCell, UsageTone,
        UsageVoiceDetail, UsageWindowDetail,
    },
    transcript::{now_epoch_ms, system_time_ms},
};
use beep_proto::{
    CreditScope, CreditUnit, PlanLimits, PlanWindow, ProviderCredits, SpendPeriod, SpendReport,
    UsageTableRow,
};
use chrono::{DateTime, Datelike, Local, NaiveDate};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path, time::Duration};

const FIVE_HOURS: u32 = 300;
const WEEK_MINUTES: u32 = 10_080;

/// Loads the last report written by the fleet session.
pub fn load_cached_usage_file(path: &Path) -> Option<UsageSnapshot> {
    let report = beep_proto::lenient::from_slice(&fs::read(path).ok()?).ok()?;
    let snapshot = snapshot_from_spend(&report);
    (snapshot != UsageSnapshot::default()).then_some(snapshot)
}

pub fn snapshot_from_spend(report: &SpendReport) -> UsageSnapshot {
    snapshot_from_spend_at(report, now_epoch_ms())
}

pub fn snapshot_from_spend_at(report: &SpendReport, now_ms: i64) -> UsageSnapshot {
    let mut pills = Vec::new();
    let mut plans = Vec::new();
    let mut credits = Vec::new();
    let mut voice_from_limits: Option<UsageVoiceDetail> = None;

    for plan in &report.limits {
        if !plan.windows.is_empty() || !plan.credits.is_empty() {
            plans.push(plan_detail_at(plan, now_ms));
            plan_pills(plan, &mut pills);
        }
    }

    let has_plans = !pills.is_empty();
    for plan in &report.limits {
        for credit in &plan.credits {
            let row = credit_detail(credit, plan.agent.as_ref());
            if row.provider == "elevenlabs" && voice_from_limits.is_none() {
                voice_from_limits = voice_detail_from_credit(credit, plan, now_ms);
            }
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
            five_hour_pct: None,
            tone: UsageTone::Normal,
        });
    }

    UsageSnapshot {
        // Older clients render this value as a fallback whenever the strip is empty.
        today_cost_usd: (!pills.is_empty()).then_some(today.cost_usd),
        pills,
        plans,
        credits,
        voice: voice_from_limits,
        today,
        week,
        month,
        historical: report.historical.iter().map(UsageDailyRow::from).collect(),
    }
}

fn voice_detail_from_credit(
    credit: &ProviderCredits,
    plan: &PlanLimits,
    now_ms: i64,
) -> Option<UsageVoiceDetail> {
    let remaining = amount(credit.remaining.as_deref())?;
    let total = amount(credit.total.as_deref());
    let limit = total.map(|t| t.max(0.0).round() as u64);
    let left = remaining.max(0.0).round() as u64;
    let used = amount(credit.used.as_deref())
        .map(|u| u.max(0.0).round() as u64)
        .or_else(|| limit.map(|lim| lim.saturating_sub(left)));
    let used_percent = match (used, limit) {
        (Some(u), Some(lim)) if lim > 0 => {
            Some((u as f64 / lim as f64 * 100.0).clamp(0.0, 100.0).round() as u8)
        }
        (Some(_), Some(0)) => Some(0),
        _ => None,
    };

    Some(UsageVoiceDetail {
        provider: "elevenlabs".to_owned(),
        provider_label: "ElevenLabs".to_owned(),
        tier_label: plan.plan.as_deref().and_then(capitalize_first_non_empty),
        as_of_label: Some(as_of_label_at(system_time_ms(plan.as_of), now_ms)),
        characters_used: used,
        characters_limit: limit,
        used_percent,
        reset_label: credit
            .resets
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|r| {
                if r.starts_with("resets ") {
                    r.to_owned()
                } else {
                    format!("resets {r}")
                }
            }),
        dictated_today_ms: 0,
        dictated_month_ms: 0,
    })
}

fn clean_cost(cost: f64) -> f64 {
    if !cost.is_finite() || cost.abs() < 0.005 {
        0.0
    } else {
        cost
    }
}

pub fn token_count(tokens: u64) -> String {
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

impl From<&UsageTableRow> for UsageDailyRow {
    fn from(row: &UsageTableRow) -> Self {
        Self {
            agent: row.agent.as_ref().map(ToString::to_string),
            date_label: format_usage_date_range(row.first.as_deref(), row.last.as_deref()),
            project: row
                .project
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Other projects")
                .to_owned(),
            cost_usd: clean_cost(row.cost_usd),
            tokens: row.tokens,
        }
    }
}

impl From<&SpendPeriod> for UsagePeriodDetail {
    fn from(period: &SpendPeriod) -> Self {
        let harnesses: Vec<UsageHarnessSpend> = period
            .harnesses
            .iter()
            .map(|bill| {
                let cleaned = bill.cost_usd.map(clean_cost);
                let (cost_usd, estimated_cost_usd) = if bill.subscription {
                    (None, cleaned.filter(|&v| v > 0.0))
                } else {
                    (cleaned, None)
                };
                let models: Vec<UsageModelSpend> = bill
                    .models
                    .iter()
                    .filter(|m| m.tokens > 0)
                    .map(|m| UsageModelSpend {
                        name: m.model.to_string(),
                        tokens: m.tokens,
                    })
                    .collect();
                UsageHarnessSpend {
                    agent: bill.agent.to_string(),
                    agent_label: agent_label(bill.agent.as_ref()),
                    cost_usd,
                    estimated_cost_usd,
                    tokens: bill.tokens,
                    subscription: bill.subscription,
                    models,
                }
            })
            .collect();

        let cells: Vec<UsageSpendCell> = period
            .cells
            .iter()
            .map(|cell| UsageSpendCell {
                project: cell.project.clone(),
                agent: cell.agent.to_string(),
                model: cell.model.to_string(),
                subscription: cell.subscription,
                cost_usd: clean_cost(cell.cost_usd),
                tokens: cell.tokens,
                hours: cell
                    .hours
                    .iter()
                    .map(|hour| UsageHourSpend {
                        at: hour.at,
                        tokens: hour.tokens,
                        cost_usd: clean_cost(hour.cost_usd),
                    })
                    .collect(),
            })
            .collect();

        let daily: Vec<UsageDailyRow> = period.daily.iter().map(UsageDailyRow::from).collect();

        let models = aggregate_period_models(&harnesses, &cells);

        Self {
            cost_usd: clean_cost(period.cost_usd),
            tokens: period
                .metered_tokens
                .saturating_add(period.subscription_tokens),
            harnesses,
            cells,
            daily,
            models,
        }
    }
}

fn aggregate_period_models(
    harnesses: &[UsageHarnessSpend],
    cells: &[UsageSpendCell],
) -> Vec<UsageModelSpend> {
    let mut totals: BTreeMap<String, u64> = BTreeMap::new();
    for harness in harnesses {
        for model in &harness.models {
            if model.tokens > 0 {
                let entry = totals.entry(model.name.clone()).or_default();
                *entry = entry.saturating_add(model.tokens);
            }
        }
    }
    if totals.is_empty() {
        for cell in cells {
            if cell.tokens > 0 && !cell.model.trim().is_empty() {
                let entry = totals.entry(cell.model.clone()).or_default();
                *entry = entry.saturating_add(cell.tokens);
            }
        }
    }
    let mut rows: Vec<UsageModelSpend> = totals
        .into_iter()
        .map(|(name, tokens)| UsageModelSpend { name, tokens })
        .collect();
    rows.sort_by(|a, b| b.tokens.cmp(&a.tokens).then_with(|| a.name.cmp(&b.name)));
    rows
}

pub fn format_usage_date_range(first: Option<&str>, last: Option<&str>) -> String {
    let parse_iso = |raw: Option<&str>| -> Option<NaiveDate> {
        let s = raw?.trim();
        let date_part = s.get(..10).unwrap_or(s);
        NaiveDate::parse_from_str(date_part, "%Y-%m-%d").ok()
    };
    let short_day = |d: NaiveDate| d.format("%b %-d").to_string();

    match (parse_iso(first), parse_iso(last)) {
        (Some(d1), Some(d2)) if d1 <= d2 => {
            if d1 == d2 {
                short_day(d1)
            } else if d1.year() == d2.year() && d1.month() == d2.month() {
                format!("{} - {}", short_day(d1), d2.day())
            } else {
                format!("{} - {}", short_day(d1), short_day(d2))
            }
        }
        (Some(d1), _) => format!("From {}", short_day(d1)),
        (None, Some(d2)) => format!("Through {}", short_day(d2)),
        (None, None) => first
            .or(last)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Unknown")
            .to_owned(),
    }
}

fn plan_detail_at(plan: &PlanLimits, now_ms: i64) -> UsagePlanDetail {
    let agent_str = plan.agent.to_string();
    let as_of_ms = system_time_ms(plan.as_of);
    let credits = plan
        .credits
        .iter()
        .map(|c| credit_detail(c, plan.agent.as_ref()))
        .collect();

    UsagePlanDetail {
        agent_label: agent_label(&agent_str),
        plan_display: plan_name(&agent_str, plan.plan.as_deref()),
        account: plan.account.as_ref().map(ToString::to_string),
        plan: plan.plan.clone(),
        machine_name: plan.machine_name.clone(),
        as_of: as_of_ms,
        as_of_label: as_of_label_at(as_of_ms, now_ms),
        windows: plan
            .windows
            .iter()
            .map(|w| {
                let used_percent = if w.used_percent.is_finite() {
                    w.used_percent
                } else {
                    0.0
                };
                let resets_at = w.resets_at.map(system_time_ms);
                UsageWindowDetail {
                    minutes: w.minutes,
                    used_percent,
                    used_pct: window_used(w),
                    label: window_name(w.minutes, w.scope.as_deref()),
                    resets_at,
                    reset_label: resets_at.map(|at| reset_label_at(at, now_ms)),
                    scope: w.scope.clone(),
                }
            })
            .collect(),
        credits,
        agent: agent_str,
    }
}

impl From<&PlanLimits> for UsagePlanDetail {
    fn from(plan: &PlanLimits) -> Self {
        plan_detail_at(plan, now_epoch_ms())
    }
}

/// Formats a plan card header matching `Limits` in original Beep (`Claude Code · Max plan`,
/// `Codex · ChatGPT Pro`, `flsh · OpenRouter credits`).
pub fn plan_header_title(plan: &UsagePlanDetail) -> String {
    let single_credit = if plan.windows.is_empty() && plan.credits.len() == 1 {
        Some(format!("{} credits", plan.credits[0].display_name))
    } else {
        None
    };
    let base_agent = if plan.agent_label.is_empty() {
        agent_label(&plan.agent)
    } else {
        plan.agent_label.clone()
    };
    [
        Some(base_agent.as_str()),
        plan.account.as_deref().filter(|s| !s.is_empty()),
        plan.plan_display.as_deref().filter(|s| !s.is_empty()),
        single_credit.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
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
        let five_hour_pct = self.regular.and(self.five_hour).map(window_used);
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
        if let Some(five_pct) = five_hour_pct {
            value.push_str(&format!(" 5h {five_pct}%"));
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
            five_hour_pct,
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

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Subscription {
    pub(crate) tier: Option<String>,
    pub(crate) character_count: u64,
    pub(crate) character_limit: u64,
    pub(crate) next_character_count_reset_unix: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VoiceReading {
    pub(crate) credit: UsageCreditDetail,
    pub(crate) voice: UsageVoiceDetail,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct StoredDictatedVoice {
    day: i32,
    today_ms: u64,
    month: (i32, u32),
    month_ms: u64,
}

impl StoredDictatedVoice {
    fn rolled(&self, today: NaiveDate) -> (u64, u64) {
        let day = today.num_days_from_ce();
        let month = (today.year(), today.month());
        let today_ms = if day > self.day { 0 } else { self.today_ms };
        let month_ms = if month > self.month { 0 } else { self.month_ms };
        (today_ms, month_ms)
    }
}

/// Loads local `(dictated_today_ms, dictated_month_ms)` from `<data_root>/voice-usage.json`.
pub(crate) fn load_dictated_voice_ms(data_root: &Path) -> (u64, u64) {
    let path = data_root.join("voice-usage.json");
    let Ok(bytes) = fs::read(path) else {
        return (0, 0);
    };
    let Ok(stored) = serde_json::from_slice::<StoredDictatedVoice>(&bytes) else {
        return (0, 0);
    };
    stored.rolled(Local::now().date_naive())
}

#[cfg(feature = "desktop")]
pub(crate) fn record_dictated_voice_ms(data_root: &Path, ms: u64) -> anyhow::Result<()> {
    static WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _write = WRITE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let path = data_root.join("voice-usage.json");
    let mut stored: StoredDictatedVoice = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let today = Local::now().date_naive();
    let (today_ms, month_ms) = stored.rolled(today);
    stored.day = stored.day.max(today.num_days_from_ce());
    stored.month = stored.month.max((today.year(), today.month()));
    stored.today_ms = today_ms.saturating_add(ms);
    stored.month_ms = month_ms.saturating_add(ms);

    fs::create_dir_all(data_root)?;
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, serde_json::to_vec(&stored)?)?;
    fs::rename(temp, path)?;
    Ok(())
}

/// Permission failures clear the balance. A transient failure keeps the last reading.
pub(crate) async fn voice_balance(key: &SecretString) -> anyhow::Result<Option<VoiceReading>> {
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
    let plan = serde_json::from_slice::<Subscription>(&bytes)?;
    Ok(Some(VoiceReading::from_subscription_at(
        plan,
        now_epoch_ms(),
    )))
}

impl Subscription {
    fn percent_used(&self) -> u8 {
        if self.character_limit == 0 {
            0
        } else {
            (self.character_count as f64 / self.character_limit as f64 * 100.0)
                .clamp(0.0, 100.0)
                .round() as u8
        }
    }
}

impl From<Subscription> for UsageCreditDetail {
    fn from(plan: Subscription) -> Self {
        let left = plan.character_limit.saturating_sub(plan.character_count);
        let percent = plan.percent_used();
        let mut detail = format!("{left} of {} characters left", plan.character_limit);
        if let Some(ref tier) = plan.tier {
            detail.push_str(&format!(" · {tier}"));
        }
        let resets_label = plan
            .next_character_count_reset_unix
            .and_then(|ts| DateTime::from_timestamp(ts, 0))
            .map(|at| at.format("%b %d, %H:%M UTC").to_string());
        if let Some(ref reset_str) = resets_label {
            detail.push_str(&format!(" · resets {reset_str}"));
        }

        Self {
            provider: "elevenlabs".to_owned(),
            display_name: "ElevenLabs".to_owned(),
            value_label: compact_characters(left),
            suffix_label: "left".to_owned(),
            detail: Some(detail),
            percent_used: Some(percent),
            tone: UsageTone::Normal,
            scope_label: plan.tier.as_deref().and_then(capitalize_first_non_empty),
            remaining_label: left.to_string(),
            used_label: plan.character_count.to_string(),
            total_label: plan.character_limit.to_string(),
            resets_label: resets_label.map(|s| format!("Resets {s}")),
            unavailable_note: None,
        }
    }
}

impl VoiceReading {
    pub(crate) fn from_subscription_at(plan: Subscription, now_ms: i64) -> Self {
        let percent = plan.percent_used();
        let tier_label = plan.tier.as_deref().and_then(capitalize_first_non_empty);
        let reset_label = plan
            .next_character_count_reset_unix
            .map(|ts| reset_label_at(ts.saturating_mul(1_000), now_ms));
        let used = plan.character_count;
        let limit = plan.character_limit;
        let credit = UsageCreditDetail::from(plan);

        let voice = UsageVoiceDetail {
            provider: "elevenlabs".to_owned(),
            provider_label: "ElevenLabs".to_owned(),
            tier_label,
            as_of_label: Some("as of just now".to_owned()),
            characters_used: Some(used),
            characters_limit: Some(limit),
            used_percent: Some(percent),
            reset_label,
            dictated_today_ms: 0,
            dictated_month_ms: 0,
        };

        Self { credit, voice }
    }
}

impl From<Subscription> for VoiceReading {
    fn from(plan: Subscription) -> Self {
        Self::from_subscription_at(plan, now_epoch_ms())
    }
}

impl UsageSnapshot {
    /// Voice is read independently from fleet spend and follows the plan balances.
    pub(crate) fn set_voice_balance(&mut self, reading: Option<VoiceReading>) {
        let (prev_today, prev_month) = self
            .voice
            .as_ref()
            .map(|v| (v.dictated_today_ms, v.dictated_month_ms))
            .unwrap_or((0, 0));
        self.credits.retain(|row| row.provider != "elevenlabs");
        self.pills.retain(|pill| pill.id != "credit:elevenlabs");

        if let Some(reading) = reading {
            let at = self
                .pills
                .iter()
                .position(|pill| pill.id == "today-spend")
                .unwrap_or(self.pills.len());
            self.pills
                .insert(at, credit_pill(&reading.credit, &self.credits));
            self.credits.push(reading.credit);
            let mut voice = reading.voice;
            voice.dictated_today_ms = prev_today;
            voice.dictated_month_ms = prev_month;
            self.voice = Some(voice);
        } else if prev_today > 0 || prev_month > 0 {
            self.voice = Some(UsageVoiceDetail {
                provider: "elevenlabs".to_owned(),
                provider_label: "ElevenLabs".to_owned(),
                tier_label: None,
                as_of_label: None,
                characters_used: None,
                characters_limit: None,
                used_percent: None,
                reset_label: None,
                dictated_today_ms: prev_today,
                dictated_month_ms: prev_month,
            });
        } else {
            self.voice = None;
        }
    }

    /// Updates local dictation counters on `voice`, creating or clearing a dictation-only card as needed.
    pub(crate) fn set_dictated_voice_ms(&mut self, today_ms: u64, month_ms: u64) {
        match self.voice.as_mut() {
            Some(voice) => {
                voice.dictated_today_ms = today_ms;
                voice.dictated_month_ms = month_ms;
                if today_ms == 0
                    && month_ms == 0
                    && voice.characters_limit.is_none()
                    && voice.characters_used.is_none()
                {
                    self.voice = None;
                }
            }
            None if today_ms > 0 || month_ms > 0 => {
                self.voice = Some(UsageVoiceDetail {
                    provider: "elevenlabs".to_owned(),
                    provider_label: "ElevenLabs".to_owned(),
                    tier_label: None,
                    as_of_label: None,
                    characters_used: None,
                    characters_limit: None,
                    used_percent: None,
                    reset_label: None,
                    dictated_today_ms: today_ms,
                    dictated_month_ms: month_ms,
                });
            }
            None => {}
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

    let scope_label = match credit.scope {
        CreditScope::Account => Some("Account".to_owned()),
        CreditScope::ApiKey => Some("API key limit".to_owned()),
        CreditScope::Budget => Some("Budget".to_owned()),
        CreditScope::Unknown => None,
    };
    let remaining_label = balance_label(credit.remaining.as_deref(), usd, true);
    let used_label = balance_label(credit.used.as_deref(), usd, true);
    let total_label = balance_label(credit.total.as_deref(), usd, true);
    let unavailable_note = (provider == "openrouter"
        && credit.scope == CreditScope::ApiKey
        && credit.remaining.is_none())
    .then(|| "Account balance unavailable.".to_owned());
    let resets_label = credit
        .resets
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|r| format!("Resets {r}"));

    let mut parts = Vec::new();
    if let Some(ref scope) = scope_label {
        parts.push(scope.clone());
    }
    for (formatted, label) in [
        (&remaining_label, "remaining"),
        (&used_label, "used"),
        (&total_label, "total"),
    ] {
        parts.push(format!("{formatted} {label}"));
    }
    if let Some(ref note) = unavailable_note {
        parts.push(note.clone());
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
        scope_label,
        remaining_label,
        used_label,
        total_label,
        resets_label,
        unavailable_note,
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
        five_hour_pct: None,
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

/// Full display name for a coding agent matching original Beep `agentLabel()`
/// (`"Claude Code"`, `"Codex"`, `"Antigravity"`, `"flsh"`, `"pi"`, `"OpenCode"`, `"Hermes"`).
pub fn agent_label(slug: &str) -> String {
    let trimmed = slug.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => "Claude Code".to_owned(),
        "codex" => "Codex".to_owned(),
        "agy" | "antigravity" => "Antigravity".to_owned(),
        "pi" => "pi".to_owned(),
        "flsh" => "flsh".to_owned(),
        "opencode" => "OpenCode".to_owned(),
        "hermes" => "Hermes".to_owned(),
        "gemini" => "Gemini".to_owned(),
        "" => "Agent".to_owned(),
        _ => trimmed.to_owned(),
    }
}

/// Short agent label for compact top-bar pills (`"Claude"` for `claude`).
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

/// Formats a plan tier matching `planName(agent, plan)` from `usage-state.ts`
/// (`"Max plan"` for Claude `max`, `"ChatGPT Pro"` for Codex `pro`).
pub fn plan_name(agent: &str, plan: Option<&str>) -> Option<String> {
    let raw = plan?.trim();
    if raw.is_empty() {
        return None;
    }
    let mut word = String::with_capacity(raw.len());
    let mut prev_sep = true;
    for ch in raw.chars() {
        if ch == '_' || ch == '-' || ch.is_whitespace() {
            if !prev_sep && !word.is_empty() {
                word.push(' ');
            }
            prev_sep = true;
        } else if prev_sep {
            for upper in ch.to_uppercase() {
                word.push(upper);
            }
            prev_sep = false;
        } else {
            word.push(ch);
        }
    }
    let word = word.trim();
    if word.is_empty() {
        return None;
    }
    if agent.trim().eq_ignore_ascii_case("codex") {
        Some(format!("ChatGPT {word}"))
    } else {
        Some(format!("{word} plan"))
    }
}

/// Formats a rate-limit window name matching `windowName(window)` from `usage-state.ts`
/// (`"5 hours"`, `"This week"`, `"5 hours, Gemini Models"`, `"This week, Claude and GPT models"`).
pub fn window_name(minutes: u32, scope: Option<&str>) -> String {
    let base = window_duration_label(minutes);
    match scope.and_then(capitalize_first_non_empty) {
        Some(scoped) => format!("{base}, {scoped}"),
        None => base,
    }
}

fn capitalize_first_non_empty(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let mut chars = trimmed.chars();
    let first = chars.next()?;
    let mut out = String::with_capacity(trimmed.len());
    for upper in first.to_uppercase() {
        out.push(upper);
    }
    out.push_str(chars.as_str());
    Some(out)
}

/// Formats `"as of just now"`, `"as of 1 min ago"`, `"as of 4 h ago"`, `"as of 2 d ago"`.
pub fn as_of_label_at(as_of_ms: i64, now_ms: i64) -> String {
    let min = now_ms.saturating_sub(as_of_ms).max(0) / 60_000;
    if min < 1 {
        "as of just now".to_owned()
    } else if min < 60 {
        format!("as of {min} min ago")
    } else {
        let hours = min / 60;
        if hours < 24 {
            format!("as of {hours} h ago")
        } else {
            format!("as of {} d ago", hours / 24)
        }
    }
}

/// Formats `"resets in 3d 12h"`, `"resets in 2h 14m"`, `"resets in 1m"`.
pub fn reset_label_at(resets_at_ms: i64, now_ms: i64) -> String {
    let diff_ms = resets_at_ms.saturating_sub(now_ms);
    let min = if diff_ms <= 60_000 {
        1
    } else {
        (diff_ms + 59_999) / 60_000
    };
    let days = min / 1440;
    let hours = (min % 1440) / 60;
    let mins = min % 60;
    let parts: [(i64, &str); 2] = if days > 0 {
        [(days, "d"), (hours, "h")]
    } else if hours > 0 {
        [(hours, "h"), (mins, "m")]
    } else {
        [(mins, "m"), (0, "")]
    };
    let joined = parts
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, unit)| format!("{n}{unit}"))
        .collect::<Vec<_>>()
        .join(" ");
    format!("resets in {joined}")
}

fn window_duration_label(minutes: u32) -> String {
    match minutes {
        FIVE_HOURS => "5 hours".to_owned(),
        WEEK_MINUTES => "This week".to_owned(),
        n if n > 0 && n.is_multiple_of(1440) => format!("{} days", n / 1440),
        n if n > 0 && n.is_multiple_of(60) => format!("{} hours", n / 60),
        n => format!("{n} min"),
    }
}

#[cfg(test)]
#[path = "tests/usage.rs"]
mod tests;
