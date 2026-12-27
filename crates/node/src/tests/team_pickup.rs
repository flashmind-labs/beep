use super::*;
use crate::agents::start::issue_of_repo;

fn pickup(started: &[u64], seen: &[u64]) -> Pickup {
    Pickup {
        started: started.iter().copied().collect(),
        seen_at_enable: seen.iter().copied().collect(),
        ..Pickup::default()
    }
}

fn set(issues: &[u64]) -> BTreeSet<u64> {
    issues.iter().copied().collect()
}

#[test]
fn a_start_names_an_issue_of_its_own_repository() {
    let github: TeamRepo = "github.com/org/repo".parse().unwrap();
    let forgejo: TeamRepo = "ssh://git@git.example.com:2222/org/repo".parse().unwrap();

    assert!(issue_of_repo(
        &github,
        52,
        "https://github.com/Org/Repo/issues/52"
    ));
    assert!(issue_of_repo(
        &forgejo,
        7,
        "https://git.example.com:3000/org/repo/issues/7"
    ));
    assert!(!issue_of_repo(
        &github,
        52,
        "https://github.com/org/repo/issues/53"
    ));
    assert!(!issue_of_repo(
        &github,
        52,
        "https://github.com/org/other/issues/52"
    ));
    assert!(!issue_of_repo(
        &github,
        52,
        "https://evil.example/org/repo/issues/52"
    ));
    assert!(!issue_of_repo(&github, 52, "github.com/org/repo/issues/52"));
}

#[test]
fn new_assignment_starts_once() {
    let mut p = pickup(&[], &[1]);
    let plan = due(&p, &[1, 3], &set(&[]), None);
    assert_eq!(plan.start, [3]);
    p.started.extend(plan.start);

    assert_eq!(due(&p, &[1, 3], &set(&[]), None), Plan::default());
}

#[test]
fn limit_queues_the_rest() {
    let plan = due(&pickup(&[], &[]), &[5, 6, 7], &set(&[]), Some(1));

    assert_eq!(plan.start, [5]);
    assert_eq!(plan.queued, [6, 7]);
}

#[test]
fn a_restarted_node_takes_the_assigned_issues_as_backlog() {
    let dir = tempfile::tempdir().unwrap();
    let repo: TeamRepo = "github.com/org/repo".parse().unwrap();
    let mut state = pickup(&[], &[1]);
    state.on = true;
    Pickups::new(dir.path().to_owned()).save(&repo, &state);

    // While the node was down another machine started #42.
    let mut state = Pickups::new(dir.path().to_owned()).take(&repo);

    assert_eq!(plan(&mut state, &[1, 42], &[], None), Plan::default());
    assert_eq!(plan(&mut state, &[1, 42, 43], &[], None).start, [43]);
}

#[test]
fn an_issue_that_cannot_start_is_given_up_after_three_tries() {
    let mut state = pickup(&[], &[]);
    state.on = true;
    let mut tries = 0;
    let mut given_up = Vec::new();

    for _ in 0..5 {
        for n in due(&state, &[7], &set(&[]), None).start {
            tries += 1;
            let refused = Err(Unstarted::Refused("no coding agent".to_owned()));
            record(&mut state, n, refused, |title| {
                given_up.push(title);
                true
            });
        }
    }

    assert_eq!(tries, 3);
    assert_eq!(given_up, ["#7 could not start: no coding agent"]);
    assert!(!state.started.contains(&7));
}

#[test]
fn a_start_that_never_reached_its_machine_is_tried_again() {
    let unsent = Some(Err(CallFailed::Unsent(anyhow::anyhow!("not connected"))));
    let sent = Some(Err(CallFailed::Sent(anyhow::anyhow!("closed"))));
    let auto = Auto {
        card: "acp-1@laptop".to_owned(),
        branch: "issue-7".to_owned(),
    };
    let done = Some(Ok(Reply::Done {
        text: serde_json::to_string(&auto).unwrap(),
        failed: false,
    }));
    let refused = Some(Ok(Reply::Done {
        text: "no checkout".to_owned(),
        failed: true,
    }));

    assert!(matches!(started_there(unsent), Err(Unstarted::Refused(_))));
    assert!(matches!(started_there(sent), Err(Unstarted::Unknown(_))));
    assert!(matches!(started_there(None), Err(Unstarted::Unknown(_))));
    assert!(matches!(started_there(refused), Err(Unstarted::Refused(e)) if e == "no checkout"));
    assert!(matches!(started_there(done), Ok(started) if started == auto));
}
