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
