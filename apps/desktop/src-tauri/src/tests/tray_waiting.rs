use super::*;
use beep_app::targets::CenterTarget;

#[test]
fn the_list_says_when_it_changed() {
    let list = WaitingList::default();
    let one = vec![WaitingRow {
        id: "wait:agent:m1:s1:1".into(),
        label: "Run cargo test".into(),
        target: CenterTarget::Home,
    }];
    assert!(list.set(one.clone()));
    assert!(!list.set(one));
    assert!(list.target("wait:agent:m1:s1:1").is_some());
    assert!(list.target("wait:agent:m1:s1:2").is_none());
    assert!(list.set(Vec::new()));
}
