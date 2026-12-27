use super::*;
use crate::notes::NoteTarget;
use beep_proto::{AgentSlug, SessionId, node::agent::MoveProgress};

fn set(lines: &[&str]) -> BTreeSet<String> {
    lines.iter().map(|line| (*line).to_owned()).collect()
}

#[test]
fn raises_a_conflict_on_a_new_path_and_settles_it_when_all_are_gone() {
    let mut conflicts = Conflicts::default();
    let kept = || set(&["a"]);

    assert_eq!(conflicts.step("p", &set(&["a"]), kept), Settle::Same);
    assert_eq!(conflicts.step("p", &set(&["a", "b"]), kept), Settle::Raise);
    assert_eq!(conflicts.step("p", &set(&["b"]), kept), Settle::Same);
    assert_eq!(conflicts.step("p", &set(&[]), kept), Settle::Settled);
    assert_eq!(conflicts.step("p", &set(&[]), kept), Settle::Same);
}

/// Released apps digest the kind, title and text, so these must not change.
#[test]
fn words_the_mesh_notes_as_the_other_apps_do() {
    let conflict = Note::conflict("acme/web", "m1", "build-box".to_owned(), &set(&["b", "a"]));
    assert_eq!(conflict.id, "conflict:acme/web:m1");
    assert_eq!(conflict.title, "2 sync conflicts in acme/web");
    assert_eq!(conflict.text, "a\nb");
    assert_eq!(conflict.source, "build-box");
    assert_eq!(
        conflict.target,
        Some(NoteTarget::Project("acme/web".to_owned()))
    );
    assert_eq!(format!("{:?}", conflict.kind), "Conflict");

    let one = Note::conflict("acme/web", "m1", "build-box".to_owned(), &set(&["a"]));
    assert_eq!(one.title, "Sync conflict in acme/web");

    let removed = Note::removed("m2", "gpu-box".to_owned());
    assert_eq!(removed.id, "removed:m2");
    assert_eq!(removed.title, "gpu-box was removed after a day offline");
    assert_eq!(
        (removed.text.as_str(), removed.source.as_str()),
        ("", "gpu-box")
    );
    assert_eq!(format!("{:?}", removed.kind), "Removed");

    let skill = Note::skill_conflict(&skills::Conflict {
        name: "review".to_owned(),
        copies: vec!["build-box ~/.claude/skills".to_owned()],
        places: vec!["build-box".to_owned(), "gpu-box".to_owned()],
        here: Vec::new(),
        held: Vec::new(),
    });
    assert_eq!(skill.id, "skill:review");
    assert_eq!(skill.title, "Skill review differs on build-box and gpu-box");
    assert_eq!(skill.text, "build-box ~/.claude/skills");
    assert_eq!(skill.source, "Skills");
    assert_eq!(format!("{:?}", skill.kind), "SkillConflict");
    assert_eq!(format!("{:?}", NoteKind::MoveFailed), "MoveFailed");
}

fn machine(seed: u8) -> EndpointId {
    iroh::SecretKey::from_bytes(&[seed; 32]).public()
}

/// A node answers `moves` with a session list, which must still ask for a read.
#[test]
fn a_machine_that_pushes_no_move_progress_is_read_when_its_moves_change() {
    let mut looks = Looks::default();
    let copies = || Value::Sessions(Box::new(SessionsReply::Moves { moves: Vec::new() }));

    assert_eq!(looks.hear(machine(1), "moves", copies()), Took::Read);
    assert_eq!(looks.hear(machine(1), "moves", Value::Missing), Took::Read);
    assert_eq!(
        looks.hear(machine(1), "agents", Value::Missing),
        Took::Nothing
    );
    assert_eq!(
        looks.hear(machine(1), MOVE_PROGRESS_TOPIC, copies()),
        Took::Moves
    );
    assert_eq!(
        looks.hear(machine(1), "moves", Value::Missing),
        Took::Nothing
    );
}

#[test]
fn pushed_moves_say_which_failed_and_a_machine_that_pushes_none_is_asked() {
    let to = machine(4);
    let record = SessionMove {
        agent: AgentSlug::from("codex"),
        id: SessionId::from("s1"),
        from: machine(5),
        to,
        project: "acme/widget".into(),
        path: String::new(),
        mode: None,
        stop: false,
        at: 9,
        worktree: None,
        model: None,
        worktrees: Vec::new(),
        conversation: None,
    };
    let entry = |at, phase, reason: &str| {
        Value::Sessions(Box::new(SessionsReply::Moves {
            moves: vec![MoveEntry {
                session: SessionId::from("s1"),
                at,
                progress: MoveProgress {
                    phase,
                    reason: Some(reason.to_owned()),
                    ..MoveProgress::default()
                },
            }],
        }))
    };
    let mut looks = Looks::default();
    let mut heard = |value, now| {
        looks.hear(to, MOVE_PROGRESS_TOPIC, value);
        heard_of(&record, &looks.moves, now)
    };

    assert_eq!(heard_of(&record, &HashMap::new(), 10), Heard::Silent);
    assert_eq!(heard(entry(9, MovePhase::Files, ""), 10), Heard::Going);
    // The outcome of an earlier move of the session is not this move's.
    assert_eq!(heard(entry(8, MovePhase::Failed, "old"), 10), Heard::Going);
    assert_eq!(
        heard(entry(9, MovePhase::Failed, "no room"), 10),
        Heard::Failed("no room".into())
    );
    assert_eq!(heard(entry(9, MovePhase::Done, ""), 10), Heard::Over);
    assert_eq!(
        heard(entry(8, MovePhase::Failed, "old"), 9 + LOST_AFTER_MS + 1),
        Heard::Lost
    );

    let note = Note::move_failed(&record, "gpu-box", "no room".into());
    assert_eq!(note.id, "move:s1:9");
    assert_eq!(note.title, "Moving a session to gpu-box failed");
    assert_eq!(
        (note.text.as_str(), note.source.as_str()),
        ("no room", "acme/widget")
    );
}
