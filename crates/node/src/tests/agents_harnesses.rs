use super::*;
use beep_proto::{FlshAutoCompact, FlshModelRule, FlshQuantization};
use std::collections::BTreeMap;

fn kind(name: &str) -> AgentKind {
    AgentKind {
        name: name.into(),
        program: "codex-acp".into(),
        args: vec!["--acp".into()],
        env: BTreeMap::from([("INITIAL_AGENT_MODE".into(), "agent-full-access".into())]),
        compact: None,
        compact_models: Vec::new(),
        default_model: None,
        bridge: None,
    }
}

#[test]
fn opencode_starts_with_the_openrouter_routing() {
    let settings = Settings::default();
    settings.set(AgentSettings {
        harnesses: Vec::new(),
        flsh: Some(FlshSettings {
            zdr: Some(true),
            ..FlshSettings::default()
        }),
        ..AgentSettings::default()
    });
    let opencode = settings.configured(&kind("opencode")).unwrap();
    let config: serde_json::Value = serde_json::from_str(&opencode.env[OPENCODE_CONFIG]).unwrap();
    assert_eq!(
        config,
        serde_json::json!({"provider": {"openrouter": {"options": {"extraBody": {"provider": {"zdr": true}}}}}})
    );
    // A vendor rule with its own quantizations keeps the shared list out.
    settings.set(AgentSettings {
        harnesses: Vec::new(),
        flsh: Some(FlshSettings {
            zdr: Some(true),
            quantizations: vec![FlshQuantization::Fp8],
            models: vec![FlshModelRule {
                model: "openrouter:anthropic/*".parse().unwrap(),
                autocompact: FlshAutoCompact {
                    enabled: true,
                    tokens: None,
                },
                inherits_compaction: true,
                quantizations: Some(vec![FlshQuantization::Unknown]),
                only: None,
            }],
            ..FlshSettings::default()
        }),
        ..AgentSettings::default()
    });
    let opencode = settings.configured(&kind("opencode")).unwrap();
    let config: serde_json::Value = serde_json::from_str(&opencode.env[OPENCODE_CONFIG]).unwrap();
    assert_eq!(
        config["provider"]["openrouter"]["options"]["extraBody"]["provider"],
        serde_json::json!({"zdr": true})
    );
    assert!(
        !settings
            .configured(&kind("codex"))
            .unwrap()
            .env
            .contains_key(OPENCODE_CONFIG)
    );
}

#[test]
fn sign_ins_are_read_from_each_status() {
    let claude = r#"{"loggedIn":true,"email":"you@example.com","subscriptionType":"max"}"#;
    let read = read_sign_in("claude", true, claude);
    assert_eq!(read.signed_in, Some(true));
    assert_eq!(read.account.as_deref(), Some("you@example.com"));
    assert_eq!(read.plan.as_deref(), Some("max"));
    let out = read_sign_in("claude", true, r#"{"loggedIn":false}"#);
    assert_eq!(out.signed_in, Some(false));
    assert_eq!(out.account, None);
    assert_eq!(
        read_sign_in("codex", true, "Logged in using ChatGPT").signed_in,
        Some(true)
    );
    assert_eq!(
        read_sign_in("codex", false, "Not logged in").signed_in,
        Some(false)
    );
    assert_eq!(read_sign_in("pi", true, "").signed_in, None);
}

#[test]
fn grok_takes_the_users_arguments_before_stdio() {
    let settings = Settings::default();
    settings.set(AgentSettings {
        harnesses: vec![HarnessConfig {
            args: vec!["--model".into(), "grok-4.5".into()],
            ..HarnessConfig::new("grok")
        }],
        ..AgentSettings::default()
    });
    let mut grok = kind("grok");
    grok.args = vec!["agent".into(), "stdio".into()];

    assert_eq!(
        settings.configured(&grok).unwrap().args,
        ["agent", "--model", "grok-4.5", "stdio"]
    );
}
