use super::*;
use serde_json::json;

fn theme(name: &str) -> PiSettings {
    PiSettings {
        theme: Some(name.into()),
        ..PiSettings::default()
    }
}

fn model(name: &str) -> PiSettings {
    PiSettings {
        default_provider: Some("anthropic".into()),
        default_model: Some(name.into()),
        ..PiSettings::default()
    }
}

fn with(mut settings: PiSettings, revision: u64) -> PiSettings {
    settings.revision = revision;
    settings
}

fn merged(a: PiSettings, b: PiSettings) -> PiSettings {
    PiSettings {
        default_provider: b.default_provider.or(a.default_provider),
        default_model: b.default_model.or(a.default_model),
        theme: b.theme.or(a.theme),
        ..a
    }
}

#[test]
fn a_file_that_matches_its_baseline_and_the_mesh_changes_nothing() {
    let record = with(theme("dark"), 5);
    let plan = plan(&theme("dark"), Some(&record), Some(&record));

    assert_eq!(plan.desired, to_fields(&theme("dark")));
    assert_eq!(plan.offer, None);
    assert_eq!(plan.baseline, Some(record));
}

#[test]
fn the_mesh_moving_writes_the_file_and_offers_nothing() {
    let base = with(theme("dark"), 5);
    let mesh = with(theme("light"), 6);
    let plan = plan(&theme("dark"), Some(&base), Some(&mesh));

    assert_eq!(plan.desired, to_fields(&theme("light")));
    assert_eq!(plan.offer, None);
    assert_eq!(plan.baseline, Some(mesh));
}

#[test]
fn a_file_with_no_record_is_offered_as_the_seed() {
    let plan = plan(&theme("dark"), None, None);

    assert_eq!(plan.offer, Some(theme("dark")));
    assert_eq!(plan.desired, to_fields(&theme("dark")));
    assert_eq!(plan.baseline, None);
    assert_eq!(super::plan(&PiSettings::default(), None, None).offer, None);
}

#[test]
fn a_machine_joining_a_seeded_mesh_takes_the_mesh_whole() {
    let mesh = with(theme("dark"), 5);
    let file = merged(model("sonnet"), theme("light"));
    let plan = plan(&file, None, Some(&mesh));

    assert_eq!(plan.desired, to_fields(&theme("dark")));
    assert_eq!(plan.offer, None);
    assert_eq!(plan.baseline, Some(mesh));
}

#[test]
fn an_edit_in_the_file_is_offered_on_the_mesh_revision_and_kept() {
    let base = with(theme("dark"), 5);
    let file = merged(theme("dark"), model("opus"));
    let plan = plan(&file, Some(&base), Some(&base));

    assert_eq!(plan.desired, to_fields(&file));
    assert_eq!(plan.offer, Some(with(file, 5)));
    assert_eq!(plan.baseline, Some(base));
}

#[test]
fn two_machines_editing_different_fields_converge() {
    // Another machine set the theme; this one's file set the model.
    let base = with(PiSettings::default(), 5);
    let mesh = with(theme("light"), 6);
    let file = model("opus");
    let first = plan(&file, Some(&base), Some(&mesh));

    assert_eq!(
        first.desired,
        to_fields(&merged(model("opus"), theme("light")))
    );
    assert_eq!(
        first.offer,
        Some(with(merged(theme("light"), model("opus")), 6))
    );

    // The desktop wrote the offer: nothing is local any more.
    let written = with(merged(theme("light"), model("opus")), 7);
    let second = plan(
        &merged(model("opus"), theme("light")),
        first.baseline.as_ref(),
        Some(&written),
    );

    assert_eq!(second.offer, None);
    assert_eq!(second.baseline, Some(written));
}

#[test]
fn an_offline_edit_loses_to_a_field_the_mesh_moved_but_survives_on_an_untouched_one() {
    let base = with(merged(theme("dark"), model("sonnet")), 5);
    let mesh = with(merged(theme("light"), model("sonnet")), 6);
    let file = merged(theme("solarized"), model("opus"));
    let plan = plan(&file, Some(&base), Some(&mesh));

    assert_eq!(
        plan.desired,
        to_fields(&merged(model("opus"), theme("light")))
    );
    assert_eq!(
        plan.offer.map(|offer| offer.default_model),
        Some(Some("opus".into()))
    );
}

#[test]
fn a_field_removed_in_the_file_is_offered_as_removed() {
    let base = with(merged(theme("dark"), model("sonnet")), 5);
    let plan = plan(&theme("dark"), Some(&base), Some(&base));
    let offer = plan.offer.unwrap();

    assert_eq!(offer.default_model, None);
    assert_eq!(offer.theme.as_deref(), Some("dark"));
}

#[test]
fn a_field_cleared_in_the_mesh_leaves_the_file() {
    let base = with(theme("dark"), 5);
    let plan = plan(
        &theme("dark"),
        Some(&base),
        Some(&with(PiSettings::default(), 6)),
    );

    assert!(plan.desired.is_empty());
}

fn dir_with(settings: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(SETTINGS), settings).unwrap();

    dir
}

fn read_back(dir: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join(SETTINGS)).unwrap()).unwrap()
}

#[test]
fn reconcile_keeps_unknown_keys_and_does_not_echo() {
    let dir =
        dir_with(r#"{"lastChangelogVersion": "1.2.3", "theme": "light", "extensions": ["a"]}"#);
    let mesh = with(merged(theme("dark"), model("sonnet")), 4);

    assert_eq!(reconcile(dir.path(), Some(&mesh)).unwrap(), None);
    let after = read_back(dir.path());
    assert_eq!(after["theme"], "dark");
    assert_eq!(after["defaultModel"], "sonnet");
    assert_eq!(after["lastChangelogVersion"], "1.2.3");
    assert_eq!(after["extensions"], json!(["a"]));

    // pi's own start-time write is not a shared field.
    let mut with_version = after.as_object().unwrap().clone();
    with_version.insert("lastChangelogVersion".into(), "1.2.4".into());
    std::fs::write(
        dir.path().join(SETTINGS),
        serde_json::to_vec(&with_version).unwrap(),
    )
    .unwrap();
    assert_eq!(reconcile(dir.path(), Some(&mesh)).unwrap(), None);
    assert_eq!(read_back(dir.path())["lastChangelogVersion"], "1.2.4");
}

#[test]
fn reconcile_offers_an_edit_made_after_its_write() {
    let dir = dir_with("{}");
    let mesh = with(theme("dark"), 4);
    reconcile(dir.path(), Some(&mesh)).unwrap();

    let mut file = read_back(dir.path());
    file["hideThinkingBlock"] = json!(true);
    std::fs::write(dir.path().join(SETTINGS), file.to_string()).unwrap();

    let offer = reconcile(dir.path(), Some(&mesh)).unwrap().unwrap();
    assert_eq!(offer.hide_thinking_block, Some(true));
    assert_eq!(offer.theme.as_deref(), Some("dark"));
    assert_eq!(offer.revision, 4);
    // The file keeps its edit.
    assert_eq!(read_back(dir.path())["hideThinkingBlock"], true);
}

#[test]
fn packages_round_trip_in_both_forms() {
    let dir = dir_with("{}");
    let mesh = with(
        PiSettings {
            packages: Some(vec![
                PiPackage {
                    source: "npm:plain".into(),
                    ..PiPackage::default()
                },
                PiPackage {
                    source: "git:github.com/a/b".into(),
                    autoload: Some(false),
                    skills: vec!["-x".into()],
                    ..PiPackage::default()
                },
            ]),
            ..PiSettings::default()
        },
        3,
    );
    reconcile(dir.path(), Some(&mesh)).unwrap();

    assert_eq!(
        read_back(dir.path())["packages"],
        json!(["npm:plain", {"source": "git:github.com/a/b", "autoload": false, "skills": ["-x"]}])
    );
    assert_eq!(reconcile(dir.path(), Some(&mesh)).unwrap(), None);
}

#[test]
fn an_unparsable_file_and_a_held_lock_are_left_alone() {
    let broken = dir_with("{\"theme\": ");
    assert_eq!(
        reconcile(broken.path(), Some(&theme("dark"))).unwrap(),
        None
    );
    assert_eq!(
        std::fs::read_to_string(broken.path().join(SETTINGS)).unwrap(),
        "{\"theme\": "
    );

    let locked = dir_with("{}");
    std::fs::create_dir(locked.path().join(LOCK)).unwrap();
    reconcile(locked.path(), Some(&with(theme("dark"), 1))).unwrap();
    assert_eq!(read_back(locked.path()), json!({}));
}
