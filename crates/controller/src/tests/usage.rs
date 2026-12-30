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

#[test]
fn window_name_ports_legacy_labels_with_and_without_scopes() {
    assert_eq!(window_name(300, None), "5 hours");
    assert_eq!(
        window_name(300, Some("Gemini Models")),
        "5 hours, Gemini Models"
    );
    assert_eq!(window_name(10080, None), "This week");
    assert_eq!(
        window_name(10080, Some("Claude and GPT models")),
        "This week, Claude and GPT models"
    );
    assert_eq!(window_name(1440, None), "1 days");
    assert_eq!(window_name(2880, Some("Opus")), "2 days, Opus");
    assert_eq!(window_name(120, None), "2 hours");
    assert_eq!(window_name(180, Some("Fast")), "3 hours, Fast");
}

#[test]
fn five_hour_pct_populates_on_multi_window_pills_and_omits_sub_percent_or_sole_window() {
    let agy_report = SpendReport {
        limits: vec![PlanLimits {
            agent: "agy".into(),
            plan: None,
            machine_name: "build-box".to_owned(),
            as_of: SystemTime::UNIX_EPOCH + Duration::from_secs(1_000),
            windows: vec![
                window(300, 1.0, Some("Gemini Models")),
                window(300, 0.0, Some("Claude and GPT models")),
                window(10080, 83.0, Some("Gemini Models")),
                window(10080, 19.0, Some("Claude and GPT models")),
            ],
            credits: Vec::new(),
            account: Some("personal".parse().expect("account")),
        }],
        ..SpendReport::default()
    };
    let agy_snap = snapshot_from_spend_at(&agy_report, 1_000_000);
    assert_eq!(agy_snap.pills.len(), 1);
    assert_eq!(agy_snap.pills[0].id, "plan:agy:personal");
    assert_eq!(agy_snap.pills[0].percent, Some(83));
    assert_eq!(agy_snap.pills[0].five_hour_pct, Some(1));
    assert_eq!(agy_snap.pills[0].value, "83% 5h 1%");
    assert_eq!(
        agy_snap.plans[0]
            .windows
            .iter()
            .map(|w| w.label.as_str())
            .collect::<Vec<_>>(),
        [
            "5 hours, Gemini Models",
            "5 hours, Claude and GPT models",
            "This week, Gemini Models",
            "This week, Claude and GPT models",
        ]
    );

    let sole_5h = snapshot_from_spend(&report_with_windows(vec![window(300, 24.0, None)]));
    assert_eq!(sole_5h.pills[0].percent, Some(24));
    assert_eq!(sole_5h.pills[0].five_hour_pct, None);
    assert_eq!(sole_5h.pills[0].value, "5h 24%");

    let sub_pct_5h = snapshot_from_spend(&report_with_windows(vec![
        window(300, 0.9, None),
        window(10080, 47.0, None),
    ]));
    assert_eq!(sub_pct_5h.pills[0].percent, Some(47));
    assert_eq!(sub_pct_5h.pills[0].five_hour_pct, None);
    assert_eq!(sub_pct_5h.pills[0].value, "47%");
}

#[test]
fn plan_headers_as_of_labels_and_inline_credits_match_usage_view() {
    assert_eq!(agent_label("claude"), "Claude Code");
    assert_eq!(
        plan_name("claude", Some("max")),
        Some("Max plan".to_owned())
    );
    assert_eq!(
        plan_name("codex", Some("pro")),
        Some("ChatGPT Pro".to_owned())
    );
    assert_eq!(agent_label("agy"), "Antigravity");
    assert_eq!(plan_name("agy", None), None);

    let now_ms = 1_800_000_000_000_i64;
    assert_eq!(as_of_label_at(now_ms - 15_000, now_ms), "as of just now");
    assert_eq!(as_of_label_at(now_ms - 60_000, now_ms), "as of 1 min ago");
    assert_eq!(
        as_of_label_at(now_ms - 4 * 3_600_000, now_ms),
        "as of 4 h ago"
    );
    assert_eq!(
        as_of_label_at(now_ms - 2 * 86_400_000, now_ms),
        "as of 2 d ago"
    );

    let report = SpendReport {
        limits: vec![
            PlanLimits {
                agent: "claude".into(),
                plan: Some("max".to_owned()),
                machine_name: "build-box".to_owned(),
                as_of: SystemTime::UNIX_EPOCH + Duration::from_millis(now_ms as u64),
                windows: vec![window(300, 12.0, None)],
                credits: Vec::new(),
                account: None,
            },
            PlanLimits {
                agent: "codex".into(),
                plan: Some("pro".to_owned()),
                machine_name: "build-box".to_owned(),
                as_of: SystemTime::UNIX_EPOCH + Duration::from_millis(now_ms as u64),
                windows: vec![window(300, 8.0, None)],
                credits: Vec::new(),
                account: None,
            },
            PlanLimits {
                agent: "flsh".into(),
                plan: None,
                machine_name: "build-box".to_owned(),
                as_of: SystemTime::UNIX_EPOCH
                    + Duration::from_millis((now_ms - 4 * 3_600_000) as u64),
                windows: Vec::new(),
                credits: vec![ProviderCredits {
                    provider: "openrouter".to_owned(),
                    scope: CreditScope::Account,
                    unit: CreditUnit::Usd,
                    remaining: Some("1255.61".to_owned()),
                    total: Some("7100.00".to_owned()),
                    used: Some("5844.39".to_owned()),
                    resets: None,
                }],
                account: Some("team".parse().expect("account")),
            },
        ],
        ..SpendReport::default()
    };
    let snap = snapshot_from_spend_at(&report, now_ms);
    assert_eq!(snap.plans.len(), 3);
    assert_eq!(plan_header_title(&snap.plans[0]), "Claude Code · Max plan");
    assert_eq!(plan_header_title(&snap.plans[1]), "Codex · ChatGPT Pro");

    let flsh = &snap.plans[2];
    assert_eq!(flsh.agent_label, "flsh");
    assert_eq!(flsh.plan_display, None);
    assert_eq!(flsh.account.as_deref(), Some("team"));
    assert_eq!(flsh.as_of_label, "as of 4 h ago");
    assert_eq!(plan_header_title(flsh), "flsh · team · OpenRouter credits");
    assert_eq!(flsh.credits.len(), 1);
    assert_eq!(flsh.credits[0].display_name, "OpenRouter");
    assert_eq!(flsh.credits[0].scope_label.as_deref(), Some("Account"));
    assert_eq!(flsh.credits[0].remaining_label, "$1255.61");
    assert_eq!(flsh.credits[0].used_label, "$5844.39");
    assert_eq!(flsh.credits[0].total_label, "$7100.00");
    assert_eq!(
        flsh.credits[0].detail.as_deref(),
        Some("Account · $1255.61 remaining · $5844.39 used · $7100.00 total")
    );
}

#[test]
fn voice_detail_populates_elevenlabs_subscription_and_local_dictation_ms() {
    let now_ms = 1_776_513_600_000_i64; // 2026-04-18T12:00:00Z
    let today = Local::now().date_naive();
    let dir = TempDir::new().expect("tempdir");
    let stored = serde_json::json!({
        "day": today.num_days_from_ce(),
        "today_ms": 185_000_u64,
        "month": [today.year(), today.month()],
        "month_ms": 600_000_u64,
    });
    std::fs::write(dir.path().join("voice-usage.json"), stored.to_string())
        .expect("write voice-usage.json");
    let (today_ms, month_ms) = load_dictated_voice_ms(dir.path());
    assert_eq!(today_ms, 185_000);
    assert_eq!(month_ms, 600_000);

    let mut snap = snapshot_from_spend_at(&SpendReport::default(), now_ms);
    snap.set_voice_balance(Some(VoiceReading::from_subscription_at(
        Subscription {
            tier: Some("payg".to_owned()),
            character_count: 14_200,
            character_limit: 100_000,
            next_character_count_reset_unix: Some(now_ms / 1_000 + (9 * 24 + 1) * 3_600),
        },
        now_ms,
    )));
    snap.set_dictated_voice_ms(today_ms, month_ms);

    let voice = snap.voice.as_ref().expect("voice card populated");
    assert_eq!(voice.provider, "elevenlabs");
    assert_eq!(voice.provider_label, "ElevenLabs");
    assert_eq!(voice.tier_label.as_deref(), Some("Payg"));
    assert_eq!(voice.as_of_label.as_deref(), Some("as of just now"));
    assert_eq!(voice.characters_used, Some(14_200));
    assert_eq!(voice.characters_limit, Some(100_000));
    assert_eq!(voice.used_percent, Some(14));
    assert_eq!(voice.reset_label.as_deref(), Some("resets in 9d 1h"));
    assert_eq!(voice.dictated_today_ms, 185_000);
    assert_eq!(voice.dictated_month_ms, 600_000);
}

#[test]
fn period_detail_populates_cells_daily_models_and_subscription_estimates() {
    use beep_proto::{HarnessBill, ModelSpend, SpendCell, UsageTableRow};

    let period = SpendPeriod {
        cost_usd: 24.68,
        metered_tokens: 685_000,
        subscription_tokens: 4_520_000,
        harnesses: vec![
            HarnessBill {
                agent: "flsh".into(),
                subscription: false,
                cost_usd: Some(24.68),
                tokens: 685_000,
                models: vec![ModelSpend {
                    model: "qwen-3-coder".into(),
                    tokens: 685_000,
                }],
            },
            HarnessBill {
                agent: "claude".into(),
                subscription: true,
                cost_usd: Some(39.10),
                tokens: 4_520_000,
                models: vec![
                    ModelSpend {
                        model: "claude-opus-4-6".into(),
                        tokens: 2_720_000,
                    },
                    ModelSpend {
                        model: "claude-sonnet-4-6".into(),
                        tokens: 1_800_000,
                    },
                ],
            },
        ],
        daily: vec![UsageTableRow {
            first: Some("2026-04-18".to_owned()),
            last: Some("2026-04-18".to_owned()),
            project: Some("acme/api".to_owned()),
            agent: None,
            cost_usd: 15.40,
            tokens: 1_480_000,
        }],
        cells: vec![
            SpendCell {
                project: Some("acme/api".to_owned()),
                agent: "flsh".into(),
                model: "qwen-3-coder".into(),
                subscription: false,
                cost_usd: 24.68,
                tokens: 685_000,
                hours: Vec::new(),
            },
            SpendCell {
                project: Some("acme/api".to_owned()),
                agent: "claude".into(),
                model: "claude-opus-4-6".into(),
                subscription: true,
                cost_usd: 26.50,
                tokens: 2_720_000,
                hours: Vec::new(),
            },
            SpendCell {
                project: Some("acme/web".to_owned()),
                agent: "claude".into(),
                model: "claude-sonnet-4-6".into(),
                subscription: true,
                cost_usd: 12.60,
                tokens: 1_800_000,
                hours: Vec::new(),
            },
        ],
        ..SpendPeriod::default()
    };

    let report = SpendReport {
        week: period,
        ..SpendReport::default()
    };
    let snap = snapshot_from_spend(&report);
    let week = &snap.week;

    assert_eq!(week.cost_usd, 24.68);
    assert_eq!(week.total_cost_usd(), 24.68);
    assert_eq!(week.total_tokens(), 5_205_000);
    assert_eq!(week.cells.len(), 3);
    assert_eq!(week.daily.len(), 1);
    assert_eq!(week.daily[0].date_label, "Apr 18");
    assert_eq!(week.daily[0].project, "acme/api");

    assert_eq!(week.harnesses.len(), 2);
    assert!(!week.harnesses[0].subscription);
    assert_eq!(week.harnesses[0].cost_usd, Some(24.68));
    assert_eq!(week.harnesses[0].estimated_cost_usd, None);

    assert!(week.harnesses[1].subscription);
    assert_eq!(week.harnesses[1].agent_label, "Claude Code");
    assert_eq!(week.harnesses[1].cost_usd, None);
    assert_eq!(week.harnesses[1].estimated_cost_usd, Some(39.10));

    assert_eq!(
        week.models
            .iter()
            .map(|m| (m.name.as_str(), m.tokens))
            .collect::<Vec<_>>(),
        [
            ("claude-opus-4-6", 2_720_000),
            ("claude-sonnet-4-6", 1_800_000),
            ("qwen-3-coder", 685_000),
        ]
    );
}

#[test]
fn historical_spend_stays_out_of_daily_totals() {
    let report = SpendReport {
        historical: vec![beep_proto::UsageTableRow {
            first: None,
            last: None,
            agent: Some("codex".into()),
            project: Some("example".into()),
            cost_usd: 2.5,
            tokens: 120,
        }],
        ..SpendReport::default()
    };
    let snapshot = snapshot_from_spend(&report);
    assert_eq!(snapshot.historical[0].agent.as_deref(), Some("codex"));
    assert_eq!(snapshot.historical[0].cost_usd, 2.5);
    assert!(snapshot.today.daily.is_empty());
    assert_eq!(snapshot.today.tokens, 0);
}
