use super::*;
use futures::future::BoxFuture;
use iroh::SecretKey;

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

fn request(args: Value) -> Request {
    Request {
        session: SessionId::from("a3f9c1"),
        tool: Tool::BeepSettings,
        args: args.to_string(),
        approved: Approved::No,
    }
}

fn text(reply: Reply) -> (String, bool) {
    match reply {
        Reply::Done { text, failed } => (text, failed),
        other => panic!("not done: {other:?}"),
    }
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
