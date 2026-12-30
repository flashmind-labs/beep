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
    assert!(decoded.remote_changes.is_empty());
    let current = ProjectRecord {
        display_name: Some("New name".into()),
        remote_renames: vec![RemoteRename {
            from: old.url.clone(),
            to: "https://github.com/team/new".into(),
        }],
        remote_changes: vec![RemoteChange {
            name: "origin".into(),
            from: None,
            to: Some("https://github.com/team/new.git".into()),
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
    #[derive(Debug, Serialize, Deserialize, PartialEq)]
    struct ReleasedDictationWithModel {
        enabled: bool,
        model: Option<String>,
    }
    #[derive(Debug, Serialize, Deserialize, PartialEq)]
    struct ReleasedDictationWithShortcut {
        enabled: bool,
        model: Option<String>,
        shortcut: bool,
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
            shortcut: true,
            language: None,
        },
    );
    let with_model = ReleasedDictationWithModel {
        enabled: true,
        model: Some("elevenlabs:scribe_v3_live".into()),
    };
    assert_eq!(
        DictationSettings::from_bytes(&rmp_serde::to_vec(&with_model).unwrap()).unwrap(),
        DictationSettings {
            enabled: true,
            model: Some("elevenlabs:scribe_v3_live".into()),
            shortcut: true,
            language: None,
        },
    );
    let with_shortcut = ReleasedDictationWithShortcut {
        enabled: true,
        model: Some("elevenlabs:scribe_v3_live".into()),
        shortcut: false,
    };
    assert_eq!(
        DictationSettings::from_bytes(&rmp_serde::to_vec(&with_shortcut).unwrap()).unwrap(),
        DictationSettings {
            enabled: true,
            model: Some("elevenlabs:scribe_v3_live".into()),
            shortcut: false,
            language: None,
        },
    );
    let saved = DictationSettings {
        enabled: true,
        model: Some("elevenlabs:scribe_v3_live".into()),
        shortcut: false,
        language: Some("en".into()),
    };
    let bytes = saved.to_bytes().unwrap();
    assert_eq!(
        crate::lenient::from_slice::<ReleasedDictation>(&bytes).unwrap(),
        old,
    );
    assert_eq!(
        crate::lenient::from_slice::<ReleasedDictationWithModel>(&bytes).unwrap(),
        with_model,
    );
    assert_eq!(
        crate::lenient::from_slice::<ReleasedDictationWithShortcut>(&bytes).unwrap(),
        with_shortcut,
    );
    assert_eq!(DictationSettings::from_bytes(&bytes).unwrap(), saved);
    assert!(
        DictationSettings {
            language: Some("en".into()),
            ..Default::default()
        }
        .check()
        .is_ok()
    );
    assert!(
        DictationSettings {
            language: Some("bad code".into()),
            ..Default::default()
        }
        .check()
        .is_err()
    );
}

#[test]
fn terminal_record_session_id_preserves_positional_compatibility() {
    #[derive(Debug, Serialize, Deserialize, PartialEq)]
    struct ReleasedTerminal {
        project: String,
        machine: EndpointId,
        task: u32,
        pty: bool,
        name: String,
        command: String,
        cwd: String,
        started_at: u64,
    }

    let machine = iroh::SecretKey::generate().public();
    let old = ReleasedTerminal {
        project: "org/repo".into(),
        machine,
        task: 7,
        pty: true,
        name: "shell".into(),
        command: "/bin/zsh".into(),
        cwd: "/srv/project".into(),
        started_at: 1234,
    };

    let decoded = TerminalRecord::from_bytes(&rmp_serde::to_vec(&old).unwrap()).unwrap();
    assert_eq!(decoded.session_id, None);
    assert_eq!(decoded.task, 7);

    let current = TerminalRecord {
        session_id: Some("session-one".into()),
        ..decoded
    };
    let bytes = current.to_bytes().unwrap();
    assert_eq!(
        crate::lenient::from_slice::<ReleasedTerminal>(&bytes).unwrap(),
        old
    );
    assert_eq!(TerminalRecord::from_bytes(&bytes).unwrap(), current);
}
