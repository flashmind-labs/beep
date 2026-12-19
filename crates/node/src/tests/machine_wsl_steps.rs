use super::*;

fn strings(args: &[OsString]) -> Vec<String> {
    args.iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn a_failure_keeps_its_last_lines() {
    assert_eq!(reason("one\n\ntwo\nthree\nfour\n"), "two three four");
    assert_eq!(reason("\n"), "wsl.exe failed and said nothing");
}

#[cfg(unix)]
#[test]
fn the_probe_script_runs_in_sh() {
    use std::os::unix::fs::PermissionsExt;

    let home = tempfile::tempdir().expect("a home");
    let bin = home.path().join(".local/bin");
    let nvm = home.path().join(".nvm/versions/node/v22.1.0/bin");
    std::fs::create_dir_all(&nvm).expect("nvm");
    std::fs::create_dir_all(&bin).expect("bin");
    let scripts = [("claude", "#!/bin/sh\n")];

    let codex = nvm.join("codex");
    std::fs::write(&codex, "#!/bin/sh\n").expect("written");
    std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).expect("mode");

    for (name, text) in scripts {
        let path = bin.join(name);
        std::fs::write(&path, text).expect("written");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("mode");
    }

    let out = std::process::Command::new("/bin/sh")
        .arg("-c")
        // Keep installed system agents out of the fake distribution.
        .arg(probe_script().replace(&SYSTEM_BINS.join(":"), "$HOME/bin"))
        .env_clear()
        .env("HOME", home.path())
        .env("PATH", home.path().join("bin"))
        .output()
        .expect("sh runs");
    assert!(out.status.success());
    let found = distro::found(&String::from_utf8_lossy(&out.stdout));
    let names: Vec<&str> = found
        .agents
        .iter()
        .map(|agent| agent.name.as_str())
        .collect();
    assert_eq!(names, ["claude", "codex"]);
}

#[test]
fn wslenv_adds_each_name_once() {
    assert_eq!(
        joined_wslenv(
            Some("USERPROFILE/p:GH_TOKEN"),
            ["GH_TOKEN", "BEEP_MCP_TOKEN"].into_iter()
        ),
        "USERPROFILE/p:GH_TOKEN:BEEP_MCP_TOKEN"
    );
    assert_eq!(joined_wslenv(None, ["A"].into_iter()), "A");
}
