use super::*;

#[test]
fn a_model_search_needs_each_word_in_the_id_or_name() {
    let model = json!({ "id": "openrouter:deepseek/deepseek-v4", "name": "DeepSeek Flash" });

    assert!(model_matches(&model, "deepseek"));
    assert!(model_matches(&model, "Flash openrouter"));
    assert!(model_matches(&model, " "));
    assert!(!model_matches(&model, "deepseek pro"));
}
