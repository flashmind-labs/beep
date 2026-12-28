use super::*;

#[test]
fn a_failure_chain_loses_the_key_everywhere() {
    let secret = SecretString::from("AIza-secret-key");
    let error = anyhow::anyhow!("websocket error: wss://host/ws?key=AIza-secret-key refused")
        .context("Could not reach Gemini");

    let text = failure_text(&error, &secret);

    assert!(!text.contains("AIza-secret-key"));
    assert!(text.contains("Could not reach Gemini"));
    assert!(text.contains("?key=[key]"));
}
