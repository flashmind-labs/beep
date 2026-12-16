use super::common::{MAX_FILES, newest_files, prompt_title};
use super::*;

fn seen(agent: Agent, id: &str, cwd: &Path, at: u64) -> Seen {
    Seen {
        agent,
        id: id.into(),
        cwd: cwd.to_owned(),
        started_at: at,
        last_activity: at,
        title: None,
        file: None,
    }
}

#[test]
fn sessions_fold_into_their_checkout() {
    let root = tempfile::tempdir().expect("a temp folder");
    let home = root.path().join("home/user");
    let repo = home.join("proj");
    let sub = repo.join("crates/core");
    let tree = repo.join(".worktrees/fix");
    let loose = home.join("notes");

    for dir in [&sub, &tree, &loose] {
        std::fs::create_dir_all(dir).expect("folders");
    }

    let gone = home.join("gone");
    let all = vec![
        seen(Agent::Claude, "a", &repo, 100),
        seen(Agent::Claude, "b", &sub, 300),
        seen(Agent::Codex, "c", &tree, 200),
        seen(Agent::Pi, "d", &loose, 400),
        seen(Agent::Claude, "e", &home, 500),
        seen(Agent::Flsh, "f", Path::new("/"), 600),
        seen(Agent::Codex, "g", &gone, 700),
    ];
    let lookup = |dir: &Path| {
        dir.starts_with(&repo).then(|| Checkout {
            root: repo.clone(),
            origin: "git@example.com:org/proj.git".into(),
        })
    };
    let found = folders(&all, Some(&home), 10, lookup);
    assert_eq!(found.len(), 1, "{found:?}");
    let one = &found[0];
    assert_eq!(one.path, repo.to_string_lossy());
    assert_eq!(one.origin, "git@example.com:org/proj.git");
    assert_eq!(one.last_activity, 300);
    assert_eq!(
        one.agents,
        [
            AgentSessions {
                agent: "claude".into(),
                sessions: 2
            },
            AgentSessions {
                agent: "codex".into(),
                sessions: 1
            },
        ]
    );
}

#[test]
fn a_checkout_at_home_is_left_out() {
    let root = tempfile::tempdir().expect("a temp folder");
    let home = root.path().to_owned();
    let all = vec![seen(Agent::Claude, "a", &home, 1)];
    let lookup = |_: &Path| {
        Some(Checkout {
            root: home.clone(),
            origin: String::new(),
        })
    };
    assert!(folders(&all, Some(&home), 10, lookup).is_empty());
}

#[test]
fn tagged_prompts_are_not_titles() {
    assert_eq!(prompt_title("  <environment_context>"), None);
    assert_eq!(prompt_title(" Fix it "), Some("Fix it".into()));
    assert_eq!(prompt_title(""), None);
}

#[test]
fn history_pages_keep_ties_and_ignore_newer_insertions_between_pages() {
    let folder = PathBuf::from("/srv/project");
    let mut all: Vec<_> = (0..125)
        .rev()
        .map(|i| seen(Agent::Codex, &format!("session-{i:03}"), &folder, 100))
        .collect();
    all.push(seen(
        Agent::Claude,
        "other-project",
        Path::new("/srv/other"),
        200,
    ));
    let (first, cursor) = history_page(all.clone(), std::slice::from_ref(&folder), 50, None);
    assert_eq!(first.len(), 50);
    assert_eq!(first[0].id, "session-000");
    all.push(seen(Agent::Claude, "new-session", &folder, 300));
    let (second, next) = history_page(
        all.clone(),
        std::slice::from_ref(&folder),
        50,
        cursor.as_ref(),
    );
    assert_eq!(second.len(), 50);
    assert_eq!(second[0].id, "session-050");
    let (last, end) = history_page(all, &[folder], 50, next.as_ref());
    assert_eq!(last.len(), 25);
    assert_eq!(last[0].id, "session-100");
    assert_eq!(last[24].id, "session-124");
    assert!(end.is_none());
}

#[test]
fn discovery_keeps_files_past_the_former_store_limit() {
    let root = tempfile::tempdir().unwrap();
    for i in 0..=MAX_FILES {
        std::fs::write(root.path().join(format!("session-{i}.jsonl")), "").unwrap();
    }
    assert_eq!(newest_files(root.path(), 0, &|_| true).len(), MAX_FILES + 1);
}

#[test]
fn an_assistant_conversation_s_folder_is_no_project() {
    let root = tempfile::tempdir().expect("a temp folder");
    let home = root.path().to_owned();
    let conversation = home.join(".beep").join("assistant").join("ab12cd");
    std::fs::create_dir_all(&conversation).expect("folders");
    let all = vec![seen(Agent::Claude, "a", &conversation, 1)];
    let lookup = |dir: &Path| {
        Some(Checkout {
            root: dir.to_owned(),
            origin: "git@example.com:org/notes.git".into(),
        })
    };

    assert!(folders(&all, Some(&home), 10, lookup).is_empty());
}

#[test]
fn many_recent_chats_leave_an_older_checkout_its_lookup() {
    let root = tempfile::tempdir().expect("a temp folder");
    let home = root.path().to_owned();
    let hidden = home.join(".beep").join("assistant");
    let project = home.join("project");
    std::fs::create_dir_all(&project).expect("folders");
    let mut all: Vec<Seen> = (0..MAX_LOOKUPS)
        .map(|at| seen(Agent::Claude, "a", &hidden.join(format!("{at:06x}")), 100))
        .collect();
    all.push(seen(Agent::Claude, "b", &project, 1));
    let lookup = |dir: &Path| {
        Some(Checkout {
            root: dir.to_owned(),
            origin: "git@example.com:org/project.git".into(),
        })
    };

    let found = folders(&all, Some(&home), 10, lookup);
    assert_eq!(found.len(), 1, "{found:?}");
}
