use super::*;

#[test]
fn advertisements_exclude_private_names_and_duplicate_branches() {
    let commit = Oid::from([1; 32]);
    for name in [
        "refs/stash",
        "refs/beep-recovery/saved",
        "refs/remotes/peer/main",
    ] {
        assert!(
            BranchTip::validate(&[BranchTip {
                name: name.into(),
                commit
            }])
            .is_err()
        );
    }
    let main = BranchTip {
        name: "refs/heads/main".into(),
        commit,
    };
    assert!(BranchTip::validate(&[main.clone(), main]).is_err());
}
