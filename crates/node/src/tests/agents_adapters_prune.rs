use super::*;
use crate::agents::adapters::layout::{agent_dir, prefix};
use semver::Version;
use std::{
    fs,
    path::{Path, PathBuf},
};

fn fake_codex(root: &Path, version: &str) -> PathBuf {
    let prefix = prefix(root, "codex", &Version::parse(version).expect("a version"));
    let package = prefix.join("node_modules/@agentclientprotocol/codex-acp");
    fs::create_dir_all(package.join("dist")).expect("folders");
    fs::write(package.join("dist/index.js"), "").expect("a script");
    let manifest = format!(
        r#"{{"name":"@agentclientprotocol/codex-acp","version":"{version}","bin":{{"codex-acp":"dist/index.js"}}}}"#
    );
    fs::write(package.join("package.json"), manifest).expect("a manifest");
    prefix
}

#[test]
fn only_the_newest_version_stays_and_the_flat_install_goes() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let root = dir.path().join("agent-adapters");
    let old = fake_codex(&root, "2.6.0");
    let newest = fake_codex(&root, "2.8.0");
    let agent = agent_dir(&root, "codex");
    fs::create_dir_all(agent.join("node_modules/x")).expect("the old layout");
    fs::write(agent.join("package.json"), "{}").expect("the old manifest");

    prune(&root);

    assert!(!old.exists());
    assert!(!agent.join("node_modules").exists());
    assert!(!agent.join("package.json").exists());
    assert!(newest.exists());
}

#[test]
fn the_flat_install_stays_while_there_is_no_version_folder() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let root = dir.path().join("agent-adapters");
    let flat = agent_dir(&root, "codex").join("node_modules/x");
    fs::create_dir_all(&flat).expect("the old layout");

    prune(&root);

    assert!(flat.exists());
}
