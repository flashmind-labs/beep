use super::*;
use serde_json::json;
use std::fs;

const ID: &str = "01a04575-2085-7b50-ace5-79c3f3ba9ff3";

fn session(root: &Path, lines: &[&str]) -> PathBuf {
    let dir = root.join("--home-user-proj--");
    fs::create_dir_all(&dir).expect("folders");
    let path = dir.join(format!("2026-08-27T23-01-39-077Z_{ID}.jsonl"));
    fs::write(&path, lines.join("\n") + "\n").expect("a session");
    path
}

const HEADER: &str = r#"{"type":"session","version":3,"id":"01a04575-2085-7b50-ace5-79c3f3ba9ff3","timestamp":"2026-08-27T23:01:39.077Z","cwd":"/home/user/proj"}"#;
const MODEL: &str = r#"{"type":"model_change","id":"a1","parentId":null,"timestamp":"2026-08-27T23:01:40.000Z","provider":"p","modelId":"m"}"#;
const USER: &str = r#"{"type":"message","id":"b2","parentId":"a1","timestamp":"2026-08-27T23:01:41.000Z","message":{"role":"user","content":[{"type":"text","text":"Tidy the README"}],"timestamp":1}}"#;

#[test]
fn reads_the_header_and_the_first_prompt() {
    let root = tempfile::tempdir().expect("a temp folder");
    let path = session(root.path(), &[HEADER, MODEL, USER]);
    fs::write(root.path().join("--home-user-proj--/notes.md"), "x").expect("a file");
    let found = sessions(root.path(), &Memos::default());
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].agent, Agent::Pi);
    assert_eq!(found[0].id, ID);
    assert_eq!(found[0].cwd, Path::new("/home/user/proj"));
    assert!(found[0].started_at > 0);
    assert_eq!(title(&path).as_deref(), Some("Tidy the README"));
}

const RUN_CHILD: &str = "01a04575-aaaa-7b50-ace5-79c3f3ba9ff3";
const FORK_CHILD: &str = "01a04575-bbbb-7b50-ace5-79c3f3ba9ff3";
const RUN: &str = "5d0c1f0e-1111-4222-8333-444455556666";

fn child_header(id: &str, fork_of: Option<&Path>) -> String {
    let mut header = json!({"type": "session", "version": 3, "id": id,
        "timestamp": "2026-08-27T23:05:00.000Z", "cwd": "/home/user/proj"});
    if let Some(parent) = fork_of {
        header["parentSession"] = json!(parent);
    }
    header.to_string()
}

/// The parent session with a child in a run folder and a forked child, and
/// the lines of the parent that start them.
fn tree(root: &Path) -> (PathBuf, PathBuf) {
    let parent = session(root, &[HEADER, MODEL, USER]);
    let folder = parent.with_extension("");
    let run = folder.join("run-folder/run-0");
    let forks = folder.join("forks");
    fs::create_dir_all(&run).expect("folders");
    fs::create_dir_all(&forks).expect("folders");
    fs::write(
        run.join("session.jsonl"),
        child_header(RUN_CHILD, None) + "\n" + USER + "\n",
    )
    .expect("a child");
    let fork = forks.join(format!("2026-08-27T23-05-00-000Z_{FORK_CHILD}.jsonl"));
    fs::write(
        &fork,
        child_header(FORK_CHILD, Some(&parent)) + "\n" + USER + "\n",
    )
    .expect("a fork");
    (parent, fork)
}

fn result(call: &str, details: Value) -> String {
    json!({"type": "message", "message": {"role": "toolResult", "toolCallId": call,
        "toolName": "subagent", "content": [], "details": details}})
    .to_string()
}

#[test]
fn a_session_listing_leaves_out_its_subagents_and_a_lookup_finds_them() {
    let root = tempfile::tempdir().expect("a temp folder");
    tree(root.path());
    let found = sessions(root.path(), &Memos::default());
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].id, ID);

    let stores = crate::logs::found::Stores::at(None, Some(root.path()), None);
    for child in [RUN_CHILD, FORK_CHILD] {
        let id: SessionId = format!("subagent:pi:{ID}:{child}").into();
        let seen = stores.seen(None, &id).expect("the child is found");
        assert_eq!(seen.id, id);
        assert_eq!(seen.agent, Agent::Pi);
        assert!(seen.file.is_some_and(|file| file.is_file()));
        assert_eq!(stores.find(Agent::Pi, &id).map(|one| one.id), Some(id));
    }

    let other: SessionId = format!("subagent:pi:{ID}:no-such-child").into();
    assert!(stores.seen(None, &other).is_none());
    let wrong: SessionId = format!("subagent:pi:other-parent:{RUN_CHILD}").into();
    assert!(stores.seen(None, &wrong).is_none());
}

#[test]
fn a_call_is_linked_by_its_result_its_notice_or_its_run_folder() {
    let root = tempfile::tempdir().expect("a temp folder");
    let (parent, fork) = tree(root.path());
    let run_file = parent
        .with_extension("")
        .join("run-folder/run-0/session.jsonl");
    let notice = json!({"type": "custom_message", "customType": "subagent-notify",
        "content": format!("Background task completed: **scout {RUN}**\n\nSession file: {}", run_file.display())});
    let outside = root.path().join("elsewhere.jsonl");
    fs::write(&outside, child_header("outside", None) + "\n").expect("a file");
    let escaping = parent.with_extension("").join("../../elsewhere.jsonl");
    let lines = [
        HEADER.to_owned(),
        result(
            "sync",
            json!({"mode": "single", "runId": "r1", "results": [{"sessionFile": fork}]}),
        ),
        result(
            "async",
            json!({"mode": "single", "runId": RUN, "results": []}),
        ),
        notice.to_string(),
        result(
            "by-async-id",
            json!({"mode": "single", "asyncId": RUN, "results": []}),
        ),
        result(
            "folder",
            json!({"mode": "single", "runId": "run-folder", "results": []}),
        ),
        result(
            "elsewhere",
            json!({"mode": "single", "runId": "none",
            "results": [{"sessionFile": outside}]}),
        ),
        result(
            "escaping",
            json!({"mode": "single", "runId": "none2",
            "results": [{"sessionFile": escaping}]}),
        ),
        result("management", json!({"mode": "management", "results": []})),
    ];
    fs::write(&parent, lines.join("\n") + "\n").expect("the parent");

    let found = Launches::read(&parent).children(&parent);
    assert_eq!(found.get("sync").map(AsRef::as_ref), Some(FORK_CHILD));
    assert_eq!(found.get("async").map(AsRef::as_ref), Some(RUN_CHILD));
    assert_eq!(found.get("by-async-id").map(AsRef::as_ref), Some(RUN_CHILD));
    assert_eq!(found.get("folder").map(AsRef::as_ref), Some(RUN_CHILD));
    assert_eq!(found.len(), 4, "{found:?}");
}

#[test]
fn a_running_child_is_linked_once_pi_writes_its_file() {
    let root = tempfile::tempdir().expect("a temp folder");
    let parent = session(root.path(), &[HEADER, MODEL, USER]);
    let line = result(
        "call-1",
        json!({"mode": "single", "asyncId": RUN, "results": []}),
    );
    fs::write(&parent, [HEADER, MODEL, USER, &line].join("\n") + "\n").expect("the parent");
    let stores = crate::logs::found::Stores::at(None, Some(root.path()), None);
    let parent_id: SessionId = ID.into();
    assert!(stores.pi_children(&parent_id).is_empty());

    // The parent has not changed, and its child's first reply is written.
    let run = parent.with_extension("").join(format!("{RUN}/run-0"));
    fs::create_dir_all(&run).expect("folders");
    fs::write(
        run.join("session.jsonl"),
        child_header(RUN_CHILD, None) + "\n",
    )
    .expect("a child");
    let found = stores.pi_children(&parent_id);
    assert_eq!(
        found.get("call-1").map(AsRef::as_ref),
        Some(format!("subagent:pi:{ID}:{RUN_CHILD}").as_str())
    );
}

#[test]
fn a_running_childs_file_links_only_inside_the_parent_folder() {
    let root = tempfile::tempdir().expect("a temp folder");
    let (parent, _) = tree(root.path());
    let stores = crate::logs::found::Stores::at(None, Some(root.path()), None);
    let parent_id: SessionId = ID.into();
    let inside = parent
        .with_extension("")
        .join("run-folder/run-0/session.jsonl");
    let outside = root.path().join("elsewhere.jsonl");
    fs::write(&outside, child_header("outside", None) + "\n").expect("a file");
    let escaping = parent.with_extension("").join("../../elsewhere.jsonl");

    assert_eq!(
        stores
            .pi_live_child(&parent_id, &inside)
            .as_ref()
            .map(AsRef::as_ref),
        Some(format!("subagent:pi:{ID}:{RUN_CHILD}").as_str())
    );
    assert_eq!(stores.pi_live_child(&parent_id, &outside), None);
    assert_eq!(stores.pi_live_child(&parent_id, &escaping), None);
}
