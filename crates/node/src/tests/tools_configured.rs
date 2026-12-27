use super::*;

use beep_proto::node::mcp_servers::{Connection, Settings};

fn save(name: &str, settings: Settings, previous: Option<Box<EditableServer>>) -> Change {
    Change::Save {
        previous,
        server: Box::new(EditableServer {
            name: name.into(),
            settings,
        }),
    }
}

fn editable(server: Server) -> Result<Box<EditableServer>> {
    Ok(Box::new(EditableServer {
        name: server.name,
        settings: server.settings.context("missing settings")?,
    }))
}

#[test]
fn codex_reads_native_entries_and_copies_one_with_its_advanced_settings() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("source.toml");
    let target = dir.path().join("target.toml");
    fs::write(
        &source,
        r#"# source settings
model = "example-model"

[mcp_servers.docs]
url = "https://tools.example.test/mcp"
enabled = false
bearer_token_env_var = "DOCS_TOKEN"
startup_timeout_ms = 2500
enabled_tools = ["read"]

[mcp_servers.docs.tools.read]
approval_mode = "prompt"

[mcp_servers.local]
command = "local-mcp"
"#,
    )?;
    fs::write(
        &target,
        r#"# keep this comment
model = "other-model"

[mcp_servers.docs]
url = "https://old.example.test/mcp"

[mcp_servers.keep]
command = "keep-mcp"
"#,
    )?;

    let stored = Document::parse(Harness::Codex, &read(&source)?)?.servers(Harness::Codex)?;
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[0].name, "docs");
    let previous = editable(stored[0].clone())?;
    let mut settings = previous.settings.clone();
    assert!(!settings.enabled);
    let options = settings.codex.as_mut().context("missing Codex settings")?;
    assert_eq!(options.startup_timeout_sec, Some(2.5));
    assert_eq!(
        options.enabled_tools.as_deref(),
        Some(&["read".to_owned()][..])
    );
    options.startup_timeout_sec = Some(8.5);
    options.enabled_tools = Some(Vec::new());
    let Connection::Remote(remote) = &mut settings.connection else {
        panic!("expected HTTP")
    };
    assert_eq!(remote.bearer_token_env_var.as_deref(), Some("DOCS_TOKEN"));
    remote
        .headers
        .insert("X-Example".to_owned(), SecretText::new("example"));
    change(
        &source,
        Harness::Codex,
        save("docs", settings, Some(previous)),
    )?;

    let entry = Document::parse(Harness::Codex, &read(&source)?)?
        .native("docs")?
        .context("missing native entry")?;
    assert!(entry.config.expose().contains("[tools.read]"));
    assert!(matches!(
        change(&target, Harness::Codex, Change::Apply(entry))?,
        Reply::Applied
    ));
    let written = read(&target)?;
    assert!(written.contains("# keep this comment"));
    let config: toml::Value = toml::from_str(&written)?;
    assert_eq!(config["model"].as_str(), Some("other-model"));
    assert_eq!(
        config["mcp_servers"]["docs"]["enabled"].as_bool(),
        Some(false)
    );
    assert_eq!(
        config["mcp_servers"]["docs"]["http_headers"]["X-Example"].as_str(),
        Some("example")
    );
    assert_eq!(
        config["mcp_servers"]["docs"]["bearer_token_env_var"].as_str(),
        Some("DOCS_TOKEN")
    );
    assert_eq!(
        config["mcp_servers"]["docs"]["startup_timeout_sec"].as_float(),
        Some(8.5)
    );
    assert!(
        config["mcp_servers"]["docs"]
            .get("startup_timeout_ms")
            .is_none()
    );
    assert!(
        config["mcp_servers"]["docs"]["enabled_tools"]
            .as_array()
            .is_some_and(Vec::is_empty)
    );
    assert_eq!(
        config["mcp_servers"]["docs"]["tools"]["read"]["approval_mode"].as_str(),
        Some("prompt")
    );
    assert_eq!(
        config["mcp_servers"]["keep"]["command"].as_str(),
        Some("keep-mcp")
    );
    Ok(())
}

#[test]
fn a_stale_edit_keeps_newer_fields_and_returns_the_current_servers() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("config.toml");
    let original = "[mcp_servers.tool]\ncommand = 'first-mcp'\n";
    let previous = editable(
        Document::parse(Harness::Codex, original)?
            .servers(Harness::Codex)?
            .pop()
            .context("missing server")?,
    )?;
    let mut draft = previous.settings.clone();
    draft.enabled = false;
    let current = "[mcp_servers.tool]\ncommand = 'newer-mcp'\n";
    fs::write(&path, current)?;

    let Reply::Conflict(mut servers) =
        change(&path, Harness::Codex, save("tool", draft, Some(previous)))?
    else {
        bail!("expected a conflict");
    };
    assert_eq!(read(&path)?, current);

    let latest = editable(servers.pop().context("missing server")?)?;
    let mut draft = latest.settings.clone();
    draft.enabled = false;
    fs::write(
        &path,
        format!(
            "{current}env_vars = ['SPECIAL_ENV']\n\n[mcp_servers.neighbor]\ncommand = 'neighbor-mcp'\n"
        ),
    )?;
    assert!(matches!(
        change(&path, Harness::Codex, save("tool", draft, Some(latest)))?,
        Reply::Servers(_)
    ));
    let config: toml::Value = toml::from_str(&read(&path)?)?;
    let servers = &config["mcp_servers"];
    assert_eq!(servers["tool"]["command"].as_str(), Some("newer-mcp"));
    assert_eq!(servers["tool"]["enabled"].as_bool(), Some(false));
    assert_eq!(servers["tool"]["env_vars"][0].as_str(), Some("SPECIAL_ENV"));
    assert_eq!(
        servers["neighbor"]["command"].as_str(),
        Some("neighbor-mcp")
    );
    Ok(())
}
