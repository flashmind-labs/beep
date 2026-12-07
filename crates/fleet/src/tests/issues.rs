use super::*;

fn lists(prs_error: Option<&str>, issues_error: Option<&str>, prs: usize) -> LabeledProjectLists {
    LabeledProjectLists {
        lists: ProjectLists {
            pull_requests: Vec::new(),
            prs_error: prs_error.map(str::to_owned),
            issues: Vec::new(),
            issues_error: issues_error.map(str::to_owned),
            synced_at: None,
        },
        pr_labels: vec![Vec::new(); prs],
    }
}

#[test]
fn a_list_this_mac_read_stays_when_the_others_fail_both() {
    let mut local = lists(None, Some("401"), 2);
    fill_failed(&mut local, lists(Some("no gh"), Some("no gh"), 0));

    assert_eq!(local.pr_labels.len(), 2);
    assert!(local.lists.prs_error.is_none());
    assert_eq!(local.lists.issues_error.as_deref(), Some("401"));
}

#[test]
fn a_list_this_mac_could_not_read_comes_from_the_others() {
    let mut local = lists(Some("401"), None, 0);
    fill_failed(&mut local, lists(None, Some("off"), 3));

    assert_eq!(local.pr_labels.len(), 3);
    assert!(local.lists.prs_error.is_none());
    assert!(local.lists.issues_error.is_none());
}
