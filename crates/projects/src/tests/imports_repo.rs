use super::*;

fn forge() -> Vec<ForgejoUrl> {
    vec![
        "https://git.example.com".parse().unwrap(),
        "https://code.example.org/forge".parse().unwrap(),
    ]
}

fn parse(input: &str) -> Result<RepoRef, ImportError> {
    RepoRef::parse(input, &forge())
}

#[test]
fn fetch_remotes_resolve_to_web_urls_without_credentials() {
    let source = |remote| RepoRef::from_remote(remote, &forge()).map(|repo| repo.web_url());
    assert_eq!(
        source("ssh://git@git.example.com:2222/team/app.git").unwrap(),
        "https://git.example.com/team/app"
    );
    assert_eq!(
        source("git@new.example.org:team/app.git").unwrap(),
        "https://new.example.org/team/app"
    );
    assert_eq!(
        source("https://user:token@code.example.org/forge/team/app.git?token=secret").unwrap(),
        "https://code.example.org/forge/team/app"
    );
    assert!(source("team/app").is_err());
    assert!(source("../team/app").is_err());
    assert!(source("file:///team/app").is_err());
}

#[test]
fn unknown_hosts_and_bad_names_are_refused() {
    assert_eq!(
        parse("https://gitlab.com/team/app"),
        Err(ImportError::UnknownHost("gitlab.com".into()))
    );
    // Another port on a saved server's host is another server.
    assert_eq!(
        parse("https://git.example.com:8443/team/app"),
        Err(ImportError::UnknownHost("git.example.com".into()))
    );
    assert!(parse("ssh://git@git.example.com:2222/team/app.git").is_ok());
    for bad in [
        "",
        "iroh",
        "a/b/c",
        "org/..",
        "org/-rm",
        "org/re po",
        "org/x'y",
        "https://github.com/onlyorg",
        "ftp://github.com/a/b",
    ] {
        assert_eq!(parse(bad), Err(ImportError::Malformed), "{bad}");
    }
}
