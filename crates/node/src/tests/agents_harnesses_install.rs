use super::*;

#[test]
fn a_pinned_install_names_exactly_one_release() {
    let step = pinned("@openai/codex", "0.166.3").unwrap();

    assert_eq!(step.args, ["install", "-g", "@openai/codex@0.166.3"]);
    assert!(pinned("codex", "1.0.0 && rm x").is_err());
    assert!(pinned("codex", "").is_err());
}

#[test]
fn omp_installs_with_standalone_script_and_updates_itself() {
    let npm = Npm {
        found: true,
        global: None,
    };
    let missing = plan(
        &Target {
            agent: "omp",
            cli: None,
            npm_adapter: None,
        },
        &npm,
    );
    assert_eq!(missing.len(), 1);
    assert_ne!(missing[0].program, "npm");
    assert!(
        missing[0]
            .args
            .iter()
            .any(|arg| arg.contains("omp.sh/install"))
    );

    let installed = plan(
        &Target {
            agent: "omp",
            cli: Some(Path::new("/usr/local/bin/omp")),
            npm_adapter: None,
        },
        &npm,
    );
    assert_eq!(
        installed,
        vec![Step::new("/usr/local/bin/omp", &["update"])]
    );
}
