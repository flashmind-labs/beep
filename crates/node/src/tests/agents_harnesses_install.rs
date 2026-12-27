use super::*;

#[test]
fn a_pinned_install_names_exactly_one_release() {
    let step = pinned("@openai/codex", "0.166.3").unwrap();

    assert_eq!(step.args, ["install", "-g", "@openai/codex@0.166.3"]);
    assert!(pinned("codex", "1.0.0 && rm x").is_err());
    assert!(pinned("codex", "").is_err());
}
