use super::*;
use crate::team::{
    board::tests::{member, repo},
    home::{Home, Project, picks_up},
    roster::Rosters,
};
use beep_mesh::Key;
use beep_proto::team::{TeamMsg, TeamRecord};
use iroh::{Endpoint, EndpointAddr, SecretKey, endpoint::presets};

#[test]
fn a_pending_announcement_moves_no_election() {
    let mut ids = [
        SecretKey::generate().public(),
        SecretKey::generate().public(),
    ];
    ids.sort();
    // The added machine would win by id once the written entry names it.
    let [added, old] = ids;
    let alice = member("alice", old);
    let bob = member("bob", SecretKey::generate().public());
    let written = TeamRecord::new(repo(), vec![alice.clone(), bob]);
    let machine = |me: EndpointId| {
        let mut rosters = Rosters::default();
        rosters.refresh([(repo(), written.clone())].into());
        let mut home = Home {
            mesh: Some(alice.mesh),
            ..Home::default()
        };
        let project = Project {
            name: "org/repo".to_owned(),
            checkout: None,
            devices: vec![EndpointAddr::new(added), EndpointAddr::new(old)],
        };
        home.projects.insert(repo(), project);
        (me, rosters, home)
    };
    let (mut on_old, on_added) = (machine(old), machine(added));
    // The old gateway announced the added machine; no desktop wrote it yet.
    let mut entry = alice.clone();
    entry.devices.push(EndpointAddr::new(added));
    let roster = TeamMsg::Roster {
        repo: repo(),
        members: vec![entry],
    };
    let applied = on_old.1.apply(old, Some(alice.mesh), &roster).unwrap();
    assert!(applied.changed.is_some());

    let ci = Ci::default();
    let chosen: Vec<Option<EndpointId>> = [&on_old, &on_added]
        .into_iter()
        .map(|(me, teams, home)| {
            let other = if *me == old { added } else { old };
            let peers = [(other, ForgeReach::default())].into();
            let team = &membership::teams(home, teams)[0];
            elected(
                &home.projects[&repo()],
                &team.mine,
                &repo(),
                *me,
                &ci,
                &peers,
            )
        })
        .collect();

    // Both pick the old gateway: exactly one machine acts.
    assert_eq!(chosen, [Some(old), Some(old)]);
}

#[tokio::test]
async fn only_a_team_this_mesh_is_on_with_pickup_on_picks_up() {
    let dir = tempfile::tempdir().unwrap();
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .bind()
        .await
        .unwrap();
    let mesh = Mesh::create(&dir.path().join("mesh"), endpoint, "build-box")
        .await
        .unwrap();
    let write = |team: &TeamRecord| Some(rmp_serde::to_vec(team).unwrap());
    assert!(!picks_up(&mesh, &repo()));

    let mut team = TeamRecord::new(repo(), vec![member("bob", SecretKey::generate().public())]);
    mesh.set(Key::Team(repo()), write(&team)).await.unwrap();
    assert!(!picks_up(&mesh, &repo()));

    let mut mine = member("alice", mesh.me());
    mine.mesh = mesh.id();
    team.members.push(mine);
    mesh.set(Key::Team(repo()), write(&team)).await.unwrap();
    assert!(picks_up(&mesh, &repo()));

    team.pickup = false;
    mesh.set(Key::Team(repo()), write(&team)).await.unwrap();
    assert!(!picks_up(&mesh, &repo()));
}

#[tokio::test]
async fn gh_runs_as_the_account_for_the_repositorys_owner() {
    use crate::{process::spawn_env, team::home::forge_command};
    use beep_projects::{
        model::{IssueHost, RepoName},
        team_forge::user_call,
    };
    use beep_proto::{GITHUB_ENV_VAR, SecretText, node::EnvSecret};
    use std::ffi::OsStr;

    let _env = spawn_env::TEST_LOCK.lock().await;
    let secret = |name: &str, value: &str| EnvSecret {
        name: name.to_owned(),
        value: SecretText::new(value),
    };
    spawn_env::set_vars(vec![
        secret(GITHUB_ENV_VAR, "default-token"),
        secret("BEEP_GH_TOKEN_ACME_LABS", "acme-token"),
    ]);
    let token = |repo: &str| {
        let repo: RepoName = repo.parse().unwrap();
        let command = forge_command(&user_call(&IssueHost::Github), &repo);
        let envs: Vec<_> = command.as_std().get_envs().collect();
        let gh = envs
            .iter()
            .rev()
            .find(|(name, _)| *name == OsStr::new(GITHUB_ENV_VAR));
        gh.and_then(|(_, value)| value.map(|value| value.to_string_lossy().into_owned()))
    };

    let owners = (token("acme-labs/widget"), token("someone/else"));
    spawn_env::set_vars(Vec::new());

    assert_eq!(owners.0.as_deref(), Some("acme-token"));
    assert_eq!(owners.1.as_deref(), Some("default-token"));
}
