use super::*;
use std::process::Command;

/// Runs git in `dir` as a test user; its output.
pub(crate) fn run_git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args([
            "-c",
            "init.defaultBranch=main",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// Writes a skill `rel` (its folder from `root`) with `body` after its frontmatter.
pub(crate) fn put(root: &Path, rel: &str, description: &str, body: &str) {
    let dir = root.join(rel);
    fs::create_dir_all(&dir).unwrap();
    let front = if description.is_empty() {
        String::new()
    } else {
        format!("---\nname: x\ndescription: {description}\n---\n")
    };
    fs::write(dir.join(SKILL_MD), format!("{front}{body}\n")).unwrap();
}

#[test]
fn a_node_without_the_clone_installs_from_a_copy_another_node_serves() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("repo");
    let reader = temp.path().join("reader");
    let other = temp.path().join("other");
    fs::create_dir_all(&repo).unwrap();
    run_git(&repo, &["init", "--quiet"]);
    put(&repo, "skills/pdf", "Reads PDFs.", "Body");
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "--quiet", "-m", "one"]);
    let url = repo.to_str().unwrap();
    // Served from the clone before it is checked out at the revision.
    let (revision, _) = inspect_git(&reader, url).unwrap();
    assert!(cloned(&reader, url));
    assert!(!cloned(&other, url));
    assert!(skill_at(&reader, url, "0000000", "pdf").unwrap().is_none());
    assert!(
        skill_at(&reader, url, &revision, "../pdf")
            .unwrap()
            .is_none()
    );
    assert!(skill_at(&other, url, &revision, "pdf").unwrap().is_none());

    let files = skill_at(&reader, url, &revision, "pdf").unwrap().unwrap();
    let root = ensure_git(&reader, url, &revision).unwrap();
    assert_eq!(
        skill_disk::read(&root.join("skills/pdf")).unwrap().unwrap(),
        files
    );
    let old = copy_root(&other, url, "abcdef0").unwrap();
    fs::create_dir_all(&old).unwrap();
    let root = copy_root(&other, url, &revision).unwrap();
    super::super::install::write(&root.join("pdf"), &files).unwrap();
    prune_copies(&other, url, &revision);

    assert!(!old.exists());
    assert_eq!(
        skills_in(&root, url).into_keys().collect::<Vec<_>>(),
        ["pdf"]
    );
    assert_eq!(
        skill_at(&other, url, &revision, "pdf").unwrap().unwrap(),
        files
    );
    assert!(copy_root(&other, url, "../x").is_err());
}
