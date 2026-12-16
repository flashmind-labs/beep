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

    assert_eq!(snap.pills[0].label, "Claude");
    assert_eq!(snap.pills[0].value, "24%");
    assert_eq!(snap.pills[0].percent, Some(24));
    assert_eq!(snap.pills[0].tone, UsageTone::Normal);

    assert_eq!(snap.pills[1].label, "OpenRouter");
    assert_eq!(snap.pills[1].value, "$1317 left");
    assert_eq!(snap.pills[1].tone, UsageTone::Ok);

    assert_eq!(snap.pills[2].label, "Codex");
    assert_eq!(snap.pills[2].value, "72%");
    assert_eq!(snap.pills[2].percent, Some(72));
    assert_eq!(snap.pills[2].tone, UsageTone::Warn);

    assert_eq!(snap.pills[3].label, "AI Credits");
    assert_eq!(snap.pills[3].value, "34.1K left");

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
    let bytes = rmp_serde::to_vec_named(&report).expect("encode usage.msgpack");
    std::fs::write(&file, bytes).expect("write usage.msgpack");

    let loaded = load_cached_usage_file(&file).expect("cached usage loaded");
    assert_eq!(loaded.today_cost_usd, Some(12.50));
    assert_eq!(loaded.pills.len(), 1);
    assert_eq!(loaded.pills[0].value, "$12.50 today");
}
