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
fn pi_reads_the_routing_where_it_looks() {
    let dir = tempfile::tempdir().unwrap();
    apply(dir.path(), &full(), Some(&[])).unwrap();
    let all: Vec<&str> = FlshQuantization::VARIANTS
        .iter()
        .map(|q| q.into())
        .collect();
    assert_eq!(
        read(dir.path()),
        json!({"providers": {"openrouter": {
            "compat": {"openRouterRouting": {
                "zdr": true,
                "quantizations": ["fp8", "bf16"],
                "sort": "throughput",
                "allow_fallbacks": false,
            }},
            "modelOverrides": {
                "vendor/any": {"compat": {"openRouterRouting": {"quantizations": all}}},
                "vendor/small": {"compat": {"openRouterRouting": {"quantizations": ["fp4"]}}},
            },
        }}})
    );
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

#[test]
fn clearing_everything_leaves_no_empty_provider() {
    let dir = tempfile::tempdir().unwrap();
    apply(dir.path(), &full(), Some(&[])).unwrap();
    apply(dir.path(), &FlshSettings::default(), Some(&[])).unwrap();
    assert_eq!(read(dir.path()), json!({}));
}

#[test]
fn no_routing_makes_no_file_and_the_same_routing_no_write() {
    let dir = tempfile::tempdir().unwrap();
    apply(dir.path(), &FlshSettings::default(), Some(&[])).unwrap();
    assert!(!dir.path().join(MODELS).exists());

    apply(dir.path(), &full(), Some(&[])).unwrap();
    let path = dir.path().join(MODELS);
    let first = fs::metadata(&path).unwrap().modified().unwrap();
    let text = fs::read_to_string(&path).unwrap();
    apply(dir.path(), &full(), Some(&[])).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), first);
}

#[test]
fn a_file_with_comments_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(MODELS);
    let text = "{\n  // mine\n  \"providers\": {}\n}\n";
    fs::write(&path, text).unwrap();
    let error = apply(dir.path(), &full(), Some(&[])).unwrap_err();
    assert!(format!("{error:#}").contains("not plain JSON"), "{error:#}");
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    assert!(!dir.path().join(OWNED).exists());
}

#[test]
fn vendor_wildcards_expand_with_exact_precedence_and_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = vec![
        "~openai/gpt-latest".to_owned(),
        "openai/gpt-5".to_owned(),
        "openai/gpt-specific".to_owned(),
        "deepseek/deepseek-v4".to_owned(),
    ];
    let mut settings = FlshSettings {
        quantizations: vec![FlshQuantization::Fp8],
        models: vec![
            rule("openrouter:openai/*", Some(vec![FlshQuantization::Unknown])),
            rule(
                "openrouter:openai/gpt-specific",
                Some(vec![FlshQuantization::Bf16]),
            ),
        ],
        ..FlshSettings::default()
    };

    apply(dir.path(), &settings, Some(&catalog)).unwrap();
    assert_eq!(
        read(dir.path())["providers"]["openrouter"]["modelOverrides"],
        json!({
            "~openai/gpt-latest": {"compat": {"openRouterRouting": {"quantizations": ["unknown"]}}},
            "openai/gpt-5": {"compat": {"openRouterRouting": {"quantizations": ["unknown"]}}},
            "openai/gpt-specific": {"compat": {"openRouterRouting": {"quantizations": ["bf16"]}}},
        })
    );

    // If listing pi's models fails transiently, existing wildcard entries stay.
    apply(dir.path(), &settings, None).unwrap();
    assert_eq!(
        read(dir.path())["providers"]["openrouter"]["modelOverrides"]["openai/gpt-5"],
        json!({"compat": {"openRouterRouting": {"quantizations": ["unknown"]}}})
    );

    // Removing the wildcard cleans up all expanded entries.
    settings
        .models
        .retain(|m| m.openrouter_vendor_wildcard().is_none());
    apply(dir.path(), &settings, Some(&catalog)).unwrap();
    assert_eq!(
        read(dir.path())["providers"]["openrouter"]["modelOverrides"],
        json!({
            "openai/gpt-specific": {"compat": {"openRouterRouting": {"quantizations": ["bf16"]}}},
        })
    );
}

#[test]
fn parse_openrouter_models_reads_pi_table() {
    let sample = "\
provider    model                       context  max-out  thinking  images
openrouter  ~openai/gpt-latest          1M       128K     yes       yes
openrouter  openai/gpt-5                1M       128K     yes       yes
openrouter  openai/gpt-5                1M       128K     yes       yes
anthropic   claude-opus                 1M       128K     yes       yes
";
    assert_eq!(
        parse_openrouter_models(sample),
        vec!["~openai/gpt-latest", "openai/gpt-5"]
    );
}

#[test]
fn only_provider_whitelist_expands_wildcards_and_cleans_up() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = vec![
        "anthropic/claude-opus-5.5".to_owned(),
        "anthropic/claude-sonnet-5.5".to_owned(),
    ];
    let mut settings = FlshSettings {
        models: vec![
            FlshModelRule {
                only: Some(vec!["google-vertex/global".to_owned()]),
                ..rule("openrouter:anthropic/*", None)
            },
            FlshModelRule {
                only: Some(vec!["anthropic".to_owned()]),
                ..rule("openrouter:anthropic/claude-opus-5.5", None)
            },
        ],
        ..FlshSettings::default()
    };
    assert!(has_vendor_wildcards(&settings));
    apply(dir.path(), &settings, Some(&catalog)).unwrap();
    assert_eq!(
        read(dir.path())["providers"]["openrouter"]["modelOverrides"],
        json!({
            "anthropic/claude-sonnet-5.5": {"compat": {"openRouterRouting": {"only": ["google-vertex/global"]}}},
            "anthropic/claude-opus-5.5": {"compat": {"openRouterRouting": {"only": ["anthropic"]}}},
        })
    );

    settings.models.clear();
    apply(dir.path(), &settings, Some(&catalog)).unwrap();
    assert!(
        read(dir.path())["providers"]["openrouter"]
            .get("modelOverrides")
            .is_none()
    );
}
