use super::*;
use std::{path::Path, process::Command};

#[test]
fn the_token_stays_out_of_the_url_and_command_lines() {
    let token = SecretString::from("tok_abc'123");
    let script = script(&Job {
        url: "https://git.example.com/o/r.git",
        folder: "/w/projects/o/r",
        token: Some(&token),
        github: false,
        fork: None,
    });
    let text = script.expose_secret();
    assert!(text.contains(&format!(
        "BEEP_GIT_TOKEN={} git -c credential.helper= -c",
        quote("tok_abc'123")
    )));
    assert!(text.contains(&format!("u={}", quote("https://git.example.com/o/r.git"))));
    assert!(text.contains(&format!("t={}", quote("/w/projects/o/.r.importing"))));
}

/// Runs the script against real git as a node's shell does: `exec 2>&1`, then `eval`.
fn run(script: &SecretString, home: &Path) -> (String, Option<i32>) {
    let out = Command::new("bash")
        .arg("-c")
        .arg("exec 2>&1; eval \"$BEEP_SCRIPT\" < /dev/null")
        .env("BEEP_SCRIPT", script.expose_secret())
        .env("HOME", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GH_TOKEN")
        .output()
        .expect("bash runs");
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        out.status.code(),
    )
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", dir)
        .output()
        .expect("git runs")
        .status
        .success();
    assert!(ok, "git {args:?}");
}

#[test]
fn clones_then_reuses_and_refuses_other_files() {
    if Command::new("git").arg("--version").output().is_err() {
        eprintln!("skipped: no git");
        return;
    }

    let root = tempfile::tempdir().unwrap();
    let src = root.path().join("src");
    std::fs::create_dir(&src).unwrap();
    git(&src, &["init", "-q", "-b", "main"]);
    git(
        &src,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "first",
        ],
    );
    let url = format!("file://{}", src.display());
    let folder = root.path().join("ws/projects/org/repo");
    let folder_text = folder.to_string_lossy().into_owned();
    let job = Job {
        url: &url,
        folder: &folder_text,
        token: None,
        github: true,
        fork: None,
    };
    let (out, code) = run(&script(&job), root.path());
    assert_eq!(outcome(&out, code, false), Outcome::Cloned, "{out}");
    assert!(folder.join(".git").is_dir());
    assert!(!root.path().join("ws/projects/org/.repo.importing").exists());

    let (out, code) = run(&script(&job), root.path());
    assert_eq!(outcome(&out, code, false), Outcome::Existing(url.clone()));

    let other = root.path().join("ws/projects/org/other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("notes.txt"), "mine").unwrap();
    let other_text = other.to_string_lossy().into_owned();
    let job = Job {
        folder: &other_text,
        ..job
    };
    let (out, code) = run(&script(&job), root.path());
    assert_eq!(outcome(&out, code, false), Outcome::Occupied);

    let missing = format!("file://{}/nope", root.path().display());
    let gone = root.path().join("ws/projects/org/gone");
    let gone_text = gone.to_string_lossy().into_owned();
    let job = Job {
        url: &missing,
        folder: &gone_text,
        ..job
    };
    let (out, code) = run(&script(&job), root.path());
    let Outcome::Failed(said) = outcome(&out, code, false) else {
        panic!("a missing repository fails: {out}");
    };
    assert!(
        said.contains("does not appear to be a git repository"),
        "{said}"
    );
    assert!(!gone.exists());
    assert!(!root.path().join("ws/projects/org/.gone.importing").exists());
}
