use super::*;
use serde_json::json;

fn text(value: &str) -> Option<PiValue> {
    Some(PiValue::Text(value.into()))
}

fn origin() -> iroh::EndpointId {
    iroh::SecretKey::from_bytes(&[7; 32]).public()
}

fn entry(value: Option<PiValue>, at: u64) -> PiHeld {
    PiHeld {
        value,
        stamp: PiStamp {
            at_ms: at,
            origin: origin(),
        },
    }
}

/// The value each changed field would be offered with.
fn values(plan: &Plan) -> BTreeMap<PiField, Option<PiValue>> {
    plan.local
        .iter()
        .map(|(field, local)| (*field, local.value.clone()))
        .collect()
}

fn entries<const N: usize>(items: [(PiField, Option<PiValue>, u64); N]) -> Entries {
    items
        .into_iter()
        .map(|(field, value, at)| (field, entry(value, at)))
        .collect()
}

fn fields<const N: usize>(items: [(PiField, PiValue); N]) -> Fields {
    items.into_iter().collect()
}

const THEME: PiField = PiField::Theme;
const MODEL: PiField = PiField::DefaultModel;

fn dark() -> PiValue {
    PiValue::Text("dark".into())
}

fn light() -> PiValue {
    PiValue::Text("light".into())
}

#[test]
fn a_file_that_matches_its_baseline_and_the_mesh_changes_nothing() {
    let held = entries([(THEME, text("dark"), 5)]);
    let plan = plan(&fields([(THEME, dark())]), &held, &held);

    assert_eq!(plan.desired, fields([(THEME, dark())]));
    assert!(plan.local.is_empty());
    assert_eq!(plan.baseline, held);
}

#[test]
fn the_mesh_moving_writes_the_file_and_offers_nothing() {
    let base = entries([(THEME, text("dark"), 5)]);
    let mesh = entries([(THEME, text("light"), 6)]);
    let plan = plan(&fields([(THEME, dark())]), &base, &mesh);

    assert_eq!(plan.desired, fields([(THEME, light())]));
    assert!(plan.local.is_empty());
    assert_eq!(plan.baseline, mesh);
}

#[test]
fn a_field_the_mesh_lacks_is_offered_to_seed_it() {
    let plan = plan(&fields([(THEME, dark())]), &Entries::new(), &Entries::new());

    assert_eq!(values(&plan), BTreeMap::from([(THEME, Some(dark()))]));
    assert_eq!(plan.desired, fields([(THEME, dark())]));
    assert!(plan.baseline.is_empty());
}

#[test]
fn with_no_baseline_the_mesh_wins_where_it_holds_a_field_and_the_rest_stays_local() {
    let mesh = entries([(THEME, text("dark"), 5)]);
    let file = fields([(THEME, light()), (MODEL, PiValue::Text("sonnet".into()))]);
    let plan = plan(&file, &Entries::new(), &mesh);

    assert_eq!(
        plan.desired,
        fields([(THEME, dark()), (MODEL, PiValue::Text("sonnet".into()))])
    );
    assert_eq!(
        values(&plan),
        BTreeMap::from([(MODEL, Some(PiValue::Text("sonnet".into())))])
    );
    assert_eq!(plan.baseline, mesh);
}

#[test]
fn an_offer_names_the_mesh_write_it_is_based_on_and_none_for_a_field_the_mesh_lacks() {
    let base = entries([(THEME, text("dark"), 5)]);
    let file = fields([(THEME, light()), (MODEL, PiValue::Text("opus".into()))]);
    let plan = plan(&file, &base, &base);

    assert_eq!(plan.local[&THEME].base, Some(entry(None, 5).stamp));
    assert_eq!(plan.local[&MODEL].base, None);
}

#[test]
fn a_field_the_mesh_lost_is_offered_again_and_its_baseline_dropped() {
    // The mesh was reset: Beep wrote the theme before, the mesh holds nothing, the file has it.
    let base = entries([(THEME, text("dark"), 5)]);
    let plan = plan(&fields([(THEME, dark())]), &base, &Entries::new());

    assert_eq!(values(&plan), BTreeMap::from([(THEME, Some(dark()))]));
    assert!(plan.baseline.is_empty());
    assert_eq!(plan.local[&THEME].base, None);
}

#[test]
fn a_field_that_fails_its_check_is_left_out_of_the_offer_and_the_rest_goes() {
    let file = fields([
        (THEME, PiValue::Text("two words".into())),
        (MODEL, PiValue::Text("opus".into())),
    ]);
    let offer = offer(&plan(&file, &Entries::new(), &Entries::new())).unwrap();

    assert_eq!(
        offer
            .fields
            .iter()
            .map(|offered| offered.field)
            .collect::<Vec<_>>(),
        vec![MODEL]
    );
    assert_eq!(offer.settings.theme, None);
    assert_eq!(offer.settings.default_model.as_deref(), Some("opus"));
}

#[test]
fn the_same_stamp_with_another_value_takes_the_mesh_value() {
    let base = entries([(THEME, text("dark"), 5)]);
    let mesh = entries([(THEME, text("light"), 5)]);
    let plan = plan(&fields([(THEME, dark())]), &base, &mesh);

    assert_eq!(plan.desired, fields([(THEME, light())]));
    assert!(plan.local.is_empty());
    assert_eq!(plan.baseline, mesh);
}

#[test]
fn an_edit_in_the_file_is_offered_and_kept() {
    let base = entries([(THEME, text("dark"), 5)]);
    let file = fields([(THEME, light())]);
    let plan = plan(&file, &base, &base);

    assert_eq!(plan.desired, file);
    assert_eq!(values(&plan), BTreeMap::from([(THEME, Some(light()))]));
    assert_eq!(plan.baseline, base);
}

#[test]
fn two_machines_editing_different_fields_both_keep_theirs() {
    // Another machine set the theme; this one's file set the model.
    let base = entries([(THEME, text("dark"), 5)]);
    let mesh = entries([(THEME, text("light"), 6)]);
    let file = fields([(THEME, dark()), (MODEL, PiValue::Text("opus".into()))]);
    let plan = plan(&file, &base, &mesh);

    assert_eq!(
        plan.desired,
        fields([(THEME, light()), (MODEL, PiValue::Text("opus".into()))])
    );
    assert_eq!(
        values(&plan),
        BTreeMap::from([(MODEL, Some(PiValue::Text("opus".into())))])
    );
}

#[test]
fn an_offline_edit_loses_to_a_field_the_mesh_moved() {
    let base = entries([(THEME, text("dark"), 5)]);
    let mesh = entries([(THEME, text("light"), 6)]);
    let plan = plan(
        &fields([(THEME, PiValue::Text("solarized".into()))]),
        &base,
        &mesh,
    );

    assert_eq!(plan.desired, fields([(THEME, light())]));
    assert!(plan.local.is_empty());
}

#[test]
fn a_field_removed_in_the_file_is_offered_as_unset() {
    let base = entries([(THEME, text("dark"), 5)]);
    let plan = plan(&Fields::new(), &base, &base);

    assert_eq!(values(&plan), BTreeMap::from([(THEME, None)]));
}

#[test]
fn a_field_unset_on_the_mesh_leaves_the_file() {
    let base = entries([(THEME, text("dark"), 5)]);
    let mesh = entries([(THEME, None, 6)]);

    assert!(
        plan(&fields([(THEME, dark())]), &base, &mesh)
            .desired
            .is_empty()
    );
}

#[test]
fn a_mesh_view_earlier_in_the_mesh_order_than_the_baseline_is_skipped() {
    // The file was written from the write stamped 8; a stale view still holds the one stamped 5.
    let base = entries([(THEME, text("light"), 8)]);
    let stale = entries([(THEME, text("dark"), 5)]);
    let plan = plan(&fields([(THEME, light())]), &base, &stale);

    assert_eq!(plan.desired, fields([(THEME, light())]));
    assert!(plan.local.is_empty());
    assert_eq!(plan.baseline, base);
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
    let mesh = entries([(THEME, text("dark"), 4), (MODEL, text("sonnet"), 4)]);

    assert_eq!(reconcile(dir.path(), &mesh).unwrap(), None);
    let after = read_back(dir.path());
    assert_eq!(after["theme"], "dark");
    assert_eq!(after["defaultModel"], "sonnet");
    assert_eq!(after["lastChangelogVersion"], "1.2.3");
    assert_eq!(after["extensions"], json!(["a"]));
    // The lock is taken for the write only.
    assert!(!dir.path().join(LOCK).exists());

    // pi's own start-time write is not a shared field.
    let mut with_version = after.as_object().unwrap().clone();
    with_version.insert("lastChangelogVersion".into(), "1.2.4".into());
    std::fs::write(
        dir.path().join(SETTINGS),
        serde_json::to_vec(&with_version).unwrap(),
    )
    .unwrap();
    assert_eq!(reconcile(dir.path(), &mesh).unwrap(), None);
    assert_eq!(read_back(dir.path())["lastChangelogVersion"], "1.2.4");
}

#[test]
fn reconcile_offers_an_edit_made_after_its_write_and_only_that_field() {
    let dir = dir_with("{}");
    let mesh = entries([(THEME, text("dark"), 4)]);
    reconcile(dir.path(), &mesh).unwrap();

    let mut file = read_back(dir.path());
    file["hideThinkingBlock"] = json!(true);
    std::fs::write(dir.path().join(SETTINGS), file.to_string()).unwrap();

    let offer = reconcile(dir.path(), &mesh).unwrap().unwrap();
    assert_eq!(
        offer
            .fields
            .iter()
            .map(|offered| offered.field)
            .collect::<Vec<_>>(),
        vec![PiField::HideThinkingBlock]
    );
    // The mesh holds no such field, so nothing is based on.
    assert_eq!(offer.fields[0].base, None);
    assert_eq!(offer.settings.hide_thinking_block, Some(true));
    assert_eq!(offer.settings.theme, None);
    assert_eq!(read_back(dir.path())["hideThinkingBlock"], true);
}

#[test]
fn packages_round_trip_in_both_forms_and_empty_filters_survive() {
    let dir = dir_with("{}");
    let packages = PiValue::Packages(vec![
        PiPackage {
            source: "npm:plain".into(),
            ..PiPackage::default()
        },
        PiPackage {
            source: "git:github.com/a/b".into(),
            autoload: Some(false),
            skills: Some(vec!["-x".into()]),
            extensions: Some(vec![]),
            ..PiPackage::default()
        },
    ]);
    let mesh = entries([(PiField::Packages, Some(packages), 3)]);
    reconcile(dir.path(), &mesh).unwrap();

    assert_eq!(
        read_back(dir.path())["packages"],
        json!(["npm:plain", {"source": "git:github.com/a/b", "autoload": false, "extensions": [], "skills": ["-x"]}])
    );
    assert_eq!(reconcile(dir.path(), &mesh).unwrap(), None);
}

#[test]
fn an_empty_tool_list_is_not_unset() {
    let dir = dir_with("{}");
    let mesh = entries([(PiField::DefaultTools, Some(PiValue::List(vec![])), 3)]);
    reconcile(dir.path(), &mesh).unwrap();

    assert_eq!(read_back(dir.path())["defaultTools"], json!([]));
    assert_eq!(reconcile(dir.path(), &mesh).unwrap(), None);
}

#[test]
fn an_unparsable_empty_or_locked_file_and_a_missing_folder_are_left_alone() {
    let mesh = entries([(THEME, text("dark"), 1)]);

    let broken = dir_with("{\"theme\": ");
    assert_eq!(reconcile(broken.path(), &mesh).unwrap(), None);
    assert_eq!(
        std::fs::read_to_string(broken.path().join(SETTINGS)).unwrap(),
        "{\"theme\": "
    );

    let empty = dir_with("");
    reconcile(empty.path(), &mesh).unwrap();
    assert_eq!(
        std::fs::read_to_string(empty.path().join(SETTINGS)).unwrap(),
        ""
    );

    let locked = dir_with("{}");
    std::fs::create_dir(locked.path().join(LOCK)).unwrap();
    reconcile(locked.path(), &mesh).unwrap();
    assert_eq!(read_back(locked.path()), json!({}));
    // pi's lock is not ours to remove.
    assert!(locked.path().join(LOCK).exists());

    let missing = tempfile::tempdir().unwrap().path().join("never-made");
    assert_eq!(reconcile(&missing, &mesh).unwrap(), None);
    assert!(!missing.exists());
}
