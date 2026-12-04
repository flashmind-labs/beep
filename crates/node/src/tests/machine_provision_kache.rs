use super::*;

const BIN: &str = "/srv/node/bin";
const KACHE: &str = "/srv/node/bin/kache";

fn run(text: Option<&str>, other: Option<&str>) -> Option<String> {
    edit(text, other, Path::new(KACHE), Path::new(BIN))
}

#[test]
fn wrapper_is_added_and_the_rest_of_the_config_stays() {
    let wrapper = format!("rustc-wrapper = \"{KACHE}\"");
    let empty = run(None, None).unwrap();
    assert!(empty.contains("[build]") && empty.contains(&wrapper));

    let existing = "# mine\n[build]\njobs = 2 # cores\n\n[net]\nretry = 5\n";
    let edited = run(Some(existing), None).unwrap();
    assert!(edited.contains("# mine\n[build]\njobs = 2 # cores\n"));
    assert!(edited.contains("[net]\nretry = 5\n") && edited.contains(&wrapper));
    // Nothing more to write once it is set.
    assert_eq!(run(Some(&edited), None), None);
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
        assert_eq!(run(Some(text), None), None, "{text}");
        assert_eq!(run(None, Some(text)), None, "{text}");
    }
}

#[test]
fn a_wrapper_in_beeps_bin_is_updated() {
    let edited = run(
        Some("[build]\nrustc-wrapper = '/srv/node/bin/old-kache'\n"),
        None,
    )
    .unwrap();
    assert!(edited.contains(KACHE) && !edited.contains("old-kache"));
}
