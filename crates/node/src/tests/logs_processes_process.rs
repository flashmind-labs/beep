use super::*;

#[test]
fn only_what_a_process_is_called_makes_it_an_mcp_server() {
    let mcp = |command: &str| {
        Process {
            pid: 1,
            parent: 0,
            group: 1,
            birth: 0,
            started_at: 0,
            command: command.into(),
        }
        .mcp_server()
    };

    for server in [
        "pch mcp",
        "/usr/bin/mcp-server-git --repository /srv/project",
        "npx -y @playwright/mcp@latest",
        "node /srv/project/node_modules/@playwright/mcp/cli.js",
        "uvx mcp-server-fetch",
        "python3 -m mcp_server_git",
    ] {
        assert!(mcp(server), "{server}");
    }

    for work in [
        "node /srv/mcp/server.js",
        "node server.js --config mcp.json",
        "vite --root /srv/mcp-demo",
        "python3 -m http.server --directory mcp-docs",
        "npm run dev",
    ] {
        assert!(!mcp(work), "{work}");
    }
}
