//! "Delete the folder" with real nodes: the folder goes only when another machine surely has
//! everything in it. `b` loses it; `a` keeps the only other copy.

use super::*;
use beep_proto::FolderCheck;
use std::process::Command;

/// `a` and `b`, with `acme/widget` in sync, and the web, which has no copy and asks.
async fn two() -> Setup {
    let mut setup = Setup::turned_off().await.0;
    knows(&mut setup).await;

    setup
}

/// Waits until the web has read the records of the project and reaches both machines.
async fn knows(setup: &mut Setup) {
    let args = json!({ "project": WIDGET, "machineId": setup.b.id.to_string() });
    let mut last = String::new();
    let checked = timeout(LIMIT, async {
        loop {
            let said = setup.web.call("project_delete_check", args.clone()).await;

            if said.as_ref().is_ok_and(|said| said["stays"].is_null()) {
                return;
            }
            last = format!("{said:?}");
            sleep(Duration::from_millis(500)).await;
        }
    })
    .await;
    assert!(checked.is_ok(), "the web cannot check: {last}");
}

fn write(device: &Device, path: &str, content: &str) {
    let path = device.folder(WIDGET).join(path);
    std::fs::create_dir_all(path.parent().expect("in a folder")).expect("made");
    std::fs::write(path, content).expect("written");
}

fn reads(device: &Device, path: &str) -> Option<String> {
    std::fs::read_to_string(device.folder(WIDGET).join(path)).ok()
}

/// Takes the project off `from` with its folder, asked in the browser.
async fn delete(web: &mut Web, from: &Device, confirm: Option<&str>) -> Result<String, String> {
    let args = json!({
        "project": WIDGET,
        "machineId": from.id.to_string(),
        "deleteFolder": true,
        "confirm": confirm,
    });
    let said = web.call("project_remove_from_machine", args).await?;

    Ok(said
        .as_str()
        .expect("says what became of the folder")
        .to_owned())
}

async fn check(web: &mut Web, from: &Device) -> FolderCheck {
    let args = json!({ "project": WIDGET, "machineId": from.id.to_string() });
    let said = web
        .call("project_delete_check", args)
        .await
        .expect("checked");

    serde_json::from_value(said).expect("a check")
}

fn kept(said: Result<String, String>, device: &Device) {
    let said = said.expect("taken off");
    assert!(said.contains("stays: "), "{said}");
    assert!(device.folder(WIDGET).is_dir(), "{said}");
}

fn deleted(said: Result<String, String>, device: &Device) {
    let said = said.expect("taken off");
    assert!(said.starts_with("Deleted "), "{said}");
    assert!(!device.folder(WIDGET).exists());
}

/// What `device`'s node lists now, asked from `from`.
async fn lists_it(from: &Device, device: &Device) -> Option<bool> {
    let client = beep_mesh::PeerClient::over(from.mesh.clone(), device.id);
    match client
        .call::<_, sync::Reply>(sync::PROTOCOL, &sync::Request::Status {})
        .await
    {
        Ok(sync::Reply::Status { projects }) => {
            Some(projects.iter().any(|status| status.name == WIDGET))
        }
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_folder_goes_when_the_other_machine_has_everything() {
    let Setup { a, b, mut web } = two().await;

    let said = check(&mut web, &b).await;
    assert_eq!(said, FolderCheck::default());

    deleted(delete(&mut web, &b, None).await, &b);
    assert!(holds_the_files(&a.folder(WIDGET)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_written_just_before_the_click_is_never_lost() {
    let Setup { a, b, mut web } = two().await;
    // Large enough to still be on its way when the delete is asked for.
    let late = "late\n".repeat(2 << 20);
    write(&b, "late.txt", &late);

    let said = delete(&mut web, &b, None).await.expect("taken off");

    if b.folder(WIDGET).exists() {
        assert!(said.contains("stays: "), "{said}");
        assert_eq!(reads(&b, "late.txt"), Some(late));
    } else {
        assert_eq!(reads(&a, "late.txt"), Some(late), "{said}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_folder_stays_while_the_other_machine_lacks_a_file() {
    use std::os::unix::fs::PermissionsExt;

    let Setup { a, b, mut web } = two().await;
    let locked = a.folder(WIDGET).join("src");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).expect("locked");
    write(&b, "src/only.rs", "only on b\n");

    let said = check(&mut web, &b).await;
    assert!(
        said.stays
            .as_deref()
            .is_some_and(|why| why.contains("no other online machine")),
        "{said:?}"
    );
    kept(delete(&mut web, &b, None).await, &b);
    assert_eq!(reads(&b, "src/only.rs").as_deref(), Some("only on b\n"));

    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).expect("opened");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_folder_stays_while_the_project_is_paused() {
    let Setup { a, b, mut web } = two().await;
    a.desk()
        .await
        .pause_sync(WIDGET, true)
        .await
        .expect("paused");
    write(&b, "only.txt", "only on b\n");

    kept(delete(&mut web, &b, None).await, &b);
    assert!(reads(&b, "only.txt").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_folder_stays_while_the_other_machine_is_offline() {
    let Setup { a, b, mut web } = two().await;
    a.fleet.stop().await;
    write(&b, "only.txt", "only on b\n");

    kept(delete(&mut web, &b, None).await, &b);
    assert!(reads(&b, "only.txt").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_folder_stays_when_its_node_closes_in_the_middle() {
    let Setup { a, b, mut web } = two().await;
    let record = Key::Project(format!("{WIDGET}/{}", b.id));
    let closing = async {
        until(&a.mesh, |mesh| mesh.get(&record).is_none()).await;
        b.fleet.stop().await;
    };

    let (said, ()) = tokio::join!(delete(&mut web, &b, None), closing);

    let said = said.expect("taken off");
    // The delete may have come first; a node that closed says nothing of itself after.
    if b.folder(WIDGET).exists() {
        assert!(said.contains("stays: "), "{said}");
    } else {
        assert!(said.starts_with("Deleted "), "{said}");
    }
    assert!(holds_the_files(&a.folder(WIDGET)));
}

/// The web takes the project off `b` while `a` takes it off itself.
#[tokio::test(flavor = "multi_thread")]
async fn two_removals_at_once_leave_a_full_copy() {
    let Setup { a, b, mut web } = two().await;
    let desk = a.desk().await;
    let on_a = a.id.to_string();

    let (said, also) = tokio::join!(
        delete(&mut web, &b, None),
        desk.remove_from_machine(WIDGET, &on_a, true, None),
    );

    assert!(
        holds_the_files(&a.folder(WIDGET)) || holds_the_files(&b.folder(WIDGET)),
        "{said:?} / {also:?}"
    );
}

/// A desktop that does not check writes the records, waits 20 s for the node to drop the
/// project and leaves the folder when it still lists it.
#[tokio::test(flavor = "multi_thread")]
async fn a_node_keeps_listing_what_a_desktop_that_does_not_check_removed() {
    let Setup { a, b, web: _web } = two().await;
    a.desk()
        .await
        .remove_from_machine(WIDGET, &b.id.to_string(), false, None)
        .await
        .expect("taken off");

    sleep(Duration::from_secs(23)).await;

    assert_eq!(lists_it(&a, &b).await, Some(true));
}

fn git(dir: &Path, args: &[&str]) -> String {
    let ran = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        ran.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&ran.stderr)
    );
    String::from_utf8_lossy(&ran.stdout).trim().to_owned()
}

/// A repository in sync on `a` and `b`, and the web, which has no copy and asks.
async fn two_checkouts() -> Setup {
    let a = Device::start("a", None).await;
    let b = Device::start("b", Some(&a)).await;
    let folder = a.folder(WIDGET);
    std::fs::create_dir_all(&folder).expect("made");
    git(&folder, &["init", "-q", "-b", "main"]);
    write(&a, "readme.md", "widget\n");
    git(&folder, &["add", "-A"]);
    git(&folder, &["commit", "-q", "-m", "first"]);
    synced_with(&a, &b, WIDGET).await;
    wait("b's checkout", || {
        reads(&b, "readme.md").is_some()
            && b.folder(WIDGET).join(".git/index").exists()
            && !b.folder(WIDGET).join(".git/beep-copying").exists()
    })
    .await;
    let mut web = Web::start().await;
    web.call("web_projects_set", json!({ "automatic": false }))
        .await
        .expect("turned off");
    let mut setup = Setup { a, b, web };
    setup.join().await;
    knows(&mut setup).await;

    setup
}

#[tokio::test(flavor = "multi_thread")]
async fn what_only_a_checkout_has_is_listed_and_deleted_only_once_confirmed() {
    let Setup { a, b, mut web } = two_checkouts().await;
    let folder = b.folder(WIDGET);
    write(&b, "new.txt", "new\n");
    git(&folder, &["checkout", "-q", "-b", "idea"]);
    write(&b, "idea.txt", "idea\n");
    git(&folder, &["add", "idea.txt"]);
    git(&folder, &["commit", "-q", "-m", "idea"]);
    git(&folder, &["checkout", "-q", "main"]);
    write(&b, "readme.md", "changed\n");

    let listed = check(&mut web, &b).await;
    assert_eq!(listed.stays, None, "{listed:?}");
    assert_eq!(
        listed.only_here,
        [
            "1 changed or staged file: readme.md",
            "1 untracked file: new.txt",
            "1 branch or tag no other machine has: idea",
        ]
    );

    let refused = delete(&mut web, &b, None).await.expect_err("asked first");
    assert!(refused.contains("new.txt"), "{refused}");
    // Nothing was written: it is still on the machine.
    let record = Key::Project(format!("{WIDGET}/{}", b.id));
    assert!(a.mesh.get(&record).is_some());

    // What came since is not covered by the confirmation.
    write(&b, "newer.txt", "newer\n");
    let refused = delete(&mut web, &b, listed.confirm.as_deref())
        .await
        .expect_err("asked again");
    assert!(refused.contains("newer.txt"), "{refused}");
    assert!(a.mesh.get(&record).is_some());

    let listed = check(&mut web, &b).await;
    deleted(delete(&mut web, &b, listed.confirm.as_deref()).await, &b);
    assert_eq!(reads(&a, "readme.md").as_deref(), Some("widget\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_checkout_stays_while_the_other_lacks_a_commit_sync_carries() {
    use std::os::unix::fs::PermissionsExt;

    let Setup { a, b, mut web } = two_checkouts().await;
    // `a` cannot take the commit: its repository takes no more packs.
    let packs = a.folder(WIDGET).join(".git/objects/pack");
    std::fs::create_dir_all(&packs).expect("made");
    std::fs::set_permissions(&packs, std::fs::Permissions::from_mode(0o500)).expect("locked");
    write(&b, "work.txt", "work\n");
    git(&b.folder(WIDGET), &["add", "-A"]);
    git(&b.folder(WIDGET), &["commit", "-q", "-m", "work"]);

    kept(delete(&mut web, &b, None).await, &b);

    std::fs::set_permissions(&packs, std::fs::Permissions::from_mode(0o700)).expect("opened");
}
