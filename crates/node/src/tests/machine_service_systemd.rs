use super::super::tests::launch;
use super::*;

#[test]
fn an_older_unit_is_rewritten_with_its_command_and_path() {
    let current = unit(&launch(Some("/home/user/work")), Scope::User);
    assert_eq!(refreshed(&current, Scope::User), None);
    // What `service install` wrote before KillMode, OOMScoreAdjust and the
    // node's own log filter.
    let older = current
        .replace("KillMode=mixed\nTimeoutStopSec=20\nOOMScoreAdjust=0\n", "")
        .replace("\n\n[Install]", "\nEnvironment=RUST_LOG=info\n\n[Install]");
    assert_ne!(older, current);
    assert_eq!(
        refreshed(&older, Scope::User).as_deref(),
        Some(current.as_str())
    );
    let without_oom = current.replace("OOMScoreAdjust=0\n", "");
    assert_eq!(
        refreshed(&without_oom, Scope::User).as_deref(),
        Some(current.as_str())
    );
}
