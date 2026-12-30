use super::*;
use crate::team::board::tests::{Pair, member, repo};
use iroh::SecretKey;
use tokio::time::{Duration, timeout};

#[tokio::test]
async fn a_member_who_lost_access_is_removed() {
    let pair = Pair::new().await;
    let carol = member("carol", SecretKey::generate().public());
    pair.gateway.with(|rosters| {
        let mut team = rosters.get(&repo()).unwrap().clone();
        team.members.push(carol.clone());
        rosters.refresh([(repo(), team)].into());
    });
    let team = Team {
        repo: repo(),
        project: "org/repo".to_owned(),
        mine: pair.alice.clone(),
        others: vec![pair.bob.clone(), carol.clone()],
    };

    check_members(&pair.gateway, &team).await;

    timeout(Duration::from_secs(5), pair.gateway.waiting())
        .await
        .expect("the change waits for a desktop");
    let (record, pending) = pair.gateway.with(|rosters| {
        let record = rosters.get(&repo()).unwrap().clone();
        (record, rosters.pending())
    });
    let logins: Vec<&ForgeLogin> = record.members.iter().map(|member| &member.login).collect();
    assert_eq!(logins, [&pair.alice.login, &pair.bob.login]);
    assert_eq!(pending[0].removed[0].login, carol.login);
}
