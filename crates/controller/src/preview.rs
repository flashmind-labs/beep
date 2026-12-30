//! Deterministic offline preview seed for headless UI tests and `--bench` mode.
//! Never touches the user's real mesh data directory or opens network sockets.

use crate::{
    approvals::{PendingQuestion, QuestionOption},
    devices::{DeviceKind, DeviceSummary},
    diff::{WorktreeDiff, parse_unified_diff},
    machines::{BeepNode, InstalledAgent, NodeUpdate},
    notes::{MACHINE, Note, NoteKind, NoteTarget, now_ms},
    state::{
        ChatEntry, ChatEntryKind, ForgeItemState, ForgeNotice, ForgeNoticeKind, ForgeReview,
        FoundFolderAgent, FoundFolderPlace, FoundFolderSummary, MachineRoutines, MachineSummary,
        MeshBanner, ModelChoice, ModelNaming, ModelRules, ProjectGroupSummary, ProjectLibraries,
        ProjectSummary, SavedCredential, SessionDetail, SessionRow, TerminalSummary, TodoItem,
        TodoStatus, ToolStep, TranscriptLoad, UsageSnapshot,
    },
    status::{RowStatus, RowStatusFacts},
    transcript::{now_epoch_ms, system_time_ms},
    usage::{Subscription, VoiceReading, snapshot_from_spend_at},
};
use beep_proto::node::mesh_state::{LibrarySkill, Pick, SkillLibrary};
use beep_proto::{
    AgentNoticeKey, ApiKey, CreditScope, CreditUnit, HarnessBill, ModelSpend, Notice, PlanLimits,
    PlanWindow, ProviderCredits, Service, SpendCell, SpendPeriod, SpendReport, UsageTableRow,
};
use beep_proto::{RoutineId, SessionId, node::agent::RoutineView};
use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, SystemTime},
};

const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const DAY_MS: i64 = 24 * HOUR_MS;

pub(crate) struct PreviewSeed {
    pub(crate) banner: MeshBanner,
    pub(crate) machines: Vec<MachineSummary>,
    pub(crate) projects: Vec<ProjectSummary>,
    pub(crate) project_groups: Vec<ProjectGroupSummary>,
    pub(crate) found_folders: Vec<FoundFolderSummary>,
    pub(crate) sessions: Vec<SessionRow>,
    pub(crate) open_session: Option<SessionDetail>,
    pub(crate) open_diff: Option<WorktreeDiff>,
    pub(crate) models: Vec<ModelChoice>,
    pub(crate) model_rules: HashMap<String, ModelRules>,
    pub(crate) usage: UsageSnapshot,
    pub(crate) git_notices: Vec<ForgeNotice>,
    pub(crate) terminals: Vec<TerminalSummary>,
    pub(crate) transcripts: HashMap<(String, String), (Vec<ChatEntry>, Vec<TodoItem>)>,
    pub(crate) pending_questions: HashMap<(String, String), PendingQuestion>,
    pub(crate) devices: Vec<DeviceSummary>,
    pub(crate) notes: Vec<Note>,
}

struct IdleSeed<'a> {
    id: &'a str,
    machine_id: &'a str,
    machine_name: &'a str,
    project_id: &'a str,
    project_name: &'a str,
    title: &'a str,
    agent: &'a str,
    model: &'a str,
    age_ms: i64,
    age_label: &'a str,
    preview: &'a str,
    last_cmd: Option<&'a str>,
    branch: &'a str,
}

fn preview_usage() -> UsageSnapshot {
    let now = SystemTime::now();
    let now_ms = system_time_ms(now);
    let window = |minutes, used_percent, scope: Option<&str>, hours: u64| PlanWindow {
        minutes,
        used_percent,
        scope: scope.map(str::to_owned),
        resets_at: now.checked_add(Duration::from_secs(hours * 3600)),
    };
    let plan = |agent: &str, tier: Option<&str>, age_secs: u64, windows| PlanLimits {
        agent: agent.into(),
        plan: tier.map(str::to_owned),
        windows,
        machine_name: "build-box".to_owned(),
        account: None,
        as_of: now
            .checked_sub(Duration::from_secs(age_secs))
            .unwrap_or(now),
        credits: Vec::new(),
    };
    let mut router = plan("flsh", None, 4 * 3600, Vec::new());
    router.credits.push(ProviderCredits {
        provider: "openrouter".to_owned(),
        scope: CreditScope::Account,
        unit: CreditUnit::Usd,
        remaining: Some("1256.28".to_owned()),
        total: Some("2000".to_owned()),
        used: Some("743.72".to_owned()),
        resets: None,
    });

    let today_cells = vec![
        preview_cell(
            Some("acme/api"),
            "claude",
            "claude-opus-4-6",
            true,
            9.80,
            520_000,
        ),
        preview_cell(
            Some("acme/web"),
            "claude",
            "claude-sonnet-4-6",
            true,
            4.40,
            355_000,
        ),
        preview_cell(Some("acme/cli"), "codex", "gpt-5.4", true, 8.10, 490_000),
    ];
    let week_cells = vec![
        preview_cell(
            Some("acme/api"),
            "flsh",
            "qwen-3-coder",
            false,
            15.40,
            430_000,
        ),
        preview_cell(
            Some("acme/mobile"),
            "flsh",
            "qwen-3-coder",
            false,
            9.28,
            255_000,
        ),
        preview_cell(
            Some("acme/api"),
            "claude",
            "claude-opus-4-6",
            true,
            26.50,
            2_720_000,
        ),
        preview_cell(
            Some("acme/web"),
            "claude",
            "claude-sonnet-4-6",
            true,
            12.60,
            1_800_000,
        ),
        preview_cell(Some("acme/cli"), "codex", "gpt-5.4", true, 18.40, 2_280_000),
        preview_cell(
            Some("acme/docs"),
            "agy",
            "gemini-3.1-pro",
            true,
            6.20,
            640_000,
        ),
    ];
    let month_cells = vec![
        preview_cell(
            Some("acme/api"),
            "flsh",
            "qwen-3-coder",
            false,
            64.12,
            1_690_000,
        ),
        preview_cell(
            Some("acme/mobile"),
            "flsh",
            "qwen-3-coder",
            false,
            34.80,
            910_000,
        ),
        preview_cell(
            Some("acme/web"),
            "flsh",
            "claude-sonnet-4-6",
            false,
            19.40,
            520_000,
        ),
        preview_cell(
            Some("acme/api"),
            "claude",
            "claude-opus-4-6",
            true,
            108.40,
            10_200_000,
        ),
        preview_cell(
            Some("acme/web"),
            "claude",
            "claude-sonnet-4-6",
            true,
            41.20,
            6_400_000,
        ),
        preview_cell(Some("acme/cli"), "codex", "gpt-5.4", true, 72.80, 8_970_000),
        preview_cell(
            Some("acme/docs"),
            "agy",
            "gemini-3.1-pro",
            true,
            21.50,
            2_450_000,
        ),
    ];

    let today_daily = vec![
        preview_daily("2026-04-18", Some("acme/api"), 0.0, 520_000),
        preview_daily("2026-04-18", Some("acme/cli"), 0.0, 490_000),
        preview_daily("2026-04-18", Some("acme/web"), 0.0, 355_000),
    ];
    let week_daily = vec![
        preview_daily("2026-04-18", Some("acme/api"), 8.20, 1_480_000),
        preview_daily("2026-04-18", Some("acme/mobile"), 5.10, 140_000),
        preview_daily("2026-04-17", Some("acme/api"), 7.20, 1_670_000),
        preview_daily("2026-04-17", Some("acme/cli"), 0.0, 2_280_000),
        preview_daily("2026-04-16", Some("acme/mobile"), 4.18, 115_000),
        preview_daily("2026-04-16", Some("acme/web"), 0.0, 1_800_000),
        preview_daily("2026-04-15", Some("acme/docs"), 0.0, 640_000),
    ];
    let month_daily = vec![
        preview_daily("2026-04-18", Some("acme/api"), 24.12, 4_200_000),
        preview_daily("2026-04-17", Some("acme/mobile"), 18.80, 910_000),
        preview_daily("2026-04-15", Some("acme/web"), 19.40, 6_920_000),
        preview_daily("2026-04-12", Some("acme/api"), 40.00, 7_690_000),
        preview_daily("2026-04-09", Some("acme/cli"), 0.0, 8_970_000),
        preview_daily("2026-04-04", Some("acme/docs"), 16.00, 2_450_000),
    ];

    let mut usage = snapshot_from_spend_at(
        &SpendReport {
            limits: vec![
                plan(
                    "claude",
                    Some("max"),
                    60,
                    vec![
                        window(300, 0.0, None, 3),
                        window(10080, 47.0, None, 65),
                        window(10080, 2.0, Some("Fable"), 65),
                    ],
                ),
                plan(
                    "codex",
                    Some("pro"),
                    0,
                    vec![window(300, 4.0, None, 2), window(10080, 78.0, None, 42)],
                ),
                plan(
                    "agy",
                    None,
                    0,
                    vec![
                        window(300, 1.0, Some("Gemini Models"), 4),
                        window(300, 0.0, Some("Claude and GPT models"), 4),
                        window(10080, 83.0, Some("Gemini Models"), 84),
                        window(10080, 19.0, Some("Claude and GPT models"), 84),
                    ],
                ),
                router,
            ],
            today: preview_period_from_cells(today_cells, today_daily),
            week: preview_period_from_cells(week_cells, week_daily),
            month: preview_period_from_cells(month_cells, month_daily),
            historical: Vec::new(),
        },
        now_ms,
    );
    usage.set_voice_balance(Some(VoiceReading::from_subscription_at(
        Subscription {
            tier: Some("payg".to_owned()),
            character_count: 66_200,
            character_limit: 100_000,
            next_character_count_reset_unix: Some(now_ms / 1_000 + (9 * 24 + 1) * 3_600),
        },
        now_ms,
    )));
    usage.set_dictated_voice_ms(185_000, 2_640_000);

    usage
}

fn preview_cell(
    project: Option<&str>,
    agent: &str,
    model: &str,
    subscription: bool,
    cost_usd: f64,
    tokens: u64,
) -> SpendCell {
    SpendCell {
        project: project.map(str::to_owned),
        agent: agent.into(),
        model: model.into(),
        subscription,
        cost_usd,
        tokens,
        hours: Vec::new(),
    }
}

fn preview_daily(date: &str, project: Option<&str>, cost_usd: f64, tokens: u64) -> UsageTableRow {
    UsageTableRow {
        first: Some(date.to_owned()),
        last: Some(date.to_owned()),
        project: project.map(str::to_owned),
        agent: None,
        cost_usd,
        tokens,
    }
}

fn preview_period_from_cells(cells: Vec<SpendCell>, daily: Vec<UsageTableRow>) -> SpendPeriod {
    use std::{cmp::Reverse, collections::BTreeMap};

    #[derive(Default)]
    struct HarnessAccum {
        cost_usd: f64,
        tokens: u64,
        models: BTreeMap<String, u64>,
    }

    let mut cost_usd = 0.0;
    let mut metered_tokens: u64 = 0;
    let mut subscription_tokens: u64 = 0;
    let mut by_harness: BTreeMap<(String, bool), HarnessAccum> = BTreeMap::new();

    for cell in &cells {
        if cell.subscription {
            subscription_tokens = subscription_tokens.saturating_add(cell.tokens);
        } else {
            cost_usd += cell.cost_usd;
            metered_tokens = metered_tokens.saturating_add(cell.tokens);
        }
        let entry = by_harness
            .entry((cell.agent.to_string(), cell.subscription))
            .or_default();
        entry.cost_usd += cell.cost_usd;
        entry.tokens = entry.tokens.saturating_add(cell.tokens);
        let model_tokens = entry.models.entry(cell.model.to_string()).or_default();
        *model_tokens = model_tokens.saturating_add(cell.tokens);
    }

    let mut harnesses: Vec<HarnessBill> = by_harness
        .into_iter()
        .map(|((agent, subscription), accum)| {
            let mut models: Vec<ModelSpend> = accum
                .models
                .into_iter()
                .map(|(m, t)| ModelSpend {
                    model: m.into(),
                    tokens: t,
                })
                .collect();
            models.sort_by_key(|a| Reverse(a.tokens));
            HarnessBill {
                agent: agent.into(),
                subscription,
                cost_usd: (accum.cost_usd > 0.0).then_some(accum.cost_usd),
                tokens: accum.tokens,
                models,
            }
        })
        .collect();
    harnesses.sort_by(|a, b| {
        let paid_a = if a.subscription {
            0.0
        } else {
            a.cost_usd.unwrap_or(0.0)
        };
        let paid_b = if b.subscription {
            0.0
        } else {
            b.cost_usd.unwrap_or(0.0)
        };
        paid_b
            .partial_cmp(&paid_a)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.tokens.cmp(&a.tokens))
    });

    SpendPeriod {
        cost_usd,
        metered_tokens,
        subscription_tokens,
        harnesses,
        daily,
        cells,
        ..SpendPeriod::default()
    }
}

fn preview_agents(agents: &[(&str, &str, bool)]) -> Vec<InstalledAgent> {
    agents
        .iter()
        .map(|&(name, version, signed_in)| InstalledAgent {
            name: name.to_owned(),
            version: version.to_owned(),
            signed_in: Some(signed_in),
        })
        .collect()
}

fn preview_node(version: &str, behind: Option<&str>, update: Option<NodeUpdate>) -> BeepNode {
    BeepNode {
        version: version.to_owned(),
        behind: behind.map(str::to_owned),
        updatable: true,
        update,
    }
}

pub(crate) fn preview_routines() -> Vec<MachineRoutines> {
    let routine = |id: &str, prompt: &str, schedule: &str, hours: u64| RoutineView {
        id: RoutineId::from(id.to_owned()),
        session: SessionId::from("sess-101".to_owned()),
        prompt: prompt.to_owned(),
        schedule: schedule.to_owned(),
        next: u64::try_from(now_epoch_ms() / 1000).unwrap_or_default() + hours * 3600,
        created_at: 0,
        agent: "claude".to_owned(),
        cwd: String::new(),
        subagent: hours > 5,
        model: None,
        harness: None,
    };
    let ci = routine("ci", "Check the build logs and CI", "every 5h", 2);
    let deps = routine("deps", "Update the dependencies", "every day at 09:00", 30);
    vec![("local-preview".to_owned(), vec![ci, deps])]
}

pub(crate) fn preview_libraries(project: &str) -> ProjectLibraries {
    let library = |skills: &[(&str, &str)], global, pick| SkillLibrary {
        url: "https://git.example.com/acme/skills.git".to_owned(),
        revision: String::new(),
        skills: skills
            .iter()
            .map(|&(name, description)| LibrarySkill {
                name: name.to_owned(),
                description: description.to_owned(),
            })
            .collect(),
        global,
        projects: [(project.to_owned(), pick)].into(),
        chats: Default::default(),
    };

    ProjectLibraries {
        libraries: vec![
            (
                "review-kit".to_owned(),
                library(
                    &[("lint", "Fix lint findings"), ("review", "Review a change")],
                    Pick::None,
                    Pick::Only(["review".to_owned()].into()),
                ),
            ),
            (
                "writing".to_owned(),
                library(&[("docs", "Write short docs")], Pick::All, Pick::None),
            ),
        ],
        keep_out_of_git: true,
    }
}

pub(crate) fn preview_credentials() -> Vec<SavedCredential> {
    let row = |id: &str, service, name: &str, account: &str, env_var: &str| SavedCredential {
        id: id.to_owned(),
        service,
        name: name.to_owned(),
        account: account.to_owned(),
        env_var: env_var.to_owned(),
        default: id == "github",
        unreadable: false,
    };
    let mut rows = vec![row("github", Service::GitHub, "GitHub", "@octo", "")];
    if let Ok(url) = "https://git.example.com".parse() {
        rows.push(row(
            "forgejo",
            Service::Forgejo { url },
            "git.example.com",
            "@octo",
            "",
        ));
    }
    rows.push(row(
        "mistral",
        Service::ApiKey {
            provider: ApiKey::Mistral,
        },
        ApiKey::Mistral.human_readable_name(),
        "…a1b2",
        ApiKey::Mistral.env_var(),
    ));

    rows
}

pub(crate) fn build_preview_seed(root: &std::path::Path) -> PreviewSeed {
    let now_ms = now_epoch_ms();
    let local_id = "local-preview".to_owned();
    let studio_id = "mac-studio-preview".to_owned();
    let air_id = "macbook-air-preview".to_owned();
    let gpu_id = "gpu-box-preview".to_owned();
    let android_id = "android-preview".to_owned();
    let iphone_id = "iphone-preview".to_owned();

    let proj_widget_id = "proj-acme-widget".to_owned();
    let proj_beep_id = "proj-beep".to_owned();
    let proj_mobile_id = "proj-acme-mobile".to_owned();
    let proj_docs_id = "proj-acme-docs".to_owned();
    let proj_engine_id = "proj-platform-engine".to_owned();
    let proj_lab_id = "proj-research-lab".to_owned();
    let proj_infra_id = "proj-infra-deploy".to_owned();
    let proj_hw_id = "proj-local-hardware".to_owned();

    let widget_cwd = root.join("widget");
    let docs_cwd = root.join("docs");
    seed_preview_workspace_files(&widget_cwd, &docs_cwd);

    let machines = vec![
        MachineSummary {
            id: local_id.clone(),
            name: "build-box".to_owned(),
            online: true,
            is_local: true,
            running_sessions: 55,
            free_disk_bytes: Some(54_000_000_000),
            total_disk_bytes: Some(512_000_000_000),
            platform: Some("linux".to_owned()),
            color_index: 0,
            node: Some(preview_node("1.9.0", None, None)),
            agents: Some(preview_agents(&[
                ("claude", "2.1.34", true),
                ("codex", "0.162.1", true),
                ("opencode", "2.2.5", false),
            ])),
        },
        MachineSummary {
            id: studio_id.clone(),
            name: "mac-studio".to_owned(),
            online: true,
            is_local: false,
            running_sessions: 0,
            free_disk_bytes: Some(6_500_000_000),
            total_disk_bytes: Some(1_000_000_000_000),
            platform: Some("macos".to_owned()),
            color_index: 1,
            node: Some(preview_node("1.8.2", Some("1.9.0"), None)),
            agents: Some(preview_agents(&[
                ("claude", "2.1.34", true),
                ("codex", "0.158.0", true),
            ])),
        },
        MachineSummary {
            id: air_id.clone(),
            name: "macbook-air".to_owned(),
            online: true,
            is_local: false,
            running_sessions: 0,
            free_disk_bytes: Some(257_000_000_000),
            total_disk_bytes: Some(512_000_000_000),
            platform: Some("macos".to_owned()),
            color_index: 2,
            node: Some(preview_node(
                "1.8.2",
                Some("1.9.0"),
                Some(NodeUpdate::Restarting {
                    to: "1.9.0".to_owned(),
                    note: "It restarts once its agent sessions are idle.".to_owned(),
                }),
            )),
            agents: Some(Vec::new()),
        },
        MachineSummary {
            id: gpu_id.clone(),
            name: "gpu-box".to_owned(),
            online: true,
            is_local: false,
            running_sessions: 0,
            free_disk_bytes: Some(1_100_000_000_000),
            total_disk_bytes: Some(2_000_000_000_000),
            platform: Some("linux".to_owned()),
            color_index: 3,
            node: Some(preview_node(
                "1.7.0",
                Some("1.9.0"),
                Some(NodeUpdate::Failed(
                    "gpu-box: the download did not finish".to_owned(),
                )),
            )),
            agents: Some(preview_agents(&[
                ("claude", "2.1.30", false),
                ("agy", "1.4.2", true),
            ])),
        },
        MachineSummary {
            id: android_id,
            name: "android".to_owned(),
            online: false,
            is_local: false,
            running_sessions: 0,
            free_disk_bytes: None,
            total_disk_bytes: None,
            platform: Some("android".to_owned()),
            color_index: 4,
            node: None,
            agents: None,
        },
        MachineSummary {
            id: iphone_id,
            name: "iPhone".to_owned(),
            online: false,
            is_local: false,
            running_sessions: 0,
            free_disk_bytes: None,
            total_disk_bytes: None,
            platform: Some("ios".to_owned()),
            color_index: 5,
            node: None,
            agents: None,
        },
    ];

    let projects = vec![
        ProjectSummary {
            id: proj_widget_id.clone(),
            name: "acme/widget".to_owned(),
            local_path: Some(widget_cwd.clone()),
            group: Some("Core".to_owned()),
            active_count: 2,
            needs_you_count: 1,
            pinned: true,
            color_index: 0,
            machine_count: 3,
            primary_machine_name: Some("build-box".to_owned()),
            synced: true,
            last_activity_ms: now_ms - 4 * MINUTE_MS,
            display_name: None,
            url: Some("https://github.com/acme/widget".to_owned()),
            harnesses: None,
        },
        ProjectSummary {
            id: proj_beep_id.clone(),
            name: "example/desktop".to_owned(),
            local_path: Some(root.join("beep")),
            group: Some("example".to_owned()),
            active_count: 2,
            needs_you_count: 1,
            pinned: true,
            color_index: 1,
            machine_count: 4,
            primary_machine_name: Some("build-box".to_owned()),
            synced: true,
            last_activity_ms: now_ms - MINUTE_MS,
            display_name: None,
            url: Some("https://git.example.com/example/desktop".to_owned()),
            harnesses: None,
        },
        ProjectSummary {
            id: proj_mobile_id.clone(),
            name: "acme/mobile".to_owned(),
            local_path: None,
            group: Some("Core".to_owned()),
            active_count: 0,
            needs_you_count: 0,
            pinned: true,
            color_index: 2,
            machine_count: 2,
            primary_machine_name: Some("mac-studio".to_owned()),
            synced: true,
            last_activity_ms: now_ms - 3 * HOUR_MS,
            display_name: None,
            url: None,
            harnesses: None,
        },
        ProjectSummary {
            id: proj_docs_id.clone(),
            name: "acme/docs".to_owned(),
            local_path: Some(docs_cwd.clone()),
            group: Some("Core".to_owned()),
            active_count: 0,
            needs_you_count: 0,
            pinned: true,
            color_index: 3,
            machine_count: 2,
            primary_machine_name: Some("build-box".to_owned()),
            synced: false,
            last_activity_ms: now_ms - HOUR_MS,
            display_name: None,
            url: None,
            harnesses: None,
        },
        ProjectSummary {
            id: proj_engine_id.clone(),
            name: "platform/engine".to_owned(),
            local_path: None,
            group: Some("platform".to_owned()),
            active_count: 0,
            needs_you_count: 0,
            pinned: false,
            color_index: 4,
            machine_count: 2,
            primary_machine_name: Some("gpu-box".to_owned()),
            synced: true,
            last_activity_ms: now_ms - 5 * HOUR_MS,
            display_name: None,
            url: None,
            harnesses: None,
        },
        ProjectSummary {
            id: proj_lab_id.clone(),
            name: "research/lab".to_owned(),
            local_path: None,
            group: Some("research".to_owned()),
            active_count: 0,
            needs_you_count: 0,
            pinned: false,
            color_index: 5,
            machine_count: 2,
            primary_machine_name: Some("gpu-box".to_owned()),
            synced: false,
            last_activity_ms: now_ms - DAY_MS,
            display_name: None,
            url: None,
            harnesses: None,
        },
        ProjectSummary {
            id: proj_infra_id.clone(),
            name: "infra/deploy".to_owned(),
            local_path: None,
            group: Some("infra".to_owned()),
            active_count: 0,
            needs_you_count: 0,
            pinned: false,
            color_index: 6,
            machine_count: 3,
            primary_machine_name: Some("macbook-air".to_owned()),
            synced: true,
            last_activity_ms: now_ms - 2 * DAY_MS,
            display_name: None,
            url: None,
            harnesses: None,
        },
        ProjectSummary {
            id: proj_hw_id.clone(),
            name: "local/hardware-kit".to_owned(),
            local_path: None,
            group: Some("local".to_owned()),
            active_count: 0,
            needs_you_count: 0,
            pinned: false,
            color_index: 7,
            machine_count: 1,
            primary_machine_name: Some("mac-studio".to_owned()),
            synced: false,
            last_activity_ms: now_ms - 4 * DAY_MS,
            display_name: None,
            url: None,
            harnesses: None,
        },
    ];

    let project_groups = vec![ProjectGroupSummary {
        id: "00000000-0000-4000-8000-000000000001".to_owned(),
        name: "Core".to_owned(),
        projects: vec![
            proj_widget_id.clone(),
            proj_mobile_id.clone(),
            proj_docs_id.clone(),
        ],
        folder_hint: Some("acme".to_owned()),
    }];
    let found_folders = vec![
        FoundFolderSummary {
            name: "example/diagram-editor".to_owned(),
            places: vec![
                FoundFolderPlace {
                    machine_id: local_id.clone(),
                    machine_name: "build-box".to_owned(),
                    folder: "/srv/projects/diagram-editor".to_owned(),
                },
                FoundFolderPlace {
                    machine_id: gpu_id.clone(),
                    machine_name: "gpu-box".to_owned(),
                    folder: "/srv/scratch/diagram-editor".to_owned(),
                },
            ],
            agents: vec![
                FoundFolderAgent {
                    agent: "codex".to_owned(),
                    sessions: 3,
                },
                FoundFolderAgent {
                    agent: "claude".to_owned(),
                    sessions: 1,
                },
            ],
            last_activity_ms: now_ms - 24 * MINUTE_MS,
        },
        FoundFolderSummary {
            name: "example/icon-library".to_owned(),
            places: vec![FoundFolderPlace {
                machine_id: local_id.clone(),
                machine_name: "build-box".to_owned(),
                folder: "/srv/projects/icon-library".to_owned(),
            }],
            agents: vec![FoundFolderAgent {
                agent: "codex".to_owned(),
                sessions: 2,
            }],
            last_activity_ms: now_ms - DAY_MS,
        },
    ];

    let s1 = SessionRow {
        is_idle: false,
        manager: false,
        id: "sess-101".to_owned(),
        machine_id: local_id.clone(),
        machine_name: "build-box".to_owned(),
        project_id: Some(proj_widget_id.clone()),
        project_name: Some("acme/widget".to_owned()),
        parent_id: None,
        title: "Implement unified diff pane".to_owned(),
        agent: "claude".to_owned(),
        model: Some("claude-sonnet-4-6".to_owned()),
        status: RowStatus::from_facts(RowStatusFacts {
            working: true,
            ..Default::default()
        }),
        doing: Some("Editing src/diff.rs".to_owned()),
        updated_label: "just now".to_owned(),
        updated_ms: now_ms,
        changed_files: 1,
        cwd: Some(widget_cwd.clone()),
        branch: Some("feat/diff-pane".to_owned()),
        last_message_preview: Some(
            "Tracked old and new line counters per hunk header and added unit coverage.".to_owned(),
        ),
        last_command: Some("cargo test -p beep-controller".to_owned()),
        is_running: true,
    };

    let s2 = SessionRow {
        is_idle: false,
        manager: false,
        id: "sess-102".to_owned(),
        machine_id: local_id.clone(),
        machine_name: "build-box".to_owned(),
        project_id: Some(proj_widget_id.clone()),
        project_name: Some("acme/widget".to_owned()),
        parent_id: None,
        title: "Approve migration script".to_owned(),
        agent: "codex".to_owned(),
        model: Some("gpt-5.4".to_owned()),
        status: RowStatus::from_facts(RowStatusFacts {
            needs_you: true,
            ..Default::default()
        }),
        doing: Some("Run cargo test --workspace".to_owned()),
        updated_label: "3m ago".to_owned(),
        updated_ms: now_ms - 3 * MINUTE_MS,
        changed_files: 0,
        cwd: Some(widget_cwd.clone()),
        branch: Some("fix/migrations".to_owned()),
        last_message_preview: Some("Waiting for approval: Run cargo test --workspace".to_owned()),
        last_command: Some("cargo test --workspace --no-fail-fast".to_owned()),
        is_running: false,
    };

    let s3_running = SessionRow {
        is_idle: false,
        manager: false,
        id: "sess-103".to_owned(),
        machine_id: local_id.clone(),
        machine_name: "build-box".to_owned(),
        project_id: Some(proj_beep_id.clone()),
        project_name: Some("example/desktop".to_owned()),
        parent_id: None,
        title: "Wire live mesh usage bar and machine strip".to_owned(),
        agent: "agy".to_owned(),
        model: Some("gemini-3.1-pro".to_owned()),
        status: RowStatus::from_facts(RowStatusFacts {
            working: true,
            ..Default::default()
        }),
        doing: Some("Running clippy across desktop crates".to_owned()),
        updated_label: "1m ago".to_owned(),
        updated_ms: now_ms - MINUTE_MS,
        changed_files: 4,
        cwd: Some(PathBuf::from("/srv/project/beep")),
        branch: Some("native-gpui".to_owned()),
        last_message_preview: Some(
            "Connected status/1 disk telemetry and usage.msgpack spend pills.".to_owned(),
        ),
        last_command: Some(
            "cargo clippy -p beep-controller -p beep-gpui --all-targets -- -D warnings".to_owned(),
        ),
        is_running: true,
    };

    let s4_needs_you = SessionRow {
        is_idle: false,
        manager: false,
        id: "sess-104".to_owned(),
        machine_id: studio_id.clone(),
        machine_name: "mac-studio".to_owned(),
        project_id: Some(proj_beep_id.clone()),
        project_name: Some("example/desktop".to_owned()),
        parent_id: None,
        title: "Verify notarized macOS bundle layout".to_owned(),
        agent: "claude".to_owned(),
        model: Some("claude-opus-4-6".to_owned()),
        status: RowStatus::from_facts(RowStatusFacts {
            needs_you: true,
            ..Default::default()
        }),
        doing: Some("Sign dev bundle with local certificate?".to_owned()),
        updated_label: "7m ago".to_owned(),
        updated_ms: now_ms - 7 * MINUTE_MS,
        changed_files: 2,
        cwd: Some(PathBuf::from("/srv/project/beep")),
        branch: Some("release/macos-bundle".to_owned()),
        last_message_preview: Some(
            "Entitlements plist is ready; confirm signing identity before packaging.".to_owned(),
        ),
        last_command: Some("python3 scripts/changelog.py check".to_owned()),
        is_running: false,
    };

    let s5_unread = SessionRow {
        is_idle: false,
        manager: false,
        id: "sess-201".to_owned(),
        machine_id: air_id.clone(),
        machine_name: "macbook-air".to_owned(),
        project_id: Some(proj_docs_id.clone()),
        project_name: Some("acme/docs".to_owned()),
        parent_id: None,
        title: "Update architecture guide".to_owned(),
        agent: "claude".to_owned(),
        model: Some("claude-opus-4-6".to_owned()),
        status: RowStatus::from_facts(RowStatusFacts {
            unread: true,
            ..Default::default()
        }),
        doing: None,
        updated_label: "14m ago".to_owned(),
        updated_ms: now_ms - 14 * MINUTE_MS,
        changed_files: 2,
        cwd: Some(docs_cwd),
        branch: Some("main".to_owned()),
        last_message_preview: Some(
            "Documented signed iroh mesh membership and positional MessagePack wire rules."
                .to_owned(),
        ),
        last_command: Some("npm run check".to_owned()),
        is_running: false,
    };

    let idle_seeds = [
        // Last Hour
        IdleSeed {
            id: "sess-202",
            machine_id: &local_id,
            machine_name: "build-box",
            project_id: &proj_beep_id,
            project_name: "example/desktop",
            title: "Review #418",
            agent: "codex",
            model: "gpt-5.4",
            age_ms: 24 * MINUTE_MS,
            age_label: "24m ago",
            preview: "Frame 1 renders in 11.4 ms with socket bind moved off the main thread.",
            last_cmd: Some("cargo run -p beep-gpui -- --bench"),
            branch: "perf/cold-start",
        },
        IdleSeed {
            id: "sess-203",
            machine_id: &studio_id,
            machine_name: "mac-studio",
            project_id: &proj_mobile_id,
            project_name: "acme/mobile",
            title: "Fix iOS simulator screenshot scaling",
            agent: "agy",
            model: "gemini-3.1-pro",
            age_ms: 38 * MINUTE_MS,
            age_label: "38m ago",
            preview: "Normalized Retina pixel dimensions before encoding PNG frames.",
            last_cmd: Some("just ios-build"),
            branch: "fix/sim-dpi",
        },
        IdleSeed {
            id: "sess-204",
            machine_id: &gpu_id,
            machine_name: "gpu-box",
            project_id: &proj_lab_id,
            project_name: "research/lab",
            title: "Profile Whisper quantization throughput",
            agent: "hermes",
            model: "hermes-3-70b",
            age_ms: 52 * MINUTE_MS,
            age_label: "52m ago",
            preview: "Q5_K_M keeps WER unchanged while cutting utterance decode to 42 ms.",
            last_cmd: Some("cargo test -p beep-controller voice"),
            branch: "exp/whisper-q5",
        },
        // Yesterday
        IdleSeed {
            id: "sess-205",
            machine_id: &local_id,
            machine_name: "build-box",
            project_id: &proj_engine_id,
            project_name: "platform/engine",
            title: "Replace shared mutex with bounded actor channel",
            agent: "codex",
            model: "gpt-5.4",
            age_ms: 19 * HOUR_MS,
            age_label: "19h ago",
            preview: "Removed lock contention across worker tasks and verified cancellation.",
            last_cmd: Some("cargo test --workspace"),
            branch: "refactor/actor-queue",
        },
        IdleSeed {
            id: "sess-206",
            machine_id: &air_id,
            machine_name: "macbook-air",
            project_id: &proj_widget_id,
            project_name: "acme/widget",
            title: "Audit keyboard focus rings in command palette",
            agent: "claude",
            model: "claude-sonnet-4-6",
            age_ms: 23 * HOUR_MS,
            age_label: "23h ago",
            preview: "Scoped hover rules to fine pointers and kept focus-visible unscoped.",
            last_cmd: None,
            branch: "ui/focus-rings",
        },
        IdleSeed {
            id: "sess-207",
            machine_id: &local_id,
            machine_name: "build-box",
            project_id: &proj_infra_id,
            project_name: "infra/deploy",
            title: "Rotate staging TLS certificates and verify healthcheck",
            agent: "hermes",
            model: "hermes-3-70b",
            age_ms: 28 * HOUR_MS,
            age_label: "1d ago",
            preview: "All 4 edge listeners reloaded cleanly with zero dropped connections.",
            last_cmd: Some("ansible-playbook site.yml --check"),
            branch: "ops/tls-rotate",
        },
        // Last Week
        IdleSeed {
            id: "sess-208",
            machine_id: &gpu_id,
            machine_name: "gpu-box",
            project_id: &proj_lab_id,
            project_name: "research/lab",
            title: "Add batch evaluation harness for diff summaries",
            agent: "agy",
            model: "gemini-3.1-pro",
            age_ms: 3 * DAY_MS,
            age_label: "3d ago",
            preview: "Added deterministic seed replay and JSONL score export across 200 diffs.",
            last_cmd: Some("pytest tests/test_eval.py"),
            branch: "feat/eval-harness",
        },
        IdleSeed {
            id: "sess-209",
            machine_id: &studio_id,
            machine_name: "mac-studio",
            project_id: &proj_mobile_id,
            project_name: "acme/mobile",
            title: "Wire UniFFI QR pairing sheet on Android",
            agent: "claude",
            model: "claude-sonnet-4-6",
            age_ms: 4 * DAY_MS,
            age_label: "4d ago",
            preview: "ShortTicket uppercase codes now round-trip cleanly through Compose.",
            last_cmd: Some("just android-native-ffi"),
            branch: "feat/qr-pairing",
        },
        IdleSeed {
            id: "sess-210",
            machine_id: &local_id,
            machine_name: "build-box",
            project_id: &proj_engine_id,
            project_name: "platform/engine",
            title: "Prune redundant snapshot serialization tests",
            agent: "codex",
            model: "gpt-5.4",
            age_ms: 6 * DAY_MS,
            age_label: "6d ago",
            preview: "Consolidated 9 duplicate fixtures into 2 property-driven round-trip checks.",
            last_cmd: Some("cargo nextest run"),
            branch: "chore/prune-tests",
        },
        // Older
        IdleSeed {
            id: "sess-211",
            machine_id: &air_id,
            machine_name: "macbook-air",
            project_id: &proj_hw_id,
            project_name: "local/hardware-kit",
            title: "Generate STEP and STL enclosure meshes for BLE sensor",
            agent: "agy",
            model: "gemini-3.1-pro",
            age_ms: 11 * DAY_MS,
            age_label: "11d ago",
            preview: "Wall thickness clears 1.6 mm minimum with snap-fit lid tolerances.",
            last_cmd: None,
            branch: "cad/rev-b",
        },
        IdleSeed {
            id: "sess-212",
            machine_id: &local_id,
            machine_name: "build-box",
            project_id: &proj_infra_id,
            project_name: "infra/deploy",
            title: "Pin container base digests in CI build matrix",
            agent: "hermes",
            model: "hermes-3-70b",
            age_ms: 18 * DAY_MS,
            age_label: "18d ago",
            preview: "Locked bookworm-slim SHA256 digests and verified reproducible image tarballs.",
            last_cmd: Some("docker buildx bake --print"),
            branch: "ci/pin-digests",
        },
        IdleSeed {
            id: "sess-213",
            machine_id: &studio_id,
            machine_name: "mac-studio",
            project_id: &proj_beep_id,
            project_name: "example/desktop",
            title: "Port 2x Retina harness SVG marks to resvg cache",
            agent: "claude",
            model: "claude-sonnet-4-6",
            age_ms: 46 * MINUTE_MS,
            age_label: "46m ago",
            preview: "Rasterized bare monochrome harness vectors at 32x32 with zero box border.",
            last_cmd: Some("cargo test -p beep-gpui icons"),
            branch: "feat/bare-svg-icons",
        },
        IdleSeed {
            id: "sess-214",
            machine_id: &local_id,
            machine_name: "build-box",
            project_id: &proj_beep_id,
            project_name: "example/desktop",
            title: "Fold child subagent rows into parent session counts",
            agent: "agy",
            model: "gemini-3.1-pro",
            age_ms: 5 * HOUR_MS,
            age_label: "5h ago",
            preview: "Top-level project rows fold child parent_id threads and paginate by 40.",
            last_cmd: Some("cargo test -p beep-gpui projects_view"),
            branch: "feat/subagent-folding",
        },
        IdleSeed {
            id: "sess-215",
            machine_id: &air_id,
            machine_name: "macbook-air",
            project_id: &proj_beep_id,
            project_name: "example/desktop",
            title: "Verify lenient MessagePack reader on appended wire fields",
            agent: "codex",
            model: "gpt-5.4",
            age_ms: 16 * HOUR_MS,
            age_label: "16h ago",
            preview: "Confirmed older node frames decode with serde defaults intact.",
            last_cmd: Some("cargo test -p beep-proto"),
            branch: "test/wire-compat",
        },
        IdleSeed {
            id: "sess-216",
            machine_id: &gpu_id,
            machine_name: "gpu-box",
            project_id: &proj_beep_id,
            project_name: "example/desktop",
            title: "Add deterministic pixel-art horizon scenes for project pages",
            agent: "claude",
            model: "claude-opus-4-6",
            age_ms: 2 * DAY_MS,
            age_label: "2d ago",
            preview: "Cached 1280x720 BGRA8 horizon floor textures keyed by project hash.",
            last_cmd: Some("cargo test -p beep-gpui painted_art"),
            branch: "art/horizon-floor",
        },
        IdleSeed {
            id: "sess-217",
            machine_id: &local_id,
            machine_name: "build-box",
            project_id: &proj_beep_id,
            project_name: "example/desktop",
            title: "Tighten right-dock tab padding at 1440px viewport width",
            agent: "hermes",
            model: "hermes-3-70b",
            age_ms: 5 * DAY_MS,
            age_label: "5d ago",
            preview: "Fit Files, Changes, Artifacts, and Agents tabs without label clipping.",
            last_cmd: Some("cargo clippy -p beep-gpui --all-targets -- -D warnings"),
            branch: "fix/dock-tabs",
        },
    ];

    let subagent_seeds = [
        (
            "sess-102-sub-1",
            &local_id,
            "build-box",
            &proj_widget_id,
            "acme/widget",
            "sess-102",
            "Audit SQL migration down-scripts for idempotency",
            "codex",
            "gpt-5.4",
            4 * MINUTE_MS,
            "4m ago",
            Some(widget_cwd.clone()),
            "fix/migrations",
            "Verified 6 reversible DDL steps against clean SQLite temp schema.",
        ),
        (
            "sess-102-sub-2",
            &local_id,
            "build-box",
            &proj_widget_id,
            "acme/widget",
            "sess-102",
            "Check foreign-key cascade constraints on session table",
            "claude",
            "claude-sonnet-4-6",
            5 * MINUTE_MS,
            "5m ago",
            Some(widget_cwd.clone()),
            "fix/migrations",
            "Confirmed ON DELETE CASCADE covers child checkpoints and tool logs.",
        ),
        (
            "sess-102-sub-3",
            &studio_id,
            "mac-studio",
            &proj_widget_id,
            "acme/widget",
            "sess-102",
            "Benchmark migration DryRun fixture on 10k rows",
            "agy",
            "gemini-3.1-pro",
            6 * MINUTE_MS,
            "6m ago",
            Some(widget_cwd),
            "fix/migrations",
            "Batch index rebuild completes in 18 ms with WAL enabled.",
        ),
        (
            "sess-103-sub-1",
            &local_id,
            "build-box",
            &proj_beep_id,
            "example/desktop",
            "sess-103",
            "Inspect center.css project split and status strip rules",
            "claude",
            "claude-sonnet-4-6",
            2 * MINUTE_MS,
            "2m ago",
            Some(PathBuf::from("/srv/project/beep")),
            "native-gpui",
            "Mapped .pj-split 236px nav rail and 5-row .pj-scroll session cap.",
        ),
        (
            "sess-103-sub-2",
            &studio_id,
            "mac-studio",
            &proj_beep_id,
            "example/desktop",
            "sess-103",
            "Verify dark and light Linear palette contrast ratios",
            "codex",
            "gpt-5.4",
            3 * MINUTE_MS,
            "3m ago",
            Some(PathBuf::from("/srv/project/beep")),
            "native-gpui",
            "Confirmed #151617 hairline panels and #212226 borders match skins.css.",
        ),
    ];

    let mut sessions = vec![
        s1.clone(),
        s2.clone(),
        s3_running.clone(),
        s4_needs_you.clone(),
        s5_unread,
    ];
    for item in idle_seeds {
        sessions.push(SessionRow {
            is_idle: matches!(item.id, "sess-202" | "sess-203" | "sess-204"),
            manager: false,
            id: item.id.to_owned(),
            machine_id: item.machine_id.to_owned(),
            machine_name: item.machine_name.to_owned(),
            project_id: Some(item.project_id.to_owned()),
            project_name: Some(item.project_name.to_owned()),
            parent_id: None,
            title: item.title.to_owned(),
            agent: item.agent.to_owned(),
            model: Some(item.model.to_owned()),
            status: RowStatus::Idle,
            doing: None,
            updated_label: item.age_label.to_owned(),
            updated_ms: now_ms - item.age_ms,
            changed_files: 0,
            cwd: Some(PathBuf::from(format!("/srv/project/{}", item.project_name))),
            branch: Some(item.branch.to_owned()),
            last_message_preview: Some(item.preview.to_owned()),
            last_command: item.last_cmd.map(str::to_owned),
            is_running: false,
        });
    }
    for (
        id,
        m_id,
        m_name,
        p_id,
        p_name,
        parent,
        title,
        agent,
        model,
        age_ms,
        age_lbl,
        cwd,
        branch,
        preview,
    ) in subagent_seeds
    {
        sessions.push(SessionRow {
            is_idle: false,
            manager: false,
            id: id.to_owned(),
            machine_id: m_id.to_owned(),
            machine_name: m_name.to_owned(),
            project_id: Some(p_id.to_owned()),
            project_name: Some(p_name.to_owned()),
            parent_id: Some(parent.to_owned()),
            title: title.to_owned(),
            agent: agent.to_owned(),
            model: Some(model.to_owned()),
            status: RowStatus::Idle,
            doing: None,
            updated_label: age_lbl.to_owned(),
            updated_ms: now_ms - age_ms,
            changed_files: 0,
            cwd,
            branch: Some(branch.to_owned()),
            last_message_preview: Some(preview.to_owned()),
            last_command: None,
            is_running: false,
        });
    }

    let usage = preview_usage();

    let git_notices = vec![
        ForgeNotice {
            id: "git:github.com:example/desktop#418".to_owned(),
            kind: ForgeNoticeKind::PullRequest,
            title: "Wire native GPUI command center onto live mesh state".to_owned(),
            project_name: "example/desktop".to_owned(),
            project_color_index: 1,
            subtitle: "#418 · Review requested · 3 comments".to_owned(),
            action_label: "Review PR".to_owned(),
            secondary_action: Some("Open in browser".to_owned()),
            url: Some("https://github.com/example/desktop/pull/418".to_owned()),
            needs_you: true,
            machine_id: None,
            session_id: None,
            updated_ms: now_ms - 5 * MINUTE_MS,
            item_number: Some(418),
            labels: vec!["desktop".to_owned(), "enhancement".to_owned()],
            item: ForgeItemState {
                opened_ms: now_ms - DAY_MS,
                review_requested: true,
                ..ForgeItemState::default()
            },
        },
        ForgeNotice {
            id: "git:github.com:acme/widget#192".to_owned(),
            kind: ForgeNoticeKind::PullRequest,
            title: "Fix QUIC stream reconnect race after sleep".to_owned(),
            project_name: "acme/widget".to_owned(),
            project_color_index: 0,
            subtitle: "#192 · Checks failing · 2 comments".to_owned(),
            action_label: "Fix checks".to_owned(),
            secondary_action: Some("Open in browser".to_owned()),
            url: Some("https://github.com/example/widget/pull/192".to_owned()),
            needs_you: true,
            machine_id: None,
            session_id: None,
            updated_ms: now_ms - 11 * MINUTE_MS,
            item_number: Some(192),
            labels: vec!["bug".to_owned(), "networking".to_owned()],
            item: ForgeItemState {
                opened_ms: now_ms - 2 * DAY_MS,
                authored: true,
                checks_failing: true,
                ..ForgeItemState::default()
            },
        },
        ForgeNotice {
            id: "git:github.com:example/desktop#415".to_owned(),
            kind: ForgeNoticeKind::PullRequest,
            title: "Add shader warm-up cache for instant cold window launch".to_owned(),
            project_name: "example/desktop".to_owned(),
            project_color_index: 1,
            subtitle: "#415 · Approved · 1 comment".to_owned(),
            action_label: "Open PR".to_owned(),
            secondary_action: None,
            url: Some("https://github.com/example/desktop/pull/415".to_owned()),
            needs_you: false,
            machine_id: None,
            session_id: None,
            updated_ms: now_ms - 47 * MINUTE_MS,
            item_number: Some(415),
            labels: vec!["performance".to_owned()],
            item: ForgeItemState {
                opened_ms: now_ms - 3 * DAY_MS,
                authored: true,
                review: ForgeReview::Approved,
                ..ForgeItemState::default()
            },
        },
        ForgeNotice {
            id: "git:github.com:example/desktop#421".to_owned(),
            kind: ForgeNoticeKind::PullRequest,
            title: "Rebuild project split overview with folded subagent counts".to_owned(),
            project_name: "example/desktop".to_owned(),
            project_color_index: 1,
            subtitle: "#421 · Checks passing · 2 comments".to_owned(),
            action_label: "Open PR".to_owned(),
            secondary_action: None,
            url: Some("https://github.com/example/desktop/pull/421".to_owned()),
            needs_you: false,
            machine_id: None,
            session_id: None,
            updated_ms: now_ms - 18 * MINUTE_MS,
            item_number: Some(421),
            labels: vec!["desktop".to_owned()],
            item: ForgeItemState {
                opened_ms: now_ms - 5 * HOUR_MS,
                authored: true,
                ..ForgeItemState::default()
            },
        },
        ForgeNotice {
            id: "git:github.com:example/desktop#419".to_owned(),
            kind: ForgeNoticeKind::PullRequest,
            title: "Paginate project session history in 40-row windows".to_owned(),
            project_name: "example/desktop".to_owned(),
            project_color_index: 1,
            subtitle: "#419 · Draft".to_owned(),
            action_label: "Open PR".to_owned(),
            secondary_action: None,
            url: Some("https://github.com/example/desktop/pull/419".to_owned()),
            needs_you: false,
            machine_id: None,
            session_id: None,
            updated_ms: now_ms - 2 * HOUR_MS,
            item_number: Some(419),
            labels: vec!["enhancement".to_owned()],
            item: ForgeItemState {
                opened_ms: now_ms - 4 * DAY_MS,
                draft: true,
                ..ForgeItemState::default()
            },
        },
        ForgeNotice {
            id: "git:github.com:example/desktop#420".to_owned(),
            kind: ForgeNoticeKind::Issue,
            title: "Fold child subagents under parent sessions in project history".to_owned(),
            project_name: "example/desktop".to_owned(),
            project_color_index: 1,
            subtitle: "#420 · area: desktop · enhancement".to_owned(),
            action_label: "Open issue".to_owned(),
            secondary_action: None,
            url: Some("https://github.com/example/desktop/issues/420".to_owned()),
            needs_you: false,
            machine_id: None,
            session_id: None,
            updated_ms: now_ms - 35 * MINUTE_MS,
            item_number: Some(420),
            labels: vec!["area: desktop".to_owned(), "enhancement".to_owned()],
            item: ForgeItemState {
                opened_ms: now_ms - HOUR_MS,
                ..ForgeItemState::default()
            },
        },
        ForgeNotice {
            id: "git:github.com:example/desktop#412".to_owned(),
            kind: ForgeNoticeKind::Issue,
            title: "Keep right-dock tabs unclipped at 1440px with branch chip open".to_owned(),
            project_name: "example/desktop".to_owned(),
            project_color_index: 1,
            subtitle: "#412 · area: desktop · bug".to_owned(),
            action_label: "Open issue".to_owned(),
            secondary_action: None,
            url: Some("https://github.com/example/desktop/issues/412".to_owned()),
            needs_you: false,
            machine_id: None,
            session_id: None,
            updated_ms: now_ms - 6 * HOUR_MS,
            item_number: Some(412),
            labels: vec!["area: desktop".to_owned(), "bug".to_owned()],
            item: ForgeItemState {
                opened_ms: now_ms - 6 * DAY_MS,
                ..ForgeItemState::default()
            },
        },
        ForgeNotice {
            id: "git:github.com:acme/mobile#87".to_owned(),
            kind: ForgeNoticeKind::Issue,
            title: "Support hardware keyboard shortcuts on tablet".to_owned(),
            project_name: "acme/mobile".to_owned(),
            project_color_index: 2,
            subtitle: "#87 · Assigned · 4 comments".to_owned(),
            action_label: "Open issue".to_owned(),
            secondary_action: None,
            url: Some("https://github.com/example/mobile/issues/87".to_owned()),
            needs_you: true,
            machine_id: None,
            session_id: None,
            updated_ms: now_ms - 3 * HOUR_MS,
            item_number: Some(87),
            labels: vec!["accessibility".to_owned()],
            item: ForgeItemState {
                opened_ms: now_ms - 12 * DAY_MS,
                assigned: true,
                ..ForgeItemState::default()
            },
        },
        ForgeNotice {
            id: "git:github.com:platform/engine#64".to_owned(),
            kind: ForgeNoticeKind::PullRequest,
            title: "Zero-copy ring buffer for telemetry frames".to_owned(),
            project_name: "platform/engine".to_owned(),
            project_color_index: 4,
            subtitle: "#64 · Draft".to_owned(),
            action_label: "Open PR".to_owned(),
            secondary_action: None,
            url: Some("https://github.com/example/engine/pull/64".to_owned()),
            needs_you: false,
            machine_id: None,
            session_id: None,
            updated_ms: now_ms - 21 * HOUR_MS,
            item_number: Some(64),
            labels: vec!["performance".to_owned()],
            item: ForgeItemState {
                opened_ms: now_ms - 2 * DAY_MS,
                draft: true,
                ..ForgeItemState::default()
            },
        },
        ForgeNotice {
            id: "git:github.com:acme/docs#31".to_owned(),
            kind: ForgeNoticeKind::Issue,
            title: "Document offline Git sync handoff guarantees".to_owned(),
            project_name: "acme/docs".to_owned(),
            project_color_index: 3,
            subtitle: "#31 · Authored".to_owned(),
            action_label: "Open issue".to_owned(),
            secondary_action: None,
            url: Some("https://github.com/example/docs/issues/31".to_owned()),
            needs_you: false,
            machine_id: None,
            session_id: None,
            updated_ms: now_ms - 2 * DAY_MS,
            item_number: Some(31),
            labels: vec!["documentation".to_owned()],
            item: ForgeItemState {
                opened_ms: now_ms - 40 * DAY_MS,
                authored: true,
                ..ForgeItemState::default()
            },
        },
    ];

    let terminals = vec![
        TerminalSummary {
            id: "term-preview-1".to_owned(),
            machine_id: local_id.clone(),
            machine_name: "build-box".to_owned(),
            title: "cargo watch -x 'check -p beep-gpui'".to_owned(),
            cwd: Some("/srv/project/beep".to_owned()),
            running: true,
            project: None,
            started_ms: Some(now_ms - 10 * MINUTE_MS),
            ended: None,
        },
        TerminalSummary {
            id: "term-preview-2".to_owned(),
            machine_id: studio_id.clone(),
            machine_name: "mac-studio".to_owned(),
            title: "just ios-sim-run".to_owned(),
            cwd: Some("/srv/project/mobile".to_owned()),
            running: true,
            project: None,
            started_ms: Some(now_ms - 10 * MINUTE_MS),
            ended: None,
        },
        TerminalSummary {
            id: "term-preview-3".to_owned(),
            machine_id: gpu_id,
            machine_name: "gpu-box".to_owned(),
            title: "python3 scripts/eval_suite.py".to_owned(),
            cwd: Some("/srv/project/lab".to_owned()),
            running: true,
            project: None,
            started_ms: Some(now_ms - 10 * MINUTE_MS),
            ended: None,
        },
        TerminalSummary {
            id: "term-preview-4".to_owned(),
            machine_id: air_id,
            machine_name: "macbook-air".to_owned(),
            title: "git status -sb".to_owned(),
            cwd: Some("/srv/project/docs".to_owned()),
            running: false,
            project: None,
            started_ms: Some(now_ms - HOUR_MS),
            ended: Some("exited 0".to_owned()),
        },
    ];

    let s1_entries = vec![
        ChatEntry {
            id: "preview-1".to_owned(),
            kind: ChatEntryKind::User,
            markdown: "Add hunk line numbers to the diff parser and keep allocation small."
                .to_owned(),
            timestamp_label: Some("09:40".to_owned()),
        },
        ChatEntry {
            id: "preview-2".to_owned(),
            kind: ChatEntryKind::Assistant {
                agent: "claude".to_owned(),
                model: Some("claude-sonnet-4-6".to_owned()),
                tools: vec![
                    ToolStep {
                        id: "tool-1".to_owned(),
                        label: "Read src/diff.rs".to_owned(),
                        detail: Some("lines 1..157".to_owned()),
                        running: false,
                        failed: false,
                        started_at_secs: None,
                    },
                    ToolStep {
                        id: "tool-2".to_owned(),
                        label: "cargo test -p beep-controller".to_owned(),
                        detail: Some("running unit tests".to_owned()),
                        running: true,
                        failed: false,
                        started_at_secs: None,
                    },
                ],
            },
            markdown: "Tracked old and new line counters per hunk header and added unit coverage."
                .to_owned(),
            timestamp_label: Some("09:41".to_owned()),
        },
    ];

    let s1_todos = vec![
        TodoItem {
            text: "Parse hunk headers into old/new start lines".to_owned(),
            status: TodoStatus::Completed,
        },
        TodoItem {
            text: "Verify diff pane rendering on large hunks".to_owned(),
            status: TodoStatus::InProgress,
        },
    ];

    let s2_entries = vec![
        ChatEntry {
            id: "preview-s2-1".to_owned(),
            kind: ChatEntryKind::User,
            markdown: "Check the migration script against an empty directory.".to_owned(),
            timestamp_label: Some("09:35".to_owned()),
        },
        ChatEntry {
            id: "preview-s2-2".to_owned(),
            kind: ChatEntryKind::SystemNote,
            markdown: "Waiting for approval: Run cargo test --workspace".to_owned(),
            timestamp_label: Some("09:37".to_owned()),
        },
    ];

    let s3_entries = vec![
        ChatEntry {
            id: "preview-s3-1".to_owned(),
            kind: ChatEntryKind::User,
            markdown: "Wire live usage pills and disk health telemetry onto AppController."
                .to_owned(),
            timestamp_label: Some("09:44".to_owned()),
        },
        ChatEntry {
            id: "preview-s3-2".to_owned(),
            kind: ChatEntryKind::Assistant {
                agent: "agy".to_owned(),
                model: Some("gemini-3.1-pro".to_owned()),
                tools: vec![ToolStep {
                    id: "tool-s3-1".to_owned(),
                    label:
                        "cargo clippy -p beep-controller -p beep-gpui --all-targets -- -D warnings"
                            .to_owned(),
                    detail: Some("checking workspace targets".to_owned()),
                    running: true,
                    failed: false,
                    started_at_secs: None,
                }],
            },
            markdown: "Connected status/1 disk telemetry and usage.msgpack spend pills.".to_owned(),
            timestamp_label: Some("09:45".to_owned()),
        },
    ];

    let s4_entries = vec![
        ChatEntry {
            id: "preview-s4-1".to_owned(),
            kind: ChatEntryKind::User,
            markdown: "Prepare the signed macOS app bundle and verify entitlements.".to_owned(),
            timestamp_label: Some("09:30".to_owned()),
        },
        ChatEntry {
            id: "preview-s4-2".to_owned(),
            kind: ChatEntryKind::SystemNote,
            markdown: "Waiting for confirmation: Sign dev bundle with local certificate?"
                .to_owned(),
            timestamp_label: Some("09:32".to_owned()),
        },
    ];

    let mut transcripts = HashMap::new();
    transcripts.insert(
        (s1.machine_id.clone(), s1.id.clone()),
        (s1_entries.clone(), s1_todos.clone()),
    );
    transcripts.insert((s2.machine_id.clone(), s2.id.clone()), (s2_entries, vec![]));
    transcripts.insert(
        (s3_running.machine_id.clone(), s3_running.id.clone()),
        (s3_entries, vec![]),
    );
    transcripts.insert(
        (s4_needs_you.machine_id.clone(), s4_needs_you.id.clone()),
        (s4_entries, vec![]),
    );

    let mut pending_questions = HashMap::new();
    pending_questions.insert(
        (s2.machine_id.clone(), s2.id.clone()),
        PendingQuestion {
            id: "1".to_owned(),
            text: "Run cargo test --workspace".to_owned(),
            detail: Some("cargo test --workspace --no-fail-fast".to_owned()),
            options: vec![
                QuestionOption {
                    id: "allow_once".to_owned(),
                    label: "Allow once".to_owned(),
                    description: Some("Run this command once".to_owned()),
                },
                QuestionOption {
                    id: "allow_always".to_owned(),
                    label: "Always allow".to_owned(),
                    description: Some("Allow matching commands in this session".to_owned()),
                },
                QuestionOption {
                    id: "reject_once".to_owned(),
                    label: "Decline".to_owned(),
                    description: Some("Skip command and reply to agent".to_owned()),
                },
            ],
            allow_free_text: true,
        },
    );
    pending_questions.insert(
        (s4_needs_you.machine_id.clone(), s4_needs_you.id.clone()),
        PendingQuestion {
            id: "2".to_owned(),
            text: "Sign dev bundle with local certificate?".to_owned(),
            detail: Some("codesign --force --sign Developer Beep.app".to_owned()),
            options: vec![
                QuestionOption {
                    id: "sign_dev".to_owned(),
                    label: "Sign bundle".to_owned(),
                    description: Some("Use local developer identity".to_owned()),
                },
                QuestionOption {
                    id: "skip_sign".to_owned(),
                    label: "Skip signing".to_owned(),
                    description: Some("Build unsigned archive only".to_owned()),
                },
            ],
            allow_free_text: true,
        },
    );

    let devices = vec![
        DeviceSummary {
            id: "sim-iphone-16-pro".to_owned(),
            name: "iPhone 16 Pro".to_owned(),
            machine_id: studio_id.clone(),
            machine_name: "mac-studio".to_owned(),
            kind: DeviceKind::IosSimulator,
            booted: true,
            os_version: Some("iOS 18.2".to_owned()),
        },
        DeviceSummary {
            id: "emu-pixel-9".to_owned(),
            name: "Pixel 9".to_owned(),
            machine_id: local_id,
            machine_name: "build-box".to_owned(),
            kind: DeviceKind::AndroidEmulator,
            booted: false,
            os_version: Some("Android 16".to_owned()),
        },
    ];

    let sample_diff = parse_unified_diff(
        "\
diff --git a/src/diff.rs b/src/diff.rs
index 1111111..2222222 100644
--- a/src/diff.rs
+++ b/src/diff.rs
@@ -1,4 +1,5 @@
 pub fn parse_unified_diff(raw: &str, branch: Option<String>) -> WorktreeDiff {
     let mut files = Vec::new();
+    let mut old_ln: u32 = 0;
     let mut new_ln: u32 = 0;
 }
",
        Some("feat/diff-pane".to_owned()),
    );

    let active_worktree = s1.cwd.clone();
    let open_session = Some(SessionDetail {
        context_usage: None,
        tokens: 0,
        spent_micros: None,
        row: s1,
        entries: s1_entries,
        todos: s1_todos,
        load: TranscriptLoad::Loaded,
        can_reply: true,
        pending_question: None,
        queued_messages: Vec::new(),
        worktrees: Vec::new(),
        active_worktree,
        manual_worktree: false,
    });

    let models = vec![
        ModelChoice {
            agent: "claude".to_owned(),
            model_id: "claude-sonnet-4-6".to_owned(),
            label: "Claude Sonnet 4.6".to_owned(),
        },
        ModelChoice {
            agent: "claude".to_owned(),
            model_id: "claude-opus-4-6".to_owned(),
            label: "Claude Opus 4.6".to_owned(),
        },
        ModelChoice {
            agent: "codex".to_owned(),
            model_id: "gpt-5.4".to_owned(),
            label: "GPT-5.4".to_owned(),
        },
        ModelChoice {
            agent: "agy".to_owned(),
            model_id: "gemini-3.1-pro".to_owned(),
            label: "Gemini 3.1 Pro".to_owned(),
        },
        ModelChoice {
            agent: "hermes".to_owned(),
            model_id: "hermes-3-70b".to_owned(),
            label: "Hermes 3 70B".to_owned(),
        },
    ];

    PreviewSeed {
        banner: MeshBanner::Ready {
            machine_name: "build-box".to_owned(),
            online_machines: 4,
        },
        machines,
        projects,
        project_groups,
        found_folders,
        sessions,
        open_session,
        open_diff: Some(sample_diff),
        models,
        model_rules: HashMap::from([(
            "claude".to_owned(),
            ModelRules {
                naming: ModelNaming::Listed { others: true },
                default: Some("Claude Opus 4.6".to_owned()),
            },
        )]),
        usage,
        git_notices,
        terminals,
        transcripts,
        pending_questions,
        devices,
        notes: preview_notes(&studio_id),
    }
}

fn preview_notes(machine: &str) -> Vec<Note> {
    let ago = |minutes: u64| now_ms().saturating_sub(minutes * 60_000);
    let told = |session: &str, question: Option<u32>, title: &str, body: &str| {
        let key = AgentNoticeKey {
            machine_id: machine.to_owned(),
            agent: "claude".to_owned(),
            session: session.to_owned().into(),
            question,
            machine_name: "mac-studio".to_owned(),
        };
        let notice = Notice {
            title: title.to_owned(),
            body: body.to_owned(),
            session_id: key.to_string(),
            cwd: String::new(),
        };
        Note::from_agent(&key, &notice)
    };

    vec![
        Note {
            at_ms: ago(7),
            allow_deny: true,
            ..told(
                "sess-104",
                Some(1),
                "example/desktop: Verify notarized macOS bundle layout",
                "Sign dev bundle with local certificate?",
            )
        },
        Note {
            at_ms: ago(12),
            ..told(
                "sess-done",
                None,
                "acme/widget: Fix the diff counters",
                "The tests pass. I changed `src/diff.rs` and added two cases.",
            )
        },
        Note {
            text: "acme/widget#42".to_owned(),
            at_ms: ago(24),
            target: Some(NoteTarget::Link(
                "https://git.example.com/acme/widget/pulls/42".to_owned(),
            )),
            ..Note::new(
                NoteKind::ReviewRequested,
                "review:https://git.example.com/acme/widget/pulls/42:1".to_owned(),
                "Review requested: Cache the project index".to_owned(),
                "acme/widget".to_owned(),
            )
        },
        Note {
            at_ms: ago(190),
            read: true,
            done: true,
            ..Note::new(
                NoteKind::Offline,
                format!("{MACHINE}gpu-box"),
                "gpu-box went offline".to_owned(),
                "gpu-box".to_owned(),
            )
        },
        Note {
            at_ms: ago(200),
            read: true,
            ..Note::conflict(
                "acme/widget",
                "mac-studio-preview",
                "mac-studio".to_owned(),
                &["src/diff.rs".to_owned(), "src/lib.rs".to_owned()].into(),
            )
        },
        Note {
            at_ms: ago(210),
            read: true,
            ..Note::new(
                NoteKind::MoveFailed,
                "move:sess-101:1".to_owned(),
                "Moving a session to gpu-box failed".to_owned(),
                "acme/widget".to_owned(),
            )
        },
        Note {
            at_ms: ago(220),
            read: true,
            done: true,
            ..Note::new(
                NoteKind::SkillConflict,
                "skill:review".to_owned(),
                "Skill review differs on build-box and gpu-box".to_owned(),
                "Skills".to_owned(),
            )
        },
        Note {
            at_ms: ago(230),
            read: true,
            ..Note::removed("container-preview", "ci-container".to_owned())
        },
    ]
}

fn seed_preview_workspace_files(widget_cwd: &std::path::Path, docs_cwd: &std::path::Path) {
    let widget_src = widget_cwd.join("src");
    let _ = std::fs::create_dir_all(&widget_src);
    let _ = std::fs::create_dir_all(docs_cwd);

    let _ = std::fs::write(
        widget_src.join("diff.rs"),
        "\
/// Parses unified diff hunks and tracks old and new line counters.
pub fn parse_unified_diff(raw: &str, branch: Option<String>) -> usize {
    let _ = branch;
    let mut old_ln: u32 = 0;
    let mut new_ln: u32 = 0;
    for line in raw.lines() {
        if line.starts_with('+') && !line.starts_with(\"+++\") {
            new_ln = new_ln.saturating_add(1);
        } else if line.starts_with('-') && !line.starts_with(\"---\") {
            old_ln = old_ln.saturating_add(1);
        }
    }
    (old_ln + new_ln) as usize
}
",
    );

    let _ = std::fs::write(
        widget_cwd.join("README.md"),
        "\
# acme/widget

Sample preview workspace for Beep GPUI.

- `src/diff.rs`: unified diff line counter
- `diagram.svg`: vector architecture preview
- `cube.obj`: 8-vertex unit cube 3D mesh
- `budget.xlsx`: two-sheet part budget
- `parts.csv`: part list
",
    );

    let _ = std::fs::write(
        widget_cwd.join("diagram.svg"),
        "\
<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"360\" height=\"180\" viewBox=\"0 0 360 180\">
  <rect width=\"360\" height=\"180\" rx=\"12\" fill=\"#171717\"/>
  <rect x=\"24\" y=\"56\" width=\"92\" height=\"68\" rx=\"8\" fill=\"#1F1F1F\" stroke=\"#363636\" stroke-width=\"1.5\"/>
  <circle cx=\"42\" cy=\"74\" r=\"4\" fill=\"#4CB782\"/>
  <rect x=\"54\" y=\"71\" width=\"46\" height=\"6\" rx=\"3\" fill=\"#E7E7E7\"/>
  <rect x=\"38\" y=\"92\" width=\"64\" height=\"5\" rx=\"2.5\" fill=\"#8E8E93\"/>
  <line x1=\"116\" y1=\"90\" x2=\"144\" y2=\"90\" stroke=\"#636366\" stroke-width=\"1.5\"/>
  <rect x=\"144\" y=\"56\" width=\"92\" height=\"68\" rx=\"8\" fill=\"#1F1F1F\" stroke=\"#363636\" stroke-width=\"1.5\"/>
  <circle cx=\"162\" cy=\"74\" r=\"4\" fill=\"#F59E0B\"/>
  <rect x=\"174\" y=\"71\" width=\"46\" height=\"6\" rx=\"3\" fill=\"#E7E7E7\"/>
  <rect x=\"158\" y=\"92\" width=\"64\" height=\"5\" rx=\"2.5\" fill=\"#8E8E93\"/>
  <line x1=\"236\" y1=\"90\" x2=\"264\" y2=\"90\" stroke=\"#636366\" stroke-width=\"1.5\"/>
  <rect x=\"264\" y=\"56\" width=\"72\" height=\"68\" rx=\"8\" fill=\"#262626\" stroke=\"#4CB782\" stroke-width=\"1.5\"/>
  <rect x=\"280\" y=\"74\" width=\"40\" height=\"6\" rx=\"3\" fill=\"#E7E7E7\"/>
  <rect x=\"280\" y=\"92\" width=\"28\" height=\"5\" rx=\"2.5\" fill=\"#4CB782\"/>
</svg>
",
    );

    let parts: String = ["bearing 608", "M3 insert", "GT2 belt", "stepper"]
        .iter()
        .cycle()
        .take(400)
        .enumerate()
        .map(|(at, part)| format!("{part},{},\"Acme, Inc\",lot {}\n", at % 9 + 1, at + 1))
        .collect();
    let _ = std::fs::write(
        widget_cwd.join("parts.csv"),
        format!("part,qty,supplier,lot\n{parts}"),
    );

    #[cfg(feature = "desktop")]
    if let Ok(workbook) = crate::sheets::xlsx::create(&[
        (
            "Budget",
            &[
                &["Item", "Qty", "Unit price", "Total", "In stock"],
                &["Stepper motor", "3", "11.5", "=B2*C2", "true"],
                &["GT2 belt, 2 m", "2", "3.9", "=B3*C3", "true"],
                &["Bearing 608", "8", "0.35", "=B4*C4", "false"],
                &["Heated bed", "1", "24", "=B5*C5", "false"],
                &["Total", "", "", "=SUM(D2:D5)", ""],
            ],
        ),
        ("Notes", &[&["Order before Friday"]]),
    ]) {
        let _ = std::fs::write(widget_cwd.join("budget.xlsx"), workbook);
    }

    let _ = std::fs::write(
        widget_cwd.join("cube.obj"),
        "\
# 8-vertex unit cube
v -0.5 -0.5  0.5
v  0.5 -0.5  0.5
v  0.5  0.5  0.5
v -0.5  0.5  0.5
v -0.5 -0.5 -0.5
v  0.5 -0.5 -0.5
v  0.5  0.5 -0.5
v -0.5  0.5 -0.5
vn  0.0  0.0  1.0
vn  0.0  0.0 -1.0
vn  1.0  0.0  0.0
vn -1.0  0.0  0.0
vn  0.0  1.0  0.0
vn  0.0 -1.0  0.0
f 1//1 2//1 3//1 4//1
f 6//2 5//2 8//2 7//2
f 2//3 6//3 7//3 3//3
f 5//4 1//4 4//4 8//4
f 4//5 3//5 7//5 8//5
f 5//6 6//6 2//6 1//6
",
    );
}
