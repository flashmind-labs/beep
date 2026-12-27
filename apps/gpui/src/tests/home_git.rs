use super::*;
use beep_controller::RowStatus;
use chrono::{Local, TimeZone};

fn item(repo: &str, number: u64, kind: ForgeNoticeKind, updated_ms: i64) -> ForgeNotice {
    let path = match kind {
        ForgeNoticeKind::Issue => "issues",
        ForgeNoticeKind::PullRequest | ForgeNoticeKind::Approval => "pull",
    };
    ForgeNotice {
        id: format!("{repo}#{number}"),
        kind,
        title: "A change".into(),
        project_name: repo.into(),
        project_color_index: 0,
        subtitle: String::new(),
        action_label: String::new(),
        secondary_action: None,
        url: Some(format!("https://github.com/{repo}/{path}/{number}")),
        needs_you: false,
        machine_id: None,
        session_id: None,
        updated_ms,
        item_number: Some(number),
        labels: Vec::new(),
        item: Default::default(),
    }
}

fn pr(repo: &str, number: u64, updated_ms: i64) -> ForgeNotice {
    item(repo, number, ForgeNoticeKind::PullRequest, updated_ms)
}

fn numbers(items: &[&ForgeNotice]) -> Vec<u64> {
    items.iter().filter_map(|item| item.item_number).collect()
}

fn session(id: &str, project: &str, title: &str, updated_ms: i64) -> SessionRow {
    SessionRow {
        manager: false,
        id: id.into(),
        machine_id: "m1".into(),
        machine_name: "build-box".into(),
        project_id: None,
        project_name: Some(project.into()),
        parent_id: None,
        title: title.into(),
        agent: "claude".into(),
        model: None,
        status: RowStatus::Idle,
        doing: None,
        updated_label: String::new(),
        updated_ms,
        changed_files: 0,
        cwd: None,
        branch: None,
        last_message_preview: None,
        last_command: None,
        is_running: false,
        is_idle: true,
    }
}

#[test]
fn sorts_by_activity_or_opening_with_unknown_openings_last() {
    let mut old = pr("acme/widget", 1, 300);
    old.item.opened_ms = 10;
    let mut young = pr("acme/widget", 2, 200);
    young.item.opened_ms = 20;
    let unknown = pr("acme/widget", 3, 400);
    let notices = [old, young, unknown];
    let order = |sort| {
        numbers(&shown_items(
            &notices,
            ForgeNoticeKind::PullRequest,
            &GitFilter::default(),
            sort,
            1_000,
        ))
    };
    assert_eq!(order(GitSort::Activity), [3, 1, 2]);
    assert_eq!(order(GitSort::Created), [2, 1, 3]);
}

#[test]
fn search_and_needs_you_narrow_one_kind() {
    let mut found = pr("acme/widget", 42, 1);
    found.title = "Encrypt the wallet".into();
    found.labels = vec!["enhancement".into()];
    for query in ["", "#42", "WALLET encrypt", "acme/widget", "enhance wallet"] {
        assert!(matches_query(&found, query), "{query}");
    }
    for query in ["#43", "wallet bug"] {
        assert!(!matches_query(&found, query), "{query}");
    }

    let mut waiting = pr("acme/widget", 2, 1);
    waiting.needs_you = true;
    let issue = item("acme/widget", 3, ForgeNoticeKind::Issue, 1);
    let notices = [found, waiting, issue];
    let filter = GitFilter {
        needs_you: true,
        ..GitFilter::default()
    };
    let shown = shown_items(
        &notices,
        ForgeNoticeKind::PullRequest,
        &filter,
        GitSort::Activity,
        1_000,
    );
    assert_eq!(numbers(&shown), [2]);
}

#[test]
fn periods_follow_local_days_and_the_week_from_monday() {
    let at = |day, hour| {
        Local
            .with_ymd_and_hms(2026, 1, day, hour, 0, 0)
            .unwrap()
            .timestamp_millis()
    };
    // Thursday, January 15.
    let now = at(15, 12);
    assert!(in_period(at(12, 0), GitPeriod::Week, now));
    assert!(!in_period(at(11, 23), GitPeriod::Week, now));
    assert!(in_period(at(15, 0), GitPeriod::Day { back: 0 }, now));
    assert!(!in_period(at(14, 23), GitPeriod::Day { back: 0 }, now));
    assert!(in_period(at(14, 23), GitPeriod::Day { back: 1 }, now));
    assert!(in_period(0, GitPeriod::All, now));
    assert_eq!(day_label(1, now), "Yesterday");
    assert_eq!(day_label(3, now), "Mon, Jan 12");
}

#[test]
fn groups_put_waiting_repositories_first_and_fold_quiet_ones_when_crowded() {
    let day = 86_400_000;
    let now = 100 * day;
    let quiet = pr("acme/quiet", 1, now - 31 * day);
    let mut waiting = pr("tools/uploader", 61, now - 40 * day);
    waiting.needs_you = true;
    let notices = [
        pr("acme/widget", 2, now - day),
        item("acme/widget", 3, ForgeNoticeKind::Issue, now),
        quiet,
        waiting,
    ];
    let items: Vec<_> = notices.iter().collect();
    let repos = repo_groups(&items, &[]);
    let names: Vec<_> = repos.iter().map(|repo| repo.name).collect();
    assert_eq!(names, ["tools/uploader", "acme/widget", "acme/quiet"]);
    assert_eq!(repos[1].key, "https://github.com/acme/widget");
    assert_eq!(numbers(&repos[1].items), [3, 2]);

    assert_eq!([0, 1, 5, 10, 40].map(items_shown), [50, 50, 10, 5, 5]);
    assert!(starts_folded(&repos[2], 11, now));
    assert!(!starts_folded(&repos[2], 10, now));
    assert!(!starts_folded(&repos[0], 11, now));
    assert!(!starts_folded(&repos[1], 11, now));
}

#[test]
fn open_review_finds_the_newest_review_session_of_the_project() {
    let notice = pr("acme/widget", 7, 1);
    let sessions = [
        session("old", "Acme/Widget", "Review #7", 1),
        session("new", "acme/widget", "Review #7", 2),
        session("other", "acme/router", "Review #7", 3),
        session("number", "acme/widget", "Review #70", 4),
    ];
    assert_eq!(earlier_review(&sessions, &notice).unwrap().id, "new");
    assert!(earlier_review(&sessions[2..], &notice).is_none());
}

#[test]
fn review_prompts_use_the_forge_of_the_url() {
    let mut notice = pr("acme/widget", 7, 1);
    let github = review_prompt(&notice, false).unwrap();
    assert!(github.starts_with("Review PR #7: A change"));
    assert!(github.contains("gh pr diff 7 --repo acme/widget"));
    assert!(github.ends_with("do not build or run its code."));

    notice.url = Some("https://git.example.com/acme/widget/pulls/7".into());
    notice.item.authored = true;
    let forgejo = review_prompt(&notice, true).unwrap();
    assert!(forgejo.starts_with("Review PR #7 again"));
    assert!(forgejo.contains("teacli pr diff acme/widget 7"));
    assert!(!forgejo.contains("Someone else"));
}
