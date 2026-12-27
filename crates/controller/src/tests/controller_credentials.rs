use super::*;
use beep_proto::ApiKey;
use std::time::UNIX_EPOCH;

fn credential(id: &str, service: Service, account: Option<&str>) -> Credential {
    Credential {
        id: id.to_owned(),
        service,
        last4: "a1b2".to_owned(),
        account: account.map(str::to_owned),
        env_var: String::new(),
        to_machines: true,
        created_at: UNIX_EPOCH,
        unreadable: false,
    }
}

#[test]
fn lists_every_github_account_and_no_secret() {
    let github = [GitHubAccount {
        id: "github-1".to_owned(),
        login: "octo".to_owned(),
        orgs: Vec::new(),
        default: true,
        last4: "zzzz".to_owned(),
        created_at: UNIX_EPOCH,
        unreadable: false,
    }];
    let url = "https://git.example.com/".parse().expect("url");
    let saved = [
        credential("github-1", Service::GitHub, Some("octo")),
        credential("forgejo-1", Service::Forgejo { url }, None),
        credential(
            "api-1",
            Service::ApiKey {
                provider: ApiKey::Mistral,
            },
            None,
        ),
    ];

    let rows = rows(&github, &saved);

    let shown: Vec<_> = rows
        .iter()
        .map(|row| (row.name.as_str(), row.account.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            ("GitHub", "@octo"),
            ("git.example.com", ""),
            (ApiKey::Mistral.human_readable_name(), "…a1b2"),
        ]
    );
}
