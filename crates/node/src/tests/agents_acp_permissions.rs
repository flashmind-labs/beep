use super::*;

fn option(id: &str, kind: OptionKind) -> AnswerOption {
    AnswerOption {
        id: id.into(),
        name: id.into(),
        kind,
    }
}

fn allowed(options: &[AnswerOption]) -> Option<&str> {
    allow_option(options).map(|option| option.id.as_str())
}

#[test]
fn a_permission_request_is_allowed_for_good_when_it_can_be() {
    use OptionKind::*;
    // Codex and OpenCode: once, always, reject.
    let request = [
        option("approved", AllowOnce),
        option("approved-for-session", AllowAlways),
        option("abort", RejectOnce),
    ];
    assert_eq!(allowed(&request), Some("approved-for-session"));
    // Claude Code's prompt for a safety check has no "always".
    let request = [
        option("allow-once", AllowOnce),
        option("reject", RejectOnce),
    ];
    assert_eq!(allowed(&request), Some("allow-once"));
    // A request with no way to allow is still asked.
    let request = [option("reject", RejectOnce)];
    assert_eq!(allowed(&request), None);
}

#[test]
fn plan_approval_keeps_the_context() {
    use OptionKind::*;
    // Claude Code's ExitPlanMode after a session in bypassPermissions.
    let request = [
        option("exit-plan-clear-bypass", AllowAlways),
        option("exit-plan-bypass", AllowAlways),
        option("exit-plan-auto", AllowAlways),
        option("exit-plan-default", AllowOnce),
        option("reject", RejectOnce),
    ];
    assert_eq!(allowed(&request), Some("exit-plan-bypass"));
}
