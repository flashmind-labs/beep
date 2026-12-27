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
fn plain_http_to_another_host_is_asked_for() {
    assert_eq!(origin(&config(None, false), "nas.example"), None);
    assert_eq!(
        origin(&config(None, true), "nas.example:47130"),
        Some(("http://nas.example:47130".into(), false))
    );
    assert!(config(Some("http://nas.example"), false).check().is_err());
    assert!(config(Some("http://nas.example"), true).check().is_ok());
}
