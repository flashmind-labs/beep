use super::*;
use crate::lenient;
use iroh::SecretKey;
use std::time::Duration;

fn id(seed: u8) -> EndpointId {
    SecretKey::from_bytes(&[seed; 32]).public()
}

fn login(s: &str) -> ForgeLogin {
    s.parse().unwrap()
}

fn repo() -> TeamRepo {
    "github.com/org/repo".parse().unwrap()
}

fn at(secs: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
}

fn member() -> Member {
    Member {
        login: login("ana"),
        mesh: id(1),
        devices: vec![EndpointAddr::new(id(2))],
        joined_at: at(10),
        admitted_by: None,
        proof: None,
    }
}

#[test]
fn a_team_record_reads_with_defaults() {
    let old = (repo(), vec![member()], Vec::<OpenInvite>::new());
    let bytes = rmp_serde::to_vec(&old).unwrap();
    let team: TeamRecord = lenient::from_slice(&bytes).unwrap();
    assert!(team.pickup);
    assert!(team.asks);
    assert_eq!(team.pickup_limit, None);
}

#[test]
fn a_removal_without_its_join_covers_every_join() {
    let old = (login("ana"), id(1));
    let bytes = rmp_serde::to_vec(&old).unwrap();
    let gone: Removed = lenient::from_slice(&bytes).unwrap();
    assert_eq!(gone.joined_at, None);
    assert!(gone.covers(&Member {
        joined_at: at(1_000),
        ..member()
    }));
}

#[test]
fn a_repo_decodes_normalized() {
    let bytes = rmp_serde::to_vec(&("GitHub.com", "Org/Repo.git")).unwrap();
    let decoded: TeamRepo = lenient::from_slice(&bytes).unwrap();
    assert_eq!(decoded, repo());

    let bad = rmp_serde::to_vec(&("github.com", "repo")).unwrap();
    assert!(lenient::from_slice::<TeamRepo>(&bad).is_err());
}

#[test]
fn a_merge_adds_and_updates_but_removes_only_through_removals() {
    let ana = member();
    let ben = Member {
        login: login("ben"),
        mesh: id(3),
        devices: vec![EndpointAddr::new(id(4))],
        joined_at: at(20),
        admitted_by: None,
        proof: None,
    };
    let mut record = TeamRecord::new(repo(), vec![ana.clone(), ben.clone()]);
    let mut moved = ana.clone();
    moved.devices.push(EndpointAddr::new(id(5)));
    let cy = Member {
        login: login("cy"),
        mesh: id(6),
        devices: vec![EndpointAddr::new(id(7))],
        joined_at: at(30),
        admitted_by: None,
        proof: None,
    };
    // Ben's login under another mesh: Ben keeps it.
    let ben_elsewhere = Member {
        mesh: id(8),
        ..ben.clone()
    };

    record.merge(TeamRecord::new(
        repo(),
        vec![moved.clone(), cy.clone(), ben_elsewhere],
    ));
    assert_eq!(record.members, [moved.clone(), ben.clone(), cy.clone()]);

    let mut gone = TeamRecord::new(repo(), Vec::new());
    gone.members.push(ben.clone());
    gone.remove(&ben.login);
    record.merge(gone);
    assert_eq!(record.members, [moved, cy]);
    assert_eq!(record.removed.len(), 1);
}
