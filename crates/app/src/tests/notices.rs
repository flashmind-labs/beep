use super::*;
use beep_proto::{GitItem, GitItems};
use std::time::{Duration, UNIX_EPOCH};

#[test]
fn converts_git_items_and_sorts_needs_you_first() {
    let items = vec![
        GitItem {
            host: "github.com".to_owned(),
            repo: "acme/docs".to_owned(),
            number: 12,
            kind: GitItemKind::Issue {},
            title: "Update setup guide".to_owned(),
            url: "https://github.com/example/docs/issues/12".to_owned(),
            updated_at: UNIX_EPOCH + Duration::from_secs(200),
            authored: true,
            assigned: false,
            review_requested: false,
            draft: false,
            review: GitReview::None {},
            checks_failing: false,
            comments: 0,
        },
        GitItem {
            host: "github.com".to_owned(),
            repo: "acme/widget".to_owned(),
            number: 44,
            kind: GitItemKind::PullRequest {},
            title: "Fix diff parser boundary".to_owned(),
            url: "https://github.com/example/widget/pull/44".to_owned(),
            updated_at: UNIX_EPOCH + Duration::from_secs(100),
            authored: false,
            assigned: false,
            review_requested: true,
            draft: false,
            review: GitReview::None {},
            checks_failing: false,
            comments: 2,
        },
    ];

    let items = LabeledGitItems {
        found: GitItems {
            items,
            hosts: Vec::new(),
        },
        labels: vec![vec!["documentation".into()], vec!["bug".into()]],
    };
    let converted = git_items_to_notices(&items, &[Some(UNIX_EPOCH + Duration::from_secs(5))], &[]);
    let merged = merge_forge_notices(&converted, &[], &HashMap::new(), &[]);
    assert_eq!(merged.len(), 2);
    assert!(merged[0].needs_you);
    assert_eq!(merged[0].kind, ForgeNoticeKind::PullRequest);
    assert_eq!(merged[0].action_label, "Review PR");
    assert_eq!(merged[0].item_number, Some(44));
    assert_eq!(merged[0].labels, ["bug"]);
    assert!(merged[0].item.review_requested);
    assert_eq!(merged[0].item.opened_ms, 0);
    assert_eq!(merged[1].item.opened_ms, 5_000);
    assert!(!merged[1].needs_you);
    assert_eq!(merged[1].kind, ForgeNoticeKind::Issue);
}

#[test]
fn needs_you_matches_the_desktop_waits_on_you() {
    let item = |kind, authored, assigned, checks_failing| GitItem {
        host: "github.com".to_owned(),
        repo: "acme/widget".to_owned(),
        number: 1,
        kind,
        title: "A change".to_owned(),
        url: String::new(),
        updated_at: UNIX_EPOCH,
        authored,
        assigned,
        review_requested: false,
        draft: false,
        review: GitReview::None {},
        checks_failing,
        comments: 0,
    };
    let needs = |one: GitItem| {
        let items = LabeledGitItems {
            found: GitItems {
                items: vec![one],
                hosts: Vec::new(),
            },
            labels: Vec::new(),
        };
        git_items_to_notices(&items, &[], &[])[0].needs_you
    };
    assert!(needs(item(GitItemKind::PullRequest {}, true, false, true)));
    assert!(!needs(item(
        GitItemKind::PullRequest {},
        false,
        false,
        true
    )));
    assert!(needs(item(GitItemKind::Issue {}, false, true, false)));
    assert!(!needs(item(GitItemKind::Issue {}, true, false, false)));
}
