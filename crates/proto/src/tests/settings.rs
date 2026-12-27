use super::*;
use serde_json::json;

fn set(settings: &mut Settings, key: &str, value: Value) -> Result<Changed, String> {
    settings.set(key, value)
}

#[test]
fn env_values_are_written_and_never_read_back() {
    let mut settings = Settings::default();

    set(
        &mut settings,
        "harness.claude.env.API_TOKEN",
        json!("s3cret-value"),
    )
    .unwrap();
    let got = settings.get();
    assert_eq!(got["harness.claude.env"], json!(["API_TOKEN"]));
    assert!(!got.to_string().contains("s3cret-value"));

    set(
        &mut settings,
        "harness.claude.env.API_TOKEN",
        json!("other"),
    )
    .unwrap();
    assert_eq!(settings.harnesses["claude"].env.len(), 1);
    assert!(set(&mut settings, "harness.claude.env.bad name", json!("x")).is_err());

    set(&mut settings, "harness.claude.env.API_TOKEN", Value::Null).unwrap();
    assert_eq!(settings.get()["harness.claude.env"], json!([]));
}
