use super::*;
use crate::notes::NoteTarget;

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
