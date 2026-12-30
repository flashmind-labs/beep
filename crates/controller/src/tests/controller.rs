use super::*;
use crate::events::FnSink;
use crate::voice::VoiceStatus;
use beep_proto::{
    AgentEntry, AgentEntryKind, AgentQuestion, AgentStatus, AgentToolCall, MachineSession,
};
use std::{process::Command, sync::Mutex as StdMutex, time::SystemTime};
use tempfile::TempDir;
use tokio::sync::Notify;

#[derive(Default)]
struct RecordingSink {
    events: StdMutex<Vec<AppEvent>>,
    notify: Notify,
}

impl RecordingSink {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn snapshot(&self) -> Vec<AppEvent> {
        self.events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    async fn wait_for(&self, pred: impl Fn(&AppEvent) -> bool) -> AppEvent {
        loop {
            let notified = self.notify.notified();
            if let Some(found) = self
                .events
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .find(|ev| pred(ev))
                .cloned()
            {
                return found;
            }
            notified.await;
        }
    }
}

impl crate::events::UiSink for RecordingSink {
    fn emit(&self, event: AppEvent) {
        self.events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event);
        self.notify.notify_waiters();
    }
}

#[tokio::test]
async fn offline_preview_seeds_snapshot_and_delivers_sink_events() {
    let dir = TempDir::new().expect("temp dir");
    let paths = AppPaths::new(dir.path().to_path_buf()).expect("paths");
    let sink = RecordingSink::new();
    let ctrl = AppController::start_offline_preview(
        paths,
        sink.clone(),
        tokio::runtime::Handle::current(),
    )
    .expect("offline preview starts");

    assert!(matches!(ctrl.banner(), MeshBanner::Ready { .. }));
    assert_eq!(ctrl.machines().len(), 6);
    assert_eq!(ctrl.projects().len(), 8);
    assert_eq!(ctrl.projects().iter().filter(|p| p.pinned).count(), 4);
    assert!(ctrl.sessions().len() >= 15);
    assert!(ctrl.open_session().is_some());
    assert!(ctrl.open_diff().is_some());
    assert!(!ctrl.models().is_empty());
    let usage = ctrl.usage();
    assert_eq!(
        usage
            .pills
            .iter()
            .map(|pill| (pill.id.as_str(), pill.label.as_str(), pill.value.as_str()))
            .collect::<Vec<_>>(),
        [
            ("plan:claude", "Claude", "47%"),
            ("plan:claude:scope:fable", "Fable", "2%"),
            ("plan:codex", "Codex", "78% 5h 4%"),
            ("plan:agy", "Antigravity", "83% 5h 1%"),
            ("credit:openrouter", "OpenRouter", "$1256 left"),
            ("credit:elevenlabs", "ElevenLabs", "33.8K left"),
        ]
    );
    assert_eq!(usage.pills[0].five_hour_pct, None);
    assert_eq!(usage.pills[2].five_hour_pct, Some(4));
    assert_eq!(usage.pills[3].five_hour_pct, Some(1));
    assert_eq!(usage.today_cost_usd, Some(0.0));
    assert_eq!(usage.credits.len(), 2);
    assert_eq!(usage.plans[0].agent_label, "Claude Code");
    assert_eq!(usage.plans[0].plan_display.as_deref(), Some("Max plan"));
    assert_eq!(usage.plans[0].windows[2].scope.as_deref(), Some("Fable"));
    assert_eq!(usage.plans[0].windows[2].label, "This week, Fable");
    assert_eq!(usage.plans[1].agent_label, "Codex");
    assert_eq!(usage.plans[1].plan_display.as_deref(), Some("ChatGPT Pro"));
    assert_eq!(usage.plans[3].agent_label, "flsh");
    assert_eq!(usage.plans[3].as_of_label, "as of 4 h ago");
    assert_eq!(usage.plans[3].credits.len(), 1);
    let voice = usage.voice.as_ref().expect("preview voice detail");
    assert_eq!(voice.provider, "elevenlabs");
    assert_eq!(voice.provider_label, "ElevenLabs");
    assert_eq!(voice.tier_label.as_deref(), Some("Payg"));
    assert_eq!(voice.used_percent, Some(66));
    assert_eq!(voice.dictated_today_ms, 185_000);
    assert_eq!(voice.dictated_month_ms, 2_640_000);
    assert!(
        usage.plans[0].windows[2]
            .resets_at
            .is_some_and(|at| at > usage.plans[0].as_of)
    );
    for period in [&usage.today, &usage.week, &usage.month] {
        assert!(!period.harnesses.is_empty());
        assert!(!period.cells.is_empty());
        assert!(!period.daily.is_empty());
        assert!(!period.models.is_empty());
        assert_eq!(
            period.tokens,
            period.harnesses.iter().map(|bill| bill.tokens).sum::<u64>()
        );
    }
    assert!(usage.today.harnesses.iter().all(|bill| bill.subscription));
    assert!(usage.month.cost_usd > usage.week.cost_usd && usage.week.cost_usd > 0.0);
    assert!(ctrl.forge_notices().len() >= 6);
    assert!(ctrl.forge_notices().iter().any(|n| n.needs_you));
    let snapshot = ctrl.snapshot();
    assert!(snapshot.project_groups.iter().any(|group| {
        !group.projects.is_empty()
            && group
                .projects
                .iter()
                .all(|id| snapshot.projects.iter().any(|project| project.id == *id))
    }));
    assert!(
        snapshot
            .found_folders
            .iter()
            .any(|folder| folder.places.len() > 1)
    );
    assert!(
        snapshot
            .forge_notices
            .iter()
            .any(|notice| notice.item_number.is_some() && !notice.labels.is_empty())
    );
    assert!(!ctrl.terminals().is_empty());
    assert!(ctrl.timeline().len() >= ctrl.sessions().len());
    assert!(dir.path().join("widget/src/diff.rs").is_file());
    assert!(dir.path().join("widget/README.md").is_file());
    assert!(dir.path().join("widget/diagram.svg").is_file());
    assert!(dir.path().join("widget/cube.obj").is_file());

    let events = sink.snapshot();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, AppEvent::MeshStatusChanged(MeshBanner::Ready { .. })))
    );
    assert!(events.contains(&AppEvent::MachinesChanged));
    assert!(events.contains(&AppEvent::ProjectsChanged));
    assert!(events.contains(&AppEvent::SessionsChanged));
    assert!(events.contains(&AppEvent::UsageChanged));
    ctrl.refresh_usage();
    assert_eq!(&sink.snapshot()[events.len()..], &[AppEvent::UsageChanged]);
    assert_eq!(ctrl.usage(), usage);
    assert!(events.contains(&AppEvent::NoticesChanged));
    assert!(events.contains(&AppEvent::TerminalsChanged));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, AppEvent::TranscriptUpdated { .. }))
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, AppEvent::DiffUpdated { .. }))
    );
}

#[tokio::test]
async fn offline_select_send_and_start_update_snapshot_and_emit_events() {
    let dir = TempDir::new().expect("temp dir");
    let paths = AppPaths::new(dir.path().to_path_buf()).expect("paths");
    let sink = RecordingSink::new();
    let ctrl = AppController::start_offline_preview(
        paths,
        sink.clone(),
        tokio::runtime::Handle::current(),
    )
    .expect("offline preview starts");

    // Select second preview session and verify transcript switches cleanly.
    let target = ctrl.sessions()[1].clone();
    ctrl.select_session(target.machine_id.clone(), target.id.clone());
    let opened = ctrl.open_session().expect("session opened");
    assert_eq!(opened.row.id, target.id);
    assert_eq!(opened.load, TranscriptLoad::Loaded);
    assert!(!opened.entries.is_empty());

    // Send a prompt optimistically and verify it appends to transcript.
    let before_len = opened.entries.len();
    ctrl.send_prompt(SendPromptRequest {
        machine_id: target.machine_id.clone(),
        session_id: target.id.clone(),
        text: "Run clippy and report warnings.".to_owned(),
        images: Vec::new(),
    });
    let updated = ctrl.open_session().expect("session still open");
    assert_eq!(updated.entries.len(), before_len + 1);
    assert_eq!(
        updated.entries.last().expect("last").kind,
        ChatEntryKind::User
    );
    assert_eq!(updated.row.status, RowStatus::Working);

    // One its machine refused does not stay there as if it was sent.
    ctrl.inner.take_back(&SendPromptRequest {
        machine_id: target.machine_id.clone(),
        session_id: target.id.clone(),
        text: "Run clippy and report warnings.".to_owned(),
        images: Vec::new(),
    });
    let updated = ctrl.open_session().expect("session still open");
    assert_eq!(updated.entries.len(), before_len);

    // Empty prompt emits AppEvent::Error without mutating entries.
    ctrl.send_prompt(SendPromptRequest {
        machine_id: target.machine_id.clone(),
        session_id: target.id.clone(),
        text: "   ".to_owned(),
        images: Vec::new(),
    });
    assert!(
        sink.snapshot()
            .iter()
            .any(|e| matches!(e, AppEvent::Error(_)))
    );

    // Start a new session and verify it becomes the active session.
    let before_count = ctrl.sessions().len();
    ctrl.start_session(StartSessionRequest {
        machine_id: target.machine_id,
        project_id: ctrl.projects().first().map(|p| p.id.clone()),
        cwd: None,
        agent: "claude".to_owned(),
        model: Some("claude-sonnet-4-6".to_owned()),
        prompt: "Refactor sidebar list state".to_owned(),
        images: Vec::new(),
        title: None,
    });
    assert_eq!(ctrl.sessions().len(), before_count + 1);
    let started = ctrl.open_session().expect("started session is open");
    assert_eq!(started.row.title, "Refactor sidebar list state");
    assert_eq!(started.entries.len(), 1);
}

#[tokio::test]
async fn refresh_diff_parses_real_temp_git_repo_and_emits_diff_updated() {
    let dir = TempDir::new().expect("temp dir");
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).expect("create repo dir");

    let run_git = |args: &[&str]| {
        let status = Command::new("git")
            .args(args)
            .current_dir(&repo)
            .env("GIT_AUTHOR_NAME", "Tester")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Tester")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .status()
            .expect("spawn git");
        assert!(status.success(), "git {args:?} failed");
    };

    run_git(&["init", "-b", "feat/native-diff"]);
    let file = repo.join("hello.rs");
    std::fs::write(&file, "fn main() {\n    println!(\"old\");\n}\n").expect("write initial");
    run_git(&["add", "hello.rs"]);
    run_git(&["commit", "-m", "initial"]);

    // Modify file in working tree so `git diff HEAD` sees 1 deletion and 2 additions.
    std::fs::write(
        &file,
        "fn main() {\n    println!(\"new\");\n    println!(\"more\");\n}\n",
    )
    .expect("write modified");

    let app_dir = TempDir::new().expect("app dir");
    let paths = AppPaths::new(app_dir.path().to_path_buf()).expect("paths");
    let sink = RecordingSink::new();
    let ctrl = AppController::start_offline_preview(
        paths,
        sink.clone(),
        tokio::runtime::Handle::current(),
    )
    .expect("offline preview");

    // Clear startup events so we wait specifically for the refresh_diff event.
    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();

    ctrl.refresh_diff(repo.clone());

    let event = timeout(
        Duration::from_secs(5),
        sink.wait_for(|e| matches!(e, AppEvent::DiffUpdated { .. }) && !ctrl.is_diff_loading()),
    )
    .await
    .expect("DiffUpdated delivered in time");
    assert!(matches!(event, AppEvent::DiffUpdated { .. }));
    assert!(!ctrl.is_diff_loading());

    let diff = ctrl.open_diff().expect("open_diff populated");
    assert_eq!(diff.branch.as_deref(), Some("feat/native-diff"));
    assert_eq!(diff.files.len(), 1);
    assert_eq!(diff.files[0].path, "hello.rs");
    assert_eq!(diff.total_additions, 2);
    assert_eq!(diff.total_deletions, 1);
}

#[tokio::test]
async fn refresh_session_diff_compares_feature_branch_against_main_and_includes_untracked_files() {
    use crate::diff::DiffLineKind;

    let dir = TempDir::new().expect("temp dir");
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).expect("create repo dir");

    let run_git = |args: &[&str]| {
        let status = Command::new("git")
            .args(args)
            .current_dir(&repo)
            .env("GIT_AUTHOR_NAME", "Tester")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Tester")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .status()
            .expect("spawn git");
        assert!(status.success(), "git {args:?} failed");
    };

    run_git(&["init", "-b", "main"]);
    std::fs::write(repo.join(".gitignore"), "ignored.log\n").expect("write gitignore");
    std::fs::write(repo.join("lib.rs"), "pub fn v1() -> u32 {\n    1\n}\n").expect("write main");
    run_git(&["add", ".gitignore", "lib.rs"]);
    run_git(&["commit", "-m", "initial on main"]);

    run_git(&["checkout", "-b", "feat/demo"]);
    std::fs::write(
        repo.join("lib.rs"),
        "pub fn v1() -> u32 {\n    2\n}\n\npub fn extra() {}\n",
    )
    .expect("write committed branch change");
    run_git(&["add", "lib.rs"]);
    run_git(&["commit", "-m", "committed feature work"]);

    let app_dir = TempDir::new().expect("app dir");
    let paths = AppPaths::new(app_dir.path().to_path_buf()).expect("paths");
    let sink = RecordingSink::new();
    let ctrl = AppController::start_offline_preview(
        paths,
        sink.clone(),
        tokio::runtime::Handle::current(),
    )
    .expect("offline preview");

    // 1. Clean working tree on feat/demo ahead of main: Branch scope returns committed diff vs main.
    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    ctrl.refresh_session_diff(
        "local".to_owned(),
        "s-demo".to_owned(),
        repo.clone(),
        DiffScope::Branch,
    );
    timeout(
        Duration::from_secs(5),
        sink.wait_for(|e| matches!(e, AppEvent::DiffUpdated { .. }) && !ctrl.is_diff_loading()),
    )
    .await
    .expect("Branch DiffUpdated delivered");

    let branch_diff = ctrl.open_diff().expect("branch diff populated");
    assert_eq!(branch_diff.branch.as_deref(), Some("feat/demo"));
    assert_eq!(branch_diff.base.as_deref(), Some("main"));
    assert_eq!(branch_diff.files.len(), 1);
    assert_eq!(branch_diff.files[0].path, "lib.rs");
    assert_eq!(branch_diff.total_additions, 3);
    assert_eq!(branch_diff.total_deletions, 1);

    // 2. Clean working tree on feat/demo: Uncommitted scope returns 0 files against HEAD.
    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    ctrl.refresh_session_diff(
        "local".to_owned(),
        "s-demo".to_owned(),
        repo.clone(),
        DiffScope::Uncommitted,
    );
    timeout(
        Duration::from_secs(5),
        sink.wait_for(|e| matches!(e, AppEvent::DiffUpdated { .. }) && !ctrl.is_diff_loading()),
    )
    .await
    .expect("Uncommitted DiffUpdated delivered");

    let uncommitted_clean = ctrl.open_diff().expect("uncommitted diff populated");
    assert_eq!(uncommitted_clean.branch.as_deref(), Some("feat/demo"));
    assert_eq!(uncommitted_clean.base.as_deref(), Some("HEAD"));
    assert!(uncommitted_clean.files.is_empty());
    assert_eq!(uncommitted_clean.total_additions, 0);
    assert_eq!(uncommitted_clean.total_deletions, 0);

    // 3. Add an untracked text file, a binary file, and an ignored file; only untracked text appears.
    std::fs::write(repo.join("fresh.rs"), "pub fn added() {}\nlet ok = true;\n")
        .expect("write untracked");
    std::fs::write(repo.join("blob.bin"), [0u8, 1, 2, 3]).expect("write binary");
    std::fs::write(repo.join("ignored.log"), "skip me\n").expect("write ignored");

    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    ctrl.refresh_session_diff(
        "local".to_owned(),
        "s-demo".to_owned(),
        repo.clone(),
        DiffScope::Uncommitted,
    );
    timeout(
        Duration::from_secs(5),
        sink.wait_for(|e| matches!(e, AppEvent::DiffUpdated { .. }) && !ctrl.is_diff_loading()),
    )
    .await
    .expect("Untracked DiffUpdated delivered");

    let with_untracked = ctrl.open_diff().expect("diff with untracked file");
    assert_eq!(with_untracked.files.len(), 1);
    let added = &with_untracked.files[0];
    assert_eq!(added.path, "fresh.rs");
    assert_eq!(added.additions, 2);
    assert_eq!(added.deletions, 0);
    assert_eq!(added.lines.len(), 3);
    assert_eq!(added.lines[0].kind, DiffLineKind::HunkHeader);
    assert_eq!(added.lines[0].text, "@@ -0,0 +1,2 @@");
    assert_eq!(added.lines[1].kind, DiffLineKind::Added);
    assert_eq!(added.lines[1].old_line, None);
    assert_eq!(added.lines[1].new_line, Some(1));
    assert_eq!(added.lines[1].text, "pub fn added() {}");
    assert_eq!(added.lines[2].new_line, Some(2));
    assert_eq!(with_untracked.total_additions, 2);
    assert_eq!(with_untracked.total_deletions, 0);

    let proto = beep_proto::WorkDiff {
        root: "/srv/project".to_owned(),
        base: "main".to_owned(),
        merge_base: "abc1234".to_owned(),
        working_tree: true,
        files: Vec::new(),
        additions: 0,
        deletions: 0,
        more: 608,
    };
    let converted = git_diff::from_proto_work_diff(proto, Some("feat/demo".to_owned()));
    assert_eq!(converted.omitted_files, 608);
    assert_eq!(converted.branch.as_deref(), Some("feat/demo"));
    assert_eq!(converted.base.as_deref(), Some("main"));
}

#[tokio::test]
async fn transcript_conversion_folds_tools_and_maps_row_status() {
    let entries = vec![
        AgentEntry {
            kind: AgentEntryKind::User {},
            text: "Fix build error".to_owned(),
            tool: None,
            sent_at: Some(1_700_000_000),
            fold: None,
        },
        AgentEntry {
            kind: AgentEntryKind::Tool {},
            text: "Read Cargo.toml [completed]\npackage = \"beep-controller\"".to_owned(),
            tool: Some(AgentToolCall {
                name: Some("Read Cargo.toml".to_owned()),
                input: Some("Cargo.toml".to_owned()),
                ..Default::default()
            }),
            sent_at: None,
            fold: None,
        },
        AgentEntry {
            kind: AgentEntryKind::Agent {},
            text: "Updated the dependency feature list.".to_owned(),
            tool: None,
            sent_at: Some(1_700_000_010),
            fold: None,
        },
        AgentEntry {
            kind: AgentEntryKind::Tool {},
            text: "cargo check [failed]\nmissing symbol".to_owned(),
            tool: None,
            sent_at: None,
            fold: None,
        },
    ];

    let chat = transcript::chat_entries(entries, "claude", Some("claude-sonnet-4-6"), 0, None);
    assert_eq!(chat.len(), 2);
    assert_eq!(chat[0].kind, ChatEntryKind::User);
    match &chat[1].kind {
        ChatEntryKind::Assistant {
            agent,
            model,
            tools,
        } => {
            assert_eq!(agent, "claude");
            assert_eq!(model.as_deref(), Some("claude-sonnet-4-6"));
            assert_eq!(tools.len(), 2);
            assert_eq!(tools[0].label, "Read Cargo.toml");
            assert!(!tools[0].failed);
            assert_eq!(tools[1].label, "cargo check");
            assert!(tools[1].failed);
        }
        other => panic!("expected Assistant entry, got {other:?}"),
    }

    let ms = MachineSession {
        machine_id: "m1".to_owned(),
        machine_name: "local-box".to_owned(),
        id: Into::<SessionId>::into("s1"),
        agent: "claude".to_owned(),
        title: Some("Ask permission".to_owned()),
        cwd: "/srv/project".to_owned(),
        status: AgentStatus::Working {},
        doing: Some("Running tests".to_owned()),
        started_at: SystemTime::now(),
        last_activity: SystemTime::now(),
        external: false,
        question: Some(AgentQuestion {
            id: 1,
            text: "Allow command?".to_owned(),
            detail: None,
            options: Vec::new(),
        }),
        subagents: 0,
        model: None,
        assistant: false,
        reply: None,
        changes: None,
        account: None,
        persona: None,
        place: None,
        continues: None,
    };

    let row = transcript::session_row(&ms, None, &[], &[], false, transcript::now_epoch_ms());
    assert_eq!(row.status, RowStatus::NeedsYou);
    assert!(!row.manager);
    let mut live = ms.clone();
    live.question = None;
    live.subagents = 0;
    live.status = AgentStatus::Idle {};
    assert!(transcript::session_row(&live, None, &[], &[], false, 0).is_idle);
    live.status = AgentStatus::Ended {};
    assert!(!transcript::session_row(&live, None, &[], &[], false, 0).is_idle);
    let mut manager = ms;
    manager.assistant = true;
    let places = [("project".into(), "m1".into(), "/srv/project/".into())];
    let row = transcript::session_row(&manager, None, &[], &places, false, 0);
    assert!(row.manager);
    manager.cwd.push_str("/subfolder");
    assert!(!transcript::session_row(&manager, None, &[], &places, false, 0).manager);
}

#[tokio::test]
async fn start_returns_immediately_with_opening_banner_and_emits_event() {
    let dir = TempDir::new().expect("temp dir");
    let paths = AppPaths::new(dir.path().to_path_buf()).expect("paths");
    let received = Arc::new(StdMutex::new(Vec::new()));
    let sink_events = Arc::clone(&received);
    let sink: SharedSink = Arc::new(FnSink(move |event| {
        sink_events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event);
    }));

    let ctrl =
        AppController::start(paths, sink, tokio::runtime::Handle::current()).expect("starts");

    // Must return immediately with Opening emitted synchronously on frame 1.
    assert!(
        received
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&AppEvent::MeshStatusChanged(MeshBanner::Opening))
    );
    drop(ctrl);
}

#[tokio::test]
async fn preview_needs_you_session_has_pending_question_and_answer_clears_it() {
    let dir = TempDir::new().expect("temp dir");
    let paths = AppPaths::new(dir.path().to_path_buf()).expect("paths");
    let sink = RecordingSink::new();
    let ctrl = AppController::start_offline_preview(
        paths,
        sink.clone(),
        tokio::runtime::Handle::current(),
    )
    .expect("offline preview starts");

    let needs_you = ctrl
        .sessions()
        .into_iter()
        .find(|s| s.status == RowStatus::NeedsYou)
        .expect("seeded needs-you session");
    let initial_project_needs = ctrl
        .projects()
        .into_iter()
        .find(|p| Some(p.id.as_str()) == needs_you.project_id.as_deref())
        .map(|p| p.needs_you_count)
        .unwrap_or(0);
    assert!(initial_project_needs >= 1);

    ctrl.select_session(needs_you.machine_id.clone(), needs_you.id.clone());
    let detail = ctrl.open_session().expect("selected session open");
    let question = detail
        .pending_question
        .clone()
        .expect("pending question populated on needs-you session");
    assert!(!question.options.is_empty());
    assert!(question.allow_free_text);

    ctrl.answer_question(
        needs_you.machine_id.clone(),
        needs_you.id.clone(),
        "stale-question".into(),
        "decline".into(),
    );
    assert_eq!(
        ctrl.pending_question(&needs_you.machine_id, &needs_you.id)
            .as_ref(),
        Some(&question)
    );
    assert_eq!(
        ctrl.open_session()
            .expect("session")
            .pending_question
            .as_ref(),
        Some(&question)
    );

    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();

    // Blank answer emits AppEvent::Error and keeps pending_question intact.
    ctrl.answer_question(
        needs_you.machine_id.clone(),
        needs_you.id.clone(),
        question.id.clone(),
        "   ".to_owned(),
    );
    assert!(
        ctrl.open_session()
            .and_then(|s| s.pending_question)
            .is_some()
    );
    assert!(
        sink.snapshot()
            .iter()
            .any(|e| matches!(e, AppEvent::Error(_)))
    );

    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();

    ctrl.answer_question(
        needs_you.machine_id.clone(),
        needs_you.id.clone(),
        question.id.clone(),
        question.options[0].id.clone(),
    );

    let after = ctrl.open_session().expect("still open");
    assert!(after.pending_question.is_none());
    assert_eq!(after.row.status, RowStatus::Working);

    let updated_project_needs = ctrl
        .projects()
        .into_iter()
        .find(|p| Some(p.id.as_str()) == needs_you.project_id.as_deref())
        .map(|p| p.needs_you_count)
        .unwrap_or(0);
    assert_eq!(updated_project_needs + 1, initial_project_needs);

    let events = sink.snapshot();
    assert!(events.contains(&AppEvent::SessionsChanged));
    assert!(events.contains(&AppEvent::TranscriptUpdated {
        machine_id: needs_you.machine_id,
        session_id: needs_you.id,
    }));
}

#[tokio::test]
async fn devices_and_voice_actions_update_controller_state_and_emit_events() {
    let dir = TempDir::new().expect("temp dir");
    let paths = AppPaths::new(dir.path().to_path_buf()).expect("paths");
    let sink = RecordingSink::new();
    let ctrl = AppController::start_offline_preview(
        paths,
        sink.clone(),
        tokio::runtime::Handle::current(),
    )
    .expect("offline preview starts");

    let initial_devices = ctrl.devices();
    assert!(initial_devices.len() >= 2);
    let unbooted = initial_devices
        .iter()
        .find(|d| !d.booted)
        .expect("unbooted preview emulator")
        .clone();

    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();

    ctrl.refresh_devices();
    ctrl.run_device_action(
        unbooted.machine_id.clone(),
        unbooted.id.clone(),
        DeviceAction::Boot,
    );
    assert!(
        ctrl.devices()
            .iter()
            .find(|d| d.id == unbooted.id)
            .expect("device present")
            .booted
    );

    ctrl.run_device_action(
        unbooted.machine_id.clone(),
        unbooted.id.clone(),
        DeviceAction::Screenshot,
    );
    ctrl.run_device_action(
        unbooted.machine_id.clone(),
        unbooted.id.clone(),
        DeviceAction::Tap { x: 0.5, y: 0.5 },
    );
    ctrl.run_device_action(
        unbooted.machine_id.clone(),
        unbooted.id.clone(),
        DeviceAction::Shutdown,
    );
    assert!(
        !ctrl
            .devices()
            .iter()
            .find(|d| d.id == unbooted.id)
            .expect("device present")
            .booted
    );

    assert_eq!(ctrl.voice_state().status, VoiceStatus::Idle);
    ctrl.toggle_dictation();
    assert_eq!(ctrl.voice_state().status, VoiceStatus::Listening);
    ctrl.toggle_voice_dictation();
    assert_eq!(ctrl.voice_state().status, VoiceStatus::Idle);
    ctrl.toggle_voice_dictation();
    {
        let mut snapshot = ctrl.inner.write_snapshot();
        snapshot.voice_mut().commit("Saved phrase");
        snapshot
            .voice_mut()
            .set_partial_transcript("Unfinished phrase");
    }
    ctrl.cancel_voice_dictation();
    let cancelled = ctrl.voice_state();
    assert_eq!(cancelled.status, VoiceStatus::Idle);
    assert!(cancelled.partial_transcript.is_empty());
    assert_eq!(cancelled.committed_seq, 1);
    assert_eq!(cancelled.committed_text, "Saved phrase");

    #[cfg(feature = "desktop")]
    {
        let events = sink.snapshot();
        assert!(events.contains(&AppEvent::DevicesChanged));
        assert!(
            events.iter().any(
                |e| matches!(e, AppEvent::DeviceFrameUpdated(f) if f.device_id == unbooted.id)
            )
        );
        assert!(events.iter().any(|e| matches!(
            e,
            AppEvent::VoiceChanged(v) if v.status == VoiceStatus::Listening
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            AppEvent::VoiceChanged(v) if v.status == VoiceStatus::Idle
        )));
    }
}

#[tokio::test]
async fn toggle_project_pin_and_quick_reply_update_snapshot_and_emit_events() {
    let dir = TempDir::new().expect("temp dir");
    let paths = AppPaths::new(dir.path().to_path_buf()).expect("paths");
    let sink = RecordingSink::new();
    let ctrl = AppController::start_offline_preview(
        paths,
        sink.clone(),
        tokio::runtime::Handle::current(),
    )
    .expect("offline preview starts");

    let unpinned_target = ctrl
        .projects()
        .into_iter()
        .find(|p| !p.pinned)
        .expect("has unpinned project");

    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();

    ctrl.toggle_project_pin(unpinned_target.id.clone());
    assert!(
        ctrl.projects()
            .into_iter()
            .find(|p| p.id == unpinned_target.id)
            .expect("project exists")
            .pinned
    );
    assert!(sink.snapshot().contains(&AppEvent::ProjectsChanged));

    ctrl.toggle_project_pin(unpinned_target.id.clone());
    assert!(
        !ctrl
            .projects()
            .into_iter()
            .find(|p| p.id == unpinned_target.id)
            .expect("project exists")
            .pinned
    );

    // Quick reply on a NeedsYou session answers its pending question and removes its Approval notice.
    let needs_you = ctrl
        .sessions()
        .into_iter()
        .find(|s| s.status == RowStatus::NeedsYou)
        .expect("needs-you session");
    let approval_notice_id = format!("approval:{}:{}", needs_you.machine_id, needs_you.id);
    assert!(
        ctrl.forge_notices()
            .iter()
            .any(|n| n.id == approval_notice_id)
    );

    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();

    ctrl.quick_reply_session(
        needs_you.machine_id.clone(),
        needs_you.id.clone(),
        "allow_once".to_owned(),
    );

    assert!(
        !ctrl
            .forge_notices()
            .iter()
            .any(|n| n.id == approval_notice_id)
    );
    assert!(sink.snapshot().contains(&AppEvent::NoticesChanged));

    // Quick reply on an Idle session sends a follow-up prompt.
    let idle = ctrl
        .sessions()
        .into_iter()
        .find(|s| s.status == RowStatus::Idle)
        .expect("idle session");
    ctrl.quick_reply_session(
        idle.machine_id.clone(),
        idle.id.clone(),
        "Summarize the benchmark results.".to_owned(),
    );
    let updated_idle = ctrl
        .snapshot()
        .sessions
        .into_iter()
        .find(|s| s.id == idle.id)
        .expect("session present");
    assert_eq!(updated_idle.status, RowStatus::Working);
    assert!(updated_idle.is_running);
}

#[test]
fn resolve_active_worktree_honors_all_five_priorities() {
    use crate::state::{ToolStep, WorktreeSummary};
    use crate::worktree::{parse_worktree_porcelain, resolve_active_worktree};

    let cwd = Path::new("/srv/project");
    let worktrees = vec![
        WorktreeSummary {
            path: PathBuf::from("/srv/project"),
            branch: Some("main".to_owned()),
            head: "1111111".to_owned(),
            own: true,
            created: false,
        },
        WorktreeSummary {
            path: PathBuf::from("/srv/project/.worktrees/feat"),
            branch: Some("feat".to_owned()),
            head: "2222222".to_owned(),
            own: false,
            created: false,
        },
        WorktreeSummary {
            path: PathBuf::from("/srv/project/.worktrees/feat-ui"),
            branch: Some("feat-ui".to_owned()),
            head: "3333333".to_owned(),
            own: false,
            created: false,
        },
        WorktreeSummary {
            path: PathBuf::from("/srv/project/.claude/worktrees/claude-fix"),
            branch: Some("claude-fix".to_owned()),
            head: "4444444".to_owned(),
            own: false,
            created: true,
        },
        WorktreeSummary {
            path: PathBuf::from("/srv/project/.worktrees/feat-ui/nested"),
            branch: Some("feat-nested".to_owned()),
            head: "5555555".to_owned(),
            own: false,
            created: false,
        },
    ];

    let entries = vec![
        ChatEntry {
            id: "e1".to_owned(),
            kind: ChatEntryKind::User,
            markdown: "Work in `/srv/project/.worktrees/feat` first.".to_owned(),
            timestamp_label: None,
        },
        ChatEntry {
            id: "e2".to_owned(),
            kind: ChatEntryKind::Assistant {
                agent: "claude".to_owned(),
                model: None,
                tools: vec![
                    ToolStep {
                        id: "t1".to_owned(),
                        label: "Edit .worktrees/feat-ui/src/lib.rs".to_owned(),
                        detail: Some(
                            "{\"Path\":\"/srv/project/.worktrees/feat-ui/src/lib.rs:42\"}"
                                .to_owned(),
                        ),
                        running: false,
                        failed: false,
                        started_at_secs: None,
                    },
                    // Reading a file in the launch checkout must not hide the active worktree.
                    ToolStep {
                        id: "t2".to_owned(),
                        label: "Read /srv/project/README.md".to_owned(),
                        detail: None,
                        running: false,
                        failed: false,
                        started_at_secs: None,
                    },
                ],
            },
            markdown: "Checked `/srv/project/README.md` for reference.".to_owned(),
            timestamp_label: None,
        },
    ];

    // Priority 1: manual_pick wins over transcript, branch, and created.
    let manual = Path::new("/srv/project/.worktrees/feat");
    assert_eq!(
        resolve_active_worktree(cwd, Some("feat-ui"), &worktrees, &entries, Some(manual)),
        PathBuf::from("/srv/project/.worktrees/feat")
    );
    // Manual pick also works when worktrees list is empty.
    assert_eq!(
        resolve_active_worktree(cwd, None, &[], &[], Some(manual)),
        PathBuf::from("/srv/project/.worktrees/feat")
    );
    // Stale manual pick absent from worktrees falls through to Priority 2.
    let stale_pick = Path::new("/srv/project/.worktrees/removed-branch");
    assert_eq!(
        resolve_active_worktree(cwd, Some("feat"), &worktrees, &entries, Some(stale_pick)),
        PathBuf::from("/srv/project/.worktrees/feat-ui")
    );

    // Priority 2: reverse transcript scan picks `.worktrees/feat-ui` (and longest path wins on nested).
    assert_eq!(
        resolve_active_worktree(cwd, Some("feat"), &worktrees, &entries, None),
        PathBuf::from("/srv/project/.worktrees/feat-ui")
    );
    let nested_entries = vec![ChatEntry {
        id: "e-nested".to_owned(),
        kind: ChatEntryKind::User,
        markdown: "Inspect `/srv/project/.worktrees/feat-ui/nested/Cargo.toml`.".to_owned(),
        timestamp_label: None,
    }];
    assert_eq!(
        resolve_active_worktree(cwd, None, &worktrees, &nested_entries, None),
        PathBuf::from("/srv/project/.worktrees/feat-ui/nested")
    );

    // Priority 3: known_branch matches linked worktree over `created: true`.
    assert_eq!(
        resolve_active_worktree(cwd, Some("feat-ui"), &worktrees, &[], None),
        PathBuf::from("/srv/project/.worktrees/feat-ui")
    );

    // Priority 4: `created: true` wins when no transcript mention or linked branch matches
    // (including when `known_branch` is the launch checkout's own `"main"` branch).
    assert_eq!(
        resolve_active_worktree(cwd, None, &worktrees, &[], None),
        PathBuf::from("/srv/project/.claude/worktrees/claude-fix")
    );
    assert_eq!(
        resolve_active_worktree(cwd, Some("main"), &worktrees, &[], None),
        PathBuf::from("/srv/project/.claude/worktrees/claude-fix")
    );

    // Priority 5: fallback to `cwd` when nothing matches.
    let no_created: Vec<WorktreeSummary> = worktrees
        .into_iter()
        .map(|mut wt| {
            wt.created = false;
            wt
        })
        .collect();
    assert_eq!(
        resolve_active_worktree(cwd, None, &no_created, &[], None),
        PathBuf::from("/srv/project")
    );

    let porcelain = "\
worktree /srv/project
HEAD 0123456789abcdef
branch refs/heads/main

worktree /srv/project/.worktrees/feat-ui
HEAD fedcba9876543210
branch refs/heads/feat-ui

worktree /srv/bare
bare
";
    let parsed = parse_worktree_porcelain(porcelain);
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].path, PathBuf::from("/srv/project"));
    assert_eq!(parsed[0].branch.as_deref(), Some("main"));
    assert_eq!(parsed[0].head, "0123456");
    assert_eq!(
        parsed[1].path,
        PathBuf::from("/srv/project/.worktrees/feat-ui")
    );
    assert_eq!(parsed[1].branch.as_deref(), Some("feat-ui"));
}

#[test]
fn flatten_work_tree_orders_remote_entries_depth_first() {
    use beep_proto::{WorkEntry, WorkFolder, WorkTree};

    let tree = WorkTree {
        folders: vec![
            WorkFolder {
                path: String::new(),
                entries: vec![
                    WorkEntry {
                        name: "src".to_owned(),
                        folder: true,
                        size: 0,
                        ignored: false,
                        change: None,
                        outside: false,
                    },
                    WorkEntry {
                        name: "Cargo.toml".to_owned(),
                        folder: false,
                        size: 120,
                        ignored: false,
                        change: None,
                        outside: false,
                    },
                ],
                more: 0,
                git: true,
            },
            WorkFolder {
                path: "src".to_owned(),
                entries: vec![WorkEntry {
                    name: "lib.rs".to_owned(),
                    folder: false,
                    size: 48,
                    ignored: false,
                    change: None,
                    outside: false,
                }],
                more: 0,
                git: true,
            },
        ],
        truncated: false,
    };

    let flat = worktree::flatten_work_tree(&tree);
    assert_eq!(
        flat,
        vec![
            RemoteFileEntry {
                path: "src".to_owned(),
                is_dir: true,
            },
            RemoteFileEntry {
                path: "src/lib.rs".to_owned(),
                is_dir: false,
            },
            RemoteFileEntry {
                path: "Cargo.toml".to_owned(),
                is_dir: false,
            },
        ]
    );
}

#[tokio::test]
async fn refresh_session_diff_resolves_linked_worktree_from_branch_and_transcript() {
    let dir = TempDir::new().expect("temp dir");
    let repo = dir.path().join("project");
    std::fs::create_dir_all(repo.join("src")).expect("create repo src");

    let git_in = |cwd: &Path, args: &[&str]| {
        let status = Command::new("git")
            .args(args)
            .current_dir(cwd)
            .env("GIT_AUTHOR_NAME", "Tester")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Tester")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .status()
            .expect("spawn git");
        assert!(status.success(), "git {args:?} failed in {}", cwd.display());
    };

    git_in(&repo, &["init", "-b", "main"]);
    std::fs::write(repo.join("src/main.rs"), "fn main() {\n    let v = 1;\n}\n")
        .expect("write initial main.rs");
    git_in(&repo, &["add", "src/main.rs"]);
    git_in(&repo, &["commit", "-m", "initial on main"]);

    let linked_wt = repo.join(".worktrees").join("feat-ui");
    git_in(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            "feat-ui",
            linked_wt.to_str().expect("utf8 path"),
        ],
    );

    // Commit one file change and add one untracked file inside `.worktrees/feat-ui`,
    // leaving the main checkout completely clean on `main`.
    std::fs::write(
        linked_wt.join("src/main.rs"),
        "fn main() {\n    let v = 2;\n}\n",
    )
    .expect("modify main.rs in worktree");
    git_in(&linked_wt, &["add", "src/main.rs"]);
    git_in(&linked_wt, &["commit", "-m", "feat-ui committed change"]);
    std::fs::write(
        linked_wt.join("src/panel.rs"),
        "pub struct Panel;\npub fn render() {}\n",
    )
    .expect("write untracked panel.rs in worktree");

    let app_dir = TempDir::new().expect("app dir");
    let paths = AppPaths::new(app_dir.path().to_path_buf()).expect("paths");
    let sink = RecordingSink::new();
    let ctrl = AppController::start_offline_preview(
        paths,
        sink.clone(),
        tokio::runtime::Handle::current(),
    )
    .expect("offline preview starts");

    // Case 1: `session.cwd` points at the clean `main` checkout, `session.branch = Some("feat-ui")`,
    // and transcript has no worktree path mention.
    {
        let mut snap = ctrl.inner.write_snapshot();
        let mut row = placeholder_row("build-box", "s-branch");
        row.cwd = Some(repo.clone());
        row.branch = Some("feat-ui".to_owned());
        snap.mutate_sessions(|sessions| {
            sessions.insert(0, row.clone());
            true
        });
        snap.set_open_session(Some(SessionDetail {
            context_usage: None,
            tokens: 0,
            spent_micros: None,
            row,
            entries: Vec::new(),
            todos: Vec::new(),
            load: TranscriptLoad::Loaded,
            can_reply: true,
            pending_question: None,
            worktrees: Vec::new(),
            active_worktree: Some(repo.clone()),
            manual_worktree: false,
            queued_messages: Vec::new(),
        }));
        snap.set_open_diff(None);
    }

    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();

    ctrl.refresh_session_diff(
        "build-box".to_owned(),
        "s-branch".to_owned(),
        repo.clone(),
        DiffScope::Branch,
    );

    timeout(
        Duration::from_secs(5),
        sink.wait_for(|e| {
            matches!(e, AppEvent::DiffUpdated { session_id, .. } if session_id == "s-branch")
                && !ctrl.is_diff_loading()
        }),
    )
    .await
    .expect("DiffUpdated delivered for branch-matched worktree");

    assert!(sink.snapshot().contains(&AppEvent::WorktreesUpdated));

    let detail_branch = ctrl.open_session().expect("open session present");
    assert_eq!(detail_branch.worktrees.len(), 2);
    assert!(worktree::paths_match(
        detail_branch
            .active_worktree
            .as_deref()
            .expect("active worktree set"),
        &linked_wt
    ));

    let diff_branch = ctrl.open_diff().expect("diff populated via branch match");
    assert_eq!(diff_branch.branch.as_deref(), Some("feat-ui"));
    assert_eq!(diff_branch.base.as_deref(), Some("main"));
    let mut paths_branch: Vec<String> = diff_branch.files.iter().map(|f| f.path.clone()).collect();
    paths_branch.sort();
    assert_eq!(
        paths_branch,
        vec!["src/main.rs".to_owned(), "src/panel.rs".to_owned()]
    );

    // Case 2: `session.cwd` points at clean `main` checkout, `session.branch = None`,
    // and transcript references `.worktrees/feat-ui`.
    {
        let mut snap = ctrl.inner.write_snapshot();
        let mut row = placeholder_row("build-box", "s-transcript");
        row.cwd = Some(repo.clone());
        row.branch = None;
        let entry = ChatEntry {
            id: "e-wt".to_owned(),
            kind: ChatEntryKind::User,
            markdown: "Work in `.worktrees/feat-ui` and add `src/panel.rs`.".to_owned(),
            timestamp_label: None,
        };
        snap.mutate_sessions(|sessions| {
            sessions.insert(0, row.clone());
            true
        });
        snap.set_open_session(Some(SessionDetail {
            context_usage: None,
            tokens: 0,
            spent_micros: None,
            row,
            entries: vec![entry],
            todos: Vec::new(),
            load: TranscriptLoad::Loaded,
            can_reply: true,
            pending_question: None,
            worktrees: Vec::new(),
            active_worktree: Some(repo.clone()),
            manual_worktree: false,
            queued_messages: Vec::new(),
        }));
        snap.set_open_diff(None);
        snap.clear_open_files();
    }

    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();

    ctrl.refresh_session_diff(
        "build-box".to_owned(),
        "s-transcript".to_owned(),
        repo.clone(),
        DiffScope::Branch,
    );

    timeout(
        Duration::from_secs(5),
        sink.wait_for(|e| {
            matches!(e, AppEvent::DiffUpdated { session_id, .. } if session_id == "s-transcript")
                && !ctrl.is_diff_loading()
        }),
    )
    .await
    .expect("DiffUpdated delivered for transcript-matched worktree");
    timeout(
        Duration::from_secs(5),
        sink.wait_for(|e| matches!(e, AppEvent::FilesUpdated)),
    )
    .await
    .expect("FilesUpdated delivered for active worktree");

    let diff_transcript = ctrl
        .open_diff()
        .expect("diff populated via transcript match");
    assert_eq!(diff_transcript.branch.as_deref(), Some("feat-ui"));
    let mut paths_transcript: Vec<String> = diff_transcript
        .files
        .iter()
        .map(|f| f.path.clone())
        .collect();
    paths_transcript.sort();
    assert_eq!(
        paths_transcript,
        vec!["src/main.rs".to_owned(), "src/panel.rs".to_owned()]
    );

    // Files list and remote/local file reader resolve against active_worktree (`.worktrees/feat-ui`).
    let listed_files = ctrl.open_files();
    assert!(listed_files.iter().any(|f| f.path == "src" && f.is_dir));
    assert!(
        listed_files
            .iter()
            .any(|f| f.path == "src/panel.rs" && !f.is_dir)
    );
    let panel_bytes = ctrl
        .read_remote_file("build-box".to_owned(), "src/panel.rs".to_owned())
        .await
        .expect("reads file from active linked worktree");
    assert_eq!(panel_bytes, b"pub struct Panel;\npub fn render() {}\n");

    let prefixed_bytes = ctrl
        .read_remote_file(
            "build-box".to_owned(),
            ".worktrees/feat-ui/src/panel.rs".to_owned(),
        )
        .await
        .expect("reads worktree-prefixed relative path");
    assert_eq!(prefixed_bytes, b"pub struct Panel;\npub fn render() {}\n");

    // Manual `select_worktree(Some(repo))` switches diff to clean `main`, and `None` resumes following agent.
    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    ctrl.select_worktree(Some(repo.clone()));
    assert!(ctrl.open_session().expect("open").manual_worktree);
    timeout(
        Duration::from_secs(5),
        sink.wait_for(|e| matches!(e, AppEvent::DiffUpdated { .. }) && !ctrl.is_diff_loading()),
    )
    .await
    .expect("DiffUpdated after manual worktree switch");
    assert!(ctrl.open_diff().expect("main diff").files.is_empty());

    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    ctrl.select_worktree(None);
    assert!(!ctrl.open_session().expect("open").manual_worktree);
    timeout(
        Duration::from_secs(5),
        sink.wait_for(|e| matches!(e, AppEvent::DiffUpdated { .. }) && !ctrl.is_diff_loading()),
    )
    .await
    .expect("DiffUpdated after returning to automatic worktree follow");
    assert_eq!(ctrl.open_diff().expect("feat-ui diff").files.len(), 2);
}

#[tokio::test]
async fn arc_getters_share_identity_and_revisions_bump_with_diff_loading_transitions() {
    let dir = TempDir::new().expect("temp dir");
    let repo_a = dir.path().join("repo-a");
    let repo_b = dir.path().join("repo-b");
    std::fs::create_dir_all(&repo_a).expect("create repo-a");
    std::fs::create_dir_all(&repo_b).expect("create repo-b");

    let git_in = |cwd: &Path, args: &[&str]| {
        let status = Command::new("git")
            .args(args)
            .current_dir(cwd)
            .env("GIT_AUTHOR_NAME", "Tester")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Tester")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .status()
            .expect("spawn git");
        assert!(status.success(), "git {args:?} failed in {}", cwd.display());
    };

    git_in(&repo_a, &["init", "-b", "feat/alpha"]);
    std::fs::write(repo_a.join("a.rs"), "pub fn a() -> u32 {\n    1\n}\n").expect("write a.rs");
    git_in(&repo_a, &["add", "a.rs"]);
    git_in(&repo_a, &["commit", "-m", "initial a"]);
    std::fs::write(repo_a.join("a.rs"), "pub fn a() -> u32 {\n    2\n}\n").expect("edit a.rs");

    git_in(&repo_b, &["init", "-b", "feat/beta"]);
    std::fs::write(repo_b.join("b.rs"), "pub fn b() -> u32 {\n    10\n}\n").expect("write b.rs");
    git_in(&repo_b, &["add", "b.rs"]);
    git_in(&repo_b, &["commit", "-m", "initial b"]);
    std::fs::write(repo_b.join("b.rs"), "pub fn b() -> u32 {\n    20\n}\n").expect("edit b.rs");

    let app_dir = TempDir::new().expect("app dir");
    let paths = AppPaths::new(app_dir.path().to_path_buf()).expect("paths");
    let sink = RecordingSink::new();
    let ctrl = AppController::start_offline_preview(
        paths,
        sink.clone(),
        tokio::runtime::Handle::current(),
    )
    .expect("offline preview starts");

    // Repeated reads without mutation share exact Arc pointers and keep revisions stable.
    assert!(!ctrl.is_diff_loading());
    let diff_rev_0 = ctrl.diff_revision();
    let sess_rev_0 = ctrl.session_revision();
    let snap_rev_0 = ctrl.snapshot_revision();

    let diff_1 = ctrl.open_diff_arc().expect("seeded diff");
    let diff_2 = ctrl.open_diff_arc().expect("seeded diff");
    assert!(Arc::ptr_eq(&diff_1, &diff_2));

    let open_1 = ctrl.open_session_arc().expect("seeded open session");
    let open_2 = ctrl.open_session_arc().expect("seeded open session");
    assert!(Arc::ptr_eq(&open_1, &open_2));

    assert!(Arc::ptr_eq(&ctrl.sessions_arc(), &ctrl.sessions_arc()));
    assert!(Arc::ptr_eq(&ctrl.projects_arc(), &ctrl.projects_arc()));
    assert!(Arc::ptr_eq(&ctrl.machines_arc(), &ctrl.machines_arc()));
    assert!(Arc::ptr_eq(
        &ctrl.forge_notices_arc(),
        &ctrl.forge_notices_arc()
    ));
    assert!(Arc::ptr_eq(&ctrl.terminals_arc(), &ctrl.terminals_arc()));
    assert!(Arc::ptr_eq(&ctrl.models_arc(), &ctrl.models_arc()));
    assert!(Arc::ptr_eq(&ctrl.timeline_arc(), &ctrl.timeline_arc()));
    assert!(Arc::ptr_eq(&ctrl.usage_arc(), &ctrl.usage_arc()));

    assert_eq!(ctrl.diff_revision(), diff_rev_0);
    assert_eq!(ctrl.session_revision(), sess_rev_0);
    assert_eq!(ctrl.snapshot_revision(), snap_rev_0);

    // Selecting a synthetic preview session bumps session_revision without mutating sessions_arc.
    let sessions_before_select = ctrl.sessions_arc();
    let second = sessions_before_select[1].clone();
    ctrl.select_session(second.machine_id.clone(), second.id.clone());

    let sess_rev_1 = ctrl.session_revision();
    assert!(sess_rev_1 > sess_rev_0);
    assert_eq!(ctrl.snapshot_revision(), snap_rev_0);
    assert!(Arc::ptr_eq(&sessions_before_select, &ctrl.sessions_arc()));
    let open_after_select = ctrl.open_session_arc().expect("selected session");
    assert!(!Arc::ptr_eq(&open_1, &open_after_select));

    // Sending a prompt bumps both session_revision and snapshot_revision and replaces held Arcs.
    let sessions_before_send = ctrl.sessions_arc();
    ctrl.send_prompt(SendPromptRequest {
        machine_id: second.machine_id.clone(),
        session_id: second.id.clone(),
        text: "Verify zero-clone getters.".to_owned(),
        images: Vec::new(),
    });
    let sess_rev_2 = ctrl.session_revision();
    let snap_rev_1 = ctrl.snapshot_revision();
    assert!(sess_rev_2 > sess_rev_1);
    assert!(snap_rev_1 > snap_rev_0);
    assert!(!Arc::ptr_eq(
        &open_after_select,
        &ctrl.open_session_arc().expect("open after send")
    ));
    assert!(!Arc::ptr_eq(&sessions_before_send, &ctrl.sessions_arc()));

    // Toggling project pin bumps snapshot_revision and updates projects_arc without touching session_revision.
    let projects_before_pin = ctrl.projects_arc();
    let first_proj_id = projects_before_pin[0].id.clone();
    ctrl.toggle_project_pin(first_proj_id);
    let snap_rev_2 = ctrl.snapshot_revision();
    assert!(snap_rev_2 > snap_rev_1);
    assert_eq!(ctrl.session_revision(), sess_rev_2);
    assert!(!Arc::ptr_eq(&projects_before_pin, &ctrl.projects_arc()));

    // Refreshing diff bumps diff_revision immediately, emits loading DiffUpdated, and settles to false.
    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();

    ctrl.refresh_diff(repo_a.clone());
    let diff_rev_loading = ctrl.diff_revision();
    assert!(diff_rev_loading > diff_rev_0);
    assert!(
        sink.snapshot()
            .iter()
            .any(|e| matches!(e, AppEvent::DiffUpdated { .. }))
    );

    timeout(
        Duration::from_secs(5),
        sink.wait_for(|e| matches!(e, AppEvent::DiffUpdated { .. }) && !ctrl.is_diff_loading()),
    )
    .await
    .expect("repo_a diff finishes");

    assert!(!ctrl.is_diff_loading());
    let diff_rev_loaded = ctrl.diff_revision();
    assert!(diff_rev_loaded > diff_rev_loading);
    let diff_a1 = ctrl.open_diff_arc().expect("repo_a diff present");
    let diff_a2 = ctrl.open_diff_arc().expect("repo_a diff present");
    assert!(Arc::ptr_eq(&diff_a1, &diff_a2));
    assert!(!Arc::ptr_eq(&diff_1, &diff_a1));
    assert_eq!(diff_a1.files.len(), 1);
    assert_eq!(diff_a1.files[0].path, "a.rs");

    // Switching to another git-backed session clears stale open_diff immediately and transitions loading -> loaded.
    {
        let mut snap = ctrl.inner.write_snapshot();
        let mut row_b = placeholder_row("build-box", "s-git-b");
        row_b.cwd = Some(repo_b.clone());
        snap.mutate_sessions(|sessions| {
            sessions.insert(0, row_b);
            true
        });
    }
    let rev_before_switch = ctrl.diff_revision();
    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();

    ctrl.select_session("build-box".to_owned(), "s-git-b".to_owned());
    assert!(ctrl.diff_revision() > rev_before_switch);

    timeout(
        Duration::from_secs(5),
        sink.wait_for(|e| {
            matches!(e, AppEvent::DiffUpdated { session_id, .. } if session_id == "s-git-b")
                && !ctrl.is_diff_loading()
        }),
    )
    .await
    .expect("repo_b diff finishes after session switch");

    assert!(!ctrl.is_diff_loading());
    let diff_b = ctrl.open_diff_arc().expect("repo_b diff present");
    assert!(!Arc::ptr_eq(&diff_a1, &diff_b));
    assert_eq!(diff_b.files.len(), 1);
    assert_eq!(diff_b.files[0].path, "b.rs");
}

#[test]
fn resolve_active_worktree_stays_on_linked_cwd_despite_parent_repo_mentions() {
    use crate::state::{ToolStep, WorktreeSummary};
    use crate::worktree::resolve_active_worktree;

    let cwd = Path::new("/srv/repo/.worktrees/feat");
    let worktrees = vec![
        WorktreeSummary {
            path: PathBuf::from("/srv/repo"),
            branch: Some("main".to_owned()),
            head: "1111111".to_owned(),
            own: false,
            created: false,
        },
        WorktreeSummary {
            path: PathBuf::from("/srv/repo/.worktrees/feat"),
            branch: Some("feat".to_owned()),
            head: "2222222".to_owned(),
            own: true,
            created: false,
        },
    ];

    // Case 1: Both paths in the same message, with parent `/srv/repo/docs/preview.jpg` last.
    let same_entry = vec![ChatEntry {
        id: "e-same".to_owned(),
        kind: ChatEntryKind::Assistant {
            agent: "claude".to_owned(),
            model: None,
            tools: vec![ToolStep {
                id: "t1".to_owned(),
                label: "Edit /srv/repo/.worktrees/feat/apps/gpui/src/main.rs".to_owned(),
                detail: Some("Compared against /srv/repo/docs/preview.jpg".to_owned()),
                running: false,
                failed: false,
                started_at_secs: None,
            }],
        },
        markdown: "Updated `/srv/repo/.worktrees/feat/apps/gpui/src/main.rs` and checked `/srv/repo/docs/preview.jpg`.".to_owned(),
        timestamp_label: None,
    }];
    assert_eq!(
        resolve_active_worktree(cwd, None, &worktrees, &same_entry, None),
        PathBuf::from("/srv/repo/.worktrees/feat")
    );

    // Case 2: Separate entries where the latest entry only mentions `/srv/repo/docs/preview.jpg`.
    let separate_entries = vec![
        ChatEntry {
            id: "e1".to_owned(),
            kind: ChatEntryKind::User,
            markdown: "Edit `/srv/repo/.worktrees/feat/apps/gpui/src/main.rs`.".to_owned(),
            timestamp_label: None,
        },
        ChatEntry {
            id: "e2".to_owned(),
            kind: ChatEntryKind::User,
            markdown: "Inspect `/srv/repo/docs/preview.jpg`.".to_owned(),
            timestamp_label: None,
        },
    ];
    assert_eq!(
        resolve_active_worktree(cwd, Some("main"), &worktrees, &separate_entries, None),
        PathBuf::from("/srv/repo/.worktrees/feat")
    );

    // Case 3: Only a stray parent repo mention and a stale `"main"` branch, no worktree mention.
    let only_parent = vec![ChatEntry {
        id: "e-parent".to_owned(),
        kind: ChatEntryKind::User,
        markdown: "Read `/srv/repo/docs/preview.jpg`.".to_owned(),
        timestamp_label: None,
    }];
    assert_eq!(
        resolve_active_worktree(cwd, Some("main"), &worktrees, &only_parent, None),
        PathBuf::from("/srv/repo/.worktrees/feat")
    );

    // Case 4: Explicit user `manual_pick` of `/srv/repo` is still honored.
    assert_eq!(
        resolve_active_worktree(
            cwd,
            None,
            &worktrees,
            &same_entry,
            Some(Path::new("/srv/repo")),
        ),
        PathBuf::from("/srv/repo")
    );

    // Case 5: With a second sibling worktree, returning to `own` linked worktree resolves back to `feat`.
    let mut with_sibling = worktrees;
    with_sibling.push(WorktreeSummary {
        path: PathBuf::from("/srv/repo/.worktrees/other"),
        branch: Some("other".to_owned()),
        head: "3333333".to_owned(),
        own: false,
        created: false,
    });
    let switched_back = vec![
        ChatEntry {
            id: "e-other".to_owned(),
            kind: ChatEntryKind::User,
            markdown: "Touched `/srv/repo/.worktrees/other/src/lib.rs`.".to_owned(),
            timestamp_label: None,
        },
        ChatEntry {
            id: "e-back".to_owned(),
            kind: ChatEntryKind::User,
            markdown: "Back to `/srv/repo/.worktrees/feat/apps/gpui/src/main.rs`.".to_owned(),
            timestamp_label: None,
        },
    ];
    assert_eq!(
        resolve_active_worktree(cwd, None, &with_sibling, &switched_back, None),
        PathBuf::from("/srv/repo/.worktrees/feat")
    );
}

#[test]
fn from_proto_work_diff_preserves_left_out_reasons_and_binary_status() {
    use beep_proto::{DiffFile as ProtoFile, DiffLeftOut, DiffStatus, WorkDiff};

    let proto = WorkDiff {
        root: "/srv/project/.worktrees/feat".to_owned(),
        base: "main".to_owned(),
        merge_base: "abc1234".to_owned(),
        working_tree: true,
        files: vec![
            ProtoFile {
                path: "Cargo.lock".to_owned(),
                old_path: None,
                status: DiffStatus::Modified {},
                additions: 120,
                deletions: 45,
                hunks: Vec::new(),
                left_out: Some(DiffLeftOut::Lockfile {}),
            },
            ProtoFile {
                path: "src/generated.rs".to_owned(),
                old_path: None,
                status: DiffStatus::Added {},
                additions: 4_500,
                deletions: 0,
                hunks: Vec::new(),
                left_out: Some(DiffLeftOut::TooLarge {}),
            },
            ProtoFile {
                path: "src/extra.rs".to_owned(),
                old_path: None,
                status: DiffStatus::Modified {},
                additions: 18,
                deletions: 4,
                hunks: Vec::new(),
                left_out: Some(DiffLeftOut::OverTotal {}),
            },
            ProtoFile {
                path: "assets/icon.png".to_owned(),
                old_path: None,
                status: DiffStatus::Binary {},
                additions: 0,
                deletions: 0,
                hunks: Vec::new(),
                left_out: None,
            },
            ProtoFile {
                path: "src/empty_mode.rs".to_owned(),
                old_path: None,
                status: DiffStatus::Modified {},
                additions: 0,
                deletions: 0,
                hunks: Vec::new(),
                left_out: None,
            },
        ],
        additions: 4_638,
        deletions: 49,
        more: 0,
    };

    let converted = git_diff::from_proto_work_diff(proto, Some("feat".to_owned()));
    assert_eq!(converted.files.len(), 5);
    assert_eq!(
        converted.files[0].left_out_reason.as_deref(),
        Some("Lockfile hidden, click to load")
    );
    assert_eq!(
        converted.files[1].left_out_reason.as_deref(),
        Some("Large file hidden, click to load")
    );
    assert_eq!(
        converted.files[2].left_out_reason.as_deref(),
        Some("Collapsed in large diff, click to load")
    );
    assert_eq!(
        converted.files[3].left_out_reason.as_deref(),
        Some("Binary file")
    );
    assert_eq!(converted.files[4].left_out_reason, None);
}

#[tokio::test]
async fn repeated_refresh_with_active_worktree_cwd_stays_stable_and_load_diff_file_hydrates_omitted_lines()
 {
    let dir = TempDir::new().expect("temp dir");
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(repo.join("apps/gpui/src")).expect("create repo dirs");
    std::fs::create_dir_all(repo.join("docs")).expect("create docs dir");

    let git_in = |cwd: &Path, args: &[&str]| {
        let status = Command::new("git")
            .args(args)
            .current_dir(cwd)
            .env("GIT_AUTHOR_NAME", "Tester")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Tester")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .status()
            .expect("spawn git");
        assert!(status.success(), "git {args:?} failed in {}", cwd.display());
    };

    git_in(&repo, &["init", "-b", "main"]);
    std::fs::write(
        repo.join("apps/gpui/src/main.rs"),
        "fn main() {\n    let v = 1;\n}\n",
    )
    .expect("write initial main.rs");
    std::fs::write(repo.join("Cargo.lock"), "version = 3\n").expect("write initial lockfile");
    git_in(&repo, &["add", "apps/gpui/src/main.rs", "Cargo.lock"]);
    git_in(&repo, &["commit", "-m", "initial on main"]);

    // Untracked doc preview in parent repo root (e.g. gitignored/untracked `docs/preview.jpg`).
    std::fs::write(repo.join("docs/preview.jpg"), b"fake-jpeg").expect("write preview");

    let linked_wt = repo.join(".worktrees").join("feat");
    git_in(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            "feat",
            linked_wt.to_str().expect("utf8 path"),
        ],
    );

    std::fs::write(
        linked_wt.join("apps/gpui/src/main.rs"),
        "fn main() {\n    let v = 2;\n}\n",
    )
    .expect("edit main.rs in worktree");
    std::fs::write(
        linked_wt.join("Cargo.lock"),
        "version = 4\n[[package]]\nname = \"demo\"\n",
    )
    .expect("edit lockfile in worktree");
    git_in(&linked_wt, &["add", "apps/gpui/src/main.rs", "Cargo.lock"]);
    git_in(&linked_wt, &["commit", "-m", "feature changes"]);

    std::fs::write(
        linked_wt.join("apps/gpui/src/extra.rs"),
        "pub fn extra() -> bool {\n    true\n}\n",
    )
    .expect("write untracked extra.rs in worktree");

    let app_dir = TempDir::new().expect("app dir");
    let paths = AppPaths::new(app_dir.path().to_path_buf()).expect("paths");
    let sink = RecordingSink::new();
    let ctrl = AppController::start_offline_preview(
        paths,
        sink.clone(),
        tokio::runtime::Handle::current(),
    )
    .expect("offline preview starts");

    {
        let mut snap = ctrl.inner.write_snapshot();
        let mut row = placeholder_row("build-box", "s-stable");
        row.cwd = Some(repo.clone());
        row.branch = Some("main".to_owned());
        let entries = vec![ChatEntry {
            id: "e1".to_owned(),
            kind: ChatEntryKind::User,
            markdown: format!(
                "Edited `{}` and checked `{}`.",
                linked_wt.join("apps/gpui/src/main.rs").display(),
                repo.join("docs/preview.jpg").display()
            ),
            timestamp_label: None,
        }];
        snap.mutate_sessions(|sessions| {
            sessions.insert(0, row.clone());
            true
        });
        snap.set_open_session(Some(SessionDetail {
            context_usage: None,
            tokens: 0,
            spent_micros: None,
            row,
            entries,
            todos: Vec::new(),
            load: TranscriptLoad::Loaded,
            can_reply: true,
            pending_question: None,
            worktrees: Vec::new(),
            active_worktree: Some(repo.clone()),
            manual_worktree: false,
            queued_messages: Vec::new(),
        }));
        snap.set_open_diff(None);
    }

    // 1. Initial refresh passing `row.cwd` (`repo`) resolves `linked_wt` and loads 3 files.
    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    ctrl.refresh_session_diff(
        "build-box".to_owned(),
        "s-stable".to_owned(),
        repo.clone(),
        DiffScope::Branch,
    );
    timeout(
        Duration::from_secs(5),
        sink.wait_for(|e| {
            matches!(e, AppEvent::DiffUpdated { session_id, .. } if session_id == "s-stable")
                && !ctrl.is_diff_loading()
        }),
    )
    .await
    .expect("first DiffUpdated delivered");

    let open_after_first = ctrl.open_session().expect("open session");
    assert!(worktree::paths_match(
        open_after_first
            .active_worktree
            .as_deref()
            .expect("active worktree"),
        &linked_wt
    ));
    assert_eq!(ctrl.open_diff().expect("first diff").files.len(), 3);

    // 2. Repeated refresh passing `active_worktree` (`linked_wt`) as `cwd` (simulating clicking the
    // Changes tab) must canonicalize back to `row.cwd`, keep `linked_wt` active, and keep all 3 files.
    for _ in 0..2 {
        sink.events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        ctrl.refresh_session_diff(
            "build-box".to_owned(),
            "s-stable".to_owned(),
            linked_wt.clone(),
            DiffScope::Branch,
        );
        timeout(
            Duration::from_secs(5),
            sink.wait_for(|e| {
                matches!(e, AppEvent::DiffUpdated { session_id, .. } if session_id == "s-stable")
                    && !ctrl.is_diff_loading()
            }),
        )
        .await
        .expect("repeated DiffUpdated delivered");

        let open_now = ctrl.open_session().expect("open session");
        assert!(worktree::paths_match(
            open_now
                .active_worktree
                .as_deref()
                .expect("active worktree preserved"),
            &linked_wt
        ));
        assert!(
            open_now
                .worktrees
                .iter()
                .any(|wt| worktree::paths_match(&wt.path, &repo) && wt.own)
        );
        let diff_now = ctrl.open_diff().expect("diff preserved");
        assert_eq!(diff_now.files.len(), 3);
    }

    // 3. Simulate omitted files (`Lockfile` and `OverTotal`) in `open_diff` and verify `load_diff_file`
    // hydrates their unified diff lines on demand, clears `left_out_reason`, and bumps `diff_revision`.
    {
        let mut snap = ctrl.inner.write_snapshot();
        let mut capped = snap.open_diff.as_deref().cloned().expect("current diff");
        for f in &mut capped.files {
            if f.path == "Cargo.lock" {
                f.lines.clear();
                f.left_out_reason = Some("Lockfile hidden, click to load".to_owned());
            } else if f.path == "apps/gpui/src/extra.rs" {
                f.lines.clear();
                f.left_out_reason = Some("Collapsed in large diff, click to load".to_owned());
            }
        }
        snap.set_open_diff(Some(capped));
    }

    let rev_before_load = ctrl.diff_revision();
    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();

    ctrl.load_diff_file("Cargo.lock".to_owned());
    timeout(
        Duration::from_secs(5),
        sink.wait_for(
            |e| matches!(e, AppEvent::DiffUpdated { session_id, .. } if session_id == "s-stable"),
        ),
    )
    .await
    .expect("DiffUpdated after load_diff_file Cargo.lock");

    assert!(ctrl.diff_revision() > rev_before_load);
    let after_lock = ctrl.open_diff().expect("open_diff after lockfile load");
    let lock_file = after_lock
        .files
        .iter()
        .find(|f| f.path == "Cargo.lock")
        .expect("Cargo.lock present");
    assert_eq!(lock_file.left_out_reason, None);
    assert!(!lock_file.lines.is_empty());

    let rev_before_untracked = ctrl.diff_revision();
    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();

    ctrl.load_diff_file("apps/gpui/src/extra.rs".to_owned());
    timeout(
        Duration::from_secs(5),
        sink.wait_for(
            |e| matches!(e, AppEvent::DiffUpdated { session_id, .. } if session_id == "s-stable"),
        ),
    )
    .await
    .expect("DiffUpdated after load_diff_file untracked file");

    assert!(ctrl.diff_revision() > rev_before_untracked);
    let after_extra = ctrl.open_diff().expect("open_diff after untracked load");
    let extra_file = after_extra
        .files
        .iter()
        .find(|f| f.path == "apps/gpui/src/extra.rs")
        .expect("extra.rs present");
    assert_eq!(extra_file.left_out_reason, None);
    assert_eq!(extra_file.lines.len(), 4);
}

#[tokio::test]
async fn running_session_send_prompt_queues_steers_and_supports_remove_and_drop() {
    let dir = TempDir::new().expect("temp dir");
    let paths = AppPaths::new(dir.path().to_path_buf()).expect("paths");
    let sink = RecordingSink::new();
    let ctrl = AppController::start_offline_preview(
        paths,
        sink.clone(),
        tokio::runtime::Handle::current(),
    )
    .expect("offline preview starts");

    let running = ctrl
        .sessions()
        .into_iter()
        .find(|s| s.is_running)
        .expect("preview includes a running session");
    let other = ctrl
        .sessions()
        .into_iter()
        .find(|s| s.id != running.id)
        .expect("preview includes a second session");

    ctrl.select_session(running.machine_id.clone(), running.id.clone());
    let before = ctrl.open_session().expect("running session opened");
    let before_entries_len = before.entries.len();
    assert!(before.queued_messages.is_empty());

    ctrl.send_prompt(SendPromptRequest {
        machine_id: running.machine_id.clone(),
        session_id: running.id.clone(),
        text: "First steer".to_owned(),
        images: Vec::new(),
    });
    ctrl.send_prompt(SendPromptRequest {
        machine_id: running.machine_id.clone(),
        session_id: running.id.clone(),
        text: "Second steer".to_owned(),
        images: Vec::new(),
    });
    ctrl.send_prompt(SendPromptRequest {
        machine_id: running.machine_id.clone(),
        session_id: running.id.clone(),
        text: "   ".to_owned(),
        images: vec![ImageAttachment {
            name: "mock.png".to_owned(),
            mime: "image/png".to_owned(),
            data: b"\x89PNG\r\n\x1a\nstub".to_vec(),
        }],
    });

    let after_queue = ctrl.open_session().expect("running session still open");
    assert_eq!(
        after_queue.entries.len(),
        before_entries_len,
        "queuing steers while running must not append fake transcript turns"
    );
    assert_eq!(
        after_queue.queued_messages,
        vec![
            "First steer".to_owned(),
            "Second steer".to_owned(),
            "[Image: mock.png]".to_owned(),
        ]
    );

    // Switching away and back preserves the session's queued steers.
    ctrl.select_session(other.machine_id, other.id);
    ctrl.select_session(running.machine_id.clone(), running.id.clone());
    assert_eq!(
        ctrl.open_session()
            .expect("reselected")
            .queued_messages
            .len(),
        3
    );

    // Taking one steer back gives it to the field and keeps the order of the others.
    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    assert!(ctrl.take_queued_steer(&running.machine_id, &running.id, 1, true));
    assert_eq!(
        ctrl.open_session().expect("after take").queued_messages,
        vec!["First steer".to_owned(), "[Image: mock.png]".to_owned()]
    );
    let taken = |sink: &RecordingSink| {
        sink.snapshot()
            .into_iter()
            .filter_map(|event| match event {
                AppEvent::SteerTaken(request) => Some((request.text, request.images.len())),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(taken(&sink), vec![("Second steer".to_owned(), 0)]);
    assert!(!ctrl.take_queued_steer(&running.machine_id, &running.id, 99, false));

    // The newest one comes back with its picture, and no image line as words.
    assert!(ctrl.take_newest_steer(&running.machine_id, &running.id));
    assert_eq!(taken(&sink).last(), Some(&(String::new(), 1)));
    assert_eq!(
        ctrl.open_session().expect("after newest").queued_messages,
        vec!["First steer".to_owned()]
    );

    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    ctrl.drop_steers(running.machine_id.clone(), running.id.clone());
    assert!(
        ctrl.open_session()
            .expect("after drop")
            .queued_messages
            .is_empty()
    );
    let events = sink.snapshot();
    assert!(events.contains(&AppEvent::SessionsChanged));
    assert!(events.contains(&AppEvent::TranscriptUpdated {
        machine_id: running.machine_id,
        session_id: running.id,
    }));
}

#[tokio::test]
async fn image_attachments_convert_to_uploads_and_support_image_only_start_and_steer_fallback() {
    let attachment = ImageAttachment {
        name: "wireframe.png".to_owned(),
        mime: "image/png".to_owned(),
        data: b"\x89PNG\r\n\x1a\npayload".to_vec(),
    };
    let upload: Upload = attachment.clone().into();
    assert_eq!(upload.name, "wireframe.png");
    assert_eq!(upload.mime, "image/png");
    assert_eq!(ImageAttachment::from(upload.clone()), attachment);

    // Verify `queued_instead` maps Steer -> Prompt or PromptImages for legacy node fallback.
    assert_eq!(
        queued_instead(&Request::Steer {
            text: "check tests".to_owned(),
            images: Vec::new(),
        }),
        Some(Request::Prompt {
            text: "check tests".to_owned(),
        })
    );
    assert_eq!(
        queued_instead(&Request::Steer {
            text: "inspect screenshot".to_owned(),
            images: vec![upload],
        }),
        Some(Request::PromptImages {
            text: "inspect screenshot".to_owned(),
            images: vec![attachment.clone().into()],
        })
    );

    let dir = TempDir::new().expect("temp dir");
    let paths = AppPaths::new(dir.path().to_path_buf()).expect("paths");
    let sink = RecordingSink::new();
    let ctrl = AppController::start_offline_preview(
        paths,
        sink.clone(),
        tokio::runtime::Handle::current(),
    )
    .expect("offline preview starts");

    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();

    let machine_id = ctrl.machines()[0].id.clone();
    ctrl.start_session(StartSessionRequest {
        machine_id,
        project_id: ctrl.projects().first().map(|p| p.id.clone()),
        cwd: None,
        agent: "claude".to_owned(),
        model: None,
        prompt: "   ".to_owned(),
        images: vec![attachment],
        title: None,
    });

    assert!(
        !sink
            .snapshot()
            .iter()
            .any(|e| matches!(e, AppEvent::Error(_))),
        "image-only start_session must succeed without emitting an empty-prompt error"
    );
    let started = ctrl.open_session().expect("image-only session opened");
    assert_eq!(started.row.title, "[Image: wireframe.png]");
    assert_eq!(started.entries.len(), 1);
    assert_eq!(started.entries[0].markdown, "[Image: wireframe.png]");
}

#[test]
fn parse_effort_maps_all_variants_case_insensitively() {
    assert_eq!(parse_effort(None), None);
    assert_eq!(parse_effort(Some("")), None);
    assert_eq!(parse_effort(Some("   ")), None);
    assert_eq!(parse_effort(Some("unknown-level")), None);

    assert_eq!(parse_effort(Some("off")), Some(Effort::Off));
    assert_eq!(parse_effort(Some("Minimal")), Some(Effort::Minimal));
    assert_eq!(parse_effort(Some("low")), Some(Effort::Low));
    assert_eq!(parse_effort(Some("LOW")), Some(Effort::Low));
    assert_eq!(parse_effort(Some("medium")), Some(Effort::Medium));
    assert_eq!(parse_effort(Some("  Medium  ")), Some(Effort::Medium));
    assert_eq!(parse_effort(Some("high")), Some(Effort::High));
    assert_eq!(parse_effort(Some("HIGH")), Some(Effort::High));
    assert_eq!(parse_effort(Some("xhigh")), Some(Effort::Xhigh));
    assert_eq!(parse_effort(Some("x-high")), Some(Effort::Xhigh));
    assert_eq!(parse_effort(Some("max")), Some(Effort::Max));
    assert_eq!(parse_effort(Some("MAX")), Some(Effort::Max));
    assert_eq!(parse_effort(Some("none")), Some(Effort::None));
    assert_eq!(parse_effort(Some("Ultra")), Some(Effort::Ultra));
}

#[tokio::test]
async fn thinking_survives_restart_and_respects_default_and_machine_scope() {
    let dir = TempDir::new().unwrap();
    let start = || {
        AppController::start_offline_preview(
            AppPaths::new(dir.path().to_path_buf()).unwrap(),
            RecordingSink::new(),
            tokio::runtime::Handle::current(),
        )
        .unwrap()
    };
    let ctrl = start();
    let row = ctrl.sessions()[0].clone();
    ctrl.configure_session(
        row.machine_id.clone(),
        row.id.clone(),
        None,
        Some("high".into()),
        None,
    );
    ctrl.remember_draft_effort("codex", Some("medium".into()));
    let other = ctrl.new_window(RecordingSink::new());
    assert_eq!(
        other.session_effort(&row.machine_id, &row.id).as_deref(),
        Some("high")
    );
    let reopened = start();
    assert_eq!(
        reopened.session_effort(&row.machine_id, &row.id).as_deref(),
        Some("high")
    );
    assert_eq!(reopened.session_effort("other", &row.id), None);
    assert_eq!(reopened.draft_effort("codex").as_deref(), Some("medium"));
    assert_eq!(reopened.draft_effort("claude"), None);
    reopened.clear_session_effort(&row.machine_id, &row.id);
    assert_eq!(start().session_effort(&row.machine_id, &row.id), None);
}

#[tokio::test]
async fn configure_session_and_start_with_options_track_effort_and_fast_and_emit_events() {
    let dir = TempDir::new().expect("temp dir");
    let paths = AppPaths::new(dir.path().to_path_buf()).expect("paths");
    let sink = RecordingSink::new();
    let ctrl = AppController::start_offline_preview(
        paths,
        sink.clone(),
        tokio::runtime::Handle::current(),
    )
    .expect("offline preview starts");

    let target = ctrl.sessions()[0].clone();
    ctrl.select_session(target.machine_id.clone(), target.id.clone());
    assert_eq!(ctrl.session_effort(&target.machine_id, &target.id), None);
    assert_eq!(ctrl.session_fast(&target.machine_id, &target.id), None);

    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    let (sess_rev_before, snap_rev_before) = (ctrl.session_revision(), ctrl.snapshot_revision());

    ctrl.configure_session(
        target.machine_id.clone(),
        target.id.clone(),
        Some("claude-opus-4-6".to_owned()),
        Some("High".to_owned()),
        Some(true),
    );

    assert_eq!(
        ctrl.session_effort(&target.machine_id, &target.id)
            .as_deref(),
        Some("high")
    );
    assert_eq!(
        ctrl.session_fast(&target.machine_id, &target.id),
        Some(true)
    );
    assert_eq!(
        ctrl.open_session()
            .and_then(|open| open.row.model)
            .as_deref(),
        Some("claude-opus-4-6")
    );
    assert!(ctrl.session_revision() > sess_rev_before);
    assert!(ctrl.snapshot_revision() > snap_rev_before);
    assert!(sink.snapshot().contains(&AppEvent::SessionsChanged));

    // Switching model via configure_session_model preserves existing effort and fast state.
    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    ctrl.configure_session_model(
        target.machine_id.clone(),
        target.id.clone(),
        "claude-sonnet-4-6".to_owned(),
    );
    assert_eq!(
        ctrl.open_session()
            .and_then(|open| open.row.model)
            .as_deref(),
        Some("claude-sonnet-4-6")
    );
    assert_eq!(
        ctrl.session_effort(&target.machine_id, &target.id)
            .as_deref(),
        Some("high")
    );
    assert_eq!(
        ctrl.session_fast(&target.machine_id, &target.id),
        Some(true)
    );
    assert!(sink.snapshot().contains(&AppEvent::SessionsChanged));

    // Updating effort and fast alone keeps the current model and bumps revisions.
    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    let snap_rev_mid = ctrl.snapshot_revision();
    ctrl.configure_session(
        target.machine_id.clone(),
        target.id.clone(),
        None,
        Some("MAX".to_owned()),
        Some(false),
    );
    assert_eq!(
        ctrl.open_session()
            .and_then(|open| open.row.model)
            .as_deref(),
        Some("claude-sonnet-4-6")
    );
    assert_eq!(
        ctrl.session_effort(&target.machine_id, &target.id)
            .as_deref(),
        Some("max")
    );
    assert_eq!(
        ctrl.session_fast(&target.machine_id, &target.id),
        Some(false)
    );
    assert!(ctrl.snapshot_revision() > snap_rev_mid);
    assert!(sink.snapshot().contains(&AppEvent::SessionsChanged));

    // Starting a new session with effort and fast options records them immediately.
    ctrl.start_session_with_options(
        StartSessionRequest {
            machine_id: target.machine_id,
            project_id: ctrl.projects().first().map(|p| p.id.clone()),
            cwd: None,
            agent: "codex".to_owned(),
            model: Some("gpt-5.4".to_owned()),
            prompt: "Verify streaming session startup".to_owned(),
            images: Vec::new(),
            title: None,
        },
        Some("Medium".to_owned()),
        Some(true),
    );
    let started = ctrl.open_session().expect("started session open");
    assert_eq!(
        ctrl.session_effort(&started.row.machine_id, &started.row.id)
            .as_deref(),
        Some("medium")
    );
    assert_eq!(
        ctrl.session_fast(&started.row.machine_id, &started.row.id),
        Some(true)
    );
}

#[tokio::test]
async fn ui_startup_cache_round_trips_and_hydrates_snapshot_before_mesh_boot() {
    let dir = TempDir::new().expect("temp dir");
    let paths = AppPaths::new(dir.path().to_path_buf()).expect("paths");
    let cache_file = ui_cache_path(&paths);

    // Missing and corrupt files return None cleanly without panicking.
    assert_eq!(load_ui_startup_cache(&cache_file), None);
    std::fs::write(&cache_file, b"\xff\x00corrupt-msgpack").expect("write corrupt");
    assert_eq!(load_ui_startup_cache(&cache_file), None);

    let sample = UiStartupCache {
        machines: vec![
            MachineSummary {
                id: "m-local".to_owned(),
                name: "build-box".to_owned(),
                online: true,
                is_local: true,
                running_sessions: 1,
                free_disk_bytes: Some(250_000_000_000),
                total_disk_bytes: Some(500_000_000_000),
                platform: Some("linux".to_owned()),
                color_index: 1,
                agents: None,
                node: None,
            },
            MachineSummary {
                id: "m-remote".to_owned(),
                name: "gpu-box".to_owned(),
                online: true,
                is_local: false,
                running_sessions: 0,
                free_disk_bytes: None,
                total_disk_bytes: None,
                platform: Some("macos".to_owned()),
                color_index: 2,
                agents: None,
                node: None,
            },
        ],
        projects: vec![ProjectSummary {
            id: "proj-core".to_owned(),
            name: "project".to_owned(),
            local_path: Some(PathBuf::from("/srv/project")),
            group: Some("Work".to_owned()),
            active_count: 1,
            needs_you_count: 1,
            pinned: true,
            color_index: 3,
            machine_count: 2,
            primary_machine_name: Some("build-box".to_owned()),
            synced: true,
            last_activity_ms: 1_700_000_000_000,
            display_name: None,
            url: None,
            harnesses: None,
        }],
        sessions: vec![SessionRow {
            is_idle: false,
            manager: false,
            id: "s-cached-1".to_owned(),
            machine_id: "m-local".to_owned(),
            machine_name: "build-box".to_owned(),
            project_id: Some("proj-core".to_owned()),
            project_name: Some("project".to_owned()),
            parent_id: None,
            title: "Cached startup session".to_owned(),
            agent: "claude".to_owned(),
            model: Some("claude-sonnet-4-6".to_owned()),
            status: RowStatus::NeedsYou,
            doing: Some("Waiting for approval".to_owned()),
            updated_label: "1m ago".to_owned(),
            updated_ms: 1_700_000_000_000,
            changed_files: 3,
            cwd: Some(PathBuf::from("/srv/project")),
            branch: Some("feat/cache".to_owned()),
            last_message_preview: Some("Ready for review".to_owned()),
            last_command: Some("cargo test".to_owned()),
            is_running: true,
        }],
    };

    save_ui_startup_cache_sync(&cache_file, &sample).expect("atomic save succeeds");
    assert_eq!(load_ui_startup_cache(&cache_file), Some(sample.clone()));

    // Verify offline preview never overwrites or writes ui-cache.msgpack.
    let preview_dir = TempDir::new().expect("preview dir");
    let preview_paths = AppPaths::new(preview_dir.path().to_path_buf()).expect("preview paths");
    let preview_ctrl = AppController::start_offline_preview(
        preview_paths.clone(),
        RecordingSink::new(),
        tokio::runtime::Handle::current(),
    )
    .expect("offline preview");
    preview_ctrl.inner.schedule_ui_cache_save();
    assert!(!ui_cache_path(&preview_paths).exists());

    // Capture the hydrated snapshot synchronously when `NoticesChanged` fires at the top of
    // `boot_live_inner`, before endpoint bind or mesh creation can overwrite machines/projects.
    #[derive(Clone)]
    struct HydratedState {
        machines: Vec<MachineSummary>,
        projects: Vec<ProjectSummary>,
        sessions: Vec<SessionRow>,
        notice_count: usize,
    }

    let hydrated_capture: Arc<StdMutex<Option<HydratedState>>> = Arc::new(StdMutex::new(None));
    let capture_slot = Arc::clone(&hydrated_capture);
    let ctrl_slot: Arc<StdMutex<Option<ControllerHandle>>> = Arc::new(StdMutex::new(None));
    let ctrl_for_sink = Arc::clone(&ctrl_slot);
    let events_seen = Arc::new(StdMutex::new(Vec::new()));
    let events_for_sink = Arc::clone(&events_seen);
    let hydrated_notify = Arc::new(Notify::new());
    let notify_for_sink = Arc::clone(&hydrated_notify);

    let sink: SharedSink = Arc::new(FnSink(move |event: AppEvent| {
        let is_notices = event == AppEvent::NoticesChanged;
        events_for_sink
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event);
        if is_notices
            && let Some(ctrl) = ctrl_for_sink
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
        {
            let mut guard = capture_slot.lock().unwrap_or_else(PoisonError::into_inner);
            if guard.is_none() {
                *guard = Some(HydratedState {
                    machines: ctrl.machines(),
                    projects: ctrl.projects(),
                    sessions: ctrl.sessions(),
                    notice_count: ctrl.forge_notices().len(),
                });
                notify_for_sink.notify_waiters();
            }
        }
    }));

    // Pause before returning to executor or register `ctrl_slot` synchronously on this thread
    // before awaiting `hydrated_notify`.
    let notified = hydrated_notify.notified();
    let ctrl = AppController::start(paths, sink, tokio::runtime::Handle::current())
        .expect("live controller starts");
    *ctrl_slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&ctrl));

    // If `hydrate_ui_startup_cache` completed on a worker thread before `ctrl_slot` was set,
    // check `events_seen` directly; otherwise await `notified`.
    let already_hydrated = events_seen
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(&AppEvent::NoticesChanged);
    if !already_hydrated {
        timeout(Duration::from_secs(5), notified)
            .await
            .expect("startup cache hydrated within timeout");
    }

    let events = events_seen
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    assert!(events.contains(&AppEvent::MachinesChanged));
    assert!(events.contains(&AppEvent::ProjectsChanged));
    assert!(events.contains(&AppEvent::SessionsChanged));
    assert!(events.contains(&AppEvent::NoticesChanged));

    if let Some(captured) = hydrated_capture
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
    {
        assert_eq!(captured.machines, sample.machines);
        assert_eq!(captured.projects, sample.projects);
        assert_eq!(captured.sessions, sample.sessions);
        assert!(captured.notice_count >= 1);
    } else {
        assert_eq!(ctrl.sessions(), sample.sessions);
    }

    drop(ctrl_slot);
    drop(ctrl);
}

#[tokio::test]
async fn streaming_machine_session_merges_preserve_peers_until_offline_prune() {
    let dir = TempDir::new().expect("temp dir");
    let paths = AppPaths::new(dir.path().to_path_buf()).expect("paths");
    let sink = RecordingSink::new();
    let ctrl = AppController::start_offline_preview(
        paths,
        sink.clone(),
        tokio::runtime::Handle::current(),
    )
    .expect("offline preview");

    let make_row = |machine_id: &str, id: &str, title: &str, updated_ms: i64| SessionRow {
        is_idle: false,
        manager: false,
        id: id.to_owned(),
        machine_id: machine_id.to_owned(),
        machine_name: machine_id.to_owned(),
        project_id: None,
        project_name: None,
        parent_id: None,
        title: title.to_owned(),
        agent: "claude".to_owned(),
        model: None,
        status: RowStatus::Working,
        doing: None,
        updated_label: "now".to_owned(),
        updated_ms,
        changed_files: 0,
        cwd: Some(PathBuf::from("/srv/project")),
        branch: None,
        last_message_preview: None,
        last_command: None,
        is_running: true,
    };

    {
        let mut snap = ctrl.inner.write_snapshot();
        snap.set_sessions(vec![
            make_row("box-fast", "s-fast-old", "Old fast", 100),
            make_row("box-slow", "s-slow-cached", "Cached slow", 200),
            make_row("box-offline", "s-offline-cached", "Cached offline", 300),
        ]);
    }
    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();

    // Fast peer resolves first: replaces only `box-fast`, preserving `box-slow` and `box-offline`.
    apply_machine_session_rows(
        &ctrl.inner,
        "box-fast",
        MachineSessionBatch {
            rows: vec![make_row("box-fast", "s-fast-new", "Fresh fast", 500)],
            ..MachineSessionBatch::default()
        },
        true,
        500,
    );
    let ids_after_fast: Vec<String> = ctrl.sessions().into_iter().map(|r| r.id).collect();
    assert_eq!(
        ids_after_fast,
        vec![
            "s-fast-new".to_owned(),
            "s-offline-cached".to_owned(),
            "s-slow-cached".to_owned(),
        ]
    );
    assert!(sink.snapshot().contains(&AppEvent::SessionsChanged));

    // Slow peer resolves second: replaces only `box-slow`.
    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    apply_machine_session_rows(
        &ctrl.inner,
        "box-slow",
        MachineSessionBatch {
            rows: vec![make_row("box-slow", "s-slow-new", "Fresh slow", 600)],
            ..MachineSessionBatch::default()
        },
        true,
        600,
    );
    let ids_after_slow: Vec<String> = ctrl.sessions().into_iter().map(|r| r.id).collect();
    assert_eq!(
        ids_after_slow,
        vec![
            "s-slow-new".to_owned(),
            "s-fast-new".to_owned(),
            "s-offline-cached".to_owned(),
        ]
    );
    assert!(sink.snapshot().contains(&AppEvent::SessionsChanged));

    // Once all online targets finish, pruning removes `box-offline`.
    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    let keep: HashSet<String> = ["box-fast".to_owned(), "box-slow".to_owned()]
        .into_iter()
        .collect();
    prune_stale_machine_sessions(&ctrl.inner, &keep, 700);
    let ids_after_prune: Vec<String> = ctrl.sessions().into_iter().map(|r| r.id).collect();
    assert_eq!(
        ids_after_prune,
        vec!["s-slow-new".to_owned(), "s-fast-new".to_owned()]
    );
    assert!(sink.snapshot().contains(&AppEvent::SessionsChanged));
}

#[tokio::test]
async fn apply_file_action_executes_local_mutations_refreshes_files_and_rejects_traversal() {
    let app_dir = TempDir::new().expect("app dir");
    let work_dir = TempDir::new().expect("work dir");
    let root = work_dir.path().to_path_buf();

    let paths = AppPaths::new(app_dir.path().to_path_buf()).expect("paths");
    let sink = RecordingSink::new();
    let ctrl = AppController::start_offline_preview(
        paths,
        sink.clone(),
        tokio::runtime::Handle::current(),
    )
    .expect("offline preview");

    let clear_events = || {
        sink.events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    };
    let wait_files_updated = || async {
        timeout(
            Duration::from_secs(5),
            sink.wait_for(|e| matches!(e, AppEvent::FilesUpdated)),
        )
        .await
        .expect("FilesUpdated delivered")
    };
    let wait_error = || async {
        timeout(
            Duration::from_secs(5),
            sink.wait_for(|e| matches!(e, AppEvent::Error(_))),
        )
        .await
        .expect("Error delivered")
    };

    // 1. CreateFile creates nested parent dirs, creates an empty file, and updates open_files.
    clear_events();
    ctrl.apply_file_action(
        "local".to_owned(),
        root.clone(),
        FileBrowserAction::CreateFile {
            rel_path: "src/hello.rs".to_owned(),
        },
    );
    wait_files_updated().await;
    assert!(root.join("src/hello.rs").is_file());
    assert_eq!(
        std::fs::read_to_string(root.join("src/hello.rs")).expect("read empty"),
        ""
    );
    assert!(ctrl.open_files().iter().any(|f| f.path == "src/hello.rs"));
    std::fs::write(root.join("src/hello.rs"), "pub fn greet() {}\n").expect("seed hello.rs");

    // Duplicate CreateFile fails without overwriting existing content.
    clear_events();
    ctrl.apply_file_action(
        "local".to_owned(),
        root.clone(),
        FileBrowserAction::CreateFile {
            rel_path: "src/hello.rs".to_owned(),
        },
    );
    wait_error().await;
    assert_eq!(
        std::fs::read_to_string(root.join("src/hello.rs")).expect("preserved"),
        "pub fn greet() {}\n"
    );

    // 2. CreateFolder creates nested directory and fails if it already exists.
    clear_events();
    ctrl.apply_file_action(
        "local".to_owned(),
        root.clone(),
        FileBrowserAction::CreateFolder {
            rel_path: "assets/icons".to_owned(),
        },
    );
    wait_files_updated().await;
    assert!(root.join("assets/icons").is_dir());

    clear_events();
    ctrl.apply_file_action(
        "local".to_owned(),
        root.clone(),
        FileBrowserAction::CreateFolder {
            rel_path: "assets/icons".to_owned(),
        },
    );
    wait_error().await;

    // 3. Rename moves file to new relative path and fails when source is missing or dest exists.
    clear_events();
    ctrl.apply_file_action(
        "local".to_owned(),
        root.clone(),
        FileBrowserAction::Rename {
            from_rel: "src/hello.rs".to_owned(),
            to_rel: "src/lib.rs".to_owned(),
        },
    );
    wait_files_updated().await;
    assert!(!root.join("src/hello.rs").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("src/lib.rs")).expect("renamed content"),
        "pub fn greet() {}\n"
    );

    // 4. Copy copies files and recursive folders into dest_dir_rel/<basename>, and rejects self-copy.
    std::fs::write(root.join("src/extra.rs"), "pub const X: u8 = 1;\n").expect("write extra");
    clear_events();
    ctrl.apply_file_action(
        "local".to_owned(),
        root.clone(),
        FileBrowserAction::Copy {
            rel_paths: vec!["src".to_owned()],
            dest_dir_rel: "backup".to_owned(),
        },
    );
    wait_files_updated().await;
    assert!(root.join("src/lib.rs").is_file());
    assert_eq!(
        std::fs::read_to_string(root.join("backup/src/lib.rs")).expect("copied lib"),
        "pub fn greet() {}\n"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("backup/src/extra.rs")).expect("copied extra"),
        "pub const X: u8 = 1;\n"
    );

    // Copying a directory into itself or a descendant must fail.
    clear_events();
    ctrl.apply_file_action(
        "local".to_owned(),
        root.clone(),
        FileBrowserAction::Copy {
            rel_paths: vec!["backup".to_owned()],
            dest_dir_rel: "backup/nested".to_owned(),
        },
    );
    wait_error().await;
    assert!(!root.join("backup/nested").exists());

    // 5. Move moves items into dest_dir_rel/<basename> (including empty dest_dir_rel for root).
    clear_events();
    ctrl.apply_file_action(
        "local".to_owned(),
        root.clone(),
        FileBrowserAction::Move {
            rel_paths: vec!["backup/src/extra.rs".to_owned()],
            dest_dir_rel: String::new(),
        },
    );
    wait_files_updated().await;
    assert!(!root.join("backup/src/extra.rs").exists());
    assert!(root.join("extra.rs").is_file());

    // Moving a directory into itself/descendant must fail.
    clear_events();
    ctrl.apply_file_action(
        "local".to_owned(),
        root.clone(),
        FileBrowserAction::Move {
            rel_paths: vec!["src".to_owned()],
            dest_dir_rel: "src/sub".to_owned(),
        },
    );
    wait_error().await;
    assert!(root.join("src/lib.rs").is_file());

    // 6. Delete removes both files and recursive directories, and refuses deleting root itself.
    clear_events();
    ctrl.apply_file_action(
        "local".to_owned(),
        root.clone(),
        FileBrowserAction::Delete {
            rel_paths: vec!["extra.rs".to_owned(), "backup".to_owned()],
        },
    );
    wait_files_updated().await;
    assert!(!root.join("extra.rs").exists());
    assert!(!root.join("backup").exists());
    assert!(root.exists());

    for invalid_root_delete in ["", "."] {
        clear_events();
        ctrl.apply_file_action(
            "local".to_owned(),
            root.clone(),
            FileBrowserAction::Delete {
                rel_paths: vec![invalid_root_delete.to_owned()],
            },
        );
        wait_error().await;
        assert!(root.exists());
    }

    // 7. Reject path traversal, absolute paths, Windows separators, and external symlinks.
    let outside_file = work_dir
        .path()
        .parent()
        .expect("parent")
        .join("escape_probe_do_not_create");
    for bad_path in ["../escape", "src/../../escape", "/abs/escape", "win\\sep"] {
        clear_events();
        ctrl.apply_file_action(
            "local".to_owned(),
            root.clone(),
            FileBrowserAction::CreateFile {
                rel_path: bad_path.to_owned(),
            },
        );
        wait_error().await;
    }
    assert!(!outside_file.exists());

    #[cfg(unix)]
    {
        let outside_dir = TempDir::new().expect("outside dir");
        std::os::unix::fs::symlink(outside_dir.path(), root.join("escape_link"))
            .expect("create symlink");
        clear_events();
        ctrl.apply_file_action(
            "local".to_owned(),
            root.clone(),
            FileBrowserAction::CreateFile {
                rel_path: "escape_link/pwned.txt".to_owned(),
            },
        );
        wait_error().await;
        assert!(!outside_dir.path().join("pwned.txt").exists());
    }
}

#[tokio::test]
async fn send_prompt_and_start_session_immediately_cache_uploaded_session_images() {
    let dir = TempDir::new().expect("temp dir");
    let paths = AppPaths::new(dir.path().to_path_buf()).expect("paths");
    let sink = RecordingSink::new();
    let ctrl = AppController::start_offline_preview(
        paths,
        sink.clone(),
        tokio::runtime::Handle::current(),
    )
    .expect("offline preview");

    let target = ctrl
        .sessions()
        .into_iter()
        .find(|s| !s.is_running)
        .expect("idle preview session");
    ctrl.select_session(target.machine_id.clone(), target.id.clone());

    let png_bytes = b"\x89PNG\r\n\x1a\nmock-diagram-bytes".to_vec();
    let key = beep_proto::image_key(&png_bytes);
    assert_eq!(
        ctrl.session_image_state(&target.id, &key),
        SessionImageState::NotRequested
    );
    assert_eq!(ctrl.session_image_full_bytes(&target.id, &key), None);

    ctrl.send_prompt(SendPromptRequest {
        machine_id: target.machine_id.clone(),
        session_id: target.id.clone(),
        text: "Review attached diagram".to_owned(),
        images: vec![ImageAttachment {
            name: "diagram.png".to_owned(),
            mime: "image/png".to_owned(),
            data: png_bytes.clone(),
        }],
    });

    let expected_arc: Arc<[u8]> = Arc::from(png_bytes.as_slice());
    assert_eq!(
        ctrl.session_image_state(&target.id, &key),
        SessionImageState::Loaded(Arc::clone(&expected_arc))
    );
    assert_eq!(
        ctrl.session_image_full_bytes(&target.id, &key),
        Some(Arc::clone(&expected_arc))
    );
    // Content-addressed fallback hits even under a different/transitioned session_id.
    assert_eq!(
        ctrl.session_image_state("transitioned-session-id", &key),
        SessionImageState::Loaded(Arc::clone(&expected_arc))
    );

    // start_session_with_options also populates both pending_id and content-addressed fallback.
    let start_bytes = b"\x89PNG\r\n\x1a\nstarter-screenshot".to_vec();
    let start_key = beep_proto::image_key(&start_bytes);
    ctrl.start_session(StartSessionRequest {
        machine_id: target.machine_id.clone(),
        project_id: ctrl.projects().first().map(|p| p.id.clone()),
        cwd: None,
        agent: "claude".to_owned(),
        model: None,
        prompt: "Inspect screenshot".to_owned(),
        images: vec![ImageAttachment {
            name: "shot.png".to_owned(),
            mime: "image/png".to_owned(),
            data: start_bytes.clone(),
        }],
        title: None,
    });
    let started = ctrl.open_session().expect("started session");
    let start_arc: Arc<[u8]> = Arc::from(start_bytes.as_slice());
    assert_eq!(
        ctrl.session_image_state(&started.row.id, &start_key),
        SessionImageState::Loaded(Arc::clone(&start_arc))
    );
    assert_eq!(
        ctrl.session_image_state("real-node-session-id", &start_key),
        SessionImageState::Loaded(start_arc)
    );

    // Requesting an unknown image in offline preview transitions to Missing and emits SessionImageLoaded.
    sink.events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    ctrl.request_session_image(
        target.machine_id,
        target.id.clone(),
        "deadbeef01234567".to_owned(),
        false,
    );
    assert_eq!(
        ctrl.session_image_state(&target.id, "deadbeef01234567"),
        SessionImageState::Missing
    );
    assert!(sink.snapshot().contains(&AppEvent::SessionImageLoaded {
        session_id: target.id,
        key: "deadbeef01234567".to_owned(),
    }));
}

#[test]
fn clearing_missing_images_preserves_cached_and_in_flight_images() {
    let mut cache = SessionImageCache::default();
    cache.insert_missing("session", "missing", false);
    cache.insert_full_bytes("session", "full", Arc::from([1_u8, 2]));
    cache.insert_thumb_bytes("session", "thumb", Arc::from([3_u8, 4]));
    assert!(cache.begin_request("session", "pending", false));
    assert!(!cache.begin_request("session", "missing", false));

    cache.clear_missing();

    assert!(matches!(
        cache.state("session", "missing"),
        SessionImageState::NotRequested
    ));
    assert!(matches!(
        cache.state("session", "pending"),
        SessionImageState::Loading
    ));
    assert!(matches!(
        cache.state("session", "thumb"),
        SessionImageState::Loaded(_)
    ));
    assert_eq!(
        cache.full_bytes("session", "full").as_deref(),
        Some(&[1, 2][..])
    );
    assert_eq!(cache.order.len(), 2);
    assert!(cache.begin_request("session", "missing", false));
}

#[tokio::test]
async fn a_side_conversation_keeps_the_primary_selection_and_uses_its_machine() {
    let dir = TempDir::new().expect("temp dir");
    let paths = AppPaths::new(dir.path().to_path_buf()).expect("paths");
    let ctrl = AppController::start_offline_preview(
        paths,
        RecordingSink::new(),
        tokio::runtime::Handle::current(),
    )
    .expect("preview");
    let rows = ctrl.sessions_arc();
    let first = &rows[0];
    ctrl.select_session(first.machine_id.clone(), first.id.clone());
    let other = rows
        .iter()
        .find(|row| {
            row.id != first.id
                && ctrl
                    .inner
                    .read_snapshot()
                    .preview_transcripts
                    .contains_key(&(row.machine_id.clone(), row.id.clone()))
        })
        .expect("other session");
    let has_entries = |side: tokio::sync::watch::Receiver<crate::controller::SideChat>| {
        beep_proto::watched::read(&side, |shown| !shown.entries.is_empty())
    };
    assert!(has_entries(ctrl.follow_side(other.clone())));
    assert_eq!(ctrl.open_session_arc().expect("primary").row.id, first.id);
    let mut missing = other.clone();
    missing.machine_id = "unknown".into();
    assert!(!has_entries(ctrl.follow_side(missing)));
    assert!(
        ctrl.session_move(other.clone(), SessionMoveAction::Start("offline".into()))
            .await
            .expect("reply")
            .is_err()
    );
}

#[tokio::test]
async fn offline_attachment_never_reports_a_local_path_as_a_remote_upload() {
    let dir = TempDir::new().expect("temp dir");
    let paths = AppPaths::new(dir.path().to_path_buf()).expect("paths");
    let ctrl = AppController::start_offline_preview(
        paths,
        RecordingSink::new(),
        tokio::runtime::Handle::current(),
    )
    .expect("preview");
    let mut events = ctrl.upload_attachment(
        "remote".into(),
        None,
        dir.path().join("notes.txt"),
        crate::UploadDestination::Temporary,
    );
    assert!(matches!(
        events.recv().await,
        Some(AttachmentUpload::Failed(_))
    ));
    assert!(events.recv().await.is_none());
}

#[cfg(feature = "desktop")]
#[tokio::test]
async fn offline_reports_require_a_live_mesh() {
    let dir = TempDir::new().expect("temp dir");
    let paths = AppPaths::new(dir.path().to_path_buf()).expect("paths");
    let ctrl = AppController::start_offline_preview(
        paths,
        RecordingSink::new(),
        tokio::runtime::Handle::current(),
    )
    .expect("preview");
    let result = ctrl
        .collect_report(crate::ReportPeriod::Hour, "test".into())
        .await
        .expect("response");
    assert!(result.is_err());
}

#[tokio::test]
async fn offline_mcp_list_reports_connection_failure() {
    let dir = TempDir::new().expect("temp dir");
    let paths = AppPaths::new(dir.path().to_path_buf()).expect("paths");
    let ctrl = AppController::start_offline_preview(
        paths,
        RecordingSink::new(),
        tokio::runtime::Handle::current(),
    )
    .expect("preview");
    let result = ctrl
        .machine_mcp("remote".into(), crate::mcp_servers::Request::Harnesses)
        .await
        .expect("response");
    assert!(result.is_err());
}

#[cfg(feature = "desktop")]
#[tokio::test]
async fn invalid_invitation_leaves_initial_setup_available() {
    let dir = TempDir::new().expect("temp dir");
    let paths = AppPaths::new(dir.path().to_path_buf()).expect("paths");
    let ctrl = AppController::start_offline_preview(
        paths,
        RecordingSink::new(),
        tokio::runtime::Handle::current(),
    )
    .expect("preview");
    let (tx, rx) = oneshot::channel();
    *ctrl
        .inner
        .setup
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(tx);
    assert!(ctrl.setup_desktop(Some("invalid")).is_err());
    let result = ctrl.setup_desktop(None).expect("create");
    let choice = rx.await.expect("request");
    assert!(choice.invite.is_none());
    assert!(ctrl.setup_desktop(None).is_err());
    choice.reply.send(Ok(())).expect("reply");
    result.await.expect("receive").expect("setup");
}

#[cfg(feature = "desktop")]
#[test]
fn sign_in_links_use_https_without_embedded_credentials() {
    assert!(validate_sign_in_url("https://example.org/login?method=device").is_ok());
    for invalid in [
        "file:///example",
        "http://example.org",
        "https://user@example.org",
        "custom:example",
        "https://example.org\n",
    ] {
        assert!(validate_sign_in_url(invalid).is_err());
    }
}

#[tokio::test]
async fn offline_settings_do_not_report_success() {
    let dir = TempDir::new().expect("temp dir");
    let paths = AppPaths::new(dir.path().to_path_buf()).expect("paths");
    let ctrl = AppController::start_offline_preview(
        paths,
        RecordingSink::new(),
        tokio::runtime::Handle::current(),
    )
    .expect("preview");
    let change = SharedChange::DefaultModel {
        agent: "codex".into(),
        model: None,
    };
    assert!(
        ctrl.change_shared_setting(change)
            .await
            .expect("reply")
            .is_err()
    );
}

#[tokio::test]
async fn project_windows_share_the_catalog_but_select_conversations_independently() {
    let dir = TempDir::new().unwrap();
    let primary = AppController::start_offline_preview(
        AppPaths::new(dir.path().into()).unwrap(),
        RecordingSink::new(),
        tokio::runtime::Handle::current(),
    )
    .unwrap();
    let first = primary.open_session_arc().unwrap();
    let other = primary.new_window(RecordingSink::new());
    assert_eq!(other.projects_arc(), primary.projects_arc());
    assert!(other.open_session_arc().is_none());
    let rows = primary.sessions_arc();
    let second = rows.iter().find(|row| row.id != first.row.id).unwrap();
    other.select_session(second.machine_id.clone(), second.id.clone());
    assert!(other.receive_window_event(&primary, &AppEvent::SessionsChanged));
    assert_eq!(other.open_session_arc().unwrap().row.id, second.id);
    assert_eq!(primary.open_session_arc().unwrap().row.id, first.row.id);
    assert!(!primary.receive_window_event(&other, &AppEvent::FilesUpdated));
}

#[tokio::test]
async fn recent_chats_keep_only_the_selected_hosts_bounded_tail() {
    let dir = TempDir::new().unwrap();
    let controller = AppController::start_offline_preview(
        AppPaths::new(dir.path().into()).unwrap(),
        RecordingSink::new(),
        tokio::runtime::Handle::current(),
    )
    .unwrap();
    let mut chat = controller.open_session().unwrap();
    let mut cache = RecentChats::default();
    chat.entries = (0..60)
        .map(|n| ChatEntry {
            id: n.to_string(),
            markdown: n.to_string(),
            kind: ChatEntryKind::User,
            timestamp_label: None,
        })
        .collect();
    cache.remember(&chat);
    assert!(cache.take("another-host", &chat.row.id).is_none());
    let tail = cache.take(&chat.row.machine_id, &chat.row.id).unwrap();
    assert_eq!(tail, chat.entries[24..]);
    chat.entries.last_mut().unwrap().markdown = "x".repeat(600_000);
    cache.remember(&chat);
    assert!(cache.take(&chat.row.machine_id, &chat.row.id).is_none());
}
