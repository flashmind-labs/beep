use super::*;
use iroh::SecretKey;

const PROJECT: &str = "org/repo";
const TRANSCRIPT: &str = "the agent's private words";

fn view(state: &str, project: &str) -> ChildView {
    ChildView {
        id: "s1@build-box".to_owned(),
        machine: "Build box".to_owned(),
        state: state.to_owned(),
        title: Some("Fix the fee model".to_owned()),
        last_message: TRANSCRIPT.to_owned(),
        question: Some(TRANSCRIPT.to_owned()),
        project: Some(project.to_owned()),
        ..ChildView::default()
    }
}

fn login() -> ForgeLogin {
    "alice".parse().unwrap()
}

fn card(view: &ChildView, branch: Option<&str>, linked: &IssueTitles) -> Option<Card> {
    let login = login();
    let facts = Facts {
        project: PROJECT,
        login: &login,
        linked,
        now: SystemTime::now(),
    };

    card_of(view, &facts, branch)
}

#[test]
fn card_carries_no_transcript() {
    let card = card(
        &view("waiting_on_user", PROJECT),
        None,
        &IssueTitles::default(),
    )
    .unwrap();
    let bytes = rmp_serde::to_vec(&card).unwrap();

    assert!(
        !bytes
            .windows(TRANSCRIPT.len())
            .any(|window| window == TRANSCRIPT.as_bytes())
    );
}

#[test]
fn teammates_keep_only_their_own_cards() {
    let none = IssueTitles::default();
    let bob: ForgeLogin = "bob".parse().unwrap();
    let mesh = SecretKey::generate().public();
    let mut theirs = card(&view("working", PROJECT), None, &none).unwrap();
    theirs.login = bob.clone();
    // A card that claims to be someone else's is not taken.
    let claimed = card(&view("working", PROJECT), None, &none).unwrap();
    let mut teammates = Teammates::default();

    teammates.board(mesh, &bob, vec![theirs.clone(), claimed.clone()]);
    assert_eq!(teammates.cards(), vec![theirs.clone()]);

    teammates.change(mesh, &bob, claimed, false);
    let mut moved = theirs.clone();
    moved.lane = Lane::NeedsYou {};
    teammates.change(mesh, &bob, moved.clone(), false);
    assert_eq!(teammates.cards(), vec![moved.clone()]);

    teammates.change(mesh, &bob, moved, true);
    assert!(teammates.cards().is_empty());

    let many = (0..MAX_CARDS + 5).map(|n| {
        let mut card = theirs.clone();
        card.id = format!("s{n}@build-box");
        card
    });
    teammates.board(mesh, &bob, many.collect());
    assert_eq!(teammates.cards().len(), MAX_CARDS);
    teammates.gone(mesh);
    assert!(teammates.cards().is_empty());
}
