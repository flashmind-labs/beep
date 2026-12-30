use super::*;
use beep_proto::{SecretText, node::EnvSecret};

#[tokio::test]
async fn forgetting_removes_the_tokens_from_disk() {
    let _env = spawn_env::TEST_LOCK.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let teacli = dir.path().join("bin/teacli");
    fs::create_dir_all(teacli.parent().unwrap()).unwrap();
    fs::write(&teacli, "#!/bin/sh\n").unwrap();
    crate::fs::fsat::set_mode(&teacli, 0o755).unwrap();
    let provision = Provision::new(dir.path());
    provision
        .apply(MachineCredentials {
            env: vec![EnvSecret {
                name: "BEEP_TEST_FORGET".into(),
                value: SecretText::new("key"),
            }],
            forgejo: vec![ForgejoLogin {
                url: "https://git.example.com".into(),
                token: SecretText::new("token"),
            }],
            agents: Vec::new(),
        })
        .await;
    let config = teacli::config_path(dir.path()).unwrap();
    assert!(config.exists());
    assert!(!dir.path().join("shims").exists());
    provision.forget().await;
    assert!(!config.exists());
    assert!(!dir.path().join("shims").exists());
    let mut command = tokio::process::Command::new("sh");
    command.args(["-c", "printf %s \"$BEEP_TEST_FORGET\""]);
    spawn_env::apply(&mut command, spawn_env::Scope::Shell);
    let out = command.output().await.unwrap();
    assert!(out.stdout.is_empty());
}
