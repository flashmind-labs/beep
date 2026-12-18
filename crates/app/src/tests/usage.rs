use super::*;
use beep_proto::{AgentSlug, CreditScope, SpendPeriod};
use std::time::SystemTime;
use tempfile::TempDir;

#[test]
fn converts_spend_report_into_plan_credit_and_today_pills() {
    let report = SpendReport {
        limits: vec![
            PlanLimits {
                agent: Into::<AgentSlug>::into("claude"),
                plan: Some("max".to_owned()),
                machine_name: "build-box".to_owned(),
                as_of: SystemTime::now(),
                windows: vec![PlanWindow {
                    minutes: 300,
                    used_percent: 24.2,
                    resets_at: None,
                    scope: None,
                }],
                credits: vec![ProviderCredits {
                    provider: "OpenRouter".to_owned(),
                    scope: CreditScope::Account,
                    unit: CreditUnit::Usd,
                    remaining: Some("1317.42".to_owned()),
                    total: Some("2000".to_owned()),
                    used: None,
                    resets: None,
                }],
                account: None,
            },
            PlanLimits {
                agent: Into::<AgentSlug>::into("codex"),
                plan: Some("pro".to_owned()),
                machine_name: "build-box".to_owned(),
                as_of: SystemTime::now(),
                windows: vec![PlanWindow {
                    minutes: 300,
                    used_percent: 72.0,
                    resets_at: None,
                    scope: None,
                }],
                credits: vec![ProviderCredits {
                    provider: "AI Credits".to_owned(),
                    scope: CreditScope::Account,
                    unit: CreditUnit::Credits,
                    remaining: Some("34100".to_owned()),
                    total: None,
                    used: None,
                    resets: None,
                }],
                account: None,
            },
        ],
        today: SpendPeriod {
            cost_usd: 54.49,
            ..SpendPeriod::default()
        },
        week: SpendPeriod {
            cost_usd: 210.15,
            ..SpendPeriod::default()
        },
        month: SpendPeriod {
            cost_usd: 640.80,
            ..SpendPeriod::default()
        },
        historical: Vec::new(),
    };

    let snap = snapshot_from_spend(&report);
    assert_eq!(snap.today_cost_usd, Some(54.49));
    assert_eq!(snap.pills.len(), 5);

    assert_eq!(snap.pills[0].id, "plan:claude");
    assert_eq!(snap.pills[0].value, "5h 24%");
    assert_eq!(snap.pills[0].percent, Some(24));
    assert_eq!(snap.pills[0].tone, UsageTone::Normal);

    assert_eq!(snap.pills[1].id, "plan:codex");
    assert_eq!(snap.pills[1].value, "5h 72%");
    assert_eq!(snap.pills[1].percent, Some(72));
    assert_eq!(snap.pills[1].tone, UsageTone::Warn);

    assert_eq!(snap.pills[2].id, "credit:openrouter");
    assert_eq!(snap.pills[2].value, "$1317 left");
    assert_eq!(snap.pills[2].tone, UsageTone::Normal);
    assert_eq!(snap.credits[0].percent_used, Some(34));
    assert!(
        snap.credits[0]
            .detail
            .as_deref()
            .is_some_and(|s| s.contains("$1317.42 remaining"))
    );

    assert_eq!(snap.pills[3].id, "credit:ai_credits");
    assert_eq!(snap.pills[3].value, "34100 left");

    assert_eq!(snap.pills[4].id, "today-spend");
    assert_eq!(snap.pills[4].value, "$54.49 today");
}

#[test]
fn empty_spend_report_produces_empty_snapshot() {
    let snap = snapshot_from_spend(&SpendReport::default());
    assert!(snap.pills.is_empty());
    assert_eq!(snap.today_cost_usd, None);
}

#[test]
fn loads_cached_usage_msgpack_from_disk() {
    let dir = TempDir::new().expect("tempdir");
    let file = dir.path().join("usage.msgpack");
    let report = SpendReport {
        today: SpendPeriod {
            cost_usd: 12.50,
            ..SpendPeriod::default()
        },
        ..SpendReport::default()
    };
    let bytes = rmp_serde::to_vec(&report).expect("encode usage.msgpack");
    std::fs::write(&file, bytes).expect("write usage.msgpack");

    let loaded = load_cached_usage_file(&file).expect("cached usage loaded");
    assert_eq!(loaded.today_cost_usd, Some(12.50));
    assert_eq!(loaded.pills.len(), 1);
    assert_eq!(loaded.pills[0].value, "$12.50 today");
}

fn window(minutes: u32, used_percent: f64, scope: Option<&str>) -> PlanWindow {
    PlanWindow {
        minutes,
        used_percent,
        resets_at: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1234)),
        scope: scope.map(str::to_owned),
    }
}

fn report_with_windows(windows: Vec<PlanWindow>) -> SpendReport {
    SpendReport {
        limits: vec![PlanLimits {
            agent: "claude".into(),
            plan: Some("max".to_owned()),
            machine_name: "build-box".to_owned(),
            as_of: SystemTime::UNIX_EPOCH + Duration::from_secs(400),
            windows,
            credits: Vec::new(),
            account: None,
        }],
        ..SpendReport::default()
    }
}

#[test]
fn selects_each_highest_reading_and_hides_sub_percent_five_hour_windows() {
    let report = report_with_windows(vec![
        window(300, 0.99, None),
        window(1440, 0.0, None),
        window(10080, 46.5, None),
        window(10080, 1.49, Some("Opus")),
        window(10080, 1.5, Some("Fable")),
        window(300, 1.0, Some("Fable")),
        window(300, 14.0, Some("Fable")),
        window(300, f64::NAN, Some("Fable")),
    ]);
    let snap = snapshot_from_spend(&report);
    assert_eq!(snap.pills.len(), 2);
    assert_eq!(snap.pills[0].value, "47%");
    assert_eq!(snap.pills[1].id, "plan:claude:scope:fable");
    assert_eq!(snap.pills[1].value, "2% 5h 14%");
    assert_eq!(snap.plans[0].as_of, 400_000);
    assert_eq!(snap.plans[0].windows.len(), 8);
    assert_eq!(snap.plans[0].windows[0].resets_at, Some(1_234_000));
    assert_eq!(snap.plans[0].windows[7].used_percent, 0.0);
}

#[test]
fn scoped_only_plans_have_one_summary_and_an_inclusive_five_hour_threshold() {
    let report = report_with_windows(vec![
        window(300, 1.0, Some("Model A")),
        window(1440, 1.0, Some("Model A")),
        window(10080, 81.0, Some("Model B")),
    ]);
    let snap = snapshot_from_spend(&report);
    assert_eq!(snap.pills.len(), 1);
    assert_eq!(snap.pills[0].id, "plan:claude");
    assert_eq!(snap.pills[0].value, "81% 5h 1%");
    assert_eq!(snap.pills[0].tone, UsageTone::Warn);
    assert_eq!(tone_for_percent(70), UsageTone::Normal);
}

#[test]
fn zero_cost_does_not_hide_plan_usage_or_produce_a_zero_dollar_pill() {
    let mut report = report_with_windows(vec![window(10080, 47.0, None)]);
    report.today.subscription_tokens = 12_300;
    for cost in [-0.0, -0.0049, 0.0049, f64::NAN] {
        report.today.cost_usd = cost;
        let snap = snapshot_from_spend(&report);
        assert_eq!(snap.today.cost_usd.to_bits(), 0.0_f64.to_bits());
        assert_eq!(snap.today_cost_usd, Some(0.0));
        assert_eq!(snap.pills.len(), 1);
        assert_eq!(snap.pills[0].value, "47%");
    }
    report.today.cost_usd = 0.005;
    assert_eq!(snapshot_from_spend(&report).pills[1].value, "$0.01 today");

    report.today.cost_usd = -0.0;
    report.limits.clear();
    assert_eq!(snapshot_from_spend(&report).pills[0].value, "12K today");
}

#[test]
fn voice_balance_precedes_spend_and_can_be_replaced_and_removed() {
    let mut report = report_with_windows(Vec::new());
    report.today.cost_usd = 1.0;
    let mut snap = snapshot_from_spend(&report);
    let voice: Subscription = serde_json::from_str(
        r#"{"tier":"creator","character_count":66200,"character_limit":100000,"next_character_count_reset_unix":1800000000}"#,
    ).expect("subscription");
    snap.set_voice_balance(Some(voice.into()));
    assert_eq!(snap.pills[0].value, "33.8K left");
    assert_eq!(snap.pills[1].id, "today-spend");
    assert_eq!(snap.credits[0].percent_used, Some(66));
    assert!(
        snap.credits[0]
            .detail
            .as_deref()
            .is_some_and(|s| s.contains("resets"))
    );
    let over: Subscription =
        serde_json::from_str(r#"{"character_count":123,"character_limit":100}"#)
            .expect("over limit");
    snap.set_voice_balance(Some(over.into()));
    assert_eq!(snap.pills.len(), 2);
    assert_eq!(snap.pills[0].value, "0 left");
    assert_eq!(snap.credits[0].percent_used, Some(100));
    snap.set_voice_balance(None);
    assert_eq!(snap, snapshot_from_spend(&report));
}

#[test]
fn credit_details_keep_unknown_balances_out_of_the_strip() {
    let mut report = report_with_windows(Vec::new());
    for remaining in [Some("12.5"), None] {
        report.limits[0].credits.push(ProviderCredits {
            provider: "meshy".to_owned(),
            scope: CreditScope::Account,
            unit: CreditUnit::Credits,
            remaining: remaining.map(str::to_owned),
            total: None,
            used: None,
            resets: None,
        });
    }
    let snap = snapshot_from_spend(&report);
    assert_eq!(snap.credits.len(), 2);
    assert_eq!(snap.pills.len(), 1);
    assert_eq!(snap.pills[0].id, "credit:meshy");
    assert_eq!(snap.pills[0].value, "13 left");
    assert_eq!(snap.credits[1].value_label, "unavailable");
}

#[test]
fn previous_snapshots_still_decode() {
    let old: UsageSnapshot =
        serde_json::from_str(r#"{"pills":[],"today_cost_usd":4.5}"#).expect("old snapshot");
    assert_eq!(old.today_cost_usd, Some(4.5));
    assert!(old.plans.is_empty() && old.credits.is_empty());
    assert_eq!(old.today, UsagePeriodDetail::default());
}

#[test]
fn hidden_five_hour_usage_keeps_the_popover_without_a_zero_spend_fallback() {
    let report = report_with_windows(vec![window(300, 0.9, None)]);
    let snap = snapshot_from_spend(&report);
    assert!(snap.pills.is_empty());
    assert_eq!(snap.today_cost_usd, None);
    assert_eq!(snap.plans[0].windows[0].used_percent, 0.9);
}

#[test]
fn credit_amounts_round_half_up_and_hide_negative_zero() {
    assert_eq!(balance_label(Some("622.5"), true, false), "$623");
    assert_eq!(balance_label(Some("0.125"), true, true), "$0.13");
    assert_eq!(balance_label(Some("1.005"), true, true), "$1.01");
    assert_eq!(balance_label(Some("-2.5"), true, false), "-$3");
    assert_eq!(balance_label(Some("-0.004"), true, true), "$0.00");
    assert_eq!(balance_label(Some("12.5"), false, false), "13");
    assert_eq!(balance_label(Some("1e3"), true, false), "$1000");
    assert_eq!(compact_characters(1005), "1.01K");
    assert_eq!(compact_characters(999_500), "1M");
}
