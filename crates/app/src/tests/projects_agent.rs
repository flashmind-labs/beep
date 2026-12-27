use super::*;

#[test]
fn create_defaults_private() {
    let action: Action = serde_json::from_str(
        r#"{"action": "create", "name": "notes", "machines": ["build-box"],
            "repository": {"host": "github.com", "owner": "someone"}}"#,
    )
    .unwrap();
    let Action::Create {
        repository: Some(repository),
        ..
    } = action
    else {
        panic!("not a create with a repository");
    };

    assert_eq!(
        NewRepository::from(repository),
        NewRepository {
            host: "github.com".to_owned(),
            owner: "someone".to_owned(),
            private: true,
        }
    );
}
