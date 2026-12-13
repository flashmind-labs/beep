use super::*;
use std::fs;

#[test]
fn has_native_build_detects_markers_and_stops_at_git_root() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();

    assert!(!has_native_build(root));

    // A Cargo.toml above a nested git repository does not bleed into it.
    fs::write(root.join("Cargo.toml"), "[package]\n").unwrap();
    let nested = root.join("nested");
    fs::create_dir_all(nested.join(".git")).unwrap();
    let sub = nested.join("src");
    fs::create_dir_all(&sub).unwrap();
    assert!(!has_native_build(&sub));

    // A marker inside the checkout is found from nested subdirectories.
    fs::write(nested.join("CMakeLists.txt"), "").unwrap();
    assert!(has_native_build(&sub));
}

#[test]
fn environment_names_the_running_harness_when_known() {
    let with_harness = environment_on(
        &Context {
            harness: Some("flsh".into()),
            machine: Some("build-box".into()),
            project: Some("app".into()),
            manages: false,
            multi_machine: false,
            rust_or_c: false,
        },
        "linux",
    );
    assert!(
        with_harness.contains("while you run under `flsh` on `build-box` (linux) in project `app`"),
        "{with_harness}"
    );
    assert!(
        with_harness.contains("omit `harness` and `model` to reuse yours unless asked otherwise"),
        "{with_harness}"
    );

    let without_harness = environment_on(&Context::default(), "linux");
    assert!(
        without_harness.contains("while you run on this machine (linux)"),
        "{without_harness}"
    );
}

#[test]
fn assistant_in_a_project_folder_manages_the_project() {
    assert_eq!(assistant(&Context::default()), None);

    // A session inside the project without manages is no manager.
    let inside = assistant(&Context {
        project: Some("app".into()),
        ..Context::default()
    });
    assert_eq!(inside, None);

    let managed = assistant(&Context {
        project: Some("app".into()),
        manages: true,
        ..Context::default()
    })
    .expect("project manager gets a brief");
    assert!(managed.starts_with("## Project manager"), "{managed}");
    assert!(managed.contains("You manage project `app`"), "{managed}");
    assert!(managed.contains("`start_agent`"), "{managed}");
    assert!(managed.contains("its own `worktree`"), "{managed}");
    assert!(managed.contains("share a `cwd` only"), "{managed}");
}
