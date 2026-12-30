use super::*;
use beep_proto::{FlshAutoCompact, FlshModelRule, FlshSort};
use serde_json::json;

fn read(dir: &Path) -> Value {
    let text = fs::read_to_string(dir.join(MODELS)).expect("models.json reads");
    serde_json::from_str(&text).expect("models.json is JSON")
}

fn rule(name: &str, quantizations: Option<Vec<FlshQuantization>>) -> FlshModelRule {
    FlshModelRule {
        model: name.parse().expect("a valid model"),
        autocompact: FlshAutoCompact {
            enabled: true,
            tokens: None,
        },
        inherits_compaction: true,
        quantizations,
        only: None,
    }
}

fn full() -> FlshSettings {
    FlshSettings {
        zdr: Some(true),
        quantizations: vec![FlshQuantization::Fp8, FlshQuantization::Bf16],
        sort: Some(FlshSort::Throughput),
        allow_fallbacks: Some(false),
        models: vec![
            rule("openrouter:vendor/any", Some(Vec::new())),
            rule("openrouter:vendor/small", Some(vec![FlshQuantization::Fp4])),
            rule("openrouter:vendor/compact-only", None),
        ],
        ..FlshSettings::default()
    }
}

#[test]
fn the_users_own_keys_stay_and_cleared_ones_go() {
    let dir = tempfile::tempdir().unwrap();
    let mine = json!({"providers": {
        "openrouter": {
            "compat": {"openRouterRouting": {"data_collection": "deny", "sort": "price"}},
            "modelOverrides": {"vendor/mine": {"name": "Mine"}},
        },
        "example": {"baseUrl": "https://provider.example/v1"},
    }});
    fs::write(dir.path().join(MODELS), mine.to_string()).unwrap();
    apply(dir.path(), &full(), Some(&[])).unwrap();
    let written = read(dir.path());
    assert_eq!(
        written["providers"]["example"],
        mine["providers"]["example"]
    );
    assert_eq!(
        written["providers"]["openrouter"]["modelOverrides"]["vendor/mine"],
        json!({"name": "Mine"})
    );

    apply(dir.path(), &FlshSettings::default(), Some(&[])).unwrap();
    // The user's sort was replaced by Beep's, so clearing Beep's drops it.
    assert_eq!(
        read(dir.path()),
        json!({"providers": {
            "openrouter": {
                "compat": {"openRouterRouting": {"data_collection": "deny"}},
                "modelOverrides": {"vendor/mine": {"name": "Mine"}},
            },
            "example": {"baseUrl": "https://provider.example/v1"},
        }})
    );
}
