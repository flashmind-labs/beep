use super::*;
use beep_mesh::Key;
use futures::future::BoxFuture;
use iroh::{Endpoint, SecretKey, endpoint::presets};

/// A desktop that answers with the arguments it got.
struct Echo;

impl ProjectTools for Echo {
    fn call(&self, _args: String) -> BoxFuture<'_, Reply> {
        Box::pin(async { fail("not used") })
    }

    fn settings(&self, args: String) -> BoxFuture<'_, Reply> {
        Box::pin(async move { ok(format!("set {args}")) })
    }

    fn import_keys(&self, args: String) -> BoxFuture<'_, Reply> {
        Box::pin(async move { ok(format!("keys {args}")) })
    }

    fn import_pi_settings(&self, args: String) -> BoxFuture<'_, Reply> {
        Box::pin(async move { ok(format!("pi {args}")) })
    }
}

/// A desktop from before the tool: it reads `BeepSettings` as `Unknown`.
struct Old;

impl ProjectTools for Old {
    fn call(&self, _args: String) -> BoxFuture<'_, Reply> {
        Box::pin(async { fail("not used") })
    }

    fn settings(&self, _args: String) -> BoxFuture<'_, Reply> {
        Box::pin(async {
            fail(format!(
                "A node does not serve {} for another node.",
                Tool::Unknown
            ))
        })
    }

    fn import_keys(&self, _args: String) -> BoxFuture<'_, Reply> {
        Box::pin(async { fail("not used") })
    }

    fn import_pi_settings(&self, _args: String) -> BoxFuture<'_, Reply> {
        Box::pin(async { fail("not used") })
    }
}

fn request(args: Value) -> Request {
    Request {
        session: SessionId::from("a3f9c1"),
        tool: Tool::BeepSettings,
        args: args.to_string(),
        approved: Approved::No,
    }
}

async fn mesh(dir: &std::path::Path) -> Mesh {
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .bind()
        .await
        .unwrap();

    Mesh::create(dir, endpoint, "build-box").await.unwrap()
}

/// A node in a mesh whose only device is an observer, as a phone is.
async fn node_of_a_phone(dir: &std::path::Path) -> Node {
    let node = Node::test(dir).await;
    let mesh = mesh(dir).await;
    mesh.set(Key::Observer(mesh.me().to_string()), Some(Vec::new()))
        .await
        .unwrap();
    node.mesh.set(mesh);

    node
}

fn text(reply: Reply) -> (String, bool) {
    match reply {
        Reply::Done { text, failed } => (text, failed),
        other => panic!("not done: {other:?}"),
    }
}

#[tokio::test]
async fn get_lists_values_and_what_each_key_takes() {
    let dir = tempfile::tempdir().unwrap();
    let node = node_of_a_phone(dir.path()).await;

    let (all, failed) = text(call(&node, &request(json!({ "action": "get" }))).await);
    assert!(!failed, "{all}");
    let all: Value = serde_json::from_str(&all).unwrap();
    assert_eq!(all["settings"]["docker.containers"], json!(true));
    assert_eq!(all["settings"]["tools.patch_updates"], json!(true));
    assert!(all["keys"]["flsh.zdr"].is_string());

    let (some, failed) =
        text(call(&node, &request(json!({ "action": "get", "key": "flsh." }))).await);
    assert!(!failed, "{some}");
    let some: Value = serde_json::from_str(&some).unwrap();
    assert!(
        some["settings"]
            .as_object()
            .unwrap()
            .keys()
            .all(|k| k.starts_with("flsh."))
    );

    let (none, failed) = text(
        call(
            &node,
            &request(json!({ "action": "get", "key": "nothing" })),
        )
        .await,
    );
    assert!(failed && none.contains("No setting starts with"), "{none}");
}

#[tokio::test]
async fn a_set_is_refused_before_anyone_is_asked() {
    let dir = tempfile::tempdir().unwrap();
    let node = node_of_a_phone(dir.path()).await;

    // No session runs here: a question would fail with that, not with these.
    let (wrong, failed) = text(
        call(
            &node,
            &request(json!({ "action": "set", "key": "flsh.sort", "value": "cheapest" })),
        )
        .await,
    );
    assert!(
        failed && wrong.contains("flsh.sort does not take"),
        "{wrong}"
    );

    let (missing, failed) = text(
        call(
            &node,
            &request(json!({ "action": "set", "key": "flsh.zdr" })),
        )
        .await,
    );
    assert!(failed && missing.contains("Give a `value`"), "{missing}");

    let (unknown, failed) = text(
        call(
            &node,
            &request(json!({ "action": "set", "key": "nothing", "value": true })),
        )
        .await,
    );
    assert!(
        failed && unknown.contains("There is no setting"),
        "{unknown}"
    );
}

#[tokio::test]
async fn a_set_with_no_desktop_online_says_so_without_asking() {
    let dir = tempfile::tempdir().unwrap();
    let node = node_of_a_phone(dir.path()).await;

    let (said, failed) = text(
        call(
            &node,
            &request(json!({ "action": "set", "key": "flsh.zdr", "value": true })),
        )
        .await,
    );

    assert!(failed);
    assert_eq!(said, NO_DESKTOP);
}

#[tokio::test]
async fn the_desktop_a_node_serves_writes_without_a_hop() {
    let dir = tempfile::tempdir().unwrap();
    let mut node = Node::test(dir.path()).await;
    let mesh = mesh(dir.path()).await;
    node.project_tools = Some(Arc::new(Echo));
    let sent = Request {
        approved: Approved::Once,
        args: r#"{"key":"flsh.zdr","value":true}"#.to_owned(),
        ..request(json!({}))
    };
    let desktops = desktops(&node, &mesh);
    let order: Vec<&Desktop> = desktops.iter().collect();

    assert_eq!(desktops[0].id, mesh.me());
    assert_eq!(
        text(deliver(&node, &mesh, &order, &sent).await),
        (r#"set {"key":"flsh.zdr","value":true}"#.to_owned(), false)
    );
}

#[tokio::test]
async fn a_desktop_answers_only_an_approved_set() {
    let hook: Arc<dyn ProjectTools> = Arc::new(Echo);
    let asked = request(json!({ "key": "theme", "value": "linear" }));

    let (said, failed) = text(answer(Some(&hook), &asked).await);
    assert!(
        failed && said.contains("only after the user approves"),
        "{said}"
    );

    let approved = Request {
        approved: Approved::Once,
        ..asked
    };
    assert_eq!(
        text(answer(Some(&hook), &approved).await),
        (r#"set {"key":"theme","value":"linear"}"#.to_owned(), false)
    );

    let (said, failed) = text(answer(None, &approved).await);
    assert!(failed && said.contains("only the Beep desktop"), "{said}");
}

#[test]
fn the_question_hides_environment_values_and_picks_a_desktop_for_local_keys() {
    let before = Settings::default();
    let mut after = before.clone();
    let value = json!("hunter2-token");
    after
        .set("harness.claude.env.API_TOKEN", value.clone())
        .unwrap();

    let said = describe("harness.claude.env.API_TOKEN", &before, &after, &value);
    assert!(
        said.contains("API_TOKEN") && !said.contains("hunter2"),
        "{said}"
    );

    let mut after = before.clone();
    after.set("flsh.zdr", json!(true)).unwrap();
    assert_eq!(
        describe("flsh.zdr", &before, &after, &json!(true)),
        "flsh.zdr: null -> true"
    );

    let desktops = vec![
        Desktop {
            id: SecretKey::generate().public(),
            name: "laptop".to_owned(),
        },
        Desktop {
            id: SecretKey::generate().public(),
            name: "studio".to_owned(),
        },
    ];
    let names = |local| -> Vec<String> {
        options(&desktops, local)
            .into_iter()
            .map(|option| option.name)
            .collect()
    };

    assert_eq!(names(false), ["Apply", "Don't"]);
    assert_eq!(names(true), ["Apply on laptop", "Apply on studio", "Don't"]);
}

#[tokio::test]
async fn a_desktop_too_old_for_the_tool_counts_as_not_reached() {
    let dir = tempfile::tempdir().unwrap();
    let mut node = Node::test(dir.path()).await;
    let mesh = mesh(dir.path()).await;
    node.project_tools = Some(Arc::new(Old));
    let sent = Request {
        approved: Approved::Once,
        ..request(json!({}))
    };
    let desktops = desktops(&node, &mesh);
    let order: Vec<&Desktop> = desktops.iter().collect();

    let (said, failed) = text(deliver(&node, &mesh, &order, &sent).await);
    assert!(failed, "{said}");
    assert!(said.starts_with("Could not reach a desktop"), "{said}");
    assert!(said.contains("too old for this tool"), "{said}");
}

#[test]
fn get_matches_a_harness_prefix_to_the_agent_placeholder_and_describes_desktop_keys() {
    let settings = Settings::default();
    let reply = |prefix| text(get(&settings, Some(prefix)).unwrap());
    let parsed = |prefix| -> Value { serde_json::from_str(&reply(prefix).0).unwrap() };

    let claude = parsed("harness.claude.");
    assert!(claude["settings"]["harness.claude.enabled"].is_boolean());
    assert!(claude["keys"]["harness.<agent>.enabled"].is_string());
    assert!(claude["keys"]["harness.<agent>.env.<NAME>"].is_string());

    for prefix in ["theme", "layout"] {
        let desktop = parsed(prefix);
        assert!(
            desktop["keys"]
                .as_object()
                .is_some_and(|keys| !keys.is_empty()),
            "{prefix}"
        );
        assert!(desktop["settings"].as_object().unwrap().is_empty());
    }

    assert!(get(&settings, Some("nothing")).is_err());
}

#[test]
fn the_desktop_is_told_what_the_user_was_shown() {
    let settings = Settings::default();

    // A mesh key sends its value, `null` included.
    let sent = args_for(&settings, "flsh.zdr", json!(true));
    assert_eq!(sent["before"], Value::Null);
    assert!(sent.as_object().unwrap().contains_key("before"));
    assert_eq!(
        args_for(&settings, "docker.containers", json!(false))["before"],
        json!(true)
    );

    // A desktop's own key and an environment variable have none.
    for key in ["theme", "layout.project", "harness.claude.env.API_TOKEN"] {
        let sent = args_for(&settings, key, json!("x"));
        assert!(!sent.as_object().unwrap().contains_key("before"), "{key}");
    }
}
