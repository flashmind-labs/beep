use super::*;
use beep_proto::team::TeamRepo;
use std::time::SystemTime;

fn repo() -> TeamRepo {
    "github.com/org/web".parse().expect("a repo")
}

#[test]
fn matches_online_found_checkout() {
    let found = [FoundProject {
        project: "org/web".to_owned(),
        remote: "git@github.com:Org/Web.git".to_owned(),
        places: vec![
            FoundPlace {
                machine_id: "offline-box".to_owned(),
                machine_name: "offline-box".to_owned(),
                folder: "/srv/offline/web".to_owned(),
            },
            FoundPlace {
                machine_id: "build-box".to_owned(),
                machine_name: "build-box".to_owned(),
                folder: "/srv/org/web".to_owned(),
            },
        ],
        agents: Vec::new(),
        last_activity: SystemTime::UNIX_EPOCH,
    }];
    let online = ["build-box".to_owned()];

    let matched = find_matching_place(&found, &repo(), &online, None).expect("matches online");
    assert_eq!(matched.0, "git@github.com:Org/Web.git");
    assert_eq!(matched.1.machine_id, "build-box");
    assert_eq!(matched.1.folder, "/srv/org/web");

    assert!(find_matching_place(&found, &repo(), &online, Some("other-box")).is_none());
    assert!(find_matching_place(&found, &repo(), &[], None).is_none());
}
