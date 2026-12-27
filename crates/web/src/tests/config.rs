use super::*;

fn config(url: Option<&str>, allow_http: bool) -> Config {
    Config {
        listen: "127.0.0.1:0".parse().expect("an address"),
        data: PathBuf::new(),
        url: url.map(|url| PublicUrl::parse(url).expect("a URL")),
        allow_http,
        name: NAME.into(),
        assets: PathBuf::new(),
        projects: None,
        limits: Limits::default(),
    }
}

fn origin(config: &Config, host: &str) -> Option<(String, bool)> {
    config.site(host).map(|site| (site.origin, site.secure))
}

#[test]
fn a_host_decides_the_origin_and_the_cookie() {
    let public = config(Some("https://beep.example.com"), false);
    let secure = Some(("https://beep.example.com".into(), true));

    assert_eq!(origin(&public, "beep.example.com"), secure);
    assert_eq!(origin(&public, "BEEP.example.com:443"), secure);
    assert_eq!(origin(&public, "beep.example.com:8443"), None);
    assert_eq!(origin(&public, "evil.example.com"), None);
    assert_eq!(origin(&public, "beep.example.com@evil.example.com"), None);
    assert_eq!(
        origin(&public, "localhost:47130"),
        Some(("http://localhost:47130".into(), false))
    );
    assert_eq!(
        origin(&public, "[::1]:47130"),
        Some(("http://[::1]:47130".into(), false))
    );
    assert!(public.is_public());
    assert!(!config(Some("http://127.0.0.1:47130"), false).is_public());
}

#[test]
fn plain_http_to_another_host_is_asked_for() {
    assert_eq!(origin(&config(None, false), "nas.example"), None);
    assert_eq!(
        origin(&config(None, true), "nas.example:47130"),
        Some(("http://nas.example:47130".into(), false))
    );
    assert!(config(Some("http://nas.example"), false).check().is_err());
    assert!(config(Some("http://nas.example"), true).check().is_ok());
}

#[test]
fn a_build_with_no_source_tree_needs_the_pages_named() {
    assert!(assets(None, None).is_err());
    assert_eq!(
        assets(Some("/srv/pages".into()), None).expect("named"),
        PathBuf::from("/srv/pages")
    );
    assert_eq!(
        assets(None, Some("/srv/source".into())).expect("source"),
        PathBuf::from("/srv/source")
    );
}
