use super::*;
use crate::agents::{Agents, Parts};
use std::collections::BTreeMap;
#[cfg(unix)]
use std::time::Duration;

fn kind(name: &str) -> AgentKind {
    AgentKind {
        name: name.to_owned(),
        program: name.to_owned(),
        args: Vec::new(),
        env: BTreeMap::new(),
        compact: None,
        compact_models: Vec::new(),
        default_model: None,
        bridge: None,
    }
}

#[test]
fn a_new_detection_wakes_the_followers_once_and_only_when_it_differs() {
    let agents = Agents::new(Parts {
        kinds: vec![kind("claude")],
        ..Parts::default()
    });
    let mut changed = agents.catalog.kinds_changed();
    watched::read_and_update(&mut changed, |_| ());

    agents.catalog.set_kinds(vec![kind("claude")]);
    assert!(!changed.has_changed().unwrap());

    agents.catalog.set_kinds(vec![kind("claude"), kind("pi")]);
    assert!(changed.has_changed().unwrap());
    assert_eq!(agents.catalog.kinds().len(), 2);
}

#[test]
fn a_session_offers_models_only_when_it_runs_the_current_launch() {
    let mut old = kind("claude");
    old.args = vec!["old/adapter".into()];
    let mut new = kind("claude");
    new.args = vec!["new/adapter".into()];
    let agents = Agents::new(Parts {
        kinds: vec![new.clone()],
        ..Parts::default()
    });
    let launched = |kind: &AgentKind| super::Offering::new(agents.catalog.clone(), kind).launch;

    assert!(agents.catalog.runs_current("claude", &launched(&new)));
    assert!(!agents.catalog.runs_current("claude", &launched(&old)));
}

/// The adapter writes the `session/new` request it got into the file named
/// by its first argument, then answers like an idle agent.
#[cfg(unix)]
const RECORDING_ADAPTER: &str = r#"
id() { printf '%s\n' "$line" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p'; }
reply() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$(id)" "$1"; }
read -r line
reply '{"protocolVersion":1,"agentCapabilities":{}}'
read -r line
printf '%s\n' "$line" > "$1"
reply '{"sessionId":"s"}'
while read -r line; do reply '{}'; done
"#;

/// What the agent was told of MCP servers when a session started on a node
/// whose catalog holds `launch`.
#[cfg(unix)]
async fn mcp_servers_told(launch: Option<Arc<Launch>>) -> serde_json::Value {
    use beep_proto::node::agent::Status;

    let dir = tempfile::tempdir().expect("a temp folder");
    let log = dir.path().join("new.json");
    let mut kind = kind("claude");
    kind.program = "sh".into();
    kind.args = vec![
        "-c".into(),
        RECORDING_ADAPTER.into(),
        "adapter".into(),
        log.display().to_string(),
    ];
    let agents = Agents::new(Parts {
        kinds: vec![kind.clone()],
        launch,
        ..Parts::default()
    });
    let session = agents
        .starter
        .start(&kind, dir.path().to_str(), crate::agents::Begin::default())
        .await
        .expect("a session starts");
    let mut live = session.live.clone();
    tokio::time::timeout(
        Duration::from_secs(60),
        watched::wait_for(&mut live, |live| live.status() != Status::Starting),
    )
    .await
    .expect("the session left starting")
    .expect("the session lives");
    let told: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&log).expect("the adapter was asked"))
            .expect("json");

    told["params"]["mcpServers"].clone()
}

#[cfg(unix)]
#[tokio::test]
async fn a_session_gets_the_mcp_server_only_when_the_catalog_holds_its_launch() {
    let none = mcp_servers_told(None).await;
    assert_eq!(none, serde_json::json!([]));

    let dir = tempfile::tempdir().expect("a temp folder");
    let launch = Arc::new(Launch::new(
        PathBuf::from("beep-node"),
        dir.path().to_owned(),
    ));
    let some = mcp_servers_told(Some(launch)).await;
    assert_eq!(some.as_array().map(Vec::len), Some(1));
    assert_eq!(some[0]["name"], crate::agents::calls::SERVER_NAME);
}

#[test]
fn auto_picks_what_the_desktop_picks_from_the_catalog_alone() {
    let kinds = vec![kind("pi"), kind("claude")];
    let host = beep_proto::AgentHost {
        machine_id: String::new(),
        machine_name: String::new(),
        agents: kinds.iter().map(|kind| kind.name.clone()).collect(),
        workspace: None,
        home: None,
        capabilities: Vec::new(),
    };
    let picked = beep_mesh::machine::pick_agent(&host, None).expect("an agent is picked");

    let catalog = Catalog::new(kinds, None, Vec::new(), None, None);

    assert_eq!(catalog.auto_harness().map(|kind| kind.name), Some(picked));
}

#[cfg(unix)]
#[tokio::test]
async fn refreshing_harnesses_detects_a_harness_installed_while_running() {
    use std::os::unix::fs::PermissionsExt;

    let bin_dir = tempfile::tempdir().expect("a temp bin folder");
    let node_dir = tempfile::tempdir().expect("a temp node folder");
    let bin = bin_dir.path().to_path_buf();
    let find_in_bin = move |program: &str| {
        let candidate = bin.join(program);
        candidate.is_file().then_some(candidate)
    };
    let extra = vec![kind("custom")];
    let detector_bin = bin_dir.path().to_path_buf();
    let detector_node = node_dir.path().to_path_buf();
    let detector_extra = extra.clone();
    let detector: Detector = Arc::new(move || {
        let find = |program: &str| {
            let candidate = detector_bin.join(program);
            candidate.is_file().then_some(candidate)
        };
        super::super::kinds::detection_with(&detector_extra, Some(&detector_node), &find, false)
    });

    let initial = detector();
    let catalog = Catalog::new(initial.kinds, None, Vec::new(), None, None);
    *crate::lock(&catalog.detector) = Some(detector);

    let before = catalog.harnesses_with(false, &find_in_bin).await;
    let opencode_before = before
        .harnesses
        .iter()
        .find(|info| info.agent == "opencode")
        .expect("opencode in report");
    assert!(!opencode_before.installed);
    assert!(!opencode_before.runnable);
    assert!(catalog.named("opencode").is_none());
    assert!(!catalog.offers().iter().any(|offer| offer == "opencode/1"));

    let mut changed = catalog.kinds_changed();
    watched::read_and_update(&mut changed, |_| ());

    // Install OpenCode while the node is running.
    let cli = bin_dir.path().join("opencode");
    std::fs::write(&cli, "#!/bin/sh\necho 'opencode 1.2.3'\n").expect("write opencode");
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).expect("chmod opencode");

    // Non-refresh read uses the cached report and does not re-detect.
    let cached = catalog.harnesses_with(false, &find_in_bin).await;
    let opencode_cached = cached
        .harnesses
        .iter()
        .find(|info| info.agent == "opencode")
        .expect("opencode in cached report");
    assert!(!opencode_cached.runnable);
    assert!(!changed.has_changed().unwrap());
    assert!(catalog.named("opencode").is_none());

    // Refresh re-runs detection, updates the offered list, and reports it runnable.
    let after = catalog.harnesses_with(true, &find_in_bin).await;
    let opencode_after = after
        .harnesses
        .iter()
        .find(|info| info.agent == "opencode")
        .expect("opencode in refreshed report");
    assert!(opencode_after.installed);
    assert!(opencode_after.runnable);
    assert_eq!(opencode_after.version.as_deref(), Some("1.2.3"));
    assert!(opencode_after.program.is_some());
    assert!(changed.has_changed().unwrap());
    assert!(catalog.named("opencode").is_some());
    assert!(catalog.named("custom").is_some());
    assert!(catalog.offers().iter().any(|offer| offer == "opencode/1"));
}

#[tokio::test]
async fn redetect_wakes_adapter_install_when_a_new_harness_lacks_an_adapter() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let installed = Arc::new(AtomicBool::new(false));
    let seen = installed.clone();
    let detector: Detector = Arc::new(move || {
        let has_pi = seen.load(Ordering::SeqCst);
        let find = |program: &str| (has_pi && program == "pi").then(|| PathBuf::from("/bin/pi"));
        super::super::kinds::detection_with(&[], None, &find, false)
    });

    let catalog = Catalog::new(Vec::new(), None, Vec::new(), None, None);
    *crate::lock(&catalog.detector) = Some(detector);

    // Nothing installed yet: redetect does not wake adapter install.
    catalog.redetect().await;
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(20),
            catalog.adapters.again.notified(),
        )
        .await
        .is_err()
    );

    // Install pi without its adapter: redetect wakes the adapter installer.
    installed.store(true, Ordering::SeqCst);
    catalog.redetect().await;
    tokio::time::timeout(
        std::time::Duration::from_secs(1),
        catalog.adapters.again.notified(),
    )
    .await
    .expect("adapter installer woken for pi");
}

#[tokio::test]
async fn follow_settings_writes_flsh_and_pi_configs_on_arrival_and_detection() {
    use beep_proto::{
        FlshAutoCompact, FlshModelRule, FlshQuantization, FlshSettings,
        node::harness::HarnessConfig,
    };

    async fn wait_for_file(path: &std::path::Path, needle: &str) -> String {
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                if let Ok(text) = std::fs::read_to_string(path)
                    && text.contains(needle)
                {
                    return text;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {needle} in {}", path.display()))
    }

    let home = tempfile::tempdir().expect("temp home");
    let flsh_home = tempfile::tempdir().expect("flsh home");
    let pi_home = tempfile::tempdir().expect("pi home");

    let catalog = Arc::new(Catalog::new(
        vec![kind("flsh")],
        None,
        Vec::new(),
        None,
        None,
    ));
    let follower = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(
        catalog
            .clone()
            .follow_settings(Some(home.path().to_path_buf())),
    ));

    let harnesses = || {
        vec![
            HarnessConfig {
                home: Some(flsh_home.path().display().to_string()),
                ..HarnessConfig::new("flsh")
            },
            HarnessConfig {
                home: Some(pi_home.path().display().to_string()),
                ..HarnessConfig::new("pi")
            },
        ]
    };

    catalog.set_settings(AgentSettings {
        harnesses: harnesses(),
        flsh: Some(FlshSettings {
            zdr: Some(true),
            quantizations: vec![FlshQuantization::Fp8],
            models: vec![FlshModelRule {
                model: "openrouter:vendor/fast".parse().unwrap(),
                autocompact: FlshAutoCompact {
                    enabled: true,
                    tokens: None,
                },
                inherits_compaction: true,
                quantizations: Some(Vec::new()),
                only: Some(vec!["cloudflare".into()]),
            }],
            ..FlshSettings::default()
        }),
        ..AgentSettings::default()
    });
    // Nothing writes until the initial mesh snapshot has settled.
    tokio::task::yield_now().await;
    assert!(!flsh_home.path().join("config.toml").exists());

    catalog.settings_arrived();
    let flsh_cfg = wait_for_file(&flsh_home.path().join("config.toml"), "cloudflare").await;
    assert!(flsh_cfg.contains("zdr = true"), "{flsh_cfg}");
    assert!(flsh_cfg.contains("\"vendor/fast\" = []"), "{flsh_cfg}");
    assert!(!pi_home.path().join("models.json").exists());

    // Detecting pi later writes pi's models.json without waiting for a session start.
    catalog.set_kinds(vec![kind("flsh"), kind("pi")]);
    let pi_cfg = wait_for_file(&pi_home.path().join("models.json"), "cloudflare").await;
    assert!(pi_cfg.contains("\"vendor/fast\""), "{pi_cfg}");

    // Updating flsh settings rewrites both files immediately.
    catalog.set_settings(AgentSettings {
        harnesses: harnesses(),
        flsh: Some(FlshSettings {
            zdr: Some(false),
            ..FlshSettings::default()
        }),
        ..AgentSettings::default()
    });
    let updated_flsh = wait_for_file(&flsh_home.path().join("config.toml"), "zdr = false").await;
    assert!(!updated_flsh.contains("cloudflare"), "{updated_flsh}");
    let updated_pi = wait_for_file(&pi_home.path().join("models.json"), "\"zdr\": false").await;
    assert!(!updated_pi.contains("cloudflare"), "{updated_pi}");

    drop(follower);
}
