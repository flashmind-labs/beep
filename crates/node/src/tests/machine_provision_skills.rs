use super::*;

const SKILL: Skill = Skill {
    name: "github",
    text: "---\nname: github\ndescription: Use for GitHub.\n---\n\n# GitHub\n\nUse gh.\n",
};
const NEWER: Skill = Skill {
    name: "github",
    text: "---\nname: github\ndescription: Use for GitHub.\n---\n\n# GitHub\n\nUse gh, newer.\n",
};

fn record(dir: &Path) -> Installed {
    Installed::load(&dir.join("node/installed-skills")).unwrap()
}

#[test]
fn beep_updates_its_own_file_and_keeps_an_edited_one() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let mut installed = record(dir);
    let path = dir.join("github/SKILL.md");
    assert_eq!(
        install(dir, &SKILL, &mut installed).unwrap(),
        Outcome::Written
    );
    assert_eq!(
        install(dir, &SKILL, &mut installed).unwrap(),
        Outcome::Current
    );
    assert_eq!(
        install(dir, &NEWER, &mut installed).unwrap(),
        Outcome::Written
    );
    assert!(fs::read_to_string(&path).unwrap().contains("newer"));

    // The user edits it: Beep leaves it alone from then on.
    let edited = fs::read_to_string(&path)
        .unwrap()
        .replace("newer", "my way");
    fs::write(&path, &edited).unwrap();
    assert_eq!(install(dir, &SKILL, &mut installed).unwrap(), Outcome::Kept);
    assert_eq!(fs::read_to_string(&path).unwrap(), edited);
}
