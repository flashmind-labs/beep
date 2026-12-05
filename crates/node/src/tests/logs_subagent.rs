use super::*;
use serde_json::json;

#[test]
fn conversation_ids_are_bounded_store_ids_not_paths() {
    for id in ["subagent:codex:thread-1", "subagent:claude:parent:child"] {
        assert_eq!(
            Conversation::try_from(id).expect("a native id").to_string(),
            id
        );
    }

    for id in [
        "subagent:codex:../thread",
        "subagent:claude:parent:child:extra",
        "subagent:claude:parent:",
        "subagent:codex:/tmp/file",
    ] {
        assert_eq!(Conversation::try_from(id).ok(), None);
    }
}

#[test]
fn a_codex_spawn_names_its_threads_once_it_has_them() {
    let started = json!({"prompt": "sleep", "receiverThreadIds": []});
    let mut found = Subagent::of_call(None, CODEX_SPAWN, Some(&started), None).expect("a subagent");
    assert!(found.threads.is_empty());
    assert_eq!(found.title.as_deref(), Some("sleep"));
    let done = json!({"prompt": "sleep", "receiverThreadIds": ["t1", " "]});
    found.update(Some(&done));
    found.update(Some(&done));
    assert_eq!(found.threads, ["t1"]);
    // Waiting on a subagent starts none.
    assert!(Subagent::of_call(None, "wait", Some(&done), None).is_none());
}

#[test]
fn spawn_calls_preserve_the_requested_model() {
    for (title, input) in [
        (
            "Agent",
            json!({"subagent_type": "general-purpose", "model": "sonnet"}),
        ),
        (
            CODEX_SPAWN,
            json!({"prompt": "Check files", "model": "sonnet"}),
        ),
    ] {
        let sub = Subagent::of_call(None, title, Some(&input), None).expect("a spawn");
        assert_eq!(sub.model.as_deref(), Some("sonnet"));
    }
}

#[test]
fn flsh_agent_events_use_the_existing_card_without_claiming_other_tools() {
    let input = json!({"flshAgent": true, "name": "worker", "model": "provider:model"});
    let sub = Subagent::of_call(Some("flsh_agent"), "Check files", Some(&input), None)
        .expect("a flsh agent");
    assert_eq!(sub.name.as_deref(), Some("worker"));
    assert_eq!(sub.model.as_deref(), Some("provider:model"));
    assert!(!sub.codex);
    assert!(Subagent::of_call(Some("agent_wait"), "Waiting", Some(&input), None).is_none());
    assert!(Subagent::of_call(Some("flsh_agent"), "Check files", Some(&json!({})), None).is_none());
}

#[test]
fn a_pi_subagent_call_starts_one_unless_it_manages_runs() {
    let single = json!({"agent": "scout", "task": "\nFind the config\nthen report", "model": "anthropic/sonnet"});
    let sub = Subagent::of_call(None, PI_SPAWN, Some(&single), None).expect("a pi subagent");
    assert_eq!(sub.name.as_deref(), Some("scout"));
    assert_eq!(sub.title.as_deref(), Some("Find the config"));
    assert_eq!(sub.model.as_deref(), Some("anthropic/sonnet"));

    let parallel = json!({"tasks": [{"agent": "reviewer", "task": "Review"}, {"agent": "scout", "task": "Look"}]});
    let sub = Subagent::of_call(None, PI_SPAWN, Some(&parallel), None).expect("parallel subagents");
    assert_eq!(sub.name.as_deref(), Some("reviewer"));

    let chain = json!({"chain": [{"agent": "planner", "task": "Plan"}]});
    assert!(Subagent::of_call(None, PI_SPAWN, Some(&chain), None).is_some());

    let status = json!({"action": "status", "agent": "scout"});
    assert!(Subagent::of_call(None, PI_SPAWN, Some(&status), None).is_none());
}

#[test]
fn pi_and_flsh_conversations_are_addressed_by_parent_and_child() {
    for id in [
        "subagent:pi:01a04575-2085-7b50-ace5-79c3f3ba9ff3:01a04575-aaaa-7b50-ace5-79c3f3ba9ff3",
        "subagent:flsh:session_0b1c2d3e00004000800001234567890a:agent_5f1c8a2e7b3d4e6f9a0b1c2d3e4f5a6b",
    ] {
        let found = Conversation::try_from(id).expect("a native id");
        assert_eq!(found.to_string(), id);
        assert!(id.len() <= 128);
    }

    assert!(matches!(
        Conversation::try_from("subagent:pi:parent:child"),
        Ok(Conversation::Pi {
            parent: "parent",
            child: "child"
        })
    ));
    assert!(matches!(
        Conversation::try_from("subagent:flsh:parent:agent_1"),
        Ok(Conversation::Flsh {
            parent: "parent",
            agent: "agent_1"
        })
    ));

    for id in [
        "subagent:pi:parent",
        "subagent:flsh:parent",
        "subagent:pi:parent:child:extra",
        "subagent:flsh:../parent:agent_1",
        "subagent:flsh:parent:",
    ] {
        assert_eq!(Conversation::try_from(id).ok(), None, "{id}");
    }
}

#[test]
fn a_flsh_agent_names_its_saved_conversation_by_its_id() {
    let uuid = "5F1C8A2E-7B3D-4E6F-9A0B-1C2D3E4F5A6B";
    let input = json!({"flshAgent": true, "name": uuid});
    let of = |parent| Subagent::of_call(Some("flsh_agent"), "Check", Some(&input), parent);
    assert_eq!(of(None).expect("an agent").session, None);
    assert_eq!(
        of(Some("session_abc"))
            .expect("an agent")
            .session
            .as_deref(),
        Some("subagent:flsh:session_abc:agent_5f1c8a2e7b3d4e6f9a0b1c2d3e4f5a6b")
    );

    let named = json!({"flshAgent": true, "name": "worker"});
    let sub = Subagent::of_call(
        Some("flsh_agent"),
        "Check",
        Some(&named),
        Some("session_abc"),
    )
    .expect("an agent");
    assert_eq!(sub.session, None, "only an id names a conversation");
    assert_eq!(sub.name.as_deref(), Some("worker"));
    assert_eq!(
        of(Some("session_abc")).expect("an agent").name,
        None,
        "a UUID id is not shown as the agent's role badge"
    );
}

#[test]
fn live_flsh_delegate_titles_and_spawn_results_parse_without_raw_input() {
    let title =
        "delegate: Delegating: Check the parser...\nName: parser-worker\nModel: provider:model";
    let sub = Subagent::of_call(None, title, None, None).expect("a live flsh delegation");
    assert!(sub.flsh_delegate);
    assert_eq!(sub.title.as_deref(), Some("Check the parser..."));
    assert_eq!(sub.name.as_deref(), Some("parser-worker"));
    assert_eq!(sub.model.as_deref(), Some("provider:model"));

    assert_eq!(
        flsh_spawned("Agent spawned: parser-worker (5f1c8a2e)\nImported persona"),
        Some((Some("parser-worker"), "5f1c8a2e", "Imported persona"))
    );
    assert_eq!(
        flsh_spawned("Agent spawned: 5f1c8a2e"),
        Some((None, "5f1c8a2e", ""))
    );
    assert_eq!(flsh_spawned("Unknown persona: reviewer"), None);
}
