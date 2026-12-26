use super::*;
use std::time::Duration;

#[test]
fn a_mac_reopens_what_was_open_and_notes_it_on_quit() {
    let dir = std::env::temp_dir().join(format!("beep-this-mac-reopen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the node's folder");
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    let _entered = runtime.enter();
    let endpoint = runtime
        .block_on(
            iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
                .secret_key(iroh::SecretKey::generate())
                .bind(),
        )
        .expect("the endpoint binds");
    let machine = Machine::new(&endpoint, &dir, "build-box".into(), None, Vec::new(), None);
    machine.reopen();
    // Nothing was open: moves stop waiting at once, settings or not.
    let agents = machine.offers().agents.clone();
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(20), async {
            while !agents.reopen.reopened() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("reopened without waiting for settings");
    });
    let note = dir.join("reopen.json");
    let _ = std::fs::remove_file(&note);
    runtime.block_on(machine.quit());
    assert!(note.exists(), "quitting notes what is open");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The app starts from async code, and its Beep tools need what the logs say.
#[tokio::test(flavor = "multi_thread")]
async fn a_machine_is_made_in_a_task_with_the_logs_it_shares() {
    let dir = tempfile::tempdir().expect("the node's folder");
    let logs_dir = tempfile::tempdir().expect("the logs' folder");
    let endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .secret_key(iroh::SecretKey::generate())
        .bind()
        .await
        .expect("the endpoint binds");
    let logs = Logs::in_directory(logs_dir.path().to_path_buf());
    let shares_logs = |offers: &Bound| {
        offers
            .extra
            .iter()
            .any(|protocol| protocol.name() == "logs/1")
    };

    let machine = Machine::new(
        &endpoint,
        dir.path(),
        "build-box".into(),
        None,
        Vec::new(),
        Some(logs),
    );

    let offers = machine.offers();
    assert!(shares_logs(&offers));
    assert!(matches!(&offers.log, Logs::Directory(path) if path == logs_dir.path()));
}
