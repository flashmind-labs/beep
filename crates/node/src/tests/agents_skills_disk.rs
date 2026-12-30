use super::*;

fn skill(home: &Path, rel: &str, name: &str, text: &str) {
    let dir = home.join(rel).join(name);
    fs::create_dir_all(dir.join("refs")).unwrap();
    fs::write(dir.join("SKILL.md"), text).unwrap();
    fs::write(dir.join("refs/more.md"), "more\n").unwrap();
    fs::write(dir.join(".DS_Store"), "junk").unwrap();
}

#[test]
fn copies_alike_list_once_and_beeps_own_are_left_out() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    skill(
        home,
        ".claude/skills",
        "notes",
        "---\nname: notes\n---\nA\n",
    );
    skill(
        home,
        ".agents/skills",
        "notes",
        "---\nname: notes\n---\nA\n",
    );
    skill(home, ".pi/agent/skills", "style", "B\n");
    skill(home, ".claude/skills", "style", "C\n");
    let beeps = "---\nname: github\n---\n<!-- Installed by Beep. Beep keeps this file current until you edit it. sha256:00 -->\n";
    skill(home, ".claude/skills", "github", beeps);
    let found = scan(home, &mut Hashes::default());
    let notes: Vec<_> = found.listed.iter().filter(|l| l.name == "notes").collect();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].folders, ["~/.claude/skills", "~/.agents/skills"]);
    assert_eq!(found.listed.iter().filter(|l| l.name == "style").count(), 2);
    assert!(!found.listed.iter().any(|l| l.name == "github"));
    assert!(found.names.contains("github"));

    // What is fetched installs into a home with nothing by that name.
    let files = files_of(home, "notes", &notes[0].hash);
    assert_eq!(files.len(), 2, "the hidden file is left out");
    let other = tempfile::tempdir().unwrap();
    fs::create_dir_all(other.path().join(".claude")).unwrap();
    fs::create_dir_all(other.path().join(".codex")).unwrap();
    assert!(install(other.path(), "notes", &files).unwrap());
    let there = scan(other.path(), &mut Hashes::default());
    assert_eq!(there.listed.len(), 1);
    assert_eq!(there.listed[0].hash, notes[0].hash);
    assert!(!install(other.path(), "notes", &files).unwrap());
}

#[test]
fn unsafe_names_and_paths_are_refused() {
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir_all(temp.path().join(".claude")).unwrap();
    let file = |path: &str| SkillFile {
        path: path.to_owned(),
        data: ByteBuf::from(b"x".to_vec()),
    };
    assert!(install(temp.path(), "../out", &[file("SKILL.md")]).is_err());
    assert!(install(temp.path(), "ok", &[file("../SKILL.md")]).is_err());
    assert!(install(temp.path(), "ok", &[file("a\\..\\b")]).is_err());
    assert!(!temp.path().join("out").exists());
}

#[test]
fn an_update_keeps_what_the_listing_leaves_out() {
    let home = tempfile::tempdir().unwrap();
    let skills = home.path().join(".claude/skills");
    skill(home.path(), ".claude/skills", "notes", "v1");
    let own = [".git/HEAD", ".env", "scripts/.cache/state"];
    for file in own {
        let path = skills.join("notes").join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "mine").unwrap();
    }
    assert!(holds_unlisted(&skills.join("notes")).unwrap());
    let files = [SkillFile {
        path: "SKILL.md".into(),
        data: ByteBuf::from("v2"),
    }];

    write_skill(&skills, "notes", &files).unwrap();

    let read = |file: &str| fs::read_to_string(skills.join("notes").join(file)).unwrap();
    assert_eq!(read("SKILL.md"), "v2");
    for file in own {
        assert_eq!(read(file), "mine", "{file}");
    }
    assert!(!skills.join(".notes.beep-old").exists());
}
