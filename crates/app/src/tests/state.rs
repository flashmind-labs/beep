use super::*;
use beep_proto::node::agent::ModelOption;

fn option(id: &str, name: &str, description: Option<&str>) -> ModelOption {
    ModelOption {
        id: id.to_owned(),
        name: name.to_owned(),
        description: description.map(str::to_owned),
        ..ModelOption::default()
    }
}

fn default_of(current: Option<&str>, models: Vec<ModelOption>) -> Option<String> {
    let list = ModelList {
        pick: ModelPick::Listed,
        current: current.map(str::to_owned),
        models,
        named: false,
    };
    ModelRules::from(&list).default
}

#[test]
fn the_default_model_is_the_one_the_agent_says_it_runs() {
    let sonnet = || option("sonnet", "Sonnet", None);
    let own = |description| option("default", "Default (recommended)", description);

    assert_eq!(
        default_of(Some("sonnet"), vec![own(None), sonnet()]).as_deref(),
        Some("Sonnet")
    );
    assert_eq!(
        default_of(Some("custom"), vec![sonnet()]).as_deref(),
        Some("custom")
    );
    assert_eq!(
        default_of(
            Some("default"),
            vec![own(Some("Opus 4.6 · Most capable")), sonnet()]
        )
        .as_deref(),
        Some("Opus 4.6")
    );
    // Neither the words in its name nor the first model of the list say what it runs.
    assert_eq!(default_of(Some("default"), vec![own(None), sonnet()]), None);
    assert_eq!(default_of(None, vec![sonnet()]), None);
}
