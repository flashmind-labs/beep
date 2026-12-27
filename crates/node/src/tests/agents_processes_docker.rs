use super::unix::{Docker, LABEL};
use crate::{
    agents::{live::Live, processes::Processes},
    lock,
};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Request, Response, StatusCode, body::Incoming, header, service::service_fn};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::{
    convert::Infallible,
    path::Path,
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    sync::watch,
};

#[derive(Default)]
struct Daemon {
    containers: Vec<Value>,
    stopped: Vec<String>,
}

fn daemon(socket: &Path) -> Arc<Mutex<Daemon>> {
    let listener = UnixListener::bind(socket).unwrap();
    let state = Arc::new(Mutex::new(Daemon::default()));
    let daemon = state.clone();

    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let daemon = daemon.clone();
            tokio::spawn(async move {
                let service = service_fn(move |request| answer(request, daemon.clone()));
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), service)
                    .with_upgrades()
                    .await;
            });
        }
    });

    state
}

async fn answer(
    mut request: Request<Incoming>,
    daemon: Arc<Mutex<Daemon>>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let path = request.uri().path().to_owned();

    if path.ends_with("/attach") {
        let upgrade = hyper::upgrade::on(&mut request);
        tokio::spawn(async move {
            let mut io = TokioIo::new(upgrade.await.unwrap());
            let mut buf = [0; 4];
            io.read_exact(&mut buf).await.unwrap();
            io.write_all(&buf).await.unwrap();
        });
        let mut reply = Response::new(Full::default());
        *reply.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
        reply
            .headers_mut()
            .insert(header::CONNECTION, "Upgrade".parse().unwrap());
        reply
            .headers_mut()
            .insert(header::UPGRADE, "tcp".parse().unwrap());
        return Ok(reply);
    }

    let reply = match path.as_str() {
        "/v1.47/containers/create" => {
            let body = request.into_body().collect().await.unwrap().to_bytes();
            let create: Value = serde_json::from_slice(&body).unwrap();
            lock(&daemon).containers.push(json!({
                "Id": "c0ffee",
                "Labels": create["Labels"],
                "Names": ["/web"],
                "Image": "nginx",
                "Created": 1_700_000_000,
                "Ports": [
                    { "IP": "0.0.0.0", "PrivatePort": 80, "PublicPort": 8080, "Type": "tcp" },
                    { "IP": "::", "PrivatePort": 80, "PublicPort": 8080, "Type": "tcp" },
                    { "PrivatePort": 9000, "Type": "tcp" },
                    { "IP": "0.0.0.0", "PrivatePort": 53, "PublicPort": 5353, "Type": "udp" }
                ]
            }));
            json!({ "Id": "c0ffee" })
        }
        "/v1.47/containers/c0ffee/start" => {
            let mut reply = Response::new(Full::default());
            *reply.status_mut() = StatusCode::NO_CONTENT;
            return Ok(reply);
        }
        "/containers/json" => {
            let query = request.uri().query().unwrap();
            let (_, filters) = url::form_urlencoded::parse(query.as_bytes())
                .find(|(key, _)| key == "filters")
                .unwrap();
            let filters: Value = serde_json::from_str(&filters).unwrap();
            let token = filters["label"][0]
                .as_str()
                .unwrap()
                .strip_prefix("beep.session=")
                .unwrap();
            let state = lock(&daemon);
            json!(
                state
                    .containers
                    .iter()
                    .filter(|c| c["Labels"][LABEL] == token)
                    .collect::<Vec<_>>()
            )
        }
        path if path.ends_with("/stop") => {
            assert_eq!(request.method(), hyper::Method::POST);
            let id = path
                .strip_prefix("/containers/")
                .unwrap()
                .strip_suffix("/stop")
                .unwrap();
            let mut state = lock(&daemon);
            state.stopped.push(id.to_owned());
            state.containers.retain(|c| c["Id"] != id);
            json!({})
        }
        _ => json!({}),
    };

    Ok(Response::new(Full::new(Bytes::from(reply.to_string()))))
}

/// Sends one request on a connection of its own to the session's socket.
async fn send(socket: &Path, request: Request<Full<Bytes>>) -> Response<Incoming> {
    let stream = UnixStream::connect(socket).await.unwrap();
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .unwrap();
    tokio::spawn(connection.with_upgrades());
    sender.send_request(request).await.unwrap()
}

async fn create(socket: &Path, labels: Value) {
    let definition = json!({ "Image": "nginx", "Labels": labels }).to_string();
    let request = Request::post("/v1.47/containers/create")
        .header(header::HOST, "docker")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Full::new(Bytes::from(definition)))
        .unwrap();
    assert!(send(socket, request).await.status().is_success());
}

#[tokio::test]
async fn only_automatic_stop_requires_the_temp_label() {
    let dir = tempfile::tempdir().unwrap();
    let upstream = dir.path().join("docker.sock");
    let state = daemon(&upstream);
    let docker = Docker::listen(dir.path(), upstream).unwrap();
    let host = docker.host();
    let socket = Path::new(host.strip_prefix("unix://").unwrap());
    create(
        socket,
        json!({"beep.temp": "true", "com.docker.compose.service": "web"}),
    )
    .await;
    let compose = lock(&state).containers[0]["Labels"].clone();
    assert_eq!(compose["com.docker.compose.service"], "web");
    assert_eq!(compose["beep.temp"], "true");

    let token = &compose[LABEL];
    lock(&state).containers = vec![
        json!({"Id": "a1", "Labels": {LABEL: token}}),
        json!({"Id": "a2", "Labels": {LABEL: token}}),
        json!({"Id": "a3", "Labels": {LABEL: token, "beep.temp": "false"}}),
        json!({"Id": "a4", "Labels": {LABEL: token, "beep.temp": "TRUE"}}),
        json!({"Id": "a5", "Labels": {LABEL: token, "beep.temp": true}}),
        json!({"Id": "b1", "Labels": {LABEL: token, "beep.temp": "true"}}),
        json!({"Id": "b2", "Labels": compose}),
        json!({"Id": "c1", "Labels": {LABEL: "other", "beep.temp": "true"}}),
    ];

    let processes = Processes::new(None, Some(docker));
    let (_session, live) = watch::channel(Live::default());
    let _task = processes.watch(live);

    let running = processes.list().await.unwrap();
    let ids: Vec<_> = running.containers.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["a1", "a2", "a3", "a4", "a5", "b1", "b2"]);
    assert!(processes.stop_container("c1").await.is_err());
    processes.stop_container("a1").await.unwrap();
    assert_eq!(lock(&state).stopped, ["a1"]);

    processes.close().await;
    let mut stopped = lock(&state).stopped.clone();
    stopped.sort();
    assert_eq!(stopped, ["a1", "b1", "b2"]);
}
