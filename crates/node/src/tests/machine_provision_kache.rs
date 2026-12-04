use super::*;

const PARENT: &str = "/srv/data/beep/kache";
const KACHE: &str = "/srv/data/beep/kache/2.5.0/kache";

fn run(text: Option<&str>, other: Option<&str>, marked: bool) -> Option<String> {
    edit(text, other, Path::new(KACHE), Path::new(PARENT), marked)
}

#[test]
fn wrapper_is_added_and_the_rest_of_the_config_stays() {
    let wrapper = format!("rustc-wrapper = \"{KACHE}\"");
    let empty = run(None, None, false).unwrap();
    assert!(empty.contains("[build]") && empty.contains(&wrapper));

    let existing = "# mine\n[build]\njobs = 2 # cores\n\n[net]\nretry = 5\n";
    let edited = run(Some(existing), None, false).unwrap();
    assert!(edited.contains("# mine\n[build]\njobs = 2 # cores\n"));
    assert!(edited.contains("[net]\nretry = 5\n") && edited.contains(&wrapper));
    // Nothing more to write once it is set.
    assert_eq!(run(Some(&edited), None, true), None);
}

#[test]
fn a_wrapper_the_user_chose_is_left_alone() {
    for text in [
        "[build]\nrustc-wrapper = '/usr/bin/sccache'\n",
        "[env]\nRUSTC_WRAPPER = 'other'\n",
        "[env]\nCARGO_BUILD_RUSTC_WRAPPER = 'other'\n",
        "include = 'more.toml'\n",
        "[invalid",
    ] {
        assert_eq!(run(Some(text), None, false), None, "{text}");
        assert_eq!(run(None, Some(text), false), None, "{text}");
    }
}

#[test]
fn a_wrapper_in_beeps_kache_folder_is_updated() {
    let edited = run(
        Some("[build]\nrustc-wrapper = '/srv/data/beep/kache/2.4.0/kache'\n"),
        None,
        true,
    )
    .unwrap();
    assert!(edited.contains(KACHE) && !edited.contains("2.4.0"));
}

#[test]
fn a_line_the_user_deleted_is_not_written_again() {
    assert_eq!(run(Some("[build]\njobs = 2\n"), None, true), None);
    assert_eq!(run(None, None, true), None);
}

#[test]
fn a_kache_folder_is_complete_with_both_programs() {
    let dir = tempfile::tempdir().unwrap();
    assert!(!complete(dir.path()));
    fs::write(program(dir.path()), "").unwrap();
    assert!(!complete(dir.path()));
    let engine = format!("kache-engine{}", env::consts::EXE_SUFFIX);
    fs::write(dir.path().join(engine), "").unwrap();
    assert!(complete(dir.path()));
}
