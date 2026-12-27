//! What `beep-web` serves besides its own pages: the pages agents made and saved files. The
//! real program, on a home and a data folder of its own, reads them from its own node.
#![cfg(unix)]

mod common;

use common::{Browser, Item, PASSWORD, Page};
use reqwest::header::{self, HeaderMap};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};
use tempfile::TempDir;

const LIMIT: Duration = Duration::from_secs(40);

/// An `opencode`, which speaks ACP itself. A node reads files in a session's folder, so the
/// pages are made in one.
const AGENT: &str = r#"#!/bin/sh
[ "$1" = acp ] || { echo 1.0.0; exit 0; }
while read -r line; do
    id=$(printf '%s\n' "$line" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p')
    result='{}'
    case "$line" in
    *'"method":"initialize"'*) result='{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}' ;;
    *'"method":"session/new"'*) result='{"sessionId":"s"}' ;;
    *'"method":"session/prompt"'*) result='{"stopReason":"end_turn"}' ;;
    esac
    case "$line" in
    *'"method":'*'"id":'*|*'"id":'*'"method":'*) printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result" ;;
    esac
done
"#;

struct Web {
    child: Child,
    root: TempDir,
    browser: Browser,
    cookie: String,
    page: Page,
    calls: u64,
}

impl Drop for Web {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Web {
    async fn start() -> Self {
        let root = tempfile::tempdir().expect("a folder");
        let path = root.path();
        for folder in ["home/project/css", "bin", "tmp", "assets"] {
            std::fs::create_dir_all(path.join(folder)).expect("made");
        }
        for page in [
            "web.html",
            "login.html",
            "bridge.js",
            "login.js",
            "center.js",
        ] {
            std::fs::write(path.join("assets").join(page), "web").expect("written");
        }
        let agent = path.join("bin/opencode");
        std::fs::write(&agent, AGENT).expect("written");
        std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).expect("made");
        for (name, text) in [
            (
                "report.html",
                "<!doctype html><link rel=stylesheet href=css/a.css><p>hi</p>",
            ),
            ("css/a.css", "p { color: red }"),
            ("chart.svg", "<svg xmlns='http://www.w3.org/2000/svg'/>"),
            ("other.html", "<p>other</p>"),
        ] {
            std::fs::write(path.join("home/project").join(name), text).expect("written");
        }

        let mut child = Command::new(env!("CARGO_BIN_EXE_beep-web"))
            .env_clear()
            .env("HOME", path.join("home"))
            .env("TMPDIR", path.join("tmp"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", path.join("bin").display()),
            )
            .env("BEEP_WEB_DATA", path.join("data"))
            .env("BEEP_WEB_LISTEN", "127.0.0.1:0")
            .env("BEEP_WEB_ASSETS", path.join("assets"))
            .env("BEEP_TEST_BIND", "127.0.0.1:0")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("beep-web starts");
        let stderr = child.stderr.take().expect("piped");
        let (lines, read) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let _ = lines.send(line);
            }
        });

        let (mut address, mut code) = (None, None);
        while address.is_none() || code.is_none() {
            let line = read.recv_timeout(LIMIT).expect("beep-web says where it is");
            if let Some((_, at)) = line.split_once("Beep web listens on ") {
                address = at.split_whitespace().next().and_then(|at| at.parse().ok());
            }
            if let Some((_, given)) = line.split_once("use the setup code: ") {
                code = Some(given.trim().to_owned());
            }
        }

        let browser = Browser::new(address.expect("an address"));
        let answer = browser.set_up_with(&code.expect("a code")).await;
        let cookie = answer.cookie("beep_session");
        let page = browser.page(&cookie).await;

        Self {
            child,
            root,
            browser,
            cookie,
            page,
            calls: 0,
        }
    }

    fn project(&self) -> PathBuf {
        self.root.path().join("home/project")
    }

    /// The page runs a command: its answer and the events that came before it.
    async fn call(
        &mut self,
        name: &str,
        args: Value,
    ) -> (Result<Value, String>, Vec<(String, Value)>) {
        self.calls += 1;
        self.page.call(self.calls, name, args).await;
        let mut events = Vec::new();
        loop {
            let frame = self.page.next().await;
            match frame[0].number() {
                4 => events.push((frame[2].text().to_owned(), frame[3].json())),
                kind @ (0 | 1) if frame[2] == Item::Number(self.calls) => {
                    let value = frame[3].json();
                    let answer = if kind == 0 {
                        Ok(value)
                    } else {
                        Err(value.to_string())
                    };
                    return (answer, events);
                }
                _ => {}
            }
        }
    }

    async fn own_id(&mut self) -> String {
        let (machines, _) = self.call("list_machines", json!({})).await;
        machines.expect("listed")[0]["id"]
            .as_str()
            .expect("an id")
            .to_owned()
    }

    /// The address of the project's page, made by a session in the project.
    async fn artifact(&mut self) -> String {
        let machine = self.own_id().await;
        let root = self.project().display().to_string();
        let (started, _) = self
            .call(
                "agent_start",
                json!({
                    "machineId": machine, "agent": "opencode", "cwd": root,
                    "prompt": "go", "assistant": false,
                }),
            )
            .await;
        started.expect("a session");
        let (view, _) = self
            .call(
                "agent_artifact",
                json!({ "machineId": machine, "root": root, "path": "report.html" }),
            )
            .await;

        view.expect("an artifact")["src"]
            .as_str()
            .expect("an address")
            .to_owned()
    }

    /// The address a save of `text` as `name`'s log offers.
    async fn saved(&mut self, name: &str, text: &str) -> String {
        let (saved, events) = self
            .call("save_machine_log", json!({ "name": name, "text": text }))
            .await;
        saved.expect("saved");
        let (_, payload) = events
            .iter()
            .find(|(event, _)| event == "web-download")
            .expect("a download is offered");

        payload["url"].as_str().expect("an address").to_owned()
    }

    async fn get(&self, path: &str, cookie: &str) -> common::Answer {
        self.browser.get(path, cookie).await
    }
}

fn header_of<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
    let mut values = headers.get_all(name).iter();
    let value = values
        .next()
        .map_or("", |value| value.to_str().expect("text"));
    assert_eq!(values.next(), None, "one {name}");
    value
}

fn assert_sandboxed(headers: &HeaderMap) {
    let policy = header_of(headers, "content-security-policy");
    assert!(policy.contains("sandbox"), "{policy}");
    for allowed in [
        "allow-same-origin",
        "allow-top-navigation",
        "allow-popups",
        "allow-forms",
    ] {
        assert!(!policy.contains(allowed), "{policy}");
    }
    assert_eq!(header_of(headers, "x-content-type-options"), "nosniff");
    assert_eq!(header_of(headers, "referrer-policy"), "no-referrer");
    assert!(!header_of(headers, "cross-origin-resource-policy").is_empty());
    assert!(headers.get(header::SET_COOKIE).is_none());
}

#[tokio::test]
async fn a_preview_carries_the_sandbox_policy() {
    let mut web = Web::start().await;
    let src = web.artifact().await;
    assert!(src.starts_with("/preview/"), "{src}");

    // No login: the token alone names what is read.
    for (path, mime) in [
        ("", "text/html"),
        ("css/a.css", "text/css"),
        ("chart.svg", "image/svg+xml"),
        ("other.html", "text/html"),
    ] {
        let answer = web.get(&format!("{src}{path}"), "").await;
        assert_eq!(answer.status, 200, "{path} {answer:?}");
        assert!(header_of(&answer.headers, "content-type").starts_with(mime));
        assert_sandboxed(&answer.headers);
        let policy = header_of(&answer.headers, "content-security-policy");
        assert!(policy.contains("sandbox allow-scripts"), "{policy}");
        let own = format!("http://{}{src}", web.browser.local().host);
        assert!(policy.contains(&own), "{policy} {own}");
    }

    let unknown = "/preview/00000000-0000-0000-0000-000000000000/";
    for path in [format!("{src}gone.png"), unknown.to_owned()] {
        let answer = web.get(&path, &web.cookie).await;
        assert_eq!(answer.status, 404, "{path}");
        assert_sandboxed(&answer.headers);
    }

    let mut at = web.browser.local();
    at.host = "evil.example".into();
    let answer = web
        .browser
        .send(reqwest::Method::GET, &src, &at, "", None)
        .await;
    assert_eq!(answer.status, 421, "{answer:?}");
}

#[tokio::test]
async fn a_preview_ends_with_its_session() {
    let mut web = Web::start().await;
    let src = web.artifact().await;
    assert_eq!(web.get(&src, "").await.status, 200);

    let out = web
        .browser
        .post("/api/logout", &web.cookie, json!({}))
        .await;
    assert_eq!(out.status, 204, "{out:?}");

    assert_eq!(web.get(&src, "").await.status, 404);
}

#[tokio::test]
async fn a_download_is_an_attachment() {
    let mut web = Web::start().await;
    let url = web.saved("build \"é", "a line\n").await;

    let answer = web.get(&url, &web.cookie).await;

    assert_eq!(answer.status, 200, "{answer:?}");
    assert_eq!(answer.body, Value::String("a line\n".into()));
    assert_eq!(
        header_of(&answer.headers, "content-disposition"),
        "attachment; filename=\"build __.log\"; filename*=UTF-8''build%20%22%C3%A9%2Elog"
    );
    assert_eq!(
        header_of(&answer.headers, "content-type"),
        "application/octet-stream"
    );
    assert_eq!(
        header_of(&answer.headers, "content-security-policy"),
        "sandbox"
    );
    assert_eq!(
        header_of(&answer.headers, "x-content-type-options"),
        "nosniff"
    );
    assert_eq!(header_of(&answer.headers, "content-length"), "7");
    let saves = web.root.path().join("data/cache/downloads");
    assert_eq!(std::fs::read_dir(saves).expect("the folder").count(), 0);
}

#[tokio::test]
async fn a_download_works_once() {
    let mut web = Web::start().await;
    let url = web.saved("build-box", "a line").await;
    assert!(
        url.strip_prefix("/download/")
            .is_some_and(|token| token.len() == 64),
        "{url}"
    );

    let head = web
        .browser
        .send(
            reqwest::Method::HEAD,
            &url,
            &web.browser.local(),
            &web.cookie,
            None,
        )
        .await;
    assert_eq!(head.status, 405, "a look does not spend it");
    assert_eq!(web.get(&url, &web.cookie).await.status, 200);
    assert_eq!(web.get(&url, &web.cookie).await.status, 404);
}

#[tokio::test]
async fn another_session_cannot_use_it() {
    let mut web = Web::start().await;
    let url = web.saved("build-box", "a line").await;
    let other = web
        .browser
        .log_in("", PASSWORD)
        .await
        .cookie("beep_session");

    assert_eq!(web.get(&url, &other).await.status, 404);
    assert_eq!(web.get(&url, "").await.status, 401);
    // Neither spent it.
    assert_eq!(web.get(&url, &web.cookie).await.status, 200);
}

#[tokio::test]
async fn nothing_is_opened_or_kept_on_the_server() {
    let mut web = Web::start().await;
    let machine = web.own_id().await;
    let project = web.project().display().to_string();
    for (name, args) in [
        ("open_folder", json!({ "path": project })),
        (
            "agent_file_open",
            json!({ "machineId": machine, "path": format!("{project}/chart.svg") }),
        ),
        ("set_save_folder", json!({ "folder": project })),
        (
            "agent_tree_save_many",
            json!({ "machineId": machine, "root": project, "paths": ["css"] }),
        ),
    ] {
        let (answer, events) = web.call(name, args).await;
        let error = answer.expect_err(name);
        assert!(error.contains("on the web"), "{name}: {error}");
        assert!(events.iter().all(|(event, _)| !event.starts_with("web-")));
    }
}

/// WebKit sends the session's cookie with what a sandboxed page of the same host asks for,
/// and what such a request says of itself is all that tells it from the app's.
#[tokio::test]
async fn what_a_preview_asks_is_refused_with_the_cookie_too() {
    let mut web = Web::start().await;
    let url = web.saved("build-box", "a line").await;
    let at = web.browser.local();

    for (name, value) in [
        ("sec-fetch-site", "cross-site"),
        ("sec-fetch-site", "same-site"),
        ("origin", "null"),
    ] {
        for path in ["/api/sessions", "/api/login", url.as_str()] {
            let answer = web
                .browser
                .client
                .get(format!("http://{}{path}", web.browser.address))
                .header(header::HOST, &at.host)
                .header(header::COOKIE, &web.cookie)
                .header(name, value)
                .send()
                .await
                .expect("an answer");
            assert_eq!(answer.status(), 403, "{path} {name}: {value}");
        }
    }
    // The download's token is not spent by what was refused.
    assert_eq!(web.get(&url, &web.cookie).await.status, 200);
}

/// A port forward would listen on the server, which the page is not on.
#[tokio::test]
async fn no_port_is_forwarded_to_the_server() {
    let mut web = Web::start().await;
    let machine = web.own_id().await;

    let (answer, _) = web
        .call(
            "machine_forward_port",
            json!({ "machineId": machine, "port": 8123 }),
        )
        .await;

    let error = answer.expect_err("refused");
    assert!(error.contains("on the web"), "{error}");
}

#[tokio::test]
async fn two_saves_of_one_name_are_both_downloaded() {
    let mut web = Web::start().await;
    let first = web.saved("build-box", "first").await;
    let second = web.saved("build-box", "second").await;

    for (url, text) in [(first, "first"), (second, "second")] {
        let answer = web.get(&url, &web.cookie).await;
        assert_eq!(answer.body, Value::String(text.into()), "{answer:?}");
        let disposition = header_of(&answer.headers, "content-disposition");
        assert!(
            disposition.contains("filename=\"build-box.log\""),
            "{disposition}"
        );
    }
    let saves = web.root.path().join("data/cache/downloads");
    assert_eq!(std::fs::read_dir(saves).expect("the folder").count(), 0);
}

/// Answers the framework makes itself are as closed as the handlers'.
#[tokio::test]
async fn every_answer_under_preview_and_download_is_closed() {
    let web = Web::start().await;
    let mut away = web.browser.local();
    away.host = "evil.example".into();
    let here = web.browser.local();

    for (method, path, at, status) in [
        (reqwest::Method::POST, "/preview/a/b", &here, 405),
        (reqwest::Method::DELETE, "/download/ab", &here, 405),
        (reqwest::Method::GET, "/download/%ff", &here, 400),
        (reqwest::Method::GET, "/preview", &here, 404),
        (reqwest::Method::GET, "/preview/", &here, 404),
        (reqwest::Method::GET, "/preview/a", &away, 421),
    ] {
        let answer = web
            .browser
            .send(method.clone(), path, at, &web.cookie, None)
            .await;
        assert_eq!(answer.status, status, "{method} {path}");
        assert_sandboxed(&answer.headers);
    }
}
