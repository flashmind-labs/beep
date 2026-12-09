use super::*;

#[test]
fn project_names_and_remote_renames_preserve_positional_compatibility() {
    #[derive(Debug, Serialize, Deserialize, PartialEq)]
    struct ReleasedRecord {
        url: String,
        syncthing_files: Option<bool>,
        git_auto_recovery: bool,
    }
    let old = ReleasedRecord {
        url: "https://github.com/team/old".into(),
        syncthing_files: Some(false),
        git_auto_recovery: true,
    };
    let decoded = ProjectRecord::from_bytes(&rmp_serde::to_vec(&old).unwrap()).unwrap();
    assert_eq!(decoded.display_name, None);
    assert!(decoded.remote_renames.is_empty());
    let current = ProjectRecord {
        display_name: Some("New name".into()),
        remote_renames: vec![RemoteRename {
            from: old.url.clone(),
            to: "https://github.com/team/new".into(),
        }],
        ..decoded
    };
    let bytes = current.to_bytes().unwrap();
    assert_eq!(
        crate::lenient::from_slice::<ReleasedRecord>(&bytes).unwrap(),
        old
    );
    assert_eq!(ProjectRecord::from_bytes(&bytes).unwrap(), current);
}

#[test]
fn dictation_settings_preserve_positional_compatibility() {
    #[derive(Debug, Serialize, Deserialize, PartialEq)]
    struct ReleasedDictation {
        enabled: bool,
    }
    assert_eq!(
        DictationSettings::from_bytes(&rmp_serde::to_vec(&[(); 0]).unwrap()).unwrap(),
        DictationSettings::default(),
    );
    let old = ReleasedDictation { enabled: true };
    assert_eq!(
        DictationSettings::from_bytes(&rmp_serde::to_vec(&old).unwrap()).unwrap(),
        DictationSettings {
            enabled: true,
            model: None,
        },
    );
    let saved = DictationSettings {
        enabled: true,
        model: Some("elevenlabs:scribe_v3_live".into()),
    };
    let bytes = saved.to_bytes().unwrap();
    assert_eq!(
        crate::lenient::from_slice::<ReleasedDictation>(&bytes).unwrap(),
        old,
    );
    assert_eq!(DictationSettings::from_bytes(&bytes).unwrap(), saved);
}

#[test]
fn pi_settings_roundtrip_and_check() {
    let saved = PiSettings {
        default_provider: Some("anthropic".into()),
        default_model: Some("sonnet".into()),
        default_thinking_level: Some("high".into()),
        default_tools: Some(vec!["read".into(), "+grep".into()]),
        theme: Some("dark".into()),
        hide_thinking_block: Some(true),
        packages: Some(vec![
            PiPackage {
                source: "npm:pi-extra".into(),
                ..Default::default()
            },
            PiPackage {
                source: "git:github.com/a/b".into(),
                extensions: vec!["-old.ts".into()],
                ..Default::default()
            },
        ]),
        revision: 1_793_000_000_000,
    };
    saved.check().unwrap();
    assert_eq!(
        PiSettings::from_bytes(&saved.to_bytes().unwrap()).unwrap(),
        saved
    );
    assert_eq!(
        PiSettings::from_bytes(&rmp_serde::to_vec(&[(); 0]).unwrap()).unwrap(),
        PiSettings::default(),
    );
    assert!(saved.packages.as_ref().unwrap()[0].is_plain());
    assert!(!saved.packages.as_ref().unwrap()[1].is_plain());

    let half = PiSettings {
        default_model: Some("sonnet".into()),
        ..Default::default()
    };
    assert!(half.check().is_err());

    let spaced = PiSettings {
        theme: Some("two words".into()),
        ..Default::default()
    };
    assert!(spaced.check().is_err());
}
