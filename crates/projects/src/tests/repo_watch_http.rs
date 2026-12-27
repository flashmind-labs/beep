use super::*;
use crate::repo_watch::test_host::{Reply, TestHost};
use reqwest::redirect::Policy;
use secrecy::SecretString;
use std::sync::Arc;
use tokio::sync::Semaphore;

#[tokio::test]
async fn a_log_redirect_is_followed_without_the_token_and_only_its_end_kept() {
    let log: String = (1..=500).map(|i| format!("line {i}\n")).collect();
    let body = log.clone();
    let host = TestHost::start(move |seen| match seen.path.as_str() {
        "/repos/acme/widget/actions/jobs/9/logs" => {
            Reply::status("302 Found").with("location", "/blob/log.txt?sig=abc")
        }
        "/blob/log.txt?sig=abc" => Reply::ok(&body),
        _ => Reply::status("404 Not Found"),
    })
    .await;
    let calls = HostCalls::default();
    // As the server's own client: it follows no redirect itself.
    let client = beep_proto::https::client()
        .redirect(Policy::none())
        .build()
        .expect("a client");
    let limit = Arc::new(Semaphore::new(2));
    let token = SecretString::from("tok");
    let caller = Caller {
        client: &client,
        calls: &limit,
        host: "github.com",
        token: &token,
    };
    let tail = calls
        .tail(
            &caller,
            &format!("{}/repos/acme/widget/actions/jobs/9/logs", host.base),
            TailLimits {
                keep: 100,
                max: 1 << 20,
            },
        )
        .await
        .expect("the log");
    assert!(tail.cut);
    assert_eq!(tail.text.len(), 100);
    assert!(tail.text.ends_with("line 500\n"), "{}", tail.text);
    let seen = host.seen();
    assert_eq!(seen.len(), 2);
    assert!(seen[0].header("authorization").is_some());
    assert_eq!(
        seen[1].header("authorization"),
        None,
        "the storage URL never sees the token"
    );
    assert!(log.len() > 100);
}
