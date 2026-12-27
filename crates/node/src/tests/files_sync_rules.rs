use super::*;
use tempfile::TempDir;

fn project(files: &[&str]) -> TempDir {
    let dir = TempDir::new().expect("a temp folder");

    for file in files {
        let path = dir.path().join(file);

        if let Some(stripped) = file.strip_suffix('/') {
            fs::create_dir_all(dir.path().join(stripped)).unwrap();
            continue;
        }

        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }

    dir
}

fn skipped(rules: &Rules, path: &str, is_dir: bool) -> Option<Rule> {
    match rules.skip(Path::new(path), is_dir) {
        Some(Skip::Rule { rule, .. }) => Some(rule),
        Some(Skip::Own) => Some(Rule::Other),
        None => None,
    }
}

#[test]
fn mesh_rules_follow_the_beepignore() {
    let dir = project(&["Cargo.toml"]);
    fs::write(dir.path().join(BEEPIGNORE), "*.log\n").unwrap();
    let rules = Rules::load(dir.path(), "datasets/\n!keep.log\n!target/release/app").unwrap();
    assert_eq!(skipped(&rules, "datasets", true), Some(Rule::BeepIgnore));
    assert_eq!(skipped(&rules, "run.log", false), Some(Rule::BeepIgnore));
    assert_eq!(skipped(&rules, "keep.log", false), None);
    assert_eq!(skipped(&rules, "target/release/app", false), None);
    // Without a .beepignore, the mesh rules alone apply.
    let bare = project(&["notes.txt"]);
    let rules = Rules::load(bare.path(), "notes.txt").unwrap();
    assert_eq!(skipped(&rules, "notes.txt", false), Some(Rule::BeepIgnore));
}
