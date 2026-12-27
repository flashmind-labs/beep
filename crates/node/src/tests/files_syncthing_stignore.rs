use super::*;
use tempfile::TempDir;

fn ignored(rules: &[Stignore], path: &str) -> bool {
    rules.iter().any(|st| st.ignores(Path::new(path), false))
}

#[test]
fn a_project_exclusion_hands_ownership_to_beep_and_keeps_user_rules() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("owner/widget");
    let other = dir.path().join("owner/other");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&other).unwrap();
    fs::write(
        dir.path().join(STIGNORE),
        format!("{BEGIN}\n/owner/widget\n{END}\n*.tmp\n"),
    )
    .unwrap();
    assert!(project_ignored(&project, dir.path()).unwrap());
    assert!(!project_ignored(&other, dir.path()).unwrap());
    let rules = Stignore::load_above(&project).unwrap();
    assert!(!ignored(&rules, "src/main.rs"));
    assert!(ignored(&rules, "cache.tmp"));
    // A matching rule written by the user still belongs to the user.
    fs::write(
        dir.path().join(STIGNORE),
        format!("{BEGIN}\n/owner/widget\n{END}\n/owner/widget\n"),
    )
    .unwrap();
    assert!(ignored(
        &Stignore::load_above(&project).unwrap(),
        "src/main.rs"
    ));
}

#[test]
fn exceptions_and_rules_outside_the_share_cannot_release_ownership() {
    let dir = TempDir::new().unwrap();
    let share = dir.path().join("share");
    let project = share.join("widget");
    fs::create_dir_all(&project).unwrap();
    fs::write(dir.path().join(STIGNORE), "/share\n").unwrap();
    assert!(!project_ignored(&project, &share).unwrap());
    fs::write(share.join(STIGNORE), "!/widget/keep.txt\n/widget\n").unwrap();
    assert!(!project_ignored(&project, &share).unwrap());
    fs::write(share.join(STIGNORE), "/**\n").unwrap();
    assert!(project_ignored(&share, &share).unwrap());
}
