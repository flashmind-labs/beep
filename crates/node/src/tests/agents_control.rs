use super::Order;
use beep_proto::node::agent::{CheckoutPlan, Effort};

fn read(line: &str) -> Order {
    serde_json::from_str::<Order>(line).unwrap()
}

#[test]
fn reads_each_order() {
    assert!(matches!(read(r#"{"op":"list"}"#), Order::List));
    assert!(matches!(read(r#"{"op":"harnesses"}"#), Order::Harnesses));
    assert!(matches!(read(r#"{"op":"accounts"}"#), Order::Accounts));
    assert!(matches!(read(r#"{"op":"plans"}"#), Order::Plans));
    assert!(matches!(
        read(r#"{"op":"models","harness":"codex"}"#),
        Order::Models { .. }
    ));
    assert!(matches!(
        read(r#"{"op":"external"}"#),
        Order::External { ref harness, limit: None } if harness == "claude"
    ));
    assert!(matches!(
        read(r#"{"op":"start","harness":"claude","prompt":"fix it"}"#),
        Order::Start {
            cwd: None,
            model: None,
            effort: None,
            title: None,
            account: None,
            checkout: None,
            continues: None,
            wait: None,
            ..
        }
    ));
    assert!(matches!(
        read(r#"{"op":"resume","harness":"claude","session":"abc","wait":60}"#),
        Order::Resume {
            wait: Some(60),
            prompt: None,
            ..
        }
    ));
    assert!(matches!(
        read(r#"{"op":"send","session":"s1","text":"go","steer":true}"#),
        Order::Send {
            steer: true,
            wait: None,
            ..
        }
    ));
    assert!(matches!(
        read(r#"{"op":"answer","session":"s1","question":3,"reply":"allow"}"#),
        Order::Answer { question: 3, .. }
    ));
    assert!(matches!(
        read(r#"{"op":"cancel","session":"s1"}"#),
        Order::Cancel { all: false, .. }
    ));
    assert!(matches!(
        read(r#"{"op":"cancel","session":"s1","all":true}"#),
        Order::Cancel { all: true, .. }
    ));
    assert!(matches!(
        read(r#"{"op":"mode","session":"s1","mode":"plan"}"#),
        Order::Mode { .. }
    ));
    assert!(matches!(
        read(r#"{"op":"status","session":"s1"}"#),
        Order::Status { .. }
    ));
    assert!(matches!(
        read(r#"{"op":"messages","session":"s1"}"#),
        Order::Messages {
            last: None,
            thoughts: false,
            ..
        }
    ));
    assert!(matches!(
        read(r#"{"op":"wait","session":"s1","timeout":5}"#),
        Order::Wait {
            timeout: Some(5),
            ..
        }
    ));
    assert!(matches!(
        read(r#"{"op":"stop","session":"s1"}"#),
        Order::Stop { .. }
    ));
}

#[test]
fn reads_what_a_start_carries() {
    let order = read(
        r#"{"op":"start","harness":"codex","prompt":"x","cwd":"/p","title":"t","account":"personal",
            "effort":"high","checkout":{"named_worktree":{"base":null,"branch":"fix"}},
            "continues":"s0","wait":120}"#,
    );
    let Order::Start {
        effort,
        checkout,
        continues,
        wait,
        account,
        ..
    } = order
    else {
        panic!("not a start");
    };
    assert_eq!(effort, Some(Effort::High));
    assert_eq!(
        checkout,
        Some(CheckoutPlan::NamedWorktree {
            base: None,
            branch: "fix".to_owned()
        })
    );
    assert_eq!(continues.as_deref(), Some("s0"));
    assert_eq!(account.as_deref(), Some("personal"));
    assert_eq!(wait, Some(120));
}

#[test]
fn reads_null_options_as_absent() {
    // The CLI sends every option, unset ones as null.
    assert!(matches!(
        read(r#"{"op":"configure","session":"s1","model":null,"effort":"low"}"#),
        Order::Configure {
            model: None,
            effort: Some(Effort::Low),
            ..
        }
    ));
}

#[test]
fn refuses_unknown_and_incomplete_orders() {
    for line in [
        r#"{"op":"format_disk"}"#,
        r#"{"op":"start","harness":"claude"}"#,
        r#"{"op":"send","session":"s1"}"#,
        r#"{"op":"answer","session":"s1","reply":"x"}"#,
        r#"{"op":"start","harness":"claude","prompt":"x","effort":"enormous"}"#,
        r#"{"op":"stop","session":"s1","force":true}"#,
    ] {
        assert!(
            serde_json::from_str::<Order>(line).is_err(),
            "{line} should be refused"
        );
    }
}
