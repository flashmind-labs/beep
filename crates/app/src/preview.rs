//! Deterministic offline preview seed for headless UI tests and `--bench` mode.
//! Never touches the user's real mesh data directory or opens network sockets.

use crate::{
    approvals::{PendingQuestion, QuestionOption},
    devices::{DeviceKind, DeviceSummary},
    diff::{WorktreeDiff, parse_unified_diff},
    state::{
        ChatEntry, ChatEntryKind, MachineSummary, MeshBanner, ModelChoice, ProjectSummary,
        SessionDetail, SessionRow, TodoItem, TodoStatus, ToolStep, TranscriptLoad,
    },
    status::{RowStatus, RowStatusFacts},
    transcript::now_epoch_ms,
};
use std::{collections::HashMap, path::PathBuf};

pub(crate) struct PreviewSeed {
    pub(crate) banner: MeshBanner,
    pub(crate) machines: Vec<MachineSummary>,
    pub(crate) projects: Vec<ProjectSummary>,
    pub(crate) sessions: Vec<SessionRow>,
    pub(crate) open_session: Option<SessionDetail>,
    pub(crate) open_diff: Option<WorktreeDiff>,
    pub(crate) models: Vec<ModelChoice>,
    pub(crate) transcripts: HashMap<(String, String), (Vec<ChatEntry>, Vec<TodoItem>)>,
    pub(crate) pending_questions: HashMap<(String, String), PendingQuestion>,
    pub(crate) devices: Vec<DeviceSummary>,
}

pub(crate) fn build_preview_seed(root: &std::path::Path) -> PreviewSeed {
    let now_ms = now_epoch_ms();
    let local_id = "local-preview".to_owned();
    let remote_id = "build-box-preview".to_owned();
    let proj_widget_id = "proj-acme-widget".to_owned();
    let proj_docs_id = "proj-acme-docs".to_owned();

    let widget_cwd = root.join("widget");
    let docs_cwd = root.join("docs");
    seed_preview_workspace_files(&widget_cwd, &docs_cwd);

    let machines = vec![
        MachineSummary {
            id: local_id.clone(),
            name: "local-box".to_owned(),
            online: true,
            is_local: true,
            running_sessions: 2,
        },
        MachineSummary {
            id: remote_id.clone(),
            name: "build-box".to_owned(),
            online: true,
            is_local: false,
            running_sessions: 1,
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
        },
        ProjectSummary {
            id: proj_docs_id.clone(),
            name: "acme/docs".to_owned(),
            local_path: Some(docs_cwd.clone()),
            group: Some("Core".to_owned()),
            active_count: 1,
            needs_you_count: 0,
        },
    ];

    let s1 = SessionRow {
        id: "sess-101".to_owned(),
        machine_id: local_id.clone(),
        machine_name: "local-box".to_owned(),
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
    };

    let s2 = SessionRow {
        id: "sess-102".to_owned(),
        machine_id: local_id.clone(),
        machine_name: "local-box".to_owned(),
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
        updated_ms: now_ms - 180_000,
        changed_files: 0,
        cwd: Some(widget_cwd),
        branch: Some("fix/migrations".to_owned()),
    };

    let s3 = SessionRow {
        id: "sess-201".to_owned(),
        machine_id: remote_id.clone(),
        machine_name: "build-box".to_owned(),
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
        updated_ms: now_ms - 840_000,
        changed_files: 2,
        cwd: Some(PathBuf::from("/srv/project/docs")),
        branch: Some("main".to_owned()),
    };

    let s4 = SessionRow {
        id: "sess-202".to_owned(),
        machine_id: remote_id.clone(),
        machine_name: "build-box".to_owned(),
        project_id: Some(proj_docs_id),
        project_name: Some("acme/docs".to_owned()),
        parent_id: None,
        title: "Benchmark startup latency".to_owned(),
        agent: "flsh".to_owned(),
        model: Some("claude-sonnet-4-6".to_owned()),
        status: RowStatus::from_facts(RowStatusFacts::default()),
        doing: None,
        updated_label: "2h ago".to_owned(),
        updated_ms: now_ms - 7_200_000,
        changed_files: 0,
        cwd: Some(docs_cwd),
        branch: Some("main".to_owned()),
    };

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
                    },
                    ToolStep {
                        id: "tool-2".to_owned(),
                        label: "cargo test -p beep-app".to_owned(),
                        detail: Some("running unit tests".to_owned()),
                        running: true,
                        failed: false,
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

    let mut transcripts = HashMap::new();
    transcripts.insert(
        (s1.machine_id.clone(), s1.id.clone()),
        (s1_entries.clone(), s1_todos.clone()),
    );
    transcripts.insert((s2.machine_id.clone(), s2.id.clone()), (s2_entries, vec![]));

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

    let devices = vec![
        DeviceSummary {
            id: "sim-iphone-16-pro".to_owned(),
            name: "iPhone 16 Pro".to_owned(),
            machine_id: local_id.clone(),
            machine_name: "local-box".to_owned(),
            kind: DeviceKind::IosSimulator,
            booted: true,
            os_version: Some("iOS 18.2".to_owned()),
        },
        DeviceSummary {
            id: "emu-pixel-9".to_owned(),
            name: "Pixel 9".to_owned(),
            machine_id: remote_id.clone(),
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

    let open_session = Some(SessionDetail {
        row: s1.clone(),
        entries: s1_entries,
        todos: s1_todos,
        load: TranscriptLoad::Loaded,
        can_reply: true,
        pending_question: None,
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
    ];

    PreviewSeed {
        banner: MeshBanner::Ready {
            machine_name: "local-box".to_owned(),
            online_machines: 2,
        },
        machines,
        projects,
        sessions: vec![s1, s2, s3, s4],
        open_session,
        open_diff: Some(sample_diff),
        models,
        transcripts,
        pending_questions,
        devices,
    }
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
