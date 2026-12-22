use super::*;

#[test]
fn the_script_comes_from_the_packages_bin() {
    let named = r#"{"name":"@agentclientprotocol/claude-agent-acp","bin":{"claude-agent-acp":"dist/index.js"}}"#;
    assert_eq!(
        bin_script(named, "claude-agent-acp"),
        Some(PathBuf::from("dist/index.js"))
    );
    assert_eq!(bin_script(named, "codex-acp"), None);
    let one = r#"{"name":"pi-acp","bin":"./dist/index.js"}"#;
    assert_eq!(
        bin_script(one, "pi-acp"),
        Some(PathBuf::from("./dist/index.js"))
    );
    let outside = r#"{"name":"pi-acp","bin":{"pi-acp":"../../evil.js"}}"#;
    assert_eq!(bin_script(outside, "pi-acp"), None);
    assert_eq!(bin_script(r#"{"name":"pi-acp"}"#, "pi-acp"), None);
}

#[test]
fn an_adapter_counts_only_when_node_and_its_script_are_there() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let claude = crate::known::known("claude").expect("claude");
    assert_eq!(installed(dir.path(), claude), None);
    let root = root(dir.path());
    let node = node_program(&node_root(&root), env::consts::OS);
    fs::create_dir_all(node.parent().expect("a folder")).expect("folders");
    fs::write(&node, "").expect("node");
    assert_eq!(installed(dir.path(), claude), None, "no adapter yet");
    let package = package_dir(
        &prefix(&root, "claude", &Version::new(0, 1, 0)),
        "@agentclientprotocol/claude-agent-acp",
    );
    fs::create_dir_all(package.join("dist")).expect("folders");
    fs::write(
        package.join("package.json"),
        r#"{"name":"@agentclientprotocol/claude-agent-acp","bin":{"claude-agent-acp":"dist/index.js"}}"#,
    )
    .expect("a manifest");
    assert_eq!(installed(dir.path(), claude), None, "no script yet");
    fs::write(package.join("dist/index.js"), "").expect("a script");
    assert_eq!(
        installed(dir.path(), claude),
        Some(Installed {
            node,
            script: package.join("dist/index.js"),
            version: None,
            current: false,
        }),
        "no version, so installed again"
    );
}

#[test]
fn an_adapter_older_than_its_minimum_is_not_current() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let codex = crate::known::known("codex").expect("codex");
    let root = root(dir.path());
    let node = node_program(&node_root(&root), env::consts::OS);
    fs::create_dir_all(node.parent().expect("a folder")).expect("folders");
    fs::write(&node, "").expect("node");
    let package = package_dir(
        &prefix(&root, "codex", &Version::new(2, 7, 0)),
        "@agentclientprotocol/codex-acp",
    );
    fs::create_dir_all(package.join("dist")).expect("folders");
    fs::write(package.join("dist/index.js"), "").expect("a script");
    let current = |version: &str| {
        let manifest = format!(
            r#"{{"name":"@agentclientprotocol/codex-acp","version":"{version}","bin":{{"codex-acp":"dist/index.js"}}}}"#
        );
        fs::write(package.join("package.json"), manifest).expect("a manifest");
        installed(dir.path(), codex).expect("installed").current
    };

    assert!(!current("2.5.0"));
    assert!(current("2.7.0"));
    assert!(current("3.0.1"));
}

/// A whole fake codex adapter at `version` under the adapters' folder `root`;
/// its folder.
fn fake_codex(root: &Path, version: &str) -> PathBuf {
    let codex = crate::known::known("codex").expect("codex");
    let prefix = prefix(
        root,
        codex.name,
        &Version::parse(version).expect("a version"),
    );
    let package = package_dir(&prefix, "@agentclientprotocol/codex-acp");
    fs::create_dir_all(package.join("dist")).expect("folders");
    fs::write(package.join("dist/index.js"), "").expect("a script");
    let manifest = format!(
        r#"{{"name":"@agentclientprotocol/codex-acp","version":"{version}","bin":{{"codex-acp":"dist/index.js"}}}}"#
    );
    fs::write(package.join("package.json"), manifest).expect("a manifest");
    prefix
}

fn fake_node(root: &Path) {
    let node = node_program(&node_root(root), env::consts::OS);
    fs::create_dir_all(node.parent().expect("a folder")).expect("folders");
    fs::write(&node, "").expect("node");
}

#[test]
fn the_newest_whole_version_folder_is_the_one_installed() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let codex = crate::known::known("codex").expect("codex");
    let root = root(dir.path());
    fake_node(&root);
    fake_codex(&root, "2.7.0");
    let newest = fake_codex(&root, "2.10.0");
    fs::create_dir_all(prefix(&root, "codex", &Version::new(9, 0, 0))).expect("an empty folder");

    let found = installed(dir.path(), codex).expect("installed");

    assert_eq!(found.version, Some(Version::new(2, 10, 0)));
    assert!(
        found.script.starts_with(&newest),
        "an empty folder is not whole"
    );
}

#[test]
fn a_flat_install_is_used_only_while_no_version_folder_exists() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let codex = crate::known::known("codex").expect("codex");
    let root = root(dir.path());
    fake_node(&root);
    let flat = fake_codex(&root, "2.7.0");
    let agent = agent_dir(&root, "codex");
    fs::rename(flat.join("node_modules"), agent.join("node_modules")).expect("the old layout");
    fs::remove_dir_all(&flat).expect("no version folder");

    let old = installed(dir.path(), codex).expect("the flat install");
    assert!(old.script.starts_with(agent.join("node_modules")));

    let version = fake_codex(&root, "2.8.0");
    let found = installed(dir.path(), codex).expect("installed");
    assert!(found.script.starts_with(&version));
}
