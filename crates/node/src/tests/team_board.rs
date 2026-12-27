use super::*;
use crate::team::home::TeamForge;
use crate::team::link::{
    TeamLink,
    board_io::{Followed, Heard, follow},
};
use crate::tools::Node;
use beep_proto::team::{Card, ForgeLogin, Lane, Member, TeamRecord};
use futures::future::BoxFuture;
use iroh::EndpointId;
use iroh::{
    Endpoint, EndpointAddr, SecretKey, address_lookup::memory::MemoryLookup, endpoint::presets,
    protocol::Router,
};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_util::task::AbortOnDropHandle;

pub(crate) const URL: &str = "https://git.example.com:3000/org/repo";
pub(crate) const LOCAL_DETAIL: &str = "gh: token for /home/someone expired";

pub(crate) fn repo() -> TeamRepo {
    URL.parse().unwrap()
}

pub(crate) fn login(name: &str) -> ForgeLogin {
    name.parse().unwrap()
}

/// What the fake forge says of a collaborator.
#[derive(Clone, Copy)]
pub(crate) enum Answer {
    Yes,
    No,
    NotCarol,
    /// Fails with local detail that must not reach the joiner.
    Fails,
}

/// The statuses the fake forges put on commits: commit, context and login.
pub(crate) static STAMPS: Mutex<Vec<(String, String, String)>> = Mutex::new(Vec::new());

/// A forge that answers without a network.
pub(crate) struct Forge {
    pub(crate) login: &'static str,
    pub(crate) collaborator: Mutex<Answer>,
    /// Whom its statuses on commits name; `None` when it refuses them, as
    /// the forge does for one who may not push.
    pub(crate) marks_as: Option<&'static str>,
}

impl Default for Forge {
    fn default() -> Self {
        Self::signed_in("alice", Answer::NotCarol)
    }
}

impl Forge {
    pub(crate) fn signed_in(login: &'static str, collaborator: Answer) -> Self {
        Self {
            login,
            collaborator: Mutex::new(collaborator),
            marks_as: Some(login),
        }
    }

    pub(crate) fn answer(&self) -> Answer {
        *self.collaborator.lock().unwrap()
    }
}

impl TeamForge for Forge {
    fn collaborator<'a>(
        &'a self,
        _repo: &'a TeamRepo,
        who: &'a ForgeLogin,
    ) -> BoxFuture<'a, Result<bool, String>> {
        Box::pin(async move {
            match self.answer() {
                Answer::Yes => Ok(true),
                Answer::No => Ok(false),
                Answer::NotCarol => Ok(who.to_string() != "carol"),
                Answer::Fails => Err(LOCAL_DETAIL.to_owned()),
            }
        })
    }

    fn login<'a>(&'a self, _repo: &'a TeamRepo) -> BoxFuture<'a, Result<ForgeLogin, String>> {
        Box::pin(async move { Ok(login(self.login)) })
    }

    fn open_issues<'a>(
        &'a self,
        _repo: &'a TeamRepo,
    ) -> BoxFuture<'a, Result<Vec<beep_projects::commands::OpenIssue>, String>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn assigned_issues<'a>(
        &'a self,
        _repo: &'a TeamRepo,
        _login: &'a ForgeLogin,
    ) -> BoxFuture<'a, Result<Vec<beep_projects::commands::OpenIssue>, String>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn self_assigned<'a>(
        &'a self,
        _repo: &'a TeamRepo,
        _number: u64,
        _login: &'a ForgeLogin,
    ) -> BoxFuture<'a, Result<bool, String>> {
        Box::pin(async { Ok(false) })
    }

    fn pull_heads<'a>(
        &'a self,
        _repo: &'a TeamRepo,
        _branch: &'a str,
    ) -> BoxFuture<'a, Result<Vec<String>, String>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn stamp<'a>(
        &'a self,
        _repo: &'a TeamRepo,
        sha: &'a str,
        context: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let by = self.marks_as.ok_or("Forbidden (HTTP 403)")?;
            let stamp = (sha.to_owned(), context.to_owned(), by.to_owned());
            STAMPS.lock().unwrap().push(stamp);
            Ok(())
        })
    }

    fn stampers<'a>(
        &'a self,
        _repo: &'a TeamRepo,
        sha: &'a str,
        context: &'a str,
    ) -> BoxFuture<'a, Result<Vec<String>, String>> {
        Box::pin(async move {
            match self.answer() {
                Answer::Fails => Err(LOCAL_DETAIL.to_owned()),
                Answer::Yes | Answer::No | Answer::NotCarol => Ok(STAMPS
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(on, of, _)| on == sha && of.starts_with(context))
                    .map(|(_, _, by)| by.clone())
                    .collect()),
            }
        })
    }
}

pub(crate) fn member(name: &str, device: EndpointId) -> Member {
    Member {
        login: login(name),
        mesh: SecretKey::generate().public(),
        devices: vec![EndpointAddr::new(device)],
        joined_at: SystemTime::now(),
        admitted_by: None,
        proof: None,
    }
}

fn card(id: &str, owner: &str, lane: Lane) -> Card {
    Card {
        id: id.to_owned(),
        title: "Fix the fee model".to_owned(),
        lane,
        login: login(owner),
        machine: "Build box".to_owned(),
        issue: Some(52),
        pr: None,
        updated_at: SystemTime::now(),
    }
}

/// A gateway serving `repo()`'s board with alice and bob on the team, and
/// bob's device, which finds it. Alice's laptop, a device of hers that does
/// not serve the board, comes first in her devices.
pub(crate) struct Pair {
    pub(crate) gateway: TeamLink,
    pub(crate) alice: Member,
    pub(crate) bob: Member,
    pub(crate) bob_link: TeamLink,
    _routers: [Router; 2],
}

/// A device of the team on its own endpoint, served.
pub(crate) async fn device() -> (TeamLink, Router) {
    device_of(|node| node).await
}

/// A device of the team served as the node `of` makes from a bare one.
pub(crate) async fn device_of(of: impl FnOnce(Node) -> Node) -> (TeamLink, Router) {
    device_on(Arc::new(Forge::default()), of).await
}

/// A device of the team on `forge` served as the node `of` makes.
pub(crate) async fn device_on(
    forge: Arc<Forge>,
    of: impl FnOnce(Node) -> Node,
) -> (TeamLink, Router) {
    let endpoint = Endpoint::builder(presets::Minimal).bind().await.unwrap();
    let link = TeamLink::new(endpoint.clone(), forge);
    let router = Router::builder(endpoint)
        .accept(
            beep_proto::team::ALPN,
            crate::tools::team_link::TeamAlpn::new(of(Node::of_link(&link))),
        )
        .spawn();

    (link, router)
}

impl Pair {
    pub(crate) async fn new() -> Self {
        Self::served_as(|node| node).await
    }

    /// The pair, whose gateway serves as the node `of` makes from a bare one.
    pub(crate) async fn served_as(of: impl FnOnce(Node) -> Node) -> Self {
        let (gateway, gateway_router) = device_of(of).await;
        let (laptop, laptop_router) = device().await;
        let lookup = MemoryLookup::new();
        lookup.add_endpoint_info(gateway.endpoint().addr());
        lookup.add_endpoint_info(laptop.endpoint().addr());
        let bob_endpoint = Endpoint::builder(presets::Minimal)
            .address_lookup(lookup)
            .bind()
            .await
            .unwrap();
        let mut alice = member("alice", laptop.endpoint().id());
        alice
            .devices
            .push(EndpointAddr::new(gateway.endpoint().id()));
        let bob = member("bob", bob_endpoint.id());
        let team = TeamRecord::new(repo(), vec![alice.clone(), bob.clone()]);

        for link in [&gateway, &laptop] {
            link.with(|rosters| rosters.refresh([(repo(), team.clone())].into()));
            link.edit_home(|home| home.mesh = Some(alice.mesh));
        }

        Self {
            gateway,
            alice,
            bob,
            bob_link: TeamLink::new(bob_endpoint, Arc::new(Forge::default())),
            _routers: [gateway_router, laptop_router],
        }
    }

    fn set(&self, cards: Vec<Card>) {
        self.gateway
            .publish(|served| served.boards.set(&repo(), cards));
    }
}

async fn next(heard: &mut mpsc::Receiver<Followed>) -> Heard {
    timeout(Duration::from_secs(10), heard.recv())
        .await
        .unwrap()
        .unwrap()
        .heard
}

#[tokio::test]
async fn a_teammate_follows_the_board_until_removed() {
    let pair = Pair::new().await;
    let working = card("s1@build-box", "alice", Lane::Working {});
    pair.set(vec![working.clone()]);
    let (tx, mut heard) = mpsc::channel(8);
    let _follow = AbortOnDropHandle::new(tokio::spawn(follow(
        pair.bob_link.clone(),
        repo(),
        pair.alice.clone(),
        tx,
    )));

    let Heard::Board(cards) = next(&mut heard).await else {
        panic!("the whole board comes first");
    };
    assert_eq!(cards, vec![working.clone()]);

    let mut done = working.clone();
    done.lane = Lane::ReadyToReview {};
    pair.set(vec![done.clone()]);
    let Heard::Change(card, false) = next(&mut heard).await else {
        panic!("a change follows");
    };
    assert_eq!(card, done);

    pair.set(Vec::new());
    let Heard::Change(card, true) = next(&mut heard).await else {
        panic!("a card that went is gone");
    };
    assert_eq!(card.id, done.id);

    // Once bob is off the team, the next change ends his subscription.
    pair.gateway
        .with(|rosters| rosters.remove_member(&repo(), &pair.bob.login));
    pair.set(vec![working]);
    assert!(matches!(next(&mut heard).await, Heard::Gone));
}
