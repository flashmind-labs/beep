use super::*;

const VALID: &str = r#"{ "id": "composer-cat", "name": "Composer cat", "version": "0.1.0",
  "description": "A cat.", "entry": "main.js", "permissions": ["ui.add"] }"#;

#[test]
fn rejects_unknown_permissions_and_fields() {
    let permission = VALID.replace("ui.add", "fs.read");
    assert!(Manifest::parse(&permission).is_err());

    let field = VALID.replace("\"name\"", "\"extra\": 1, \"name\"");
    assert!(Manifest::parse(&field).is_err());
}

#[test]
fn rejects_bad_version_and_entry() {
    assert!(Manifest::parse(&VALID.replace("0.1.0", "one")).is_err());

    for entry in ["../x.js", "/abs.js", ""] {
        let text = VALID.replace("main.js", entry);
        assert!(
            matches!(Manifest::parse(&text), Err(ManifestError::Entry(_))),
            "{entry:?}"
        );
    }
}

#[test]
fn a_style_needs_its_permission_and_may_go_without_activation() {
    let theme = r##"{ "id": "ab", "name": "n", "version": "1.0.0", "permissions": ["style"],
        "activation": [], "style": { "--radius": "0", "--accent": "#f80" } }"##;
    let manifest = Manifest::parse(theme).unwrap();
    assert_eq!(manifest.style.len(), 2);

    let unallowed = theme.replace(r#"["style"]"#, "[]");
    assert!(matches!(
        Manifest::parse(&unallowed),
        Err(ManifestError::StylePermission)
    ));

    let unknown = theme.replace("--radius", "--anything");
    assert!(Manifest::parse(&unknown).is_err());

    let loads = theme.replace("\"0\"", "\"url(https://example.com)\"");
    assert!(Manifest::parse(&loads).is_err());
}
