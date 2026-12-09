use super::*;

fn keys(json: &str) -> Vec<FoundKey> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    std::fs::write(&path, json).unwrap();

    keys_in(&path, "pi")
}

#[test]
fn only_literal_api_keys_are_taken() {
    let found = keys(
        r#"{
            "openrouter": {"type": "api_key", "key": "sk-or-1"},
            "mistral": {"type": "api_key", "key": "!op read secret"},
            "zai": {"type": "api_key", "key": "${ZAI_KEY}"},
            "google": {"type": "oauth", "access": "a", "refresh": "r"},
            "anthropic": {"type": "api_key", "key": "sk-ant-1"},
            "openai": {"type": "api_key", "key": "sk-1"},
            "groq": {"type": "api_key", "key": "gsk-1"},
            "moonshotai": {"type": "api", "key": " mk-1 "}
        }"#,
    );
    let taken: Vec<(ApiKey, &str)> = found
        .iter()
        .map(|key| (key.provider, key.secret.expose()))
        .collect();

    assert_eq!(
        taken,
        vec![(ApiKey::Moonshot, "mk-1"), (ApiKey::OpenRouter, "sk-or-1")]
    );
}

#[test]
fn a_missing_or_broken_file_offers_nothing() {
    assert!(keys("not json").is_empty());
    assert!(keys_in(Path::new("/nonexistent/auth.json"), "pi").is_empty());
}

#[test]
fn references_and_keys_the_desktop_would_refuse_are_not_literal() {
    for key in [
        "!op read x",
        "${NAME}",
        "$NAME",
        "sk-$NAME",
        "has a space",
        "",
        "  ",
    ] {
        assert!(!literal(key), "{key:?}");
    }

    assert!(literal("sk-or-v1-abc"));
}
