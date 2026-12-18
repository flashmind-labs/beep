use super::*;
use crate::{
    credentials::GitHubLogin,
    repo_watch::test_host::{Reply, TestHost},
};
use secrecy::SecretString;
use std::time::{Duration, UNIX_EPOCH};
use tokio::sync::Semaphore;

fn at(seconds: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(seconds)
}

fn test_hosts() -> (Client, Arc<Semaphore>) {
    (
        beep_proto::https::client().build().expect("a client"),
        Arc::new(Semaphore::new(4)),
    )
}

fn github_account(login: &str, token: &str, default: bool) -> Opened {
    Opened {
        service: Service::GitHub,
        secret: SecretString::from(token.to_owned()),
        github: Some(GitHubLogin {
            login: login.to_owned(),
            orgs: Vec::new(),
            default,
        }),
    }
}

fn forgejo_credential(server: ForgejoUrl) -> Opened {
    Opened {
        service: Service::Forgejo { url: server },
        secret: SecretString::from("forgejo-token".to_owned()),
        github: None,
    }
}

/// A shell whose command always fails with `why`.
struct Broken(&'static str);

#[async_trait::async_trait]
impl Shell for Broken {
    async fn run(&self, _: &str, _: Duration) -> Result<crate::ShellOutput> {
        Err(anyhow!(self.0))
    }
}

#[tokio::test]
async fn a_list_no_machine_could_read_says_why_for_each() {
    let shells: Vec<Arc<dyn Shell>> = vec![
        Arc::new(Broken("gh is not signed in")),
        Arc::new(Broken("gh is not installed")),
    ];
    let http = test_hosts();
    let hosts = read_hosts(HostSources {
        hosts: &http,
        credentials: &[],
        github_api: None,
        gh: &shells,
        tea: &[],
    })
    .await;
    let said = hosts[0].error.clone().expect("both machines fail");
    assert!(
        said.contains("not signed in") && said.contains("not installed"),
        "{said}"
    );
}

#[tokio::test]
async fn github_reads_all_saved_accounts_deduplicates_and_follows_pages() {
    let first_path = format!("/{GH_REPOS_QUERY}");
    let api = TestHost::start(move |seen| {
        let auth = seen.header("authorization");
        match (auth.as_deref(), seen.path.as_str()) {
            (Some("token work-tok"), path) if path == first_path => {
                let host = seen.header("host").expect("host header");
                Reply::ok(
                    r#"[
                        {"full_name": "work/app", "archived": false, "updated_at": "2026-01-01T00:00:30Z"},
                        {"full_name": "shared/lib", "archived": false, "updated_at": "2026-01-01T00:00:10Z"},
                        {"full_name": "work/old", "archived": true, "updated_at": "2026-01-01T00:00:40Z"}
                    ]"#,
                )
                .with("Link", &format!("<http://{host}/user/repos?page=2>; rel=\"next\""))
            }
            (Some("token work-tok"), "/user/repos?page=2") => Reply::ok(
                r#"[{"full_name": "work/cli", "archived": false, "updated_at": "2026-01-01T00:00:05Z"}]"#,
            ),
            (Some("token personal-tok"), path) if path == first_path => Reply::ok(
                r#"[
                    {"full_name": "personal/tool", "archived": false, "updated_at": "2026-01-01T00:00:25Z"},
                    {"full_name": "Shared/Lib", "archived": false, "updated_at": "2026-01-01T00:00:20Z"}
                ]"#,
            ),
            _ => Reply::status("401 Unauthorized"),
        }
    })
    .await;

    let http = test_hosts();
    let credentials = vec![
        github_account("work", "work-tok", true),
        github_account("personal", "personal-tok", false),
    ];
    let gh: Vec<Arc<dyn Shell>> = vec![Arc::new(Broken("gh must not run when tokens are saved"))];
    let hosts = read_hosts(HostSources {
        hosts: &http,
        credentials: &credentials,
        github_api: Some(&api.base),
        gh: &gh,
        tea: &[],
    })
    .await;

    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0].host, GITHUB);
    assert_eq!(hosts[0].error, None);
    let names: Vec<&str> = hosts[0].repos.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        vec!["work/app", "personal/tool", "Shared/Lib", "work/cli"]
    );
    assert_eq!(hosts[0].repos[2].updated_at, at(1_767_225_620));
}

#[tokio::test]
async fn github_keeps_working_accounts_when_one_fails_and_errors_when_all_fail() {
    let first_path = format!("/{GH_REPOS_QUERY}");
    let api = TestHost::start(move |seen| {
        match (seen.header("authorization").as_deref(), seen.path.as_str()) {
            (Some("token good-tok"), path) if path == first_path => Reply::ok(
                r#"[{"full_name": "personal/tool", "archived": false, "updated_at": "2026-01-01T00:00:10Z"}]"#,
            ),
            _ => Reply::status("401 Unauthorized"),
        }
    })
    .await;

    let http = test_hosts();
    let partial = vec![
        github_account("work", "bad-tok", true),
        github_account("personal", "good-tok", false),
    ];
    let hosts = read_hosts(HostSources {
        hosts: &http,
        credentials: &partial,
        github_api: Some(&api.base),
        gh: &[],
        tea: &[],
    })
    .await;
    assert_eq!(hosts[0].error, None);
    assert_eq!(hosts[0].repos.len(), 1);
    assert_eq!(hosts[0].repos[0].name, "personal/tool");

    let all_bad = vec![
        github_account("work", "bad-tok", true),
        github_account("personal", "also-bad", false),
    ];
    let hosts = read_hosts(HostSources {
        hosts: &http,
        credentials: &all_bad,
        github_api: Some(&api.base),
        gh: &[],
        tea: &[],
    })
    .await;
    assert!(hosts[0].repos.is_empty());
    let err = hosts[0].error.as_deref().expect("all accounts failed");
    assert!(err.contains("refused the token"), "{err}");
}

/// A machine whose teacli is set up for the servers in `config`, and lists one repository
/// for any of them. What it ran is kept.
struct Tea {
    config: &'static str,
    ran: std::sync::Mutex<Vec<String>>,
}

impl Tea {
    fn new(config: &'static str) -> Arc<Self> {
        Arc::new(Self {
            config,
            ran: Default::default(),
        })
    }

    fn ran(&self) -> Vec<String> {
        self.ran.lock().expect("not poisoned").clone()
    }
}

#[async_trait::async_trait]
impl Shell for Tea {
    async fn run(&self, script: &str, _: Duration) -> Result<crate::ShellOutput> {
        self.ran
            .lock()
            .expect("not poisoned")
            .push(script.to_owned());
        let listed = "    \"full_name\": \"team/infra\",\n    \"archived\": false,\n    \"updated_at\": \"2026-01-01T00:00:00Z\",";
        Ok(crate::ShellOutput::exited(
            0,
            if script == TEA_SERVERS {
                self.config
            } else {
                listed
            },
        ))
    }
}

#[tokio::test]
async fn a_forgejo_list_runs_only_where_teacli_has_that_server_by_its_name() {
    let other = Tea::new(r#"[{"name":"work","url":"https://git.other.example","default":true}]"#);
    let has = Tea::new(r#"[{"name":"home","url":"https://GIT.example.com/","default":false}]"#);
    let tea: Vec<Arc<dyn Shell>> = vec![other.clone(), has.clone()];
    let server: ForgejoUrl = "https://git.example.com".parse().expect("a server URL");
    let http = test_hosts();
    let credentials = vec![forgejo_credential(server.clone())];
    let hosts = read_hosts(HostSources {
        hosts: &http,
        credentials: &credentials,
        github_api: None,
        gh: &[],
        tea: &tea,
    })
    .await;
    assert_eq!(hosts[0].error, None);
    assert_eq!(hosts[0].repos.len(), 1);
    assert_eq!(other.ran(), vec![TEA_SERVERS.to_owned()]);
    let ran = has.ran();
    assert_eq!(ran.len(), 2, "{ran:?}");
    assert!(ran[1].contains("--host home "), "{}", ran[1]);

    let none: Vec<Arc<dyn Shell>> = vec![Tea::new("[]")];
    let hosts = read_hosts(HostSources {
        hosts: &http,
        credentials: &credentials,
        github_api: None,
        gh: &[],
        tea: &none,
    })
    .await;
    assert_eq!(
        hosts[0].error.as_deref(),
        Some("No machine's teacli is signed in to git.example.com.")
    );
}

#[test]
fn gh_and_teacli_lists_parse_newest_first_without_archived_repos() {
    let gh = "me/tool\t2026-01-01T00:00:00Z\nacme/app\t2026-01-01T00:00:10Z\n\n";
    assert_eq!(
        parse_gh(gh).expect("gh output parses"),
        vec![
            Listed {
                name: "acme/app".into(),
                updated_at: at(1_767_225_610)
            },
            Listed {
                name: "me/tool".into(),
                updated_at: at(1_767_225_600)
            }
        ]
    );
    assert!(parse_gh("not a repo line").is_err());
    let many: String = (0..GH_MOST + 5)
        .map(|n| format!("acme/r{n}\t2026-01-01T00:00:00Z\n"))
        .collect();
    assert_eq!(parse_gh(&many).expect("a long list parses").len(), GH_MOST);
    let tea = r#"    "full_name": "team/infra",
    "archived": false,
    "updated_at": "2026-01-01T01:00:10+01:00",
    "full_name": "team/old",
    "archived": true,
    "updated_at": "2026-01-01T00:00:00Z","#;
    assert_eq!(
        parse_teacli(tea).expect("teacli output parses"),
        vec![Listed {
            name: "team/infra".into(),
            updated_at: at(1_767_225_610)
        }]
    );
    assert!(parse_teacli("").expect("nothing parses").is_empty());
}
