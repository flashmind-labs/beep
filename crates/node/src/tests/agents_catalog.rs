use super::*;
use std::collections::BTreeMap;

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

#[tokio::test(start_paused = true)]
async fn a_rediscovered_agent_stays_turned_off() {
    use beep_proto::node::harness::HarnessConfig;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let catalog = Catalog::default();
    catalog.set_settings(AgentSettings {
        harnesses: vec![HarnessConfig {
            enabled: false,
            ..HarnessConfig::new("flsh")
        }],
        ..AgentSettings::default()
    });

    let scans = Arc::new(AtomicUsize::new(0));
    let count = scans.clone();
    *crate::lock(&catalog.detector) = Some(Arc::new(move || {
        // The CLI is absent on the first scan and installed by the next.
        let installed = count.fetch_add(1, Ordering::Relaxed) > 0;
        Detection {
            kinds: if installed {
                vec![kind("flsh")]
            } else {
                Vec::new()
            },
            lacking: Vec::new(),
            on_own_node: Vec::new(),
        }
    }));

    let (named, auto) = tokio::join!(catalog.harness_models("flsh"), catalog.auto_or_refusal());
    assert_eq!(
        named.unwrap_err(),
        "This machine has no flsh agent. It has: ."
    );
    assert_eq!(
        auto.unwrap_err(),
        "This machine has no coding agents available."
    );
    assert_eq!(scans.load(Ordering::Relaxed), 1);

    tokio::time::advance(Duration::from_secs(2)).await;
    let refused = catalog.harness_models("flsh").await.unwrap_err();
    assert_eq!(refused, "flsh is turned off on this machine");
    assert_eq!(scans.load(Ordering::Relaxed), 2);
}
