use super::*;
use beep_proto::{FlshAutoCompact, FlshModelRule, FlshSort};

fn read_yaml(path: &Path) -> serde_json::Value {
    let text = fs::read_to_string(path).expect("models yaml reads");
    let yaml: Value = serde_yaml::from_str(&text).expect("valid yaml");
    serde_json::to_value(yaml).expect("converts to json")
}

fn rule(
    name: &str,
    quantizations: Option<Vec<FlshQuantization>>,
    only: Option<Vec<&str>>,
) -> FlshModelRule {
    FlshModelRule {
        model: name.parse().expect("valid model"),
        autocompact: FlshAutoCompact {
            enabled: true,
            tokens: None,
        },
        inherits_compaction: true,
        quantizations,
        only: only.map(|items| items.into_iter().map(str::to_owned).collect()),
    }
}

#[test]
fn omp_routing_syncs_zdr_wildcards_and_preserves_user_yaml() {
    let dir = tempfile::tempdir().unwrap();
    let unused = dir.path().join("unused");
    apply(&unused, None).unwrap();
    assert!(!unused.exists());

    let existing = dir.path().join("models.yaml");
    fs::write(
        &existing,
        "providers:\n  example:\n    baseUrl: https://provider.example/v1\n  openrouter:\n    modelOverrides:\n      vendor/mine:\n        name: Mine\n",
    )
    .unwrap();

    let settings = FlshSettings {
        zdr: Some(true),
        quantizations: vec![FlshQuantization::Fp8, FlshQuantization::Bf16],
        sort: Some(FlshSort::Throughput),
        allow_fallbacks: Some(false),
        models: vec![
            rule(
                "openrouter:vendor/exact",
                Some(vec![FlshQuantization::Fp4]),
                Some(vec!["together"]),
            ),
            rule("openrouter:vendor/*", Some(Vec::new()), None),
        ],
        ..FlshSettings::default()
    };

    apply(dir.path(), Some(&settings)).unwrap();
    assert!(!dir.path().join("models.yml").exists());
    let env_path = dir.path().join(".env");
    assert_eq!(
        fs::read_to_string(&env_path).unwrap(),
        "PI_OPENROUTER_RESPONSES=0\n"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&env_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    let raw = fs::read_to_string(&existing).unwrap();
    let wildcard_pos = raw.find("vendor/*").expect("wildcard written");
    let exact_pos = raw.find("vendor/exact").expect("exact written");
    assert!(
        wildcard_pos < exact_pos,
        "wildcards must precede exact keys:\n{raw}"
    );

    let written = read_yaml(&existing);
    assert_eq!(
        written["providers"]["example"]["baseUrl"],
        serde_json::json!("https://provider.example/v1")
    );
    assert_eq!(
        written["providers"]["openrouter"]["modelOverrides"]["vendor/mine"]["name"],
        serde_json::json!("Mine")
    );
    assert_eq!(
        written["providers"]["openrouter"]["compat"]["extraBody"]["provider"],
        serde_json::json!({
            "zdr": true,
            "quantizations": ["fp8", "bf16"],
            "sort": "throughput",
            "allow_fallbacks": false,
        })
    );
    assert_eq!(
        written["providers"]["openrouter"]["modelOverrides"]["vendor/exact"]["compat"]["extraBody"]
            ["provider"],
        serde_json::json!({
            "quantizations": ["fp4"],
            "only": ["together"],
        })
    );

    // Clearing routing removes Beep's .env when no user lines exist.
    apply(dir.path(), Some(&FlshSettings::default())).unwrap();
    assert!(!env_path.exists());
    let cleared = read_yaml(&existing);
    assert_eq!(
        cleared,
        serde_json::json!({
            "providers": {
                "example": {"baseUrl": "https://provider.example/v1"},
                "openrouter": {
                    "modelOverrides": {
                        "vendor/mine": {"name": "Mine"}
                    }
                }
            }
        })
    );

    // User lines in .env stay intact, and user overrides are respected.
    fs::write(&env_path, "# user env\nOPENROUTER_API_KEY=test-key").unwrap();
    apply(dir.path(), Some(&settings)).unwrap();
    assert_eq!(
        fs::read_to_string(&env_path).unwrap(),
        "# user env\nOPENROUTER_API_KEY=test-key\nPI_OPENROUTER_RESPONSES=0\n"
    );
    apply(dir.path(), None).unwrap();
    assert_eq!(
        fs::read_to_string(&env_path).unwrap(),
        "# user env\nOPENROUTER_API_KEY=test-key\n"
    );

    fs::write(&env_path, "PI_OPENROUTER_RESPONSES=1\n").unwrap();
    apply(dir.path(), Some(&settings)).unwrap();
    assert_eq!(
        fs::read_to_string(&env_path).unwrap(),
        "PI_OPENROUTER_RESPONSES=1\n"
    );
    apply(dir.path(), None).unwrap();
    assert_eq!(
        fs::read_to_string(&env_path).unwrap(),
        "PI_OPENROUTER_RESPONSES=1\n"
    );

    // Adding OMP_OPENROUTER_RESPONSES while Beep owns PI_OPENROUTER_RESPONSES=0
    // removes Beep's line instead of orphaning it.
    fs::remove_file(&env_path).unwrap();
    apply(dir.path(), Some(&settings)).unwrap();
    assert_eq!(
        fs::read_to_string(&env_path).unwrap(),
        "PI_OPENROUTER_RESPONSES=0\n"
    );
    fs::write(
        &env_path,
        "PI_OPENROUTER_RESPONSES=0\nOMP_OPENROUTER_RESPONSES=1\n",
    )
    .unwrap();
    apply(dir.path(), Some(&settings)).unwrap();
    assert_eq!(
        fs::read_to_string(&env_path).unwrap(),
        "OMP_OPENROUTER_RESPONSES=1\n"
    );
}
