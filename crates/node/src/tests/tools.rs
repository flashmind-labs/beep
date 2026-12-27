use super::*;
use crate::agents::{
    calls::SERVER_NAME,
    mcp_launch::{Launch, TOKEN_ENV},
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
