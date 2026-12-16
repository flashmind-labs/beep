use super::*;
use crate::events::FnSink;
use crate::voice::VoiceStatus;
use beep_proto::{AgentEntry, AgentEntryKind, AgentQuestion, AgentStatus, AgentToolCall};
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
    assert_eq!(ctrl.usage().pills.len(), 6);
    assert_eq!(ctrl.usage().today_cost_usd, Some(54.49));
    assert!(ctrl.forge_notices().len() >= 6);
    assert!(ctrl.forge_notices().iter().any(|n| n.needs_you));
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
    });
    let updated = ctrl.open_session().expect("session still open");
    assert_eq!(updated.entries.len(), before_len + 1);
    assert_eq!(
        updated.entries.last().expect("last").kind,
        ChatEntryKind::User
    );
    assert_eq!(updated.row.status, RowStatus::Working);

    // Empty prompt emits AppEvent::Error without mutating entries.
    ctrl.send_prompt(SendPromptRequest {
        machine_id: target.machine_id.clone(),
        session_id: target.id.clone(),
        text: "   ".to_owned(),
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
        sink.wait_for(|e| matches!(e, AppEvent::DiffUpdated { .. })),
    )
    .await
    .expect("DiffUpdated delivered in time");
    assert!(matches!(event, AppEvent::DiffUpdated { .. }));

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
        sink.wait_for(|e| matches!(e, AppEvent::DiffUpdated { .. })),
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
        sink.wait_for(|e| matches!(e, AppEvent::DiffUpdated { .. })),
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
        sink.wait_for(|e| matches!(e, AppEvent::DiffUpdated { .. })),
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
        more: 0,
    };
    let converted = git_diff::from_proto_work_diff(proto, Some("feat/demo".to_owned()));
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
        },
        AgentEntry {
            kind: AgentEntryKind::Tool {},
            text: "Read Cargo.toml [completed]\npackage = \"beep-app\"".to_owned(),
            tool: Some(AgentToolCall {
                name: Some("Read Cargo.toml".to_owned()),
                input: Some("Cargo.toml".to_owned()),
                ..Default::default()
            }),
            sent_at: None,
        },
        AgentEntry {
            kind: AgentEntryKind::Agent {},
            text: "Updated the dependency feature list.".to_owned(),
            tool: None,
            sent_at: Some(1_700_000_010),
        },
        AgentEntry {
            kind: AgentEntryKind::Tool {},
            text: "cargo check [failed]\nmissing symbol".to_owned(),
            tool: None,
            sent_at: None,
        },
    ];

    let chat = transcript::chat_entries(entries, "claude", Some("claude-sonnet-4-6"));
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
    ctrl.toggle_dictation();
    assert_eq!(ctrl.voice_state().status, VoiceStatus::Idle);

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
