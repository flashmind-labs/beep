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
fn hermes_skills_are_ignored() {
    let home = tempfile::tempdir().unwrap();
    skill(home.path(), ".hermes/skills", "notes", "Local edits\n");
    assert!(scan(home.path(), &mut Hashes::default()).listed.is_empty());
    assert!(!targets(home.path()).contains(&home.path().join(".hermes/skills")));
}

#[test]
fn a_kept_copy_replaces_the_other_folders() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    skill(home, ".claude/skills", "style", "kept\n");
    skill(home, ".pi/agent/skills", "style", "edited apart\n");
    skill(home, ".agents/skills", "style", "another\n");
    let found = scan(home, &mut Hashes::default());
    assert_eq!(found.listed.len(), 3);
    let kept = found
        .listed
        .iter()
        .find(|l| l.folders == ["~/.claude/skills"])
        .unwrap();
    assert!(kept.changed > 0 && kept.bytes == 10);
    let old: Vec<Listed> = found
        .listed
        .iter()
        .filter(|l| l.hash != kept.hash)
        .cloned()
        .collect();
    keep(home, "style", &kept.hash, &old).unwrap();
    let after = scan(home, &mut Hashes::default());
    assert_eq!(after.listed.len(), 1);
    assert_eq!(after.listed[0].hash, kept.hash);
    assert_eq!(after.listed[0].folders.len(), 3);
    assert!(keep(home, "style", "gone", &[]).is_err());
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
fn relevant_change_ignores_hidden_skill_entries() {
    let temp = tempfile::tempdir().unwrap();
    let codex_skills = temp.path().join(".codex/skills");
    fs::create_dir_all(&codex_skills).unwrap();
    let missing_skills = temp.path().join(".gemini/skills");
    let roots = vec![codex_skills.clone(), missing_skills];

    assert!(!relevant_change(
        &roots,
        &[
            codex_skills.join(".system/skill-creator/SKILL.md"),
            codex_skills.join(".DS_Store"),
            temp.path().join(".gemini"),
        ],
    ));
    assert!(relevant_change(
        &roots,
        &[codex_skills.join("my-skill/SKILL.md")],
    ));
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

#[cfg(unix)]
#[test]
fn a_script_of_a_skill_can_be_run() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let file = |path: &str, data: &str| SkillFile {
        path: path.into(),
        data: ByteBuf::from(data.to_owned()),
    };
    let files = [file("SKILL.md", "v1"), file("run.sh", "#!/bin/sh\n")];

    write_skill(dir.path(), "notes", &files).unwrap();

    let mode = |file: &str| {
        let path = dir.path().join("notes").join(file);
        fs::metadata(path).unwrap().permissions().mode() & 0o111
    };
    assert_ne!(mode("run.sh"), 0);
    assert_eq!(mode("SKILL.md"), 0);
}

#[test]
fn a_hidden_file_the_new_version_has_no_room_for_is_kept_aside() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("notes/data")).unwrap();
    fs::write(dir.path().join("notes/data/.env"), "mine").unwrap();
    let files = [SkillFile {
        path: "data".into(),
        data: ByteBuf::from("a file now"),
    }];

    write_skill(dir.path(), "notes", &files).unwrap();
    write_skill(dir.path(), "notes", &files).unwrap();

    let kept = fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .find(|entry| entry.file_name().to_string_lossy().contains("beep-kept"))
        .expect("the old folder is kept");
    assert_eq!(
        fs::read_to_string(kept.path().join("data/.env")).unwrap(),
        "mine"
    );
}
