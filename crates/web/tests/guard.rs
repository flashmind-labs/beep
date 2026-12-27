//! What keeps a stranger from shutting the owner out, and what a failure answers.

mod common;

use beep_web::config::Limits;
use common::*;
use reqwest::Method;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};

fn database(test: &Test) -> Connection {
    Connection::open(test.dir.path().join("data/login.sqlite")).expect("the database")
}

fn step() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("after 1970")
        .as_secs()
        / 30
}

/// Whether the server closes `stream` within `limit`.
async fn closes(stream: &mut TcpStream, limit: Duration) -> bool {
    let mut rest = Vec::new();
    timeout(limit, stream.read_to_end(&mut rest)).await.is_ok()
}

#[tokio::test]
async fn a_stranger_cannot_delay_setup() {
    let (limits, _) = clocked();
    let delay = limits.setup_delay;
    let test = server_limited(None, false, limits).await;
    let wrong = json!({ "code": "AAAAAAAAAA", "password": PASSWORD });

    for _ in 0..8 {
        let began = Instant::now();
        let answer = test.post("/api/setup", "", wrong.clone()).await;
        assert_eq!(answer.status, 401);
        assert!(began.elapsed() >= delay, "a wrong code answers late");
    }

    test.set_up().await;
}

#[tokio::test]
async fn logins_before_a_password_count_for_nothing() {
    let (limits, _) = clocked();
    let test = server_limited(None, false, limits).await;

    for _ in 0..8 {
        assert_eq!(test.log_in("", "not the password").await.status, 401);
    }
}

#[tokio::test]
async fn a_refused_attempt_does_not_extend_the_wait() {
    let (limits, ahead) = clocked();
    let test = server_limited(None, false, limits).await;
    test.set_up().await;
    for _ in 0..5 {
        test.log_in("", "not the password").await;
    }

    for at in [0, 400, 900] {
        ahead.store(at, Ordering::SeqCst);
        assert_eq!(test.log_in("", PASSWORD).await.status, 429, "{at}");
    }
    ahead.store(1_001, Ordering::SeqCst);

    assert_eq!(test.log_in("", PASSWORD).await.status, 200);
}

#[tokio::test]
async fn a_database_error_is_not_a_logout() {
    let test = server().await;
    let session = test.session().await;
    database(&test)
        .execute_batch(
            "CREATE TRIGGER no_note BEFORE UPDATE ON session BEGIN SELECT RAISE(ABORT, 'full'); END",
        )
        .expect("made");

    // The note of its use fails: the session still holds.
    assert_eq!(test.get("/", &session).await.status, 200);
    assert_eq!(
        test.get("/api/login", &session).await.body["loggedIn"],
        true
    );

    database(&test)
        .execute_batch("DROP TABLE session")
        .expect("dropped");
    for path in ["/", "/api/login", "/api/sessions"] {
        assert_eq!(test.get(path, &session).await.status, 500, "{path}");
    }
}

#[tokio::test]
async fn a_clock_that_was_ahead_locks_no_new_code_out() {
    let test = server_with(Some(PUBLIC), false).await;
    let secret = [7u8; 20];
    let password = test_password_hash(&test).await;
    // A code of a time far ahead was the last one taken.
    let database = database(&test);
    database
        .execute("DELETE FROM account", [])
        .expect("cleared");
    database
        .execute(
            "INSERT INTO account (id, password, totp, step) VALUES (1, ?1, ?2, ?3)",
            rusqlite::params![password, secret, (step() + 100_000) as i64],
        )
        .expect("kept");
    let code = beep_web::login::code_at(&secret, step() * 30).expect("a code");
    let body = json!({ "password": PASSWORD, "code": code });
    let log_in = async || {
        let at = At {
            host: "beep.example.com".into(),
            origin: PUBLIC.into(),
        };
        test.send(Method::POST, "/api/login", &at, "", Some(body.clone()))
            .await
            .status
    };

    assert_eq!(log_in().await, 200);
    assert_eq!(log_in().await, 401, "the same code again");
    // Even when the kept step runs ahead once more.
    database
        .execute("UPDATE account SET step = ?1", [(step() + 100_000) as i64])
        .expect("moved");
    assert_eq!(log_in().await, 401, "a code taken before");
}

/// The hash of `PASSWORD`, as a server with no authenticator keeps it.
async fn test_password_hash(_of: &Test) -> String {
    let plain = server().await;
    plain.set_up().await;
    database(&plain)
        .query_row("SELECT password FROM account", [], |row| row.get(0))
        .expect("a hash")
}

#[tokio::test]
async fn a_setup_the_server_forgot_says_it_must_start_again() {
    let test = server_with(Some(PUBLIC), false).await;
    let at = At {
        host: "beep.example.com".into(),
        origin: PUBLIC.into(),
    };
    let body = json!({ "code": "AAAAAAAAAA", "password": PASSWORD, "totp": "000000" });

    let answer = test
        .send(Method::POST, "/api/setup", &at, "", Some(body))
        .await;

    assert_eq!(answer.status, 409);
    assert_eq!(answer.body["restart"], Value::Bool(true));
}

#[tokio::test]
async fn pages_that_are_not_built_stop_the_start() {
    let test = server().await;
    let assets = test.dir.path().join("assets");

    for missing in ["bridge.js", "login.js"] {
        std::fs::remove_file(assets.join(missing)).expect("removed");
        let started = start_again(&test, test.dir.path().join("other"), Limits::default()).await;
        assert!(started.is_err(), "{missing}");
        std::fs::write(assets.join(missing), missing).expect("written");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_control_socket_that_cannot_bind_does_not_stop_the_server() {
    let test = server().await;
    // Longer than a socket's address may be.
    let data = test.dir.path().join("d".repeat(120));

    let started = start_again(&test, data, Limits::default()).await;

    assert!(started.is_ok(), "{:?}", started.err());
}

#[tokio::test]
async fn an_https_site_asks_browsers_to_stay_on_https() {
    let test = server_with(Some(PUBLIC), false).await;
    let at = At {
        host: "beep.example.com".into(),
        origin: String::new(),
    };

    let public = test.send(Method::GET, "/login", &at, "", None).await;
    let local = test.get("/login", "").await;

    assert_eq!(
        public.headers["strict-transport-security"],
        "max-age=31536000"
    );
    assert!(!local.headers.contains_key("strict-transport-security"));
}

#[tokio::test]
async fn a_connection_that_sends_no_headers_is_closed() {
    let limits = Limits {
        header_timeout: Duration::from_millis(300),
        ..Limits::default()
    };
    let test = server_limited(None, false, limits).await;
    let mut silent = TcpStream::connect(test.address).await.expect("connected");
    let mut slow = TcpStream::connect(test.address).await.expect("connected");
    slow.write_all(b"GET /login HTTP/1.1\r\nHost: localhost\r\n")
        .await
        .expect("sent");

    assert!(closes(&mut silent, Duration::from_secs(5)).await);
    assert!(closes(&mut slow, Duration::from_secs(5)).await);
}

#[tokio::test]
async fn strangers_cannot_use_up_the_connections() {
    let limits = Limits {
        connections: 8,
        ..Limits::default()
    };
    let test = server_limited(None, false, limits).await;
    let session = test.session().await;
    let mut page = test.page(&session).await;

    let mut strangers = Vec::new();
    for _ in 0..24 {
        strangers.push(TcpStream::connect(test.address).await.expect("connected"));
    }

    // The oldest with no login went, the owner's socket stayed, and a new one gets in.
    assert!(closes(&mut strangers[0], Duration::from_secs(5)).await);
    page.call(1, "echo", json!({})).await;
    assert!(page.answer(1).await.0);
    let fresh = beep_proto::https::client()
        .build()
        .expect("a client")
        .get(format!("http://{}/login", test.address))
        .send()
        .await
        .expect("an answer");
    assert_eq!(fresh.status().as_u16(), 200);
}

#[tokio::test]
async fn an_idle_connection_outlasts_the_time_for_headers() {
    let limits = Limits {
        header_timeout: Duration::from_millis(300),
        idle_timeout: Duration::from_secs(2),
        ..Limits::default()
    };
    let test = server_limited(None, false, limits).await;
    let request = b"GET /login HTTP/1.1\r\nHost: localhost\r\n\r\n";
    let answered = async |stream: &mut TcpStream| {
        let mut heard = Vec::new();
        let mut some = [0; 4096];
        timeout(Duration::from_secs(5), async {
            while !heard.windows(10).any(|part| part == b"login.html") {
                match stream.read(&mut some).await {
                    Ok(0) | Err(_) => return false,
                    Ok(count) => heard.extend_from_slice(&some[..count]),
                }
            }
            true
        })
        .await
        .unwrap_or(false)
    };
    let mut kept = TcpStream::connect(test.address).await.expect("connected");
    let mut slow = TcpStream::connect(test.address).await.expect("connected");
    for stream in [&mut kept, &mut slow] {
        stream.write_all(request).await.expect("asked");
        assert!(answered(stream).await);
    }

    tokio::time::sleep(Duration::from_millis(900)).await;
    kept.write_all(request).await.expect("asked again");
    assert!(answered(&mut kept).await, "kept between requests");
    // Begun, and not finished: it has the short time.
    slow.write_all(b"GET /login HTTP/1.1\r\n")
        .await
        .expect("begun");
    assert!(closes(&mut slow, Duration::from_millis(900)).await);
    assert!(
        closes(&mut kept, Duration::from_secs(5)).await,
        "not for ever"
    );
}
