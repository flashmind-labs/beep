use super::*;
use tempfile::TempDir;

fn write(at: &Path, rel: &str, text: &str) {
    let path = at.join(rel);
    fs::create_dir_all(path.parent().expect("a file has a folder")).expect("folder made");
    fs::write(path, text).expect("file written");
}

struct Setup {
    _dir: TempDir,
    project: PathBuf,
    home: PathBuf,
}

fn setup() -> Setup {
    let dir = TempDir::new().expect("a temp folder can be made");
    let project = dir.path().join("work/widget");
    let home = dir.path().join("home");
    fs::create_dir_all(&project).expect("project made");
    fs::create_dir_all(&home).expect("home made");
    Setup {
        project,
        home,
        _dir: dir,
    }
}

#[test]
fn a_symlink_out_of_the_folder_is_not_read() {
    let s = setup();
    let p = Path::new(&s.project);
    write(&s.home, "secret.md", "---\nname: secret\n---\nPrivate.");
    fs::create_dir_all(p.join(".claude/agents")).unwrap();
    std::os::unix::fs::symlink(s.home.join("secret.md"), p.join(".claude/agents/out.md")).unwrap();
    let config = s.home.join(".codex");
    write(
        &config,
        "config.toml",
        "[agents.x]\ndescription = \"X\"\nconfig_file = \"../secret.md\"\n",
    );
    let agents = list(&s.project, Some(&s.home)).unwrap();
    assert_eq!(agents.len(), 2);
    assert_eq!(agents[0].name, "out");
    assert!(agents[0].error.as_deref().unwrap().contains("outside"));
    assert!(agents[0].prompt.is_empty());
    assert_eq!(agents[1].name, "x");
    assert!(agents[1].error.as_deref().unwrap().contains("outside"));
    assert!(agents[1].prompt.is_empty());
}

#[test]
fn omp_custom_agents_read_from_project_and_user_folders() {
    let s = setup();
    write(
        &s.project,
        ".omp/agents/scout.md",
        "---\nname: scout\ndescription: Finds files\nmodel: anthropic/claude-opus-5-5\ntools: read, grep\n---\nSearch first.\n",
    );
    write(
        &s.home,
        ".omp/agent/agents/helper.md",
        "---\ndescription: Helps everywhere\n---\nKeep it short.\n",
    );
    let agents = list(&s.project, Some(&s.home)).unwrap();
    assert_eq!(agents.len(), 2);
    assert_eq!(agents[0].harness, CustomAgentHarness::Omp {});
    assert_eq!(agents[0].scope, CustomAgentScope::Project {});
    assert_eq!(agents[0].name, "scout");
    assert_eq!(agents[0].path, ".omp/agents/scout.md");
    assert_eq!(
        agents[0].model.as_deref(),
        Some("anthropic/claude-opus-5-5")
    );
    assert_eq!(agents[1].harness, CustomAgentHarness::Omp {});
    assert_eq!(agents[1].scope, CustomAgentScope::User {});
    assert_eq!(agents[1].name, "helper");
    assert_eq!(agents[1].path, "~/.omp/agent/agents/helper.md");
}
