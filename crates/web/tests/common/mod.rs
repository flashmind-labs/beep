//! A server on a folder of its own, in front of a backend the tests make, and a browser's
//! side of it.
#![allow(dead_code, unused_imports)]

mod clock;

pub use clock::clocked;

use beep_app::{
    App, Body, Call, Channel, Dirs, FromCall, HostEvent, HostFacts, Ran, Reply, State,
    store::on_screen::{OnScreen, emit_latest},
};
use beep_proto::watched;
use beep_web::{
    Backend, Config, Server,
    config::{Limits, PublicUrl},
};
use bytes::Bytes;
use futures::{SinkExt, StreamExt};
use reqwest::{Method, header};
use secrecy::ExposeSecret;
use serde::Serialize;
use serde_json::{Value, value::to_raw_value};
use std::{
    net::SocketAddr,
    ops::Deref,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{sync::mpsc, sync::watch, time::timeout};
use yawc::{Frame, HttpRequest, OpCode, Options, TcpWebSocket, WebSocket, WebSocketError};

pub const PASSWORD: &str = "correct horse battery";
pub const PUBLIC: &str = "https://beep.example.com";
/// The bytes of one value of a `gated` stream.
pub const PIECE: usize = 256 * 1024;
const LIMIT: Duration = Duration::from_secs(20);

/// What the stand-in commands note.
#[derive(Default)]
pub struct Noted {
    pub runs: AtomicUsize,
    pub order: Mutex<Vec<u64>>,
    pub closed: Mutex<Vec<String>>,
    /// A stream was refused because its page was gone.
    pub stopped: AtomicBool,
    /// Pieces a `gated` stream sent.
    pub sent: AtomicUsize,
    /// The values of `queue` calls, in the order they got in.
    pub queue: tokio::sync::Mutex<Vec<u64>>,
}

fn json(value: impl Serialize) -> Result<Reply, Value> {
    Ok(Reply::Json(to_raw_value(&value).expect("JSON")))
}

fn argument<T: FromCall>(call: &Call, name: &str) -> T {
    T::from_call(call, name).expect("an argument")
}

fn run(name: &str, call: Call) -> Ran {
    let noted: State<Arc<Noted>> = call.app.state();

    match name {
        "echo" => Ran::Now(json(Value::Object(call.args))),
        "count_run" => Ran::Now(json(noted.runs.fetch_add(1, Ordering::SeqCst) + 1)),
        "bytes" => Ran::Now(Ok(Reply::Raw(Bytes::from_static(&[0, 159, 146, 150])))),
        "bytes_channel" => {
            let channel: Channel<Body> = argument(&call, "on_event");
            channel
                .send(Body::Raw(Bytes::from_static(&[0, 255, 1])))
                .expect("sent");
            Ran::Now(json(()))
        }
        "count_to" => {
            let channel: Channel<u64> = argument(&call, "on_event");
            let to: u64 = argument(&call, "to");
            tokio::spawn(async move {
                for value in 1..=to {
                    channel.send(value).expect("sent");
                    if value % 10 == 0 {
                        tokio::time::sleep(Duration::from_millis(2)).await;
                    }
                }
            });
            Ran::Now(json(()))
        }
        "stream" => {
            let channel: Channel<u64> = argument(&call, "on_event");
            let noted = noted.inner().clone();
            tokio::spawn(async move {
                while channel.send(1).is_ok() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                noted.stopped.store(true, Ordering::SeqCst);
            });
            Ran::Now(json(()))
        }
        "gated" => {
            let channel: Channel<Body> = argument(&call, "on_event");
            let count: usize = argument(&call, "count");
            let noted = noted.inner().clone();
            tokio::spawn(async move {
                for _ in 0..count {
                    channel.ready().await;
                    if channel.send(Body::Raw(vec![0; PIECE].into())).is_err() {
                        break;
                    }
                    noted.sent.fetch_add(1, Ordering::SeqCst);
                }
                noted.stopped.store(true, Ordering::SeqCst);
            });
            Ran::Now(json(()))
        }
        // Async, and queued at its first wait, as a terminal's keys are.
        "queue" => {
            let value: u64 = argument(&call, "value");
            let noted = noted.inner().clone();
            Ran::Later(Box::pin(async move {
                noted.queue.lock().await.push(value);
                json(())
            }))
        }
        "note" => {
            let value: u64 = argument(&call, "value");
            // The first ones are the slowest, so only their order keeps them in order.
            std::thread::sleep(Duration::from_millis(30u64.saturating_sub(value * 10)));
            noted.order.lock().expect("noted").push(value);
            Ran::Now(json(value))
        }
        "latest" => {
            let value: u64 = argument(&call, "value");
            emit_latest(&call.app, "latest", value).expect("sent");
            Ran::Now(json(()))
        }
        "flood" => {
            let channel: Channel<Body> = argument(&call, "on_event");
            let count: usize = argument(&call, "count");
            for _ in 0..count {
                channel
                    .send(Body::Raw(vec![0; 1024 * 1024].into()))
                    .expect("sent");
            }
            Ran::Now(json(()))
        }
        "big" => Ran::Now(Ok(Reply::Raw(vec![7; 20 * 1024 * 1024].into()))),
        "open_it" => Ran::Later(Box::pin(async move {
            let asked = call.app.clone();
            tokio::task::spawn_blocking(move || {
                asked.ask(|answer| HostEvent::Reveal {
                    view: None,
                    path: "/srv/project".into(),
                    answer,
                })
            })
            .await
            .expect("asked")
            .map_err(|e| Value::String(e.to_string()))?;
            json(())
        })),
        "panics" => panic!("a command that panics"),
        "panics_later" => Ran::Later(Box::pin(async { panic!("a command that panics later") })),
        _ => beep_web::run(name, call),
    }
}

fn closed(app: &App, label: &str) {
    app.close_view(label);
    app.state::<Arc<Noted>>()
        .closed
        .lock()
        .expect("noted")
        .push(label.to_owned());
}

/// A browser's side of the server at `address`.
pub struct Browser {
    pub address: SocketAddr,
    pub client: reqwest::Client,
}

impl Browser {
    pub fn new(address: SocketAddr) -> Self {
        Self {
            address,
            client: beep_proto::https::client()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("a client"),
        }
    }
}

pub struct Test {
    pub browser: Browser,
    pub dir: tempfile::TempDir,
    pub setup_code: String,
    pub app: App,
    pub noted: Arc<Noted>,
    pub looking: watch::Receiver<Vec<String>>,
}

impl Deref for Test {
    type Target = Browser;

    fn deref(&self) -> &Browser {
        &self.browser
    }
}

pub async fn server() -> Test {
    server_with(None, false).await
}

pub async fn server_with(url: Option<&str>, allow_http: bool) -> Test {
    server_limited(url, allow_http, Limits::default()).await
}

pub async fn server_limited(url: Option<&str>, allow_http: bool, limits: Limits) -> Test {
    let dir = tempfile::tempdir().expect("a folder");
    let assets = dir.path().join("assets");
    std::fs::create_dir_all(assets.join("diagrams")).expect("made");
    for name in [
        "web.html",
        "login.html",
        "bridge.js",
        "login.js",
        "center.js",
        "diagrams/index.html",
    ] {
        std::fs::write(assets.join(name), name).expect("written");
    }
    let dirs = Dirs {
        data: dir.path().join("app"),
        cache: dir.path().join("cache"),
        home: dir.path().to_owned(),
    };
    let (looked, looking) = watch::channel(Vec::new());
    let read = looking.clone();
    let facts = HostFacts {
        version: "0.0.0".into(),
        name: std::sync::Arc::new(|| "build-box".into()),
        autostart: Box::new(|| false),
        permissions: Default::default,
        downloads: Box::new(|| None),
        looking_at: Box::new(move || watched::read(&read, Clone::clone)),
    };
    let app = App::new(dirs, facts, mpsc::unbounded_channel().0);
    let noted = Arc::new(Noted::default());
    app.manage(noted.clone());
    app.manage(OnScreen::default());
    let backend = Backend {
        app: app.clone(),
        run,
        closed,
        looking: looked,
    };
    let config = Config {
        listen: "127.0.0.1:0".parse().expect("an address"),
        data: dir.path().join("data"),
        url: url.map(|url| PublicUrl::parse(url).expect("a URL")),
        allow_http,
        name: "build-box".into(),
        assets,
        projects: None,
        limits,
    };
    let server = Server::with_backend(config, backend)
        .await
        .expect("a server");
    let address = server.address();
    let setup_code = server
        .setup_code()
        .await
        .expect("read")
        .expect("a code")
        .expose_secret()
        .to_owned();
    tokio::spawn(server.run(std::future::pending()));

    Test {
        browser: Browser::new(address),
        dir,
        setup_code,
        app,
        noted,
        looking,
    }
}

/// Starts another server on the pages of `test` and the data folder `data`.
pub async fn start_again(test: &Test, data: PathBuf, limits: Limits) -> anyhow::Result<Server> {
    let config = Config {
        listen: "127.0.0.1:0".parse().expect("an address"),
        data,
        url: None,
        allow_http: false,
        name: "build-box".into(),
        assets: test.dir.path().join("assets"),
        projects: None,
        limits,
    };
    let (looking, _) = watch::channel(Vec::new());
    let backend = Backend {
        app: test.app.clone(),
        run,
        closed,
        looking,
    };

    Server::with_backend(config, backend).await
}

/// What a browser sends: the address it asks, and that address's origin.
pub struct At {
    pub host: String,
    pub origin: String,
}

#[derive(Debug)]
pub struct Answer {
    pub status: u16,
    pub body: Value,
    pub headers: header::HeaderMap,
}

impl Answer {
    /// `name=value` of the cookie the answer sets.
    pub fn cookie(&self, name: &str) -> String {
        self.set_cookie(name)
            .split(';')
            .next()
            .expect("a value")
            .to_owned()
    }

    pub fn set_cookie(&self, name: &str) -> String {
        self.headers
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .find(|value| value.starts_with(&format!("{name}=")))
            .unwrap_or_else(|| panic!("no cookie {name} in {self:?}"))
            .to_owned()
    }
}

impl Test {
    /// Sets the password and returns the answer with its cookies.
    pub async fn set_up(&self) -> Answer {
        self.browser.set_up_with(&self.setup_code).await
    }

    /// The session cookie of a browser that set the password.
    pub async fn session(&self) -> String {
        self.set_up().await.cookie("beep_session")
    }
}

impl Browser {
    pub fn local(&self) -> At {
        let host = format!("127.0.0.1:{}", self.address.port());
        At {
            origin: format!("http://{host}"),
            host,
        }
    }

    pub async fn send(
        &self,
        method: Method,
        path: &str,
        at: &At,
        cookie: &str,
        body: Option<Value>,
    ) -> Answer {
        let mut request = self
            .client
            .request(method, format!("http://{}{path}", self.address))
            .header(header::HOST, &at.host)
            .header(header::COOKIE, cookie);
        if !at.origin.is_empty() {
            request = request.header(header::ORIGIN, &at.origin);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.expect("an answer");
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let body = response.text().await.expect("a body");

        Answer {
            status,
            headers,
            body: serde_json::from_str(&body).unwrap_or(Value::String(body)),
        }
    }

    pub async fn get(&self, path: &str, cookie: &str) -> Answer {
        self.send(Method::GET, path, &self.local(), cookie, None)
            .await
    }

    pub async fn post(&self, path: &str, cookie: &str, body: Value) -> Answer {
        self.send(Method::POST, path, &self.local(), cookie, Some(body))
            .await
    }

    pub async fn set_up_with(&self, code: &str) -> Answer {
        let body = serde_json::json!({ "code": code, "password": PASSWORD });
        let answer = self.post("/api/setup", "", body).await;
        assert_eq!(answer.status, 200, "{answer:?}");
        answer
    }

    pub async fn log_in(&self, cookie: &str, password: &str) -> Answer {
        self.post(
            "/api/login",
            cookie,
            serde_json::json!({ "password": password }),
        )
        .await
    }

    pub async fn connect(&self, at: &At, cookie: &str) -> Result<Socket, u16> {
        let url = format!("ws://{}/socket", self.address)
            .parse()
            .expect("an address");
        let mut request = HttpRequest::builder()
            .header("host", &at.host)
            .header("cookie", cookie);
        if !at.origin.is_empty() {
            request = request.header("origin", &at.origin);
        }
        // A browser takes a frame of any size.
        let limits = Options::default().with_limits(64 << 20, 128 << 20);

        match WebSocket::connect(url)
            .with_options(limits)
            .with_request(request)
            .await
        {
            Ok(socket) => Ok(socket),
            Err(WebSocketError::InvalidStatusCode(status)) => Err(status),
            Err(e) => panic!("connecting: {e}"),
        }
    }

    /// A new page of the session `cookie` names.
    pub async fn page(&self, cookie: &str) -> Page {
        self.return_to(cookie, None, 0).await
    }

    pub async fn return_to(&self, cookie: &str, label: Option<&str>, received: u64) -> Page {
        let mut socket = self
            .connect(&self.local(), cookie)
            .await
            .expect("connected");
        send(&mut socket, &(3, label, received)).await;
        let welcome = next(&mut socket).await.expect("a welcome");
        assert_eq!(welcome[0], Item::Number(5), "{welcome:?}");

        Page {
            socket,
            label: welcome[1].text().to_owned(),
            resumed: welcome[2] == Item::Bool(true),
            last_id: welcome[3].number(),
            received,
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Item {
    Nil,
    Bool(bool),
    Number(u64),
    Text(String),
    Bytes(Vec<u8>),
}

impl Item {
    pub fn number(&self) -> u64 {
        match self {
            Self::Number(number) => *number,
            other => panic!("not a number: {other:?}"),
        }
    }

    pub fn text(&self) -> &str {
        match self {
            Self::Text(text) => text,
            other => panic!("not text: {other:?}"),
        }
    }

    /// The JSON this text holds.
    pub fn json(&self) -> Value {
        serde_json::from_str(self.text()).expect("JSON")
    }
}

fn items(mut bytes: &[u8]) -> Vec<Item> {
    use rmp::{Marker, decode};

    let bytes = &mut bytes;
    let length = decode::read_array_len(bytes).expect("an array");
    (0..length)
        .map(|_| match Marker::from_u8(bytes[0]) {
            Marker::Null => {
                decode::read_nil(bytes).expect("nil");
                Item::Nil
            }
            Marker::True | Marker::False => Item::Bool(decode::read_bool(bytes).expect("a flag")),
            Marker::FixStr(_) | Marker::Str8 | Marker::Str16 | Marker::Str32 => {
                let (text, rest) = decode::read_str_from_slice(*bytes).expect("text");
                *bytes = rest;
                Item::Text(text.to_owned())
            }
            Marker::Bin8 | Marker::Bin16 | Marker::Bin32 => {
                let length = decode::read_bin_len(bytes).expect("bytes") as usize;
                let (value, rest) = bytes.split_at(length);
                *bytes = rest;
                Item::Bytes(value.to_vec())
            }
            _ => Item::Number(decode::read_int(bytes).expect("a number")),
        })
        .collect()
}

pub type Socket = TcpWebSocket;

pub async fn send(socket: &mut Socket, frame: &impl Serialize) {
    let frame = rmp_serde::to_vec(frame).expect("a frame");
    socket
        .send(Frame::binary(frame))
        .await
        .expect("sent to the server");
}

/// The next message, `None` when the connection ended.
async fn received(socket: &mut Socket) -> Option<Frame> {
    loop {
        // A look before a delete waits for another machine a while before it answers.
        let frame = timeout(3 * LIMIT, socket.next())
            .await
            .expect("the server says something")?;
        if !matches!(frame.opcode(), OpCode::Ping | OpCode::Pong) {
            return Some(frame);
        }
    }
}

/// The next frame, `None` when the server closed.
pub async fn next(socket: &mut Socket) -> Option<Vec<Item>> {
    let frame = received(socket).await?;
    (frame.opcode() == OpCode::Binary).then(|| items(frame.payload()))
}

/// The close code the server ends the socket with.
pub async fn close_code(socket: &mut Socket) -> Option<u16> {
    loop {
        let frame = received(socket).await?;
        if frame.opcode() == OpCode::Close {
            return frame.close_code().map(u16::from);
        }
    }
}

pub struct Page {
    pub socket: Socket,
    pub label: String,
    pub resumed: bool,
    pub last_id: u64,
    pub received: u64,
}

impl Page {
    pub async fn call(&mut self, id: u64, name: &str, args: Value) {
        send(&mut self.socket, &(0, id, name, args.to_string())).await;
    }

    /// The next frame, its place in the sequence checked.
    pub async fn next(&mut self) -> Vec<Item> {
        let mut whole = Vec::new();
        loop {
            let (frame, last) = self.piece(&mut whole).await;
            if last {
                return frame;
            }
        }
    }

    /// The next message: a frame, or a piece of one put after `whole`, and whether the frame
    /// is complete with it.
    pub async fn piece(&mut self, whole: &mut Vec<u8>) -> (Vec<Item>, bool) {
        let frame = next(&mut self.socket).await.expect("a frame");
        let seq = frame[1].number();
        assert_eq!(seq, self.received + 1, "{:?}", frame[0]);
        self.received = seq;
        if frame[0] != Item::Number(7) {
            return (frame, true);
        }
        let Item::Bytes(part) = &frame[3] else {
            panic!("a piece holds bytes");
        };
        assert!(part.len() <= 256 * 1024, "{}", part.len());
        whole.extend_from_slice(part);

        match frame[2] {
            Item::Bool(true) => (items(whole), true),
            _ => (Vec::new(), false),
        }
    }

    /// The answer to call `id`: whether it succeeded, and its value.
    pub async fn answer(&mut self, id: u64) -> (bool, Item) {
        loop {
            let mut frame = self.next().await;
            let kind = frame[0].number();
            if kind <= 1 && frame[2].number() == id {
                return (kind == 0, frame.remove(3));
            }
        }
    }
}

/// Waits for `done`, which a task of the server makes true.
pub async fn until(done: impl Fn() -> bool) {
    timeout(LIMIT, async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("it happens");
}

/// The pages a person looks at.
pub fn looked_at(looking: &watch::Receiver<Vec<String>>) -> Vec<String> {
    watched::read(looking, Clone::clone)
}
