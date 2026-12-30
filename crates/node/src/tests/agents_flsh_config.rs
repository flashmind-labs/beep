use super::*;
use beep_proto::{FlshModelRule, FlshQuantization, FlshSort};
use flashmind_types::{Model, ProviderPreferences, ProviderSort, Quantization};
use std::collections::HashMap;

/// flsh's config as flsh reads it: the parts Beep writes, with flsh's own
/// types where they are public and its serde attributes copied where not
/// (flashmind-cli's `Config` and `AutoCompactSettings`).
#[derive(Debug, Deserialize)]
struct FlshConfig {
    openrouter: OpenRouterConfig,
    autocompact: Option<Rule>,
    #[serde(default)]
    auto_compact_models: HashMap<Model, Rule>,
}

#[derive(Debug, Deserialize)]
struct OpenRouterConfig {
    stream_idle_timeout_secs: std::num::NonZeroU32,
    routing: Option<ProviderPreferences>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(default)]
struct Rule {
    #[serde(rename = "enable", alias = "enabled")]
    enabled: bool,
    tokens: Option<u32>,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            enabled: true,
            tokens: None,
        }
    }
}

fn read(dir: &Path) -> String {
    fs::read_to_string(dir.join(CONFIG)).expect("the config reads")
}

fn as_flsh(dir: &Path) -> FlshConfig {
    toml::from_str(&read(dir)).expect("flsh reads the config")
}

fn model(name: &str) -> Model {
    name.parse().expect("a valid model")
}

fn rule(name: &str, enabled: bool, tokens: Option<u32>) -> FlshModelRule {
    FlshModelRule {
        model: name.parse().expect("a valid model"),
        autocompact: FlshAutoCompact { enabled, tokens },
        inherits_compaction: false,
        quantizations: None,
        only: None,
    }
}

fn full() -> FlshSettings {
    FlshSettings {
        stream_idle_timeout_secs: std::num::NonZeroU32::new(120),
        zdr: Some(true),
        quantizations: vec![FlshQuantization::Fp8, FlshQuantization::Bf16],
        sort: Some(FlshSort::Throughput),
        allow_fallbacks: Some(false),
        autocompact: Some(FlshAutoCompact {
            enabled: true,
            tokens: Some(300_000),
        }),
        models: vec![rule("openrouter:vendor/small", true, Some(60_000))],
    }
}

#[test]
fn flsh_reads_every_setting_beep_writes() {
    let dir = tempfile::tempdir().unwrap();
    apply(dir.path(), Some(&full())).unwrap();
    let config = as_flsh(dir.path());
    assert_eq!(config.openrouter.stream_idle_timeout_secs.get(), 120);
    let routing = config.openrouter.routing.expect("routing is set");
    assert_eq!(routing.zdr, Some(true));
    assert_eq!(routing.sort, Some(ProviderSort::Throughput));
    assert_eq!(routing.allow_fallbacks, Some(false));
    assert_eq!(
        routing.quantizations,
        [Quantization::Fp8, Quantization::Bf16]
    );
    assert_eq!(
        config.autocompact,
        Some(Rule {
            enabled: true,
            tokens: Some(300_000)
        })
    );
    assert_eq!(
        config.auto_compact_models[&model("openrouter:vendor/small")],
        Rule {
            enabled: true,
            tokens: Some(60_000)
        }
    );
    // Tables, not inline ones, as flsh writes them itself.
    let text = read(dir.path());
    assert!(text.contains("[openrouter.routing]"), "{text}");
    assert!(
        text.contains("[auto_compact_models.\"openrouter:vendor/small\"]"),
        "{text}"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(dir.path().join(CONFIG))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

const HAND_WRITTEN: &str = r#"# flsh settings
model = "openrouter:vendor/large"

[providers.openrouter]
api_key = "placeholder-key"  # kept as is

[openrouter.routing]
order = ["example-provider"]
data_collection = "deny"

[autocompact]
enabled = false

[auto_compact_models."openrouter:vendor/large"]
enabled = false
tokens = 90000
"#;

#[test]
fn the_users_own_keys_and_comments_stay() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(CONFIG), HAND_WRITTEN).unwrap();
    apply(dir.path(), Some(&full())).unwrap();
    let text = read(dir.path());
    for kept in [
        "# flsh settings\nmodel = \"openrouter:vendor/large\"\n",
        "[providers.openrouter]\napi_key = \"placeholder-key\"  # kept as is\n",
        "order = [\"example-provider\"]\ndata_collection = \"deny\"\n",
    ] {
        assert!(text.contains(kept), "{kept:?} went:\n{text}");
    }
    let config = as_flsh(dir.path());
    let routing = config.openrouter.routing.unwrap();
    assert_eq!(routing.order, ["example-provider"]);
    assert_eq!(routing.data_collection.as_deref(), Some("deny"));
    assert_eq!(routing.zdr, Some(true));
    // `enabled` is another name for `enable` there: both would not read.
    assert!(!text.contains("[autocompact]\nenabled"), "{text}");
    assert_eq!(config.autocompact.unwrap().tokens, Some(300_000));
}
