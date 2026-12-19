use super::*;
#[test]
fn install_requires_review_and_preserves_source() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("source");
    fs::create_dir(&source)?;
    fs::write(
        source.join("beep-plugin.json"),
        r#"{"id":"sample","name":"Example","version":"0.1.0","permissions":["ui.add"],"activation":["slot:view"],"views":[{"id":"status","title":"Status"}]}"#,
    )?;
    fs::write(source.join("main.js"), "const value = 1;")?;
    let (tx, _rx) = mpsc::channel(1);
    let host = Host::start(
        dir.path().join("plugins"),
        Changes(tx),
        Policy::Managed,
        &[],
    )?;
    let staged = Staged::prepare(&host, &source)?;
    assert_eq!(staged.preview.permissions.len(), 1);
    let destination = host.dir().join("sample");
    assert!(!destination.exists());
    drop(staged);
    assert!(!destination.exists());
    let staged = Staged::prepare(&host, &source)?;
    staged.install(&host)?;
    assert!(destination.join("main.js").is_file());
    assert!(source.join("main.js").is_file());
    Ok(())
}

#[test]
fn sprite_respects_per_frame_duration_and_returns_to_rest() {
    let steps = [
        beep_plugins::Step { frame: 2, ms: 25 },
        beep_plugins::Step { frame: 1, ms: 50 },
    ];
    assert_eq!(sprite_frame(&steps, 0, 24), 2);
    assert_eq!(sprite_frame(&steps, 0, 25), 1);
    assert_eq!(sprite_frame(&steps, 0, 74), 1);
    assert_eq!(sprite_frame(&steps, 0, 75), 0);
}
