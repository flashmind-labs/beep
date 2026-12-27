use super::host::*;
use crate::model::{IssueHost, RepoName};
use std::str::FromStr;

fn github() -> IssueHost {
    IssueHost::Github
}

fn forgejo() -> IssueHost {
    IssueHost::Forgejo(crate::model::ForgejoHost::from_str("git.example.com").expect("a host"))
}

#[test]
fn gh_runs_as_the_account_for_the_owner() {
    let repo = RepoName::from_str("octo-two/tool").unwrap();
    assert_eq!(
        HostCommand::CommentPr {
            number: 1,
            body: "hi"
        }
        .render(&github(), &repo)
        .as_deref(),
        Some(
            "GH_TOKEN=\"${BEEP_GH_TOKEN_OCTO_TWO:-$GH_TOKEN}\" gh pr comment 1 -R octo-two/tool --body hi"
        )
    );
    // A name GitHub would not give an owner gets no account var.
    let odd = RepoName::from_str("my.org/tool").unwrap();
    assert_eq!(
        HostCommand::CommentPr {
            number: 1,
            body: "hi"
        }
        .render(&github(), &odd)
        .as_deref(),
        Some("gh pr comment 1 -R my.org/tool --body hi")
    );
    // Forgejo is untouched.
    assert!(
        HostCommand::CommentPr {
            number: 1,
            body: "hi"
        }
        .render(&forgejo(), &repo)
        .is_some_and(|line| line.starts_with("teacli "))
    );
}
