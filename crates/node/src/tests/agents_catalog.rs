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
