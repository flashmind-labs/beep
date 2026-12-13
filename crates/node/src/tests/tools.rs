use super::*;
use crate::agents::{
    calls::SERVER_NAME,
    mcp_launch::{Invocation, Launch, SOCKET_ENV, TOKEN_ENV},
};
use agent_client_protocol::v1::schema::McpServer;

#[test]
fn a_token_is_good_for_its_own_session_only() {
    let launch = Launch::new("/usr/local/bin/beep-node".into(), "/srv/node".into());
    let token = launch
        .token(&SessionId::from("a3f9c1"))
        .to_hex()
        .to_string();
    assert!(launch.verify(&SessionId::from("a3f9c1"), &token));
    assert!(!launch.verify(&SessionId::from("b4e0d2"), &token));
    assert!(!launch.verify(&SessionId::from("a3f9c1"), "not hex"));
    let other = Launch::new("/usr/local/bin/beep-node".into(), "/srv/node".into());
    assert!(
        !other.verify(&SessionId::from("a3f9c1"), &token),
        "a new run has a new key"
    );
    let McpServer::Stdio(server) = launch.server(&SessionId::from("a3f9c1")) else {
        panic!("the server is not a command");
    };
    assert_eq!(server.name, SERVER_NAME);
    assert_eq!(
        server.args,
        ["--dir", "/srv/node", "mcp", "--session", "a3f9c1"]
    );
    assert_eq!(server.env[0].name, TOKEN_ENV);
    assert_eq!(server.env[0].value, token);
}

#[test]
fn a_session_connects_to_the_socket_the_node_bound() {
    let user = "a".repeat(64);
    let dir = PathBuf::from(format!(
        "/Users/{user}/Library/Application Support/com.flashmind.beep.desktop/node"
    ));
    let launch = Launch::new("/srv/Beep.app/Contents/MacOS/beep".into(), dir.clone());
    let McpServer::Stdio(server) = launch.server(&SessionId::from("a3f9c1")) else {
        panic!("the server is not a command");
    };
    let named = server
        .env
        .iter()
        .find(|var| var.name == SOCKET_ENV)
        .expect("the socket is named");
    assert_eq!(Path::new(&named.value), launch.socket);
    assert!(named.value.len() < 104, "{}", named.value);
    assert_eq!(
        connect_to(Some(named.value.clone().into()), &dir),
        launch.socket
    );
    // A session started before the node named its socket.
    assert_eq!(connect_to(None, &dir), launch.socket);
    assert_eq!(
        connect_to(None, Path::new("/srv/node")),
        Path::new("/srv/node/mcp.sock")
    );
}

#[test]
fn a_sessions_arguments_read_back_as_its_invocation() {
    let launch = Launch::new(
        "/srv/Beep.app/Contents/MacOS/beep".into(),
        "/srv/node".into(),
    );
    let McpServer::Stdio(server) = launch.server(&SessionId::from("a3f9c1")) else {
        panic!("the server is not a command");
    };
    assert_eq!(
        Invocation::parse(&server.args),
        Some(Invocation {
            dir: "/srv/node".into(),
            session: "a3f9c1".into(),
        })
    );
}

#[cfg(unix)]
#[tokio::test]
async fn bind_gives_the_launch_of_the_socket_it_listens_on() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let socket = bind(dir.path()).expect("the socket binds");
    let launch = socket.launch();

    assert_eq!(launch.dir, std::path::absolute(dir.path()).unwrap());
    assert!(
        launch.socket.exists(),
        "the listener made the socket the launch names"
    );
    assert!(crate::run::local_socket::is_listening(&launch.socket));

    // A node that left a socket behind is replaced by the next bind, as
    // `Listener::bind` replaces a stopped node's socket.
    let again = bind(dir.path()).expect("a stale socket is replaced");
    assert_eq!(again.launch().socket, launch.socket);
}

#[tokio::test]
async fn a_socket_that_cannot_bind_gives_no_launch() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let file = dir.path().join("not-a-folder");
    std::fs::write(&file, "").expect("a file");

    assert!(bind(&file).is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn serve_accepts_more_than_sixty_four_concurrent_mcp_connections() {
    use crate::agents::{AgentKind, Agents, Begin, Parts};
    use std::collections::BTreeMap;

    const ADAPTER: &str = r#"
id() { printf '%s\n' "$line" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p'; }
reply() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$(id)" "$1"; }
while read -r line; do
  case "$line" in
    *'"initialize"'*) reply '{"protocolVersion":1,"agentCapabilities":{}}' ;;
    *'"session/new"'*) reply '{"sessionId":"s-mcp"}' ;;
    *'"session/prompt"'*) reply '{"stopReason":"end_turn"}' ;;
    *'"id"'*) reply '{}' ;;
  esac
done
"#;

    let dir = tempfile::tempdir().expect("a temp folder");
    let kind = AgentKind {
        name: "fake".into(),
        program: "sh".into(),
        args: vec!["-c".into(), ADAPTER.into(), "fake-adapter".into()],
        env: BTreeMap::new(),
        compact: None,
        compact_models: Vec::new(),
        default_model: None,
        bridge: None,
    };
    let mut node = Node::test(dir.path()).await;
    node.agents = Arc::new(Agents::new(Parts {
        kinds: vec![kind.clone()],
        mesh: node.mesh.clone(),
        ..Parts::default()
    }));
    let session = node
        .agents
        .starter
        .start(&kind, Some(&dir.path().to_string_lossy()), Begin::default())
        .await
        .expect("the session starts");
    let id = session.id.clone();

    let socket = bind(dir.path()).expect("the socket binds");
    let launch = socket.launch();
    let token = launch.token(&id).to_hex().to_string();
    let _server = serve(socket, node.clone());

    let mut held = Vec::new();
    for number in 0..70u32 {
        let stream = local_socket::connect(&launch.socket)
            .await
            .expect("the MCP socket connects");
        let (read, mut write) = tokio::io::split(stream);
        let mut reader = BufReader::new(read);
        let hello = serde_json::json!({ "session": id, "token": token });
        write
            .write_all(format!("{hello}\n").as_bytes())
            .await
            .expect("hello writes");
        let ping = serde_json::json!({ "jsonrpc": "2.0", "id": number, "method": "ping" });
        write
            .write_all(format!("{ping}\n").as_bytes())
            .await
            .expect("ping writes");
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .await
            .expect("the MCP server answers past 64 open connections");
        let reply: Value = serde_json::from_str(&line).expect("valid JSON-RPC reply");
        assert_eq!(reply["id"], number);
        held.push((reader, write));
    }

    drop(held);
    node.agents.shutdown().await;
}
