use std::process::Command;

use beep_plugins::{Handler, Placement, Policy, PreviewKind, Reach, Topic};

use super::*;

struct Quiet;

impl Handler for Quiet {
    fn shown(&self, _placements: &[Placement]) {}

    fn wanted(&self, _topics: &[Topic]) {}
}

fn manifest(version: &str, permissions: &str) -> String {
    format!(
        r#"{{ "id": "cat-one", "name": "Cat", "version": "{version}", "description": "A cat.",
              "permissions": [{permissions}] }}"#
    )
}

/// Runs git in `dir` with a fixed identity and no user config.
fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.test"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn commit_all(repo: &Path) -> String {
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "change"]);

    git(repo, &["rev-parse", "HEAD"])
}

/// A repository with a plugin at its root.
fn repo_with(version: &str, permissions: &str) -> tempfile::TempDir {
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-q", "-b", "main"]);
    std::fs::write(
        repo.path().join("beep-plugin.json"),
        manifest(version, permissions),
    )
    .unwrap();
    std::fs::write(repo.path().join("main.js"), "// plugin").unwrap();
    commit_all(repo.path());

    repo
}

struct Setup {
    /// Keeps the folder until the test ends.
    _plugins: tempfile::TempDir,
    host: Host,
    installer: Installer,
}

fn setup() -> Setup {
    let plugins = tempfile::tempdir().unwrap();
    let host = Host::start(
        plugins.path().to_path_buf(),
        Quiet,
        Policy::Managed,
        &[],
        Reach::Any,
    )
    .unwrap();

    Setup {
        _plugins: plugins,
        host,
        installer: Installer::with(Git::allowing_files_for_tests()),
    }
}

impl Setup {
    fn dir(&self) -> &Path {
        self.host.dir()
    }

    fn request(&self, repo: &Path, reference: &str, folder: &str) -> GitRequest {
        GitRequest {
            url: RepoUrl::local_for_tests(repo),
            reference: (!reference.is_empty()).then(|| GitRef::parse(reference).unwrap()),
            subfolder: (!folder.is_empty()).then(|| Subfolder::parse(folder).unwrap()),
        }
    }

    async fn stage(&self, request: &GitRequest) -> Result<Staged, PluginsError> {
        let fetched = self.installer.fetch(self.dir(), request).await?;

        self.installer.preview(&self.host, fetched)
    }

    fn leftovers(&self) -> Vec<String> {
        std::fs::read_dir(self.dir())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(STAGE_PREFIX))
            .collect()
    }
}

fn id() -> PluginId {
    "cat-one".parse().unwrap()
}

fn commit_of(origin: &Origin) -> String {
    match origin {
        Origin::Git(git) => git.commit.to_string(),
        other => panic!("expected a git origin, got {other:?}"),
    }
}

#[tokio::test]
async fn staging_previews_without_installing_and_confirming_installs() {
    let repo = repo_with("0.1.0", r#""ui.add""#);
    let head = git(repo.path(), &["rev-parse", "HEAD"]);
    let set = setup();

    let staged = set.stage(&set.request(repo.path(), "", "")).await.unwrap();

    let preview = &staged.preview;
    assert_eq!(preview.kind, PreviewKind::New);
    assert_eq!(preview.id, id());
    assert_eq!(preview.name, "Cat");
    assert_eq!(preview.description, "A cat.");
    assert_eq!(preview.added.len(), 1);
    assert_eq!(commit_of(&preview.source), head);
    assert!(
        !set.dir().join("cat-one").exists(),
        "nothing is installed yet"
    );
    assert!(set.host.status().is_empty(), "nothing runs yet");
    assert!(!set.dir().join(STAGE_PREFIX).exists());
    assert_eq!(set.leftovers().len(), 1);

    let installed = set.installer.confirm(&set.host, &staged.stage).unwrap();

    assert_eq!(installed, id());
    assert!(set.dir().join("cat-one/main.js").is_file());
    assert!(
        !set.dir().join("cat-one/.git").exists(),
        "the repository's own files stay out"
    );
    assert!(set.leftovers().is_empty());
    let record = set.host.record(&id()).unwrap();
    assert_eq!(commit_of(&record.origin), head);
    assert_eq!(record.approved.len(), 1);
    assert_eq!(set.host.status().len(), 1);
}

#[cfg(unix)]
#[test]
fn copying_refuses_links_that_leave_the_folder() {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret"), "x").unwrap();
    let source = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("main.js"), "x").unwrap();
    std::os::unix::fs::symlink(outside.path().join("secret"), source.path().join("link")).unwrap();
    let target = tempfile::tempdir().unwrap();

    let result = copy_tree(source.path(), &target.path().join("out"), MAX_PLUGIN_BYTES);

    assert!(matches!(result, Err(PluginsError::UnsafeLink(path)) if path == "link"));
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlink_out_of_the_plugin_is_refused() {
    let repo = repo_with("0.1.0", "");
    std::os::unix::fs::symlink("/etc/hosts", repo.path().join("hosts")).unwrap();
    commit_all(repo.path());
    let set = setup();

    let result = set.stage(&set.request(repo.path(), "", "")).await;

    assert!(matches!(result, Err(PluginsError::UnsafeLink(path)) if path == "hosts"));
    assert!(set.leftovers().is_empty());
}
