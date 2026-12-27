use super::*;

const STATUS_TWO: &str = "github.com
  \u{2713} Logged in to github.com account octo-one (keyring)
  - Active account: false
  - Git operations protocol: https
  - Token: gho_************************************
  - Token scopes: 'gist', 'read:org', 'repo', 'workflow'

  \u{2713} Logged in to github.com account octo-two (keyring)
  - Active account: true
  - Git operations protocol: https
  - Token: gho_************************************
  - Token scopes: 'gist', 'read:org', 'repo'

  X Failed to log in to github.com account octo-three (keyring)
  - Active account: false
  - The token in keyring is invalid.
";

#[test]
fn gh_status_lists_each_account_and_the_active_one() {
    assert_eq!(
        parse_gh_status(STATUS_TWO),
        [
            GhAccount {
                login: "octo-one".into(),
                active: false
            },
            GhAccount {
                login: "octo-two".into(),
                active: true
            },
        ]
    );
}

#[test]
fn servers_match_by_scheme_host_and_port() {
    assert!(same_server(
        "https://git.example.com",
        "https://git.example.com/"
    ));
    assert!(same_server(
        "https://Git.Example.com:443",
        "https://git.example.com"
    ));
    assert!(!same_server(
        "http://git.example.com",
        "https://git.example.com"
    ));
    assert!(!same_server(
        "https://git.example.com:3000",
        "https://git.example.com"
    ));
    assert!(!same_server("git.example.com", "git.example.com"));
}

#[test]
fn the_bar_never_gets_the_token() {
    let login = Login::SignedIn {
        token: SecretText::new("gho_secret"),
        account: Some("you".into()),
    };
    let json = serde_json::to_string(&LoginView::from(&login)).expect("serializes");
    assert_eq!(json, r#"{"state":"signed_in","account":"you"}"#);
    assert!(!json.contains("gho_secret"));
}
