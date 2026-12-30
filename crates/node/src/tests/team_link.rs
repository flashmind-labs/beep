use super::*;
use crate::team::{
    board::tests::{Answer, Forge, device_on, login},
    home::{Checkout, Project},
    roster::{Applied, Refusal, Rosters},
};
use beep_mesh::{JoinSecret, TeamTicket, secret_hash};
use beep_proto::team::{Member, OpenInvite, TeamMsg, TeamRecord, TeamRepo};
use iroh::{
    Endpoint, EndpointAddr, EndpointId, SecretKey, address_lookup::memory::MemoryLookup,
    endpoint::presets, protocol::Router,
};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::{Duration, SystemTime},
};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

fn repo() -> TeamRepo {
    "github.com/org/repo".parse().unwrap()
}

fn mesh_id() -> EndpointId {
    SecretKey::generate().public()
}

fn member(name: &str, mesh: EndpointId, device: EndpointId) -> Member {
    Member {
        login: login(name),
        mesh,
        devices: vec![EndpointAddr::new(device)],
        joined_at: SystemTime::now(),
        admitted_by: None,
        proof: None,
    }
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// An inviter and a joiner on two endpoints, each with a checkout of one bare remote.
struct Pair {
    _root: tempfile::TempDir,
    remote: String,
    inviter: TeamLink,
    inviter_id: EndpointId,
    inviter_addr: EndpointAddr,
    alice_mesh: EndpointId,
    joiner: TeamLink,
    joiner_checkout: PathBuf,
    secret: JoinSecret,
    _router: Router,
}

impl Pair {
    async fn new(expires_at: SystemTime) -> Self {
        Self::with(expires_at, Answer::Yes, "bob").await
    }

    /// An inviter whose forge gives `collaborator`, and a joiner signed in as `joiner`.
    async fn with(expires_at: SystemTime, collaborator: Answer, joiner: &'static str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let bare = root.path().join("remote.git");
        std::fs::create_dir(&bare).unwrap();
        git(&bare, &["init", "--bare"]);
        let remote = bare.to_string_lossy().into_owned();
        let checkout = |name: &str| {
            let dir = root.path().join(name);
            std::fs::create_dir(&dir).unwrap();
            git(&dir, &["init"]);
            dir
        };
        let (inviter_checkout, joiner_checkout) = (checkout("alice"), checkout("bob"));

        let inviter_forge = Arc::new(Forge::signed_in("alice", collaborator));
        let (inviter, router) = device_on(inviter_forge.clone(), |node| node).await;
        let inviter_id = inviter.endpoint().id();
        let inviter_addr = inviter.endpoint().addr();
        let secret = JoinSecret::generate();
        let alice_mesh = mesh_id();
        let mut team = TeamRecord::new(repo(), vec![member("alice", alice_mesh, inviter_id)]);
        team.invites.push(OpenInvite {
            secret_hash: secret_hash(&secret),
            expires_at,
        });
        let folder = inviter_checkout.clone();
        let place = remote.clone();
        inviter.with(|rosters| rosters.refresh([(repo(), team)].into()));
        inviter.edit_home(|home| {
            home.mesh = Some(alice_mesh);
            home.projects.insert(
                repo(),
                Project {
                    name: "org/repo".to_owned(),
                    checkout: Some(Checkout {
                        folder,
                        remote: place,
                    }),
                    devices: vec![EndpointAddr::new(inviter_id)],
                },
            );
        });

        let joiner = joiner_link(&inviter_addr, Forge::signed_in(joiner, Answer::Yes)).await;

        Self {
            _root: root,
            remote,
            inviter,
            inviter_id,
            inviter_addr,
            alice_mesh,
            joiner,
            joiner_checkout,
            secret,
            _router: router,
        }
    }

    fn ticket(&self, secret: JoinSecret) -> TeamTicket {
        TeamTicket {
            inviter: self.inviter_id,
            repo: repo(),
            secret,
        }
    }

    async fn join(&self, secret: JoinSecret) -> Result<TeamRecord, TeamError> {
        self.joiner
            .join(self.ticket(secret), &self.joiner_checkout, &self.remote)
            .await
    }

    fn inviter_pending(&self) -> Vec<TeamRecord> {
        self.inviter.with(|rosters| rosters.pending())
    }

    /// Sends a `Join` by hand from the joiner and reads the first answer.
    async fn send_join(&self, mesh: EndpointId, devices: Vec<EndpointAddr>) -> Option<TeamMsg> {
        let (mut tx, mut rx) = self
            .joiner
            .dial(&[EndpointAddr::new(self.inviter_id)])
            .await
            .unwrap();
        tx.send(&TeamMsg::Join {
            secret: *self.secret.as_bytes(),
            repo: repo(),
            login: login("bob"),
            mesh,
            devices,
        })
        .await
        .unwrap();

        rx.recv().await.ok().flatten()
    }

    /// Hands `msg` to the inviter as `peer`'s device would.
    async fn tell(&self, peer: EndpointId, msg: TeamMsg) -> Option<TeamMsg> {
        self.inviter.answer(peer, &msg).await.sent()
    }
}

/// A joiner on `forge` in a mesh of its own, which finds the inviter by
/// `inviter`'s address.
async fn joiner_link(inviter: &EndpointAddr, forge: Forge) -> TeamLink {
    let lookup = MemoryLookup::new();
    lookup.add_endpoint_info(inviter.clone());
    let endpoint = Endpoint::builder(presets::Minimal)
        .address_lookup(lookup)
        .bind()
        .await
        .unwrap();
    let id = endpoint.id();
    let link = TeamLink::new(endpoint, Arc::new(forge));
    link.edit_home(|home| {
        home.mesh = Some(mesh_id());
        home.projects.insert(
            repo(),
            Project {
                name: "org/repo".to_owned(),
                checkout: None,
                devices: vec![EndpointAddr::new(id)],
            },
        );
    });

    link
}

/// Waits until `remote` holds no proof ref: the inviter deletes it after answering.
async fn no_proof_refs(remote: &str) {
    for _ in 0..50 {
        let out = Command::new("git")
            .args(["ls-remote", remote, "refs/beep/proof/*"])
            .output()
            .unwrap();

        if out.stdout.is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    panic!("a proof ref stays on the remote");
}

fn refused(result: Result<TeamRecord, TeamError>) -> String {
    match result {
        Err(TeamError::Refused(reason)) => reason,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn reason(answer: Option<TeamMsg>) -> String {
    match answer {
        Some(TeamMsg::Refused { reason }) => reason,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// The inviter's record with `carol` as a member on `device`.
fn with_carol(pair: &Pair, carol: EndpointId, device: EndpointId) {
    pair.inviter.with(|rosters| {
        let mut team = rosters.get(&repo()).unwrap().clone();
        team.members.push(member("carol", carol, device));
        rosters.refresh([(repo(), team)].into());
    });
}

#[tokio::test]
async fn join_admits_with_proof() {
    let pair = Pair::new(SystemTime::now() + DAY).await;

    let joined = pair.join(pair.secret.clone()).await.unwrap();

    let logins: Vec<String> = joined.members.iter().map(|m| m.login.to_string()).collect();
    assert_eq!(logins, ["alice", "bob"]);
    let pending = pair.inviter_pending();
    assert_eq!(pending.len(), 1);
    let bob = pending[0]
        .members
        .iter()
        .find(|m| m.login == login("bob"))
        .unwrap();
    assert!(bob.proof.is_some(), "the entry keeps the proof commit");
    no_proof_refs(&pair.remote).await;
}

#[tokio::test]
async fn wrong_secret_is_refused() {
    let pair = Pair::new(SystemTime::now() + DAY).await;

    let reason = refused(pair.join(JoinSecret::generate()).await);

    assert!(reason.contains("not valid"), "{reason}");
    assert!(pair.inviter_pending().is_empty());
}

#[tokio::test]
async fn expired_invite_is_refused() {
    let pair = Pair::new(SystemTime::now() - Duration::from_secs(60)).await;

    let reason = refused(pair.join(pair.secret.clone()).await);

    assert!(reason.contains("expired"), "{reason}");
    assert!(pair.inviter_pending().is_empty());
}

#[tokio::test]
async fn a_joiner_cannot_join_under_another_writers_login() {
    // Bob may push, and claims carol, who may too.
    let mut pair = Pair::new(SystemTime::now() + DAY).await;
    let forge = Forge {
        marks_as: Some("bob"),
        ..Forge::signed_in("carol", Answer::Yes)
    };
    pair.joiner = joiner_link(&pair.inviter_addr, forge).await;

    let reason = refused(pair.join(pair.secret.clone()).await);

    assert_eq!(reason, "carol did not mark the proof on the forge");
    assert!(pair.inviter_pending().is_empty());
    no_proof_refs(&pair.remote).await;
}

#[tokio::test]
async fn stranger_connection_is_closed() {
    let pair = Pair::new(SystemTime::now() + DAY).await;

    let (mut tx, mut rx) = pair
        .joiner
        .dial(&[EndpointAddr::new(pair.inviter_id)])
        .await
        .unwrap();
    tx.send(&TeamMsg::Subscribe { repo: repo() }).await.unwrap();
    let answer = rx.recv::<TeamMsg>().await;

    assert!(
        !matches!(answer, Ok(Some(_))),
        "a stranger gets nothing: {answer:?}"
    );
}

#[tokio::test]
async fn join_from_own_mesh_or_for_other_devices_is_refused() {
    let pair = Pair::new(SystemTime::now() + DAY).await;
    let joiner = EndpointAddr::new(pair.joiner.endpoint().id());

    let own = pair.send_join(pair.alice_mesh, vec![joiner.clone()]).await;
    assert_eq!(reason(own), Refusal::OwnMesh.to_string());

    let not_the_peer = pair
        .send_join(mesh_id(), vec![EndpointAddr::new(mesh_id())])
        .await;
    assert_eq!(reason(not_the_peer), Refusal::NotThePeer.to_string());

    let alice_device = pair
        .send_join(mesh_id(), vec![joiner, EndpointAddr::new(pair.inviter_id)])
        .await;
    assert_eq!(reason(alice_device), Refusal::Taken.to_string());
}

#[tokio::test]
async fn forge_failure_says_nothing_of_the_inviter() {
    let pair = Pair::with(SystemTime::now() + DAY, Answer::Fails, "bob").await;

    let reason = refused(pair.join(pair.secret.clone()).await);

    assert_eq!(reason, "Could not check access on the forge");
    assert!(pair.inviter_pending().is_empty());
}

#[tokio::test]
async fn roster_newcomer_needs_the_forge() {
    let (carol, device) = (mesh_id(), mesh_id());
    let dave = mesh_id();
    let add_dave = || TeamMsg::Roster {
        repo: repo(),
        members: vec![Member {
            admitted_by: Some(carol),
            ..member("dave", mesh_id(), dave)
        }],
    };

    let refusing = Pair::with(SystemTime::now() + DAY, Answer::No, "bob").await;
    with_carol(&refusing, carol, device);
    let answer = refusing.tell(device, add_dave()).await;
    assert!(reason(answer).contains("not a collaborator"));
    assert!(
        !refusing
            .inviter
            .with(|rosters| rosters.allows(dave, &repo()))
    );

    let vouching = Pair::new(SystemTime::now() + DAY).await;
    with_carol(&vouching, carol, device);
    assert_eq!(vouching.tell(device, add_dave()).await, None);
    assert!(
        vouching
            .inviter
            .with(|rosters| rosters.allows(dave, &repo()))
    );
}

#[test]
fn member_cannot_take_another_entry() {
    let (alice, bob, own) = (mesh_id(), mesh_id(), mesh_id());
    let (alice_device, bob_device, bob_laptop) = (mesh_id(), mesh_id(), mesh_id());
    let mut rosters = Rosters::default();
    rosters.refresh(
        [(
            repo(),
            TeamRecord::new(
                repo(),
                vec![
                    member("alice", alice, alice_device),
                    member("bob", bob, bob_device),
                ],
            ),
        )]
        .into(),
    );
    let mut from_bob = |members: Vec<Member>| {
        let msg = TeamMsg::Roster {
            repo: repo(),
            members,
        };
        rosters.apply(bob_device, Some(own), &msg)
    };

    // Alice's mesh under a new login, then Alice's login under a new mesh.
    assert_eq!(
        from_bob(vec![member("x", alice, bob_laptop)]),
        Err(Refusal::Taken)
    );
    assert_eq!(
        from_bob(vec![member("alice", mesh_id(), bob_laptop)]),
        Err(Refusal::Taken)
    );
    // Alice's device, as a newcomer or in Bob's own entry.
    assert_eq!(
        from_bob(vec![member("x", mesh_id(), alice_device)]),
        Err(Refusal::Taken)
    );
    let mut grab = member("bob", bob, bob_device);
    grab.devices.push(EndpointAddr::new(alice_device));
    assert_eq!(from_bob(vec![grab]), Err(Refusal::Taken));
    // This mesh, from outside.
    assert_eq!(
        from_bob(vec![member("x", own, bob_laptop)]),
        Err(Refusal::OwnMesh)
    );

    assert!(rosters.pending().is_empty());
    assert!(!rosters.allows(bob_laptop, &repo()));
}

#[test]
fn removed_member_stays_out() {
    let (alice, carol) = (mesh_id(), mesh_id());
    let (alice_device, carol_device) = (mesh_id(), mesh_id());
    let team = TeamRecord::new(
        repo(),
        vec![
            member("alice", alice, alice_device),
            member("carol", carol, carol_device),
        ],
    );
    let mut rosters = Rosters::default();
    rosters.refresh([(repo(), team.clone())].into());

    let removed = rosters
        .apply(
            alice_device,
            None,
            &TeamMsg::Remove {
                repo: repo(),
                login: login("carol"),
            },
        )
        .unwrap();
    assert_eq!(removed.changed.unwrap().members.len(), 1);

    let stale = rosters.apply(
        alice_device,
        None,
        &TeamMsg::Roster {
            repo: repo(),
            members: team.members.clone(),
        },
    );
    assert_eq!(stale, Ok(Applied::default()));
    let rejoin = rosters.add(&repo(), alice_device, None, team.members[1].clone());
    assert_eq!(rejoin, Err(Refusal::Removed(login("carol"))));
    let from_carol = rosters.apply(
        carol_device,
        None,
        &TeamMsg::Roster {
            repo: repo(),
            members: team.members.clone(),
        },
    );
    assert_eq!(from_carol, Err(Refusal::NotMember(repo())));
    let subscribe = rosters.apply(carol_device, None, &TeamMsg::Subscribe { repo: repo() });
    assert_eq!(subscribe, Err(Refusal::NotMember(repo())));
    assert!(!rosters.allows(carol_device, &repo()));
}

#[test]
fn roster_rules() {
    let (alice, bob) = (mesh_id(), mesh_id());
    let (alice_device, bob_device) = (mesh_id(), mesh_id());
    let mut rosters = Rosters::default();
    rosters.refresh(
        [(
            repo(),
            TeamRecord::new(
                repo(),
                vec![
                    member("alice", alice, alice_device),
                    member("bob", bob, bob_device),
                ],
            ),
        )]
        .into(),
    );
    let roster = |members: Vec<Member>| TeamMsg::Roster {
        repo: repo(),
        members,
    };
    let laptop = mesh_id();
    let mut moved = member("bob", bob, bob_device);
    moved.devices.push(EndpointAddr::new(laptop));

    // Alice cannot change Bob's devices; Bob can.
    let by_alice = rosters.apply(alice_device, None, &roster(vec![moved.clone()]));
    assert_eq!(by_alice, Ok(Applied::default()));
    rosters
        .apply(bob_device, None, &roster(vec![moved]))
        .unwrap();
    assert!(rosters.allows(laptop, &repo()));

    // A newcomer from another mesh's admission, or admitted by nobody, is
    // not Alice's to vouch for.
    let dave = member("dave", mesh_id(), mesh_id());
    let by_bob = Member {
        admitted_by: Some(bob),
        ..dave.clone()
    };
    for claimed in [by_bob, dave] {
        let applied = rosters.apply(alice_device, None, &roster(vec![claimed.clone()]));
        assert_eq!(applied, Ok(Applied::default()));
        assert!(!rosters.allows(claimed.devices[0].id, &repo()));
    }

    // A newcomer Alice's mesh admitted waits for the forge, then is added.
    let dave = Member {
        admitted_by: Some(alice),
        ..member("dave", mesh_id(), mesh_id())
    };
    let applied = rosters
        .apply(alice_device, None, &roster(vec![dave.clone()]))
        .unwrap();
    assert_eq!(applied.newcomers, std::slice::from_ref(&dave));
    assert!(!rosters.allows(dave.devices[0].id, &repo()));
    rosters
        .add(&repo(), alice_device, None, dave.clone())
        .unwrap();
    assert!(rosters.allows(dave.devices[0].id, &repo()));

    // Leave only from the leaver.
    let leave = TeamMsg::Leave {
        repo: repo(),
        login: login("bob"),
    };
    assert_eq!(
        rosters.apply(alice_device, None, &leave),
        Err(Refusal::NotLeaver(login("bob")))
    );
    rosters.apply(laptop, None, &leave).unwrap();
    assert!(!rosters.allows(bob_device, &repo()));

    // A message about another repo is refused.
    let other: TeamRepo = "github.com/org/other".parse().unwrap();
    assert_eq!(
        rosters.apply(
            alice_device,
            None,
            &TeamMsg::Subscribe {
                repo: other.clone()
            }
        ),
        Err(Refusal::NotMember(other))
    );
}

#[tokio::test]
async fn a_joiner_refuses_an_inviter_the_forge_does_not_vouch_for() {
    let mut pair = Pair::new(SystemTime::now() + DAY).await;
    pair.joiner = joiner_link(&pair.inviter_addr, Forge::signed_in("bob", Answer::No)).await;

    let reason = refused(pair.join(pair.secret.clone()).await);

    assert!(reason.contains("alice is not a collaborator"), "{reason}");
    no_proof_refs(&pair.remote).await;
}
