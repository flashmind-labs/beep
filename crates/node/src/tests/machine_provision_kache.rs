use super::*;

const PARENT: &str = "/srv/data/beep/kache";
const KACHE: &str = "/srv/data/beep/kache/2.6.1/kache";

/// `written` is the path in the marker, `None` before Beep wrote one.
fn run(text: Option<&str>, other: Option<&str>, written: Option<&str>) -> Option<String> {
    let owned = Owned {
        parent: Path::new(PARENT),
        written,
    };
    edit(text, other, Path::new(KACHE), &owned)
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
        assert_eq!(run(Some(text), None, None), None, "{text}");
        assert_eq!(run(None, Some(text), None), None, "{text}");
    }
}
