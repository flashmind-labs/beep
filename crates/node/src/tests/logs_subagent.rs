use super::*;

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
