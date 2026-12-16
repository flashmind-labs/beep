use super::*;
use std::time::{Duration, UNIX_EPOCH};

#[test]
fn resolves_home_relative_group_paths_across_linux_and_macos() {
    let groups = vec![
        DecodedGroup {
            name: "Work".to_owned(),
            paths: vec!["work".to_owned()],
            created_ms: 10,
        },
        DecodedGroup {
            name: "Mobile".to_owned(),
            paths: vec!["work/mobile".to_owned()],
            created_ms: 20,
        },
    ];

    assert_eq!(
        resolve_project_group(
            "acme/widget",
            &["/home/user/work/widget".to_owned()],
            &groups
        ),
        Some("Work".to_owned())
    );
    assert_eq!(
        resolve_project_group(
            "acme/ios",
            &["/Users/user/Projects/work/mobile/ios".to_owned()],
            &groups
        ),
        Some("Mobile".to_owned())
    );
    assert_eq!(
        resolve_project_group("acme/docs", &["/srv/other/docs".to_owned()], &groups),
        Some("acme".to_owned())
    );
}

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

    let converted = git_items_to_notices(&items, &[]);
    let merged = merge_forge_notices(&converted, &[], &HashMap::new(), &[]);
    assert_eq!(merged.len(), 2);
    assert!(merged[0].needs_you);
    assert_eq!(merged[0].kind, ForgeNoticeKind::PullRequest);
    assert_eq!(merged[0].action_label, "Review PR");
    assert!(!merged[1].needs_you);
    assert_eq!(merged[1].kind, ForgeNoticeKind::Issue);
}
