//! Tests of `beep_proto::node` through the public API.

mod admin {
    mod update {
        use beep_proto::node::update::*;
        use serde::Deserialize;

        #[test]
        fn minor_updates_round_trip_and_older_nodes_reject_them() {
            #[derive(Debug, Deserialize)]
            enum Older {
                Update { now: bool },
            }
            for now in [false, true] {
                let request = Request::Minor { now };
                let bytes = rmp_serde::to_vec(&request).expect("encodes");
                assert_eq!(
                    beep_proto::lenient::from_slice::<Request>(&bytes).expect("decodes"),
                    request
                );
                assert!(beep_proto::lenient::from_slice::<Older>(&bytes).is_err());

                let bytes = rmp_serde::to_vec(&Request::Update { now }).expect("encodes");
                let Older::Update { now: decoded } =
                    beep_proto::lenient::from_slice::<Older>(&bytes).expect("legacy update");
                assert_eq!(decoded, now);
            }
        }
    }
}

mod stream {
    use beep_proto::node::*;
    use serde::{Deserialize, Serialize};

    #[derive(Debug, PartialEq, Deserialize)]
    struct Pair {
        a: u8,
    }

    #[derive(Serialize)]
    struct NewerPair {
        a: u8,
        b: u8,
    }

    #[tokio::test]
    async fn a_node_message_with_a_field_from_a_newer_build_is_read() {
        let LocalLink {
            caller: (mut tx, _),
            node: (_, mut rx),
        } = local_link();
        tx.send(&NewerPair { a: 1, b: 2 }).await.expect("sends");
        assert_eq!(rx.recv::<Pair>().await.expect("reads"), Some(Pair { a: 1 }));
    }
}

mod mesh_state {
    use beep_proto::AgentSlug;
    use beep_proto::SecretText;
    use beep_proto::node::EnvSecret;
    use beep_proto::node::mesh_state::*;
    use iroh::{EndpointId, SecretKey};
    use serde::Serialize;
    use std::collections::BTreeMap;

    #[test]
    fn ignored_sync_defaults_off_for_released_specs_and_older_readers_skip_the_selection() {
        #[derive(Debug, PartialEq, Serialize, serde::Deserialize)]
        struct ReleasedSpec {
            folders: BTreeMap<EndpointId, String>,
            paused: bool,
        }
        let released = ReleasedSpec {
            folders: BTreeMap::from([(SecretKey::generate().public(), "/srv/project".into())]),
            paused: true,
        };
        let bytes = rmp_serde::to_vec(&released).unwrap();
        let mut current = SyncSpec::from_bytes(&bytes).unwrap();
        assert_eq!(current.ignored, Default::default());
        current.ignored = beep_proto::node::sync::IgnoredSync {
            enabled: true,
            folders: vec!["models".into()],
        };
        let older: ReleasedSpec =
            beep_proto::lenient::from_slice(&current.to_bytes().unwrap()).unwrap();
        assert_eq!(older, released);
    }

    #[test]
    fn a_value_with_a_field_from_a_newer_build_is_read() {
        #[derive(Serialize)]
        struct NewerSpec {
            folders: BTreeMap<EndpointId, String>,
            paused: bool,
            ignored: beep_proto::node::sync::IgnoredSync,
            rules: String,
            added_later: u8,
        }
        let id = SecretKey::generate().public();
        let sent = NewerSpec {
            folders: BTreeMap::from([(id, "/srv/project".to_owned())]),
            paused: true,
            ignored: Default::default(),
            rules: "logs/".to_owned(),
            added_later: 1,
        };
        let bytes = rmp_serde::to_vec(&sent).unwrap();
        let spec = SyncSpec::from_bytes(&bytes).unwrap();
        assert!(spec.paused);
        assert_eq!(spec.folders.len(), 1);
        assert_eq!(spec.rules, "logs/");
    }

    #[test]
    fn a_move_record_from_before_worktree_moves_reads_as_a_checkout_move() {
        #[derive(Serialize)]
        struct BeforeWorktrees {
            agent: AgentSlug,
            id: String,
            from: EndpointId,
            to: EndpointId,
            project: String,
            path: String,
            mode: Option<String>,
            stop: bool,
            at: u64,
        }
        let sent = BeforeWorktrees {
            agent: AgentSlug::CODEX,
            id: "s1".into(),
            from: SecretKey::generate().public(),
            to: SecretKey::generate().public(),
            project: "org/app".into(),
            path: String::new(),
            mode: None,
            stop: false,
            at: 7,
        };
        let record = SessionMove::from_bytes(&rmp_serde::to_vec(&sent).unwrap()).unwrap();
        assert_eq!(record.worktree, None);
        // A node from before it reads the new record's first nine fields.
        let moved = SessionMove {
            worktree: Some(MovedWorktree {
                branch: "feat".into(),
                from: "/srv/app/.worktrees/feat".into(),
            }),
            ..record
        };
        let older: (
            AgentSlug,
            String,
            EndpointId,
            EndpointId,
            String,
            String,
            Option<String>,
            bool,
            u64,
        ) = beep_proto::lenient::from_slice(&moved.to_bytes().unwrap()).unwrap();
        assert_eq!(older.8, 7);
    }

    #[test]
    fn project_syncthing_preference_defaults_and_is_appended() {
        #[derive(serde::Serialize, serde::Deserialize)]
        struct OldProject {
            url: String,
        }
        let old = OldProject {
            url: "https://example.com/example/repo".into(),
        };
        let bytes = rmp_serde::to_vec(&old).unwrap();
        let mut record = ProjectRecord::from_bytes(&bytes).unwrap();
        assert_eq!(record.syncthing_files, None);
        assert!(!record.git_auto_recovery);
        record.git_auto_recovery = true;
        let released: (String, Option<bool>) =
            beep_proto::lenient::from_slice(&record.to_bytes().unwrap()).unwrap();
        assert_eq!(released.1, None);
        assert!(
            ProjectRecord::from_bytes(&record.to_bytes().unwrap())
                .unwrap()
                .git_auto_recovery
        );
        record.syncthing_files = Some(false);
        let older: OldProject =
            beep_proto::lenient::from_slice(&record.to_bytes().unwrap()).unwrap();
        assert_eq!(older.url, old.url);
        assert_eq!(
            ProjectRecord::from_bytes(&record.to_bytes().unwrap())
                .unwrap()
                .syncthing_files,
            Some(false)
        );
    }

    #[test]
    fn values_round_trip_and_hide_secrets_in_debug() {
        let id = SecretKey::generate().public();
        let spec = SyncSpec {
            ignored: Default::default(),
            folders: BTreeMap::from([(id, "/srv/project".to_owned())]),
            paused: false,
            rules: "logs/\n!keep.log".to_owned(),
        };
        assert_eq!(
            SyncSpec::from_bytes(&spec.to_bytes().unwrap()).unwrap(),
            spec
        );
        // A spec written before the rules reads with none.
        let older = rmp_serde::to_vec(&(&spec.folders, spec.paused, &spec.ignored)).unwrap();
        assert_eq!(SyncSpec::from_bytes(&older).unwrap().rules, "");
        let credential = Credential::Env(EnvSecret {
            name: "GH_TOKEN".to_owned(),
            value: SecretText::new("ghp_example1234"),
        });
        let back = Credential::from_bytes(&credential.to_bytes().unwrap()).unwrap();
        assert_eq!(back, credential);
        assert!(!format!("{back:?}").contains("1234"));
    }
}

mod tools {
    use beep_proto::node::tools::*;

    #[test]
    fn the_agent_tools_go_by_their_names_and_an_older_server_reads_them_as_unknown() {
        for (tool, name) in [
            (Tool::StartAgent, "start_agent"),
            (Tool::StartAgentWorktree, "start_agent_worktree"),
            (Tool::AgentStatus, "agent_status"),
            (Tool::SendToAgent, "send_to_agent"),
            (Tool::AnswerAgent, "answer_agent"),
            (Tool::StopAgent, "stop_agent"),
            (Tool::ListAgents, "list_agents"),
            (Tool::AgentParent, "agent_parent"),
            (Tool::AgentCount, "agent_count"),
            (Tool::Review, "review"),
            (Tool::SubmitReview, "submit_review"),
            (Tool::AgentNote, "agent_note"),
            (Tool::AgentAdopt, "agent_adopt"),
            (Tool::BeepStatus, "beep_status"),
            (Tool::BeepLogs, "beep_logs"),
            (Tool::BeepMetrics, "beep_metrics"),
            (Tool::FileReport, "file_report"),
            (Tool::HarnessInfo, "harness_info"),
            (Tool::ListProjects, "list_projects"),
            (Tool::Plugins, "plugins"),
            (Tool::Projects, "projects"),
            (Tool::TeamApp, "team_app"),
        ] {
            assert_eq!(tool.to_string(), name);
            assert_eq!(name.parse::<Tool>(), Ok(tool));
        }
        // What a node from before the tools sends for one it does not know.
        let bytes = rmp_serde::to_vec("schedule").expect("encodes");
        assert_eq!(
            beep_proto::lenient::from_slice::<Tool>(&bytes).expect("decodes"),
            Tool::Unknown
        );
    }
}

mod agent {
    mod steps_on_demand {
        use beep_proto::node::agent::*;
        use beep_proto::{AgentToolCall, Calls, Fold, FoldKind};
        use serde::de::DeserializeOwned;
        use serde::{Deserialize, Serialize};

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct OldFollow {
            agent: String,
            session: String,
            last: u32,
            after: Option<SessionCursor>,
            patches: bool,
            shown: bool,
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct OldSnapshot {
            source: SessionSource,
            entries: Vec<OldEntry>,
            earlier: u64,
            cursor: SessionCursor,
            resumed: bool,
            controls: bool,
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        enum OldEntryPatch {
            AppendText { index: u64, text: String },
            Replace { index: u64, entry: OldEntry },
            Truncate { next: u64 },
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct OldPatch {
            source: Option<SessionSource>,
            cursor: SessionCursor,
            ops: Vec<OldEntryPatch>,
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        enum OldKind {
            User,
            Agent,
            Tool,
            Question,
            Thought,
            Compacted,
            #[serde(other)]
            Other,
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct OldCall {
            name: Option<String>,
            input: Option<String>,
            input_truncated: bool,
            result: Option<String>,
            result_truncated: bool,
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct OldEntry {
            kind: OldKind,
            text: String,
            #[serde(default)]
            ms: Option<u64>,
            #[serde(default)]
            tool: Option<OldCall>,
            #[serde(default)]
            sent_at: Option<u64>,
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        enum OldRequest {
            List {},
            Transcript {
                session: String,
                last: u32,
                #[serde(default)]
                thoughts: bool,
                #[serde(default)]
                before: Option<u64>,
            },
        }

        fn read<T: DeserializeOwned>(sent: &impl Serialize) -> T {
            let bytes = rmp_serde::to_vec(sent).expect("encodes");
            beep_proto::lenient::from_slice(&bytes).expect("decodes")
        }

        fn cursor() -> SessionCursor {
            SessionCursor {
                start: 1,
                next: 2,
                fingerprint: "f".into(),
                prefix_next: 1,
                prefix_fingerprint: "p".into(),
            }
        }

        fn source() -> SessionSource {
            SessionSource::Owned(Box::default())
        }

        fn old_call() -> OldCall {
            OldCall {
                name: Some("Bash".into()),
                input: Some("{}".into()),
                input_truncated: false,
                result: Some("ok".into()),
                result_truncated: true,
            }
        }

        fn old_entry() -> OldEntry {
            OldEntry {
                kind: OldKind::Tool,
                text: "ls".into(),
                ms: None,
                tool: Some(old_call()),
                sent_at: Some(7),
            }
        }

        fn call() -> AgentToolCall {
            AgentToolCall {
                name: Some("Bash".into()),
                input: Some("{}".into()),
                input_truncated: false,
                result: Some("ok".into()),
                result_truncated: true,
                omitted: true,
                call: 9,
            }
        }

        fn entry() -> Entry {
            let fold = Fold {
                kind: FoldKind::Turn,
                len: 3,
                first: 9,
                commands: Calls {
                    calls: 2,
                    files: 2,
                    failed: 1,
                },
                edited: Some("/srv/project".into()),
                folders: vec!["/srv/project".into()],
                ended_at: Some(8),
                ..Fold::default()
            };
            Entry {
                tool: Some(call()),
                sent_at: Some(7),
                fold: Some(fold),
                ..Entry::new(EntryKind::Tool, "ls".into())
            }
        }

        #[test]
        fn older_peers_read_steps_on_demand() {
            // From an older peer: every new field takes its default.
            let follow: FollowSession = read(&OldFollow {
                agent: "claude".into(),
                session: "s1".into(),
                last: 5,
                after: Some(cursor()),
                patches: true,
                shown: true,
            });
            assert_eq!((follow.detail, follow.shown), (Detail::Full, true));
            let snapshot: SessionSnapshot = read(&OldSnapshot {
                source: source(),
                entries: vec![old_entry()],
                earlier: 4,
                cursor: cursor(),
                resumed: true,
                controls: true,
            });
            assert_eq!((snapshot.detail, snapshot.controls), (Detail::Full, true));
            let patch: SessionPatch = read(&OldPatch {
                source: Some(source()),
                cursor: cursor(),
                ops: vec![OldEntryPatch::Replace {
                    index: 1,
                    entry: old_entry(),
                }],
            });
            assert_eq!((patch.fields, patch.ops.len()), (Vec::new(), 1));
            let got: Entry = read(&old_entry());
            assert_eq!((got.fold, got.sent_at), (None, Some(7)));
            let got: AgentToolCall = read(&old_call());
            assert_eq!((got.omitted, got.call), (false, 0));
            let request: SessionsRequest = read(&OldRequest::Transcript {
                session: "s1".into(),
                last: 5,
                thoughts: true,
                before: Some(2),
            });
            assert!(matches!(
                request,
                SessionsRequest::Transcript {
                    detail: Detail::Full,
                    before: Some(2),
                    call: 0,
                    ..
                }
            ));

            // To an older peer: it skips what it does not know.
            let got: OldFollow = read(&FollowSession {
                agent: "claude".into(),
                session: "s1".into(),
                last: 5,
                after: Some(cursor()),
                patches: true,
                shown: true,
                detail: Detail::Turns,
            });
            assert_eq!((got.last, got.shown), (5, true));
            let got: OldSnapshot = read(&SessionSnapshot {
                source: source(),
                entries: vec![entry(), entry()],
                earlier: 4,
                cursor: cursor(),
                resumed: true,
                controls: true,
                detail: Detail::Runs,
            });
            assert_eq!(got.entries, [old_entry(), old_entry()]);
            assert!(got.controls);
            let got: SessionSnapshot = read(&SessionSnapshot {
                source: source(),
                entries: vec![entry()],
                earlier: 4,
                cursor: cursor(),
                resumed: true,
                controls: true,
                detail: Detail::Runs,
            });
            assert_eq!((got.detail, got.entries), (Detail::Runs, vec![entry()]));
            #[derive(Serialize)]
            enum NewerDetail {
                Outline,
            }
            assert_eq!(read::<Detail>(&NewerDetail::Outline), Detail::Turns);
            let got: OldPatch = read(&SessionPatch {
                source: Some(source()),
                cursor: cursor(),
                ops: vec![EntryPatch::Replace {
                    index: 1,
                    entry: entry(),
                }],
                fields: vec![FieldPatch {
                    path: vec![1, 2],
                    value: vec![3, 4],
                }],
            });
            assert_eq!(
                got.ops,
                [OldEntryPatch::Replace {
                    index: 1,
                    entry: old_entry()
                }]
            );
            assert_eq!(read::<OldEntry>(&entry()), old_entry());
            assert_eq!(read::<OldCall>(&call()), old_call());
            let folded = Entry {
                kind: EntryKind::Folded,
                ..entry()
            };
            assert_eq!(read::<OldEntry>(&folded).kind, OldKind::Other);
            assert_eq!(read::<Entry>(&folded), folded);
            let got: OldRequest = read(&SessionsRequest::Transcript {
                session: "s1".into(),
                last: 5,
                thoughts: true,
                before: Some(2),
                detail: Detail::Slim,
                call: 9,
            });
            assert!(matches!(
                got,
                OldRequest::Transcript {
                    before: Some(2),
                    ..
                }
            ));
        }
    }

    mod checkout {
        use beep_proto::node::agent::*;

        #[test]
        fn base_refs_are_plain_names() {
            for good in ["main", "origin/main", "v1.2.0", "HEAD~2", "a1b2c3d"] {
                assert!(valid_ref(good), "{good}");
            }

            let long = "x".repeat(MAX_REF + 1);
            for bad in [
                "",
                "-x",
                "--upload-pack=x",
                "a..b",
                "a b",
                "a:b",
                "a\nb",
                "@{-1}",
                &long,
            ] {
                assert!(!valid_ref(bad), "{bad:?}");
            }
        }
    }

    mod session {
        use beep_proto::AgentContext;
        use beep_proto::node::agent::*;
        use serde::{Deserialize, Serialize};

        #[test]
        fn a_session_with_a_parent_reads_compact_on_a_lenient_older_reader() {
            // What a node from before `parent` reads: the fields up to `place`.
            #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
            #[serde(default)]
            struct Older {
                id: String,
                agent: String,
                cwd: String,
                title: Option<String>,
                started_at: u64,
                state: State,
                question: Option<Question>,
                last_message: String,
                turns: u32,
                context: Option<AgentContext>,
                tokens: u64,
                cost_usd: Option<f64>,
                modes: Vec<ModeOption>,
                mode: Option<String>,
                plan_ready: Option<String>,
                place: Option<WorkPlace>,
            }
            let newer = SessionInfo {
                id: "c1".into(),
                agent: "codex".into(),
                turns: 3,
                parent: Some(ParentLink {
                    machine: None,
                    session: "p1".into(),
                    key: "p1".into(),
                    root_machine: None,
                    root: "p1".into(),
                    depth: 2,
                    others: 1,
                    agent: "claude".into(),
                    mode: Some("plan".into()),
                    background: false,
                    independent: false,
                    reopens: false,
                }),
                ..SessionInfo::default()
            };
            let compact = rmp_serde::to_vec(&newer).unwrap();
            let read: Older = beep_proto::lenient::from_slice(&compact).unwrap();
            assert_eq!((read.id.as_str(), read.turns), ("c1", 3));
            // Plain rmp refuses the longer array, which is why readers are lenient.
            assert!(rmp_serde::from_slice::<Older>(&compact).is_err());
            // A node from before the field sends the short array.
            let short = rmp_serde::to_vec(&Older::default()).unwrap();
            let read: SessionInfo = beep_proto::lenient::from_slice(&short).unwrap();
            assert_eq!(read.parent, None);
            assert_eq!(
                beep_proto::lenient::from_slice::<SessionInfo>(&compact).unwrap(),
                newer
            );
        }
    }

    mod sessions {
        use beep_proto::node::agent::*;
        use serde::Deserialize;

        /// What a node from before moves reads on `agents/1`.
        #[derive(Debug, PartialEq, Deserialize)]
        enum BeforeMoves {
            List {},
        }

        /// What a peer from before `omp` sends and reads for `CustomAgents`.
        #[derive(Debug, PartialEq, serde::Serialize, Deserialize)]
        enum BeforeOmp {
            CustomAgents { folder: String },
        }

        #[test]
        fn the_move_request_is_new_and_a_node_before_it_refuses_it() {
            let legacy = rmp_serde::to_vec(&BeforeOmp::CustomAgents {
                folder: "/srv/project".into(),
            })
            .expect("encodes");
            assert_eq!(
                beep_proto::lenient::from_slice::<SessionsRequest>(&legacy).expect("decodes"),
                SessionsRequest::CustomAgents {
                    folder: "/srv/project".into(),
                    omp: false,
                    grok: false,
                }
            );
            let current = rmp_serde::to_vec(&SessionsRequest::CustomAgents {
                folder: "/srv/project".into(),
                omp: true,
                grok: true,
            })
            .expect("encodes");
            assert_eq!(
                beep_proto::lenient::from_slice::<BeforeOmp>(&current).expect("decodes"),
                BeforeOmp::CustomAgents {
                    folder: "/srv/project".into(),
                }
            );

            let asked = SessionsRequest::MoveProgress {
                session: "s1".into(),
            };
            let bytes = rmp_serde::to_vec(&asked).expect("encodes");
            // Fixture: a map of one entry, the variant's name, its fields in a
            // list. It never changes once released.
            let mut fixture = vec![0x81, 0xac];
            fixture.extend_from_slice(b"MoveProgress");
            fixture.extend_from_slice(&[0x91, 0xa2, b's', b'1']);
            assert_eq!(bytes, fixture);
            assert_eq!(
                beep_proto::lenient::from_slice::<SessionsRequest>(&fixture).expect("decodes"),
                asked
            );
            // The older node cannot read it: its stream closes.
            assert!(rmp_serde::from_slice::<BeforeMoves>(&bytes).is_err());
            // What it did read still reads.
            let list = rmp_serde::to_vec(&SessionsRequest::List {}).expect("encodes");
            assert_eq!(
                rmp_serde::from_slice::<BeforeMoves>(&list).expect("decodes"),
                BeforeMoves::List {}
            );
        }

        #[test]
        fn rel_paths_read_plain_strings_and_refuse_escapes() {
            use beep_proto::node::agent::RelPath;
            // An older peer sends the path as a plain string.
            let bytes = rmp_serde::to_vec("./src//a.rs/").expect("encodes");
            let path: RelPath = beep_proto::lenient::from_slice(&bytes).expect("decodes");
            assert_eq!(path.as_ref(), "src/a.rs");
            assert_eq!(
                rmp_serde::to_vec(&path).expect("encodes"),
                rmp_serde::to_vec("src/a.rs").expect("encodes")
            );
            assert!(RelPath::try_from("").expect("the folder").is_root());

            for bad in ["/etc", "..", "a/../b", "a\\b", "C:/a"] {
                let bytes = rmp_serde::to_vec(bad).expect("encodes");
                assert!(
                    beep_proto::lenient::from_slice::<RelPath>(&bytes).is_err(),
                    "{bad}"
                );
            }
        }
    }
}
