mod common;

use common::*;
use reqwest::Method;
use serde_json::{Value, json};
use std::{
    sync::atomic::Ordering,
    time::{SystemTime, UNIX_EPOCH},
};
use totp_rs::Secret;

fn public() -> At {
    At {
        host: "beep.example.com".into(),
        origin: PUBLIC.into(),
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("after 1970")
        .as_secs()
}

async fn state(test: &Test, at: &At) -> Value {
    test.send(Method::GET, "/api/login", at, "", None)
        .await
        .body
}

/// Sets up a public server, and returns the authenticator secret, the time of the code used
/// and the answer.
async fn set_up_public(test: &Test) -> (Vec<u8>, u64, Answer) {
    let body = json!({ "code": test.setup_code, "password": PASSWORD });
    let enroll = test
        .send(Method::POST, "/api/setup", &public(), "", Some(body))
        .await;
    assert_eq!(enroll.status, 200, "{enroll:?}");
    let uri = enroll.body["uri"].as_str().expect("an address");
    assert!(uri.starts_with("otpauth://totp/"), "{uri}");
    assert!(
        enroll.body["svg"]
            .as_str()
            .expect("a picture")
            .contains("<svg")
    );
    let secret = uri
        .split(['?', '&'])
        .find_map(|pair| pair.strip_prefix("secret="))
        .expect("a secret");
    let secret = Secret::try_from_base32(secret)
        .expect("base 32")
        .as_bytes()
        .to_vec();

    let time = now();
    let code = beep_web::login::code_at(&secret, time).expect("a code");
    let body = json!({ "code": test.setup_code, "password": PASSWORD, "totp": code });
    let done = test
        .send(Method::POST, "/api/setup", &public(), "", Some(body))
        .await;
    assert_eq!(done.status, 200, "{done:?}");

    (secret, time, done)
}

#[tokio::test]
async fn the_socket_and_the_page_need_a_login() {
    let test = server().await;
    let forged = format!("beep_session={}", "0".repeat(64));

    for cookie in ["", &forged] {
        let page = test.get("/", cookie).await;
        assert_eq!(page.status, 303);
        assert_eq!(page.headers["location"], "/login");
        assert_eq!(test.connect(&test.local(), cookie).await.err(), Some(401));
        assert_eq!(test.get("/api/sessions", cookie).await.status, 401);
        let ended = test
            .send(
                Method::DELETE,
                "/api/sessions/1",
                &test.local(),
                cookie,
                None,
            )
            .await;
        assert_eq!(ended.status, 401);
    }

    let session = test.session().await;

    let page = test.get("/", &session).await;
    assert_eq!(page.status, 200);
    assert_eq!(page.body, "web.html");
    assert!(test.connect(&test.local(), &session).await.is_ok());
}

#[tokio::test]
async fn every_answer_has_its_headers() {
    let test = server().await;

    for path in ["/", "/login", "/center.js", "/nothing", "/api/login"] {
        let answer = test.get(path, "").await;
        let policy = answer.headers["content-security-policy"]
            .to_str()
            .expect("text");
        assert!(
            policy.ends_with("frame-ancestors 'none'"),
            "{path}: {policy}"
        );
        assert_eq!(answer.headers["x-content-type-options"], "nosniff");
        assert_eq!(answer.headers["referrer-policy"], "no-referrer");
    }
    // The app frames its own diagram page.
    let diagrams = test.get("/diagrams/index.html", "").await;
    let policy = diagrams.headers["content-security-policy"]
        .to_str()
        .expect("text");
    assert!(policy.ends_with("frame-ancestors 'self'"), "{policy}");

    for path in [
        "/../data/login.sqlite",
        "/%2e%2e/data/login.sqlite",
        "/..%2fdata/login.sqlite",
    ] {
        let answer = test.get(path, "").await;
        assert_ne!(answer.status, 200, "{path}");
    }
}

#[tokio::test]
async fn setup_needs_the_printed_code() {
    let test = server().await;
    assert_eq!(test.setup_code.len(), 10);

    let body = json!({ "code": "AAAAAAAAAA", "password": PASSWORD });
    assert_eq!(test.post("/api/setup", "", body).await.status, 401);
    let body = json!({ "code": test.setup_code, "password": "eleven char" });
    assert_eq!(test.post("/api/setup", "", body).await.status, 400);
    assert_eq!(state(&test, &test.local()).await["setup"], true);

    let done = test.set_up().await;

    let session = done.set_cookie("beep_session");
    for part in ["HttpOnly", "SameSite=Strict", "Path=/;", "Max-Age=2592000"] {
        assert!(session.contains(part), "{session}");
    }
    assert!(!session.contains("Secure"), "{session}");
    let device = done.set_cookie("beep_device");
    for part in [
        "HttpOnly",
        "SameSite=Strict",
        "Path=/api/login;",
        "Max-Age=31536000",
    ] {
        assert!(device.contains(part), "{device}");
    }
}

#[tokio::test]
async fn setup_works_once() {
    let test = server().await;
    let body = json!({ "code": test.setup_code, "password": PASSWORD });
    let other = json!({ "code": test.setup_code, "password": "another long password" });

    let (first, second) = tokio::join!(
        test.post("/api/setup", "", body),
        test.post("/api/setup", "", other)
    );

    let mut statuses = [first.status, second.status];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 409]);
    let winner = if first.status == 200 {
        PASSWORD
    } else {
        "another long password"
    };
    assert_eq!(test.log_in("", winner).await.status, 200);
}

#[tokio::test]
async fn a_public_address_needs_an_authenticator_code() {
    let test = server_with(Some(PUBLIC), false).await;
    assert_eq!(state(&test, &public()).await["code"], true);

    // A setup that stops before the code keeps no password.
    let body = json!({ "code": test.setup_code, "password": PASSWORD });
    test.send(Method::POST, "/api/setup", &public(), "", Some(body))
        .await;
    let body = json!({ "code": test.setup_code, "password": PASSWORD, "totp": "000000" });
    let wrong = test
        .send(Method::POST, "/api/setup", &public(), "", Some(body))
        .await;
    assert_eq!(wrong.status, 401);
    assert_eq!(state(&test, &public()).await["setup"], true);

    let (_, _, done) = set_up_public(&test).await;

    assert!(done.set_cookie("beep_session").contains("; Secure"));
    assert!(done.set_cookie("beep_device").contains("; Secure"));
    // The setting decides, not the host a caller picks.
    for at in [public(), test.local()] {
        let body = json!({ "password": PASSWORD });
        let answer = test
            .send(Method::POST, "/api/login", &at, "", Some(body))
            .await;
        assert_eq!(answer.status, 401, "{}", at.host);
    }
}

#[tokio::test]
async fn a_code_works_once() {
    let test = server_with(Some(PUBLIC), false).await;
    let (secret, time, _) = set_up_public(&test).await;
    let log_in = async |time| {
        let code = beep_web::login::code_at(&secret, time).expect("a code");
        let body = json!({ "password": PASSWORD, "code": code });
        test.send(Method::POST, "/api/login", &public(), "", Some(body))
            .await
    };

    let used_at_setup = log_in(time).await;
    let next = log_in(time + 30).await;
    let again = log_in(time + 30).await;

    assert_eq!(used_at_setup.status, 401);
    assert_eq!(next.status, 200, "{next:?}");
    assert_eq!(again.status, 401);
    // A wrong password and a wrong code answer alike.
    let body = json!({ "password": "not the password", "code": "000000" });
    let password = test
        .send(Method::POST, "/api/login", &public(), "", Some(body))
        .await;
    assert_eq!(password.body, again.body);
}

#[tokio::test]
async fn the_sixth_wrong_password_waits() {
    let (limits, ahead) = clocked();
    let test = server_limited(None, false, limits).await;
    test.set_up().await;

    for _ in 0..5 {
        assert_eq!(test.log_in("", "not the password").await.status, 401);
    }
    let sixth = test.log_in("", "not the password").await;
    let right = test.log_in("", PASSWORD).await;

    assert_eq!(sixth.status, 429);
    assert_eq!(sixth.headers["retry-after"], "1");
    assert_eq!(right.status, 429);
    ahead.store(1_001, Ordering::SeqCst);
    assert_eq!(test.log_in("", PASSWORD).await.status, 200);
}

#[tokio::test]
async fn many_attempts_at_once_get_no_extra_tries() {
    let test = server().await;
    test.set_up().await;

    let answers =
        futures::future::join_all((0..20).map(|_| test.log_in("", "not the password"))).await;

    let tried = answers.iter().filter(|answer| answer.status == 401).count();
    assert_eq!(tried, 5);
    assert!(
        answers
            .iter()
            .all(|answer| [401, 429].contains(&answer.status))
    );
}

#[tokio::test]
async fn strangers_cannot_keep_a_known_browser_out() {
    let (limits, _) = clocked();
    let test = server_limited(None, false, limits).await;
    let device = test.set_up().await.cookie("beep_device");

    for _ in 0..6 {
        test.log_in("", "not the password").await;
    }
    let forged = format!("beep_device={}", "0".repeat(64));

    assert_eq!(test.log_in("", PASSWORD).await.status, 429);
    assert_eq!(test.log_in(&forged, PASSWORD).await.status, 429);
    assert_eq!(test.log_in(&device, PASSWORD).await.status, 200);
}

#[tokio::test]
async fn a_foreign_origin_is_refused() {
    let test = server().await;
    let session = test.session().await;

    for origin in ["https://evil.example.com", "null", "", "http://127.0.0.1:1"] {
        let at = At {
            origin: origin.into(),
            ..test.local()
        };
        let body = Some(json!({ "password": PASSWORD }));
        for (method, path) in [
            (Method::POST, "/api/login"),
            (Method::POST, "/api/logout"),
            (Method::DELETE, "/api/sessions/1"),
        ] {
            let answer = test.send(method, path, &at, &session, body.clone()).await;
            assert_eq!(answer.status, 403, "{origin} {path}");
        }
        assert_eq!(
            test.connect(&at, &session).await.err(),
            Some(403),
            "{origin}"
        );
    }
    assert_eq!(test.get("/api/sessions", &session).await.status, 200);
}

#[tokio::test]
async fn an_unexpected_host_is_refused() {
    let at = |host: &str| At {
        host: host.into(),
        origin: String::new(),
    };
    let status = async |test: &Test, host: &str| {
        let answer = test.send(Method::GET, "/login", &at(host), "", None).await;
        if answer.status == 421 {
            let page = answer.body.as_str().expect("a page");
            assert!(page.contains("BEEP_WEB_URL") && page.contains("BEEP_WEB_ALLOW_HTTP"));
        }
        answer.status
    };

    let plain = server().await;
    assert_eq!(status(&plain, "nas.example:47130").await, 421);
    assert_eq!(status(&plain, "beep.example.com").await, 421);
    assert_eq!(status(&plain, "localhost:47130").await, 200);
    assert_eq!(status(&plain, "[::1]:47130").await, 200);

    let public = server_with(Some(PUBLIC), false).await;
    assert_eq!(status(&public, "beep.example.com").await, 200);
    assert_eq!(status(&public, "nas.example:47130").await, 421);
    assert_eq!(status(&public, "localhost:47130").await, 200);

    let allowed = server_with(None, true).await;
    assert_eq!(status(&allowed, "nas.example:47130").await, 200);
}

#[tokio::test]
async fn an_ended_session_closes_its_socket() {
    let test = server().await;
    let first = test.set_up().await.cookie("beep_session");
    let second = test.log_in("", PASSWORD).await.cookie("beep_session");
    let third = test.log_in("", PASSWORD).await.cookie("beep_session");
    let mut one = test.page(&first).await;
    let mut two = test.page(&second).await;
    let mut three = test.page(&third).await;

    let listed = test.get("/api/sessions", &first).await.body;
    let listed = listed.as_array().expect("sessions");
    assert_eq!(listed.len(), 3);
    let own = listed
        .iter()
        .find(|row| row["current"] == true)
        .expect("own");

    // Ended from another session.
    let path = format!("/api/sessions/{}", own["id"]);
    let ended = test
        .send(Method::DELETE, &path, &test.local(), &second, None)
        .await;
    assert_eq!(ended.status, 204);
    assert_eq!(close_code(&mut one.socket).await, Some(4001));
    assert_eq!(test.connect(&test.local(), &first).await.err(), Some(401));

    // Logged out.
    let out = test.post("/api/logout", &second, json!({})).await;
    assert_eq!(out.status, 204);
    assert!(out.set_cookie("beep_session").contains("Max-Age=0"));
    assert_eq!(close_code(&mut two.socket).await, Some(4001));

    // Reset from a second process.
    let code = beep_web::reset_login(&test.dir.path().join("data"))
        .await
        .expect("reset")
        .expect("the server's new code");
    assert_eq!(close_code(&mut three.socket).await, Some(4001));
    assert_eq!(test.connect(&test.local(), &third).await.err(), Some(401));
    assert_eq!(state(&test, &test.local()).await["setup"], true);
    assert_ne!(secrecy::ExposeSecret::expose_secret(&code), test.setup_code);

    // Each page ended at once, without its minute.
    until(|| test.noted.closed.lock().expect("noted").len() == 3).await;
    for label in [&one.label, &two.label, &three.label] {
        assert!(test.app.view(label).is_none());
    }
}

#[cfg(unix)]
#[tokio::test]
async fn only_the_owner_reads_the_data() {
    use std::os::unix::fs::PermissionsExt;

    let test = server().await;
    test.set_up().await;
    let data = test.dir.path().join("data");
    let mode = |name: &str| {
        let meta = std::fs::metadata(data.join(name)).expect("there");
        meta.permissions().mode() & 0o777
    };

    assert_eq!(mode(""), 0o700);
    assert_eq!(mode("login.sqlite"), 0o600);
    assert_eq!(mode("admin.sock"), 0o600);
}
