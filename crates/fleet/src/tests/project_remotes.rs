use super::*;

#[test]
fn normalize_remote_url_accepts_git_urls_and_shorthand() {
    let forgejo: Vec<beep_projects::model::ForgejoUrl> =
        vec!["https://forge.example.com".parse().unwrap()];
    assert_eq!(
        normalize_remote_url("https://github.com/org/repo.git", &forgejo).unwrap(),
        "https://github.com/org/repo.git"
    );
    assert_eq!(
        normalize_remote_url("git@github.com:org/repo.git", &forgejo).unwrap(),
        "git@github.com:org/repo.git"
    );
    assert_eq!(
        normalize_remote_url("ssh://git@forge.example.com:2222/org/repo.git", &forgejo).unwrap(),
        "ssh://git@forge.example.com:2222/org/repo.git"
    );
    assert_eq!(
        normalize_remote_url("org/repo", &forgejo).unwrap(),
        "https://github.com/org/repo.git"
    );
    assert!(normalize_remote_url("", &forgejo).is_err());
    assert!(normalize_remote_url("https://github.com/org/repo with space", &forgejo).is_err());
    assert!(normalize_remote_url("not a url", &forgejo).is_err());
}

#[test]
fn aggregate_remotes_orders_origin_first_and_flags_conflicts() {
    let a = iroh::SecretKey::generate().public();
    let b = iroh::SecretKey::generate().public();
    let scanned = vec![
        MachineRemotes {
            id: a,
            name: "box-a".into(),
            folder: "/srv/app".into(),
            online: true,
            remotes: vec![
                ("upstream".into(), "https://github.com/org/app.git".into()),
                (
                    "origin".into(),
                    "https://forge.example.com/me/app.git".into(),
                ),
            ],
        },
        MachineRemotes {
            id: b,
            name: "box-b".into(),
            folder: "/srv/app".into(),
            online: true,
            remotes: vec![
                ("origin".into(), "git@forge.example.com:me/app.git".into()),
                ("upstream".into(), "https://github.com/other/app.git".into()),
            ],
        },
    ];
    let rows = aggregate_remotes(&scanned, "https://forge.example.com/me/app");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].name, "origin");
    assert!(rows[0].conflicts.is_empty());
    assert_eq!(rows[0].machines, vec!["box-a", "box-b"]);
    assert_eq!(rows[1].name, "upstream");
    assert_eq!(rows[1].conflicts.len(), 1);
    assert_eq!(rows[1].conflicts[0].machine, "box-b");
}
