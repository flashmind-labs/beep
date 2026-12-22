//! Tests of `beep_proto::node` through the public API.

mod skills {
    use beep_proto::node::skills::*;

    #[test]
    fn an_older_conflict_and_listing_still_read() {
        let older = (
            "notes",
            vec!["box-a ~/.claude/skills", "box-b ~/.claude/skills"],
            vec!["box-a", "box-b"],
            vec!["box-a ~/.claude/skills"],
        );
        let bytes = rmp_serde::to_vec(&older).expect("encodes");
        let read: Conflict = beep_proto::lenient::from_slice(&bytes).expect("decodes");
        assert_eq!(read.here, ["box-a ~/.claude/skills"]);
        assert!(read.held.is_empty());

        let older = ("notes", "00", vec!["~/.claude/skills"], 2u64, true);
        let bytes = rmp_serde::to_vec(&older).expect("encodes");
        let read: Listed = beep_proto::lenient::from_slice(&bytes).expect("decodes");
        assert_eq!((read.ver, read.edited), (2, true));
        assert_eq!((read.kept, read.changed, read.bytes), (false, 0, 0));
    }
}

mod admin {
    mod version {
        use beep_proto::node::version::*;

        #[test]
        fn the_offset_is_signed_and_a_clock_that_went_back_is_dropped() {
            assert_eq!(clock_offset_ms(1_000, 1_100, 11_050), Some(10_000));
            assert_eq!(clock_offset_ms(100_000, 100_200, 40_100), Some(-60_000));
            assert_eq!(clock_offset_ms(2_000, 1_000, 1_500), None);
        }

        #[test]
        fn an_older_node_has_no_time() {
            let old = rmp_serde::to_vec(&("0.2.3",)).expect("encodes");
            let read: Version = beep_proto::lenient::from_slice(&old).expect("decodes");
            assert_eq!(read.now_ms, None);
        }
    }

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

mod env {
    use beep_proto::node::*;

    #[test]
    fn a_syncthing_folder_holds_itself_and_what_is_inside() {
        let folder = |id: &str, path: &str| SyncthingFolder {
            id: id.into(),
            label: String::new(),
            path: path.into(),
        };
        let report = EnvReport {
            syncthing: vec![
                folder("work", "/srv/work/"),
                folder("game", "/srv/work/game"),
            ],
            ..EnvReport::default()
        };
        let found = |path| report.syncthing_folder(path).map(|f| f.id.as_str());
        assert_eq!(found("/srv/work"), Some("work"));
        assert_eq!(found("/srv/work/notes"), Some("work"));
        assert_eq!(found("/srv/work/game/src"), Some("game"));
        assert_eq!(found("/srv/workshop"), None);
        assert_eq!(found(""), None);
        let windows = folder("w", r"C:\Users\sam\work");
        assert!(windows.holds(r"C:\Users\sam\work\game"));
        assert_eq!(windows.name(), "w");
    }

    #[test]
    fn a_short_positional_report_fills_the_rest_with_defaults() {
        let short = ("linux", "Ubuntu 24.04", "x86_64", "box", 8u32);
        let bytes = rmp_serde::to_vec(&short).expect("encodes");
        let read: EnvReport = beep_proto::lenient::from_slice(&bytes).expect("decodes");
        assert_eq!((read.os.as_str(), read.cpus), ("linux", 8));
        assert!(read.apps.is_empty() && read.gpus.is_empty() && read.adapters.is_empty());
        assert!(read.syncthing.is_empty() && read.version.is_empty());
        assert!(read.wsl.is_empty());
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

mod desktop {
    use beep_proto::node::desktop::*;

    fn press(text: &str) -> KeyPress {
        text.parse().unwrap()
    }

    #[test]
    fn key_presses_read_like_shortcuts() {
        assert_eq!(
            press("cmd+t"),
            KeyPress {
                key: "t".into(),
                modifiers: vec![Modifier::Command]
            }
        );
        assert_eq!(
            press("Shift+CMD+Left"),
            KeyPress {
                key: "left".into(),
                modifiers: vec![Modifier::Command, Modifier::Shift]
            }
        );
        assert_eq!(press("enter").key, "return");
        assert_eq!(press("cmd++").key, "+");
        assert_eq!(press("cmd+plus").to_string(), "cmd++");
        assert_eq!(press("alt+ctrl+esc").to_string(), "option+ctrl+escape");
        assert!("cmd+".parse::<KeyPress>().is_err());
        assert!("hyper+t".parse::<KeyPress>().is_err());
    }
}

mod harness {
    use beep_proto::node::harness::*;

    #[test]
    fn versions_are_read_from_what_each_cli_prints() {
        assert_eq!(
            parse_version("2.1.312 (Claude Code)").as_deref(),
            Some("2.1.312")
        );
        assert_eq!(
            parse_version("codex-cli 0.166.0").as_deref(),
            Some("0.166.0")
        );
        assert_eq!(parse_version("v0.99.2\n").as_deref(), Some("0.99.2"));
        assert_eq!(
            parse_version("flsh 0.41.0-beta.1").as_deref(),
            Some("0.41.0-beta.1")
        );
        assert_eq!(parse_version("opencode"), None);
        assert_eq!(parse_version("error: 42 things"), None);
    }

    #[test]
    fn newer_compares_numbers_not_text() {
        assert!(is_newer("2.1.320", "2.1.312"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("1.0", "0.99.2"));
        assert!(!is_newer("2.1.312", "2.1.312"));
        assert!(!is_newer("2.1.3", "2.1.312"));
        assert!(!is_newer("1.2.0-beta", "1.2.0"));
    }

    #[test]
    fn patch_is_the_same_major_and_minor_with_a_higher_patch() {
        assert!(is_patch("1.4.5", "1.4.2"));
        assert!(!is_patch("1.5.0", "1.4.5"));
        assert!(!is_patch("2.0.0", "1.9.9"));
        assert!(!is_patch("1.9.9", "2.0.0"));
        assert!(!is_patch("1.4.2", "1.4.2"));
        assert!(!is_patch("1.4.1", "1.4.2"));
        assert!(!is_patch("1.4.3-beta.1", "1.4.2"));
        assert!(!is_patch("1.4.3+build", "1.4.2"));
        assert!(!is_patch("v1.4.3", "1.4.2"));
        assert!(!is_patch("1.4", "1.3"));
        assert!(!is_patch("1.4.3.1", "1.4.2"));
        assert!(!is_patch("2026.12.08.1", "2026.12.08"));
    }

    mod output {
        use beep_proto::node::harness::*;

        /// The end of what a failed `opencode upgrade` printed, cut to its last
        /// characters as an older node did: the tail of its logo in colored
        /// blocks, then its error.
        const OPENCODE: &str = "238m \u{1b}[0m\u{1b}[0m\u{2588}\u{1b}[0m\u{1b}[0m\u{2588}\u{1b}[0m\u{1b}[0m\u{1b}[48;5;238m\u{2580}\u{1b}[0m\u{1b}[0m\u{1b}[48;5;238m\u{2580}\u{1b}[0m\u{1b}[0m\u{1b}[48;5;238m\u{2580}\u{1b}[0m \u{1b}[90m\u{2580}\u{1b}[0m\u{1b}[90m\u{2580}\u{1b}[0m\u{1b}[90m\u{2580}\u{1b}[0m\u{1b}[90m\u{2580}\u{1b}[0m \u{1b}[90m\u{2588}\u{1b}[0m\u{1b}[90m\u{2580}\u{1b}[0m\u{1b}[38;5;235m\u{2580}\u{1b}[0m\u{1b}[38;5;235m\u{2580}\u{1b}[0m\u{1b}[90m\u{2580}\u{1b}[0m \u{1b}[0m\u{2580}\u{1b}[0m\u{1b}[0m\u{2580}\u{1b}[0m\u{1b}[0m\u{2580}\u{1b}[0m \u{1b}[0m \u{1b}[91m\u{1b}[1mError: \u{1b}[0mUnexpected error, check log file at /path/to/home/.local/share/opencode/log/2026-11-03T112330.log for more details SyntaxError: JSON Parse error: Unexpected EOF";

        #[test]
        fn the_opencode_sample_comes_down_to_its_error() {
            let clean = clean_output(OPENCODE);
            let expected = "Error: Unexpected error, check log file at /path/to/home/.local/share/opencode/log/2026-11-03T112330.log for more details SyntaxError: JSON Parse error: Unexpected EOF";
            assert_eq!(clean, expected);
            assert_eq!(failure_line(&clean, 300), expected);
        }

        #[test]
        fn the_same_error_on_its_own_lines_keeps_both() {
            let text = "\u{1b}[48;5;238m\u{2580}\u{2580}\u{2580}\u{1b}[0m\n\u{1b}[90m\u{2588}\u{2588}\u{1b}[0m\n\n\u{1b}[91m\u{1b}[1mError: \u{1b}[0mUnexpected error, check log file\nSyntaxError: JSON Parse error: Unexpected EOF\n";
            let clean = clean_output(text);
            assert_eq!(
                clean,
                "Error: Unexpected error, check log file\nSyntaxError: JSON Parse error: Unexpected EOF"
            );
            assert_eq!(
                failure_line(&clean, 300),
                "Error: Unexpected error, check log file SyntaxError: JSON Parse error: Unexpected EOF"
            );
        }

        #[test]
        fn progress_bars_and_spinners_are_dropped() {
            let text = "Downloading\r[####      ] 40%\r[##########] 100%\n\
                \u{280b} Resolving\r\u{2819} Resolving\r\u{2839} Resolving\n\
                \u{2593}\u{2593}\u{2593}\u{2591}\u{2591} 60%\n\
                \u{1b}]0;npm install\u{7}\u{1b}[2K\u{1b}[1G\n\
                \u{1b}[?25l\u{1b}[?25h\n\
                added 3 packages in 2s\n\
                added 3 packages in 2s\n";
            assert_eq!(clean_output(text), "Resolving\nadded 3 packages in 2s");
        }

        #[test]
        fn the_failure_line_is_cut_to_length() {
            let long = format!("Error: {}", "word ".repeat(100));
            let line = failure_line(&long, 60);
            assert!(line.starts_with("Error: word"), "{line}");
            assert!(line.ends_with('…'), "{line}");
            assert!(line.chars().count() <= 61, "{line}");
            // Without an error line, the last words are kept.
            let words = (0..100)
                .map(|i| format!("w{i}"))
                .collect::<Vec<_>>()
                .join(" ");
            let line = failure_line(&words, 30);
            assert!(line.starts_with('…') && line.ends_with("w99"), "{line}");
            // The earliest error line that fits starts the line.
            let text = "Downloading formula\nError: refusing to load\nRun brew trust to trust it.";
            assert_eq!(
                failure_line(text, 300),
                "Error: refusing to load Run brew trust to trust it."
            );
        }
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
    fn a_move_record_reads_with_a_field_a_newer_build_added() {
        #[derive(Serialize)]
        struct NewerMove {
            agent: AgentSlug,
            id: String,
            from: EndpointId,
            to: EndpointId,
            project: String,
            path: String,
            mode: Option<String>,
            stop: bool,
            at: u64,
            worktree: Option<MovedWorktree>,
            model: Option<String>,
            worktrees: Vec<String>,
            conversation: Option<ConversationMove>,
            added_later: u8,
        }
        let (from, to) = (
            SecretKey::generate().public(),
            SecretKey::generate().public(),
        );
        let sent = NewerMove {
            agent: AgentSlug::CODEX,
            id: "s1".into(),
            from,
            to,
            project: "org/app".into(),
            path: "crates/a".into(),
            mode: None,
            stop: true,
            at: 7,
            worktree: None,
            model: None,
            worktrees: vec!["/srv/app/.worktrees/fix".into()],
            conversation: None,
            added_later: 1,
        };
        let record = SessionMove::from_bytes(&rmp_serde::to_vec(&sent).unwrap()).unwrap();
        assert_eq!((record.from, record.to, record.stop), (from, to, true));
        assert_eq!(record.worktrees, ["/srv/app/.worktrees/fix"]);
        assert_eq!(
            SessionMove::from_bytes(&record.to_bytes().unwrap()).unwrap(),
            record
        );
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
    fn a_move_record_from_before_conversations_reads_as_a_project_move() {
        let record = SessionMove {
            agent: AgentSlug::CODEX,
            id: "s1".into(),
            from: SecretKey::generate().public(),
            to: SecretKey::generate().public(),
            project: String::new(),
            path: "ab12/research".into(),
            mode: None,
            stop: false,
            at: 7,
            worktree: None,
            model: None,
            worktrees: Vec::new(),
            conversation: Some(ConversationMove {
                root: "/srv/home/.beep/assistant".into(),
                ended: true,
            }),
        };
        let bytes = record.to_bytes().unwrap();
        assert_eq!(SessionMove::from_bytes(&bytes).unwrap(), record);
        // A record written before conversations moved has none.
        let before = rmp_serde::to_vec(&(
            &record.agent,
            &record.id,
            record.from,
            record.to,
            "org/app",
            "",
            &record.mode,
            record.stop,
            record.at,
            &record.worktree,
            &record.model,
            &record.worktrees,
        ))
        .unwrap();
        assert_eq!(SessionMove::from_bytes(&before).unwrap().conversation, None);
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

    #[test]
    fn an_apps_team_call_reads_as_not_sent_on() {
        let repo: beep_proto::team::TeamRepo = "github.com/org/web".parse().expect("a repo");
        for args in [TeamAppArgs::Invites, TeamAppArgs::Cards { repo }] {
            let text = serde_json::to_string(&args).expect("encodes");
            let call: TeamAppCall = serde_json::from_str(&text).expect("decodes");

            assert_eq!(
                call,
                TeamAppCall {
                    args,
                    forwarded: false
                }
            );
        }
    }

    #[test]
    fn team_cards_from_an_older_node_have_no_own_queued() {
        let text = r#"{"needs_you":[],"teammates":[]}"#;

        assert_eq!(
            serde_json::from_str::<TeamCards>(text).expect("decodes"),
            TeamCards::default()
        );
    }
}

mod transfer {
    use beep_proto::node::transfer::*;

    #[test]
    fn taken_names_get_a_number_before_the_extension() {
        let file = ContentKind::File;
        assert_eq!(numbered("report.pdf", file, 1), "report.pdf");
        assert_eq!(numbered("report.pdf", file, 2), "report (2).pdf");
        assert_eq!(numbered("scene.tar.gz", file, 3), "scene.tar (3).gz");
        assert_eq!(numbered("Makefile", file, 2), "Makefile (2)");
        assert_eq!(numbered(".env", file, 2), ".env (2)");
        assert_eq!(
            numbered("renders.v2", ContentKind::Folder, 2),
            "renders.v2 (2)"
        );
    }
}

mod usage {
    use beep_proto::node::usage::*;
    use beep_proto::{AgentSlug, CreditScope, CreditUnit, ProviderCredits};

    #[test]
    fn session_spend_round_trips_and_an_older_turn_reads() {
        let spend = SessionSpend {
            agent: "claude".into(),
            session: "0f3c2a9e-1111-4222-8333-944455556666".into(),
            cwd: "/srv/project".into(),
            since: 1_789_000_000,
            historical: vec![HistoricalSpend {
                cost_usd: 2.5,
                ..Default::default()
            }],
            hours: vec![HourSpend {
                hour: 1_789_995_600,
                model: "claude-opus-4-1".into(),
                input_tokens: 10,
                output_tokens: 20,
                cache_read_tokens: 300,
                cache_write_tokens: 40,
                cost_usd: 0.5,
                unpriced_tokens: 0,
                billing: Billing::Metered,
            }],
        };
        let legacy = (
            &spend.agent,
            &spend.session,
            &spend.cwd,
            spend.since,
            &spend.hours,
        );
        let compact = rmp_serde::to_vec(&legacy).unwrap();
        let old: SessionSpend = beep_proto::lenient::from_slice(&compact).unwrap();
        assert!(old.historical.is_empty());
        assert_eq!(old.hours, spend.hours);
        assert_eq!(spend.hours[0].tokens(), 370);
    }

    #[test]
    fn plan_usage_round_trips_and_reads_without_fields() {
        let plan = PlanUsage {
            agent: AgentSlug::CLAUDE,
            plan: Some("max".into()),
            windows: vec![LimitWindow {
                minutes: 300,
                used_percent: 38.0,
                resets_at: Some(1_790_000_000),
                scope: None,
            }],
            credits: Vec::new(),
            at: 1_789_990_000,
            account: Some("Work".parse().unwrap()),
        };

        // Positional reports from released nodes end before the credit field.
        let old = rmp_serde::to_vec(&(
            "flsh",
            Option::<String>::None,
            Vec::<LimitWindow>::new(),
            7_u64,
        ))
        .unwrap();
        let read: PlanUsage = beep_proto::lenient::from_slice(&old).unwrap();
        assert!(read.credits.is_empty());
        assert_eq!(read.at, 7);

        let mut with_credits = plan;
        with_credits.credits.push(ProviderCredits {
            provider: "openrouter".into(),
            scope: CreditScope::ApiKey,
            unit: CreditUnit::Usd,
            remaining: Some("0".into()),
            total: None,
            used: Some("42.123456".into()),
            resets: None,
        });
        let compact = rmp_serde::to_vec(&with_credits).unwrap();
        let read: PlanUsage = beep_proto::lenient::from_slice(&compact).unwrap();
        assert_eq!(read, with_credits);

        #[derive(serde::Deserialize)]
        struct Released {
            agent: String,
            plan: Option<String>,
            windows: Vec<LimitWindow>,
            at: u64,
        }
        let read: Released = beep_proto::lenient::from_slice(&compact).unwrap();
        assert_eq!(read.agent, with_credits.agent.as_ref());
        assert_eq!(read.plan, with_credits.plan);
        assert_eq!(read.windows, with_credits.windows);
        assert_eq!(read.at, with_credits.at);
    }
}

mod agent {
    #[test]
    fn resume_models_are_compatible_with_older_nodes() {
        use beep_proto::node::agent::Request;
        use serde::{Deserialize, Serialize};

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        enum Before {
            Resume {
                session: beep_proto::SessionId,
                prompt: Option<String>,
            },
        }

        let before = Before::Resume {
            session: "saved-session".into(),
            prompt: None,
        };
        let bytes = rmp_serde::to_vec(&before).unwrap();
        assert_eq!(
            beep_proto::lenient::from_slice::<Request>(&bytes).unwrap(),
            Request::Resume {
                session: "saved-session".into(),
                prompt: None,
                model: None,
            }
        );

        let resume = Request::Resume {
            session: "saved-session".into(),
            prompt: None,
            model: Some("selected-model".into()),
        };
        let bytes = rmp_serde::to_vec(&resume).unwrap();
        assert_eq!(
            beep_proto::lenient::from_slice::<Before>(&bytes).unwrap(),
            before
        );
        assert_eq!(
            beep_proto::lenient::from_slice::<Request>(&bytes).unwrap(),
            resume
        );
    }

    #[test]
    fn routine_view_model_and_harness_interoperate_with_older_peers() {
        use beep_proto::node::agent::RoutineView;
        use serde::{Deserialize, Serialize};

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct Before {
            id: beep_proto::RoutineId,
            session: beep_proto::SessionId,
            prompt: String,
            schedule: String,
            next: u64,
            created_at: u64,
            agent: String,
            cwd: String,
            subagent: bool,
        }

        let before = Before {
            id: "a1b2c3".into(),
            session: "chat-1".into(),
            prompt: "check CI".into(),
            schedule: "every 1h".into(),
            next: 100,
            created_at: 50,
            agent: "claude".into(),
            cwd: "/srv/project".into(),
            subagent: true,
        };
        let bytes = rmp_serde::to_vec(&before).unwrap();
        let read: RoutineView = beep_proto::lenient::from_slice(&bytes).unwrap();
        assert_eq!(read.model, None);
        assert_eq!(read.harness, None);

        let full = RoutineView {
            model: Some("model-fast".into()),
            harness: Some("codex".into()),
            ..read
        };
        let bytes = rmp_serde::to_vec(&full).unwrap();
        assert_eq!(
            beep_proto::lenient::from_slice::<Before>(&bytes).unwrap(),
            before
        );
        assert_eq!(
            beep_proto::lenient::from_slice::<RoutineView>(&bytes).unwrap(),
            full
        );
    }

    mod checkout {
        use beep_proto::node::agent::*;

        #[test]
        fn a_prompt_names_its_branch_and_worktree() {
            assert_eq!(slug("Fix the Android build!"), "fix-the-android-build");
            assert_eq!(slug("  Ünïcode -- and   spaces  "), "n-code-and-spaces");
            assert_eq!(slug("!!!"), "");
            let long = slug(&format!("{} {}", "a".repeat(39), "b".repeat(20)));
            assert_eq!(long, "a".repeat(39), "cut at 40, then the hyphen goes");
            assert_eq!(
                prompt_branch("Add a dark mode\nto settings"),
                "beep/add-a-dark-mode-to-settings"
            );
            assert_eq!(prompt_branch("?"), "beep/agent");
            assert_eq!(worktree_path("beep/fix-it-2"), ".worktrees/beep-fix-it-2");
        }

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

    mod external {
        use beep_proto::node::agent::*;
        use serde::Deserialize;

        /// A reader from before `place`: it reads with `lenient`, as the
        /// node's streams and mesh frames do, and skips the field it lacks.
        #[test]
        fn a_session_with_a_place_still_reads_for_an_older_reader() {
            #[derive(Deserialize)]
            struct Before {
                id: String,
                agent: String,
                cwd: String,
                title: Option<String>,
                started_at: u64,
                last_activity: u64,
                presence: Presence,
                pid: Option<u32>,
                last_prompt: String,
                last_message: String,
                taken_over: Option<String>,
            }
            let sent = ExternalSession {
                id: "s1".into(),
                agent: "codex".into(),
                cwd: "/srv/project".into(),
                taken_over: Some("a3f9c1".into()),
                place: Some(WorkPlace {
                    folder: "/srv/project/.worktrees/fix".into(),
                    main: "/srv/project".into(),
                    linked: true,
                    branch: Some("fix".into()),
                    origin: String::new(),
                }),
                ..ExternalSession::default()
            };
            let bytes = rmp_serde::to_vec(&sent).expect("encodes");
            let read: Before = beep_proto::lenient::from_slice(&bytes).expect("reads");
            assert_eq!(read.id, "s1");
            assert_eq!(read.agent, "codex");
            assert_eq!(read.cwd, "/srv/project");
            assert_eq!(read.title, None);
            assert_eq!((read.started_at, read.last_activity), (0, 0));
            assert_eq!(read.presence, Presence::default());
            assert_eq!(read.pid, None);
            assert!(read.last_prompt.is_empty() && read.last_message.is_empty());
            assert_eq!(read.taken_over.as_deref(), Some("a3f9c1"));
            // And one without it reads for this build.
            let old = rmp_serde::to_vec(&(
                "s2",
                "claude",
                "/srv/project",
                None::<String>,
                1u64,
                2u64,
                "Working",
                None::<u32>,
                "",
                "",
                None::<String>,
            ))
            .expect("encodes");
            let now: ExternalSession = beep_proto::lenient::from_slice(&old).expect("reads");
            assert_eq!(now.place, None);
        }
    }

    mod session {
        use beep_proto::node::agent::*;
        use beep_proto::{AgentContext, Upload};
        use serde::{Deserialize, Serialize};

        #[test]
        fn start_without_assistant_reads_false() {
            #[derive(Serialize)]
            enum Older {
                Start {
                    cwd: Option<String>,
                    prompt: String,
                    model: Option<String>,
                    effort: Option<Effort>,
                    checkout: Option<CheckoutPlan>,
                    images: Vec<Upload>,
                },
            }
            let body = rmp_serde::to_vec(&Older::Start {
                cwd: None,
                prompt: "go".into(),
                model: None,
                effort: None,
                checkout: None,
                images: Vec::new(),
            })
            .unwrap();
            let Request::Start { assistant, .. } =
                beep_proto::lenient::from_slice::<Request>(&body).unwrap()
            else {
                panic!("a start")
            };
            assert!(!assistant);
        }

        #[test]
        fn taking_steers_back_reads_both_ways_across_the_waiting_field() {
            #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
            enum Older {
                DropSteers {},
            }
            let body = rmp_serde::to_vec(&Request::DropSteers {
                waiting: vec!["make it blue".into()],
            })
            .unwrap();
            assert_eq!(
                beep_proto::lenient::from_slice::<Older>(&body).unwrap(),
                Older::DropSteers {}
            );
            let body = rmp_serde::to_vec(&Older::DropSteers {}).unwrap();
            assert_eq!(
                beep_proto::lenient::from_slice::<Request>(&body).unwrap(),
                Request::DropSteers {
                    waiting: Vec::new()
                }
            );
        }

        #[test]
        fn a_start_with_assistant_reads_on_a_node_from_before_it() {
            // The node reads frames with `lenient::from_slice` (mesh wire `recv`).
            #[derive(Debug, PartialEq, Deserialize)]
            enum Older {
                Start {
                    cwd: Option<String>,
                    prompt: String,
                    model: Option<String>,
                    effort: Option<Effort>,
                    checkout: Option<CheckoutPlan>,
                    images: Vec<Upload>,
                },
            }
            let body = rmp_serde::to_vec(&Request::Start {
                cwd: Some("/srv/project".into()),
                prompt: "go".into(),
                model: None,
                effort: None,
                fast: None,
                checkout: None,
                images: Vec::new(),
                assistant: true,
                continues: None,
            })
            .unwrap();
            assert_eq!(
                beep_proto::lenient::from_slice::<Older>(&body).unwrap(),
                Older::Start {
                    cwd: Some("/srv/project".into()),
                    prompt: "go".into(),
                    model: None,
                    effort: None,
                    checkout: None,
                    images: Vec::new(),
                }
            );
        }

        #[test]
        fn session_info_without_assistant_reads_false() {
            let mut value = rmp_serde::to_vec(&SessionInfo::default()).unwrap();
            // Drop the last field, as a node from before it sends the row.
            let len = rmp_serde::to_vec(&true).unwrap().len();
            value.truncate(value.len() - len);
            // More than 15 fields: an array16 header, `0xdc` and a big-endian count.
            assert_eq!(value[0], 0xdc);
            let count = u16::from_be_bytes([value[1], value[2]]) - 1;
            value[1..3].copy_from_slice(&count.to_be_bytes());
            let read: SessionInfo = beep_proto::lenient::from_slice(&value).unwrap();
            assert!(!read.assistant);
        }

        #[test]
        fn session_credits_follow_the_existing_reviewer_field() {
            #[derive(Serialize, Deserialize)]
            struct Released {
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
                parent: Option<ParentLink>,
                last_activity: u64,
                reviewer: bool,
            }
            let session = SessionInfo {
                reviewer: true,
                model: Some("example-model".into()),
                credits: vec![beep_proto::ProviderCredits {
                    provider: "openrouter".into(),
                    scope: beep_proto::CreditScope::Account,
                    unit: beep_proto::CreditUnit::Usd,
                    remaining: Some("7.25".into()),
                    total: None,
                    used: None,
                    resets: None,
                }],
                ..SessionInfo::default()
            };
            let compact = rmp_serde::to_vec(&session).unwrap();
            let released: Released = beep_proto::lenient::from_slice(&compact).unwrap();
            assert!(released.reviewer);
            let read: SessionInfo = beep_proto::lenient::from_slice(&compact).unwrap();
            assert_eq!(read, session);
            // A node before credits sends the same fields through reviewer.
            let older = rmp_serde::to_vec(&released).unwrap();
            let read: SessionInfo = beep_proto::lenient::from_slice(&older).unwrap();
            assert!(read.reviewer);
            assert!(read.credits.is_empty());
            assert_eq!(read.model, None);
        }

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

        #[test]
        fn a_sessions_persona_reads_compact_and_a_session_before_it_has_none() {
            let newer = SessionInfo {
                id: "t1".into(),
                agent: "claude".into(),
                persona: Some(Persona {
                    name: "researcher".into(),
                    color: Some("blue".into()),
                }),
                ..SessionInfo::default()
            };
            let compact = rmp_serde::to_vec(&newer).unwrap();
            assert_eq!(
                beep_proto::lenient::from_slice::<SessionInfo>(&compact).unwrap(),
                newer
            );
            // A node from before the field sends the row without it.
            let before = SessionInfo {
                persona: None,
                continues: None,
                ..newer.clone()
            };
            let mut short = rmp_serde::to_vec(&before).unwrap();
            short.truncate(short.len() - 1);
            assert_eq!(short[0], 0xdc);
            let count = u16::from_be_bytes([short[1], short[2]]) - 1;
            short[1..3].copy_from_slice(&count.to_be_bytes());
            let read: SessionInfo = beep_proto::lenient::from_slice(&short).unwrap();
            assert_eq!(read, before);
        }
    }

    mod sessions {
        use beep_proto::node::agent::*;
        use serde::{Deserialize, Serialize};

        /// What a node from before moves reads on `agents/1`.
        #[derive(Debug, PartialEq, Deserialize)]
        enum BeforeMoves {
            List {},
        }

        #[test]
        fn the_move_request_is_new_and_a_node_before_it_refuses_it() {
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
        fn the_adopt_request_is_new_and_reads_without_the_machine() {
            let asked = SessionsRequest::AdoptSession {
                manager: "m1".into(),
                session: "s1".into(),
                machine: None,
            };
            let bytes = rmp_serde::to_vec(&asked).expect("encodes");
            // Fixture: a map of one entry, the variant's name, its fields in a
            // list. It never changes once released.
            let mut fixture = vec![0x81, 0xac];
            fixture.extend_from_slice(b"AdoptSession");
            fixture.extend_from_slice(&[0x93, 0xa2, b'm', b'1', 0xa2, b's', b'1', 0xc0]);
            assert_eq!(bytes, fixture);
            assert_eq!(
                beep_proto::lenient::from_slice::<SessionsRequest>(&fixture).expect("decodes"),
                asked
            );
            // A caller that leaves the machine out reads as this node's own.
            let mut short = vec![0x81, 0xac];
            short.extend_from_slice(b"AdoptSession");
            short.extend_from_slice(&[0x92, 0xa2, b'm', b'1', 0xa2, b's', b'1']);
            assert_eq!(
                beep_proto::lenient::from_slice::<SessionsRequest>(&short).expect("decodes"),
                asked
            );
            // A node from before it cannot read the request: its stream closes.
            assert!(rmp_serde::from_slice::<BeforeMoves>(&bytes).is_err());
            // The reply is an empty map entry that a newer reader names.
            let reply = rmp_serde::to_vec(&SessionsReply::Adopted {}).expect("encodes");
            assert_eq!(reply[..2], [0x81, 0xa7]);
            assert_eq!(
                beep_proto::lenient::from_slice::<SessionsReply>(&reply).expect("decodes"),
                SessionsReply::Adopted {}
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

        #[test]
        fn running_processes_default_missing_fields_and_skip_newer_fields() {
            let bytes = rmp_serde::to_vec(&(42, "watch", 1_700_000_000_u64)).unwrap();
            let process: RunningProcess = beep_proto::lenient::from_slice(&bytes).unwrap();
            assert!(process.ports.is_empty());
            assert!(!process.left_group);
            assert_eq!(process.parent, 0);
            assert!(process.pages.is_empty());
            let bytes = rmp_serde::to_vec(&(
                42,
                "watch",
                1_700_000_000_u64,
                vec![3000],
                true,
                7,
                vec![3000],
                "extra",
            ))
            .unwrap();
            let process: RunningProcess = beep_proto::lenient::from_slice(&bytes).unwrap();
            assert_eq!(process.ports, [3000]);
            assert!(process.left_group);
            assert_eq!(process.parent, 7);
            assert_eq!(process.pages, [3000]);
        }

        #[test]
        fn a_command_without_a_hint_reads_with_an_empty_one() {
            #[derive(Serialize)]
            struct Older {
                name: String,
                description: String,
            }
            let body = rmp_serde::to_vec(&Older {
                name: "compact".into(),
                description: "Free up context".into(),
            })
            .unwrap();
            let read: AgentCommand = beep_proto::lenient::from_slice(&body).unwrap();
            assert_eq!(read.name, "compact");
            assert_eq!(read.hint, "");
        }

        #[test]
        fn a_transcript_ask_from_before_before_reads_here_and_a_field_after_it_is_skipped() {
            #[derive(Debug, PartialEq, Serialize, Deserialize)]
            enum Older {
                Transcript {
                    session: String,
                    last: u32,
                    thoughts: bool,
                },
            }
            let older = Older::Transcript {
                session: "s".into(),
                last: 5,
                thoughts: true,
            };
            let old = rmp_serde::to_vec(&older).unwrap();
            assert_eq!(
                beep_proto::lenient::from_slice::<SessionsRequest>(&old).unwrap(),
                SessionsRequest::Transcript {
                    session: "s".into(),
                    last: 5,
                    thoughts: true,
                    before: None,
                }
            );
            let ask = SessionsRequest::Transcript {
                session: "s".into(),
                last: 5,
                thoughts: true,
                before: Some(120),
            };
            let compact = rmp_serde::to_vec(&ask).unwrap();
            assert_eq!(
                beep_proto::lenient::from_slice::<Older>(&compact).unwrap(),
                older
            );

            // A newer app's field after `before` is skipped by the lenient reader.
            #[derive(Serialize)]
            enum Newer {
                Transcript {
                    session: String,
                    last: u32,
                    thoughts: bool,
                    before: Option<u64>,
                    later: u8,
                },
            }
            let newer = rmp_serde::to_vec(&Newer::Transcript {
                session: "s".into(),
                last: 5,
                thoughts: false,
                before: Some(9),
                later: 1,
            })
            .unwrap();
            assert_eq!(
                beep_proto::lenient::from_slice::<SessionsRequest>(&newer).unwrap(),
                SessionsRequest::Transcript {
                    session: "s".into(),
                    last: 5,
                    thoughts: false,
                    before: Some(9),
                }
            );
        }

        #[test]
        fn a_transcript_reply_with_at_start_interoperates_with_older_peers() {
            #[derive(Debug, PartialEq, Serialize, Deserialize)]
            enum OlderReply {
                Sessions { sessions: Vec<SessionInfo> },
                Transcript { entries: Vec<Entry>, earlier: u32 },
            }
            let entry = Entry::new(EntryKind::User, "first".into());
            let old = OlderReply::Transcript {
                entries: vec![entry.clone()],
                earlier: 4,
            };
            let old_bytes = rmp_serde::to_vec(&old).unwrap();
            assert_eq!(
                beep_proto::lenient::from_slice::<SessionsReply>(&old_bytes).unwrap(),
                SessionsReply::Transcript {
                    entries: vec![entry.clone()],
                    earlier: 4,
                    at_start: false,
                }
            );

            let new = SessionsReply::Transcript {
                entries: vec![entry],
                earlier: 126,
                at_start: true,
            };
            let new_bytes = rmp_serde::to_vec(&new).unwrap();
            assert_eq!(
                beep_proto::lenient::from_slice::<OlderReply>(&new_bytes).unwrap(),
                OlderReply::Transcript {
                    entries: vec![Entry::new(EntryKind::User, "first".into())],
                    earlier: 126,
                }
            );
        }

        #[test]
        fn protocols_name_their_agent() {
            assert_eq!(protocol("claude"), "claude/1");
            assert_eq!(agent_of("codex/1"), Some("codex"));
            assert_eq!(agent_of("shell/1"), None);
            assert_eq!(agent_of("files/1"), None);
            assert_eq!(agent_of("process/1"), None);
            assert_eq!(agent_of(beep_proto::node::sync::PROTOCOL), None);
            assert_eq!(agent_of(beep_proto::node::terminal::PROTOCOL), None);
            assert_eq!(agent_of(beep_proto::node::transfer::PROTOCOL), None);
            assert_eq!(agent_of(beep_proto::node::tool_update::PROTOCOL), None);
            assert_eq!(agent_of(beep_proto::node::update::PROTOCOL), None);
            assert_eq!(agent_of(SESSIONS_PROTOCOL), None);
            assert_eq!(agent_of("claude/2"), None);
        }
    }
}

mod tool_details {
    use beep_proto::{
        AgentToolCall,
        node::agent::{Entry, EntryKind},
    };
    use serde::Deserialize;

    #[test]
    fn transcript_entries_read_without_details_and_older_readers_skip_details() {
        let old = (EntryKind::Tool, "Sleep [completed]", None::<u64>);
        let bytes = rmp_serde::to_vec(&old).unwrap();
        let entry: Entry = beep_proto::lenient::from_slice(&bytes).unwrap();
        assert!(entry.tool.is_none());
        let mut entry = entry;
        entry.tool = Some(AgentToolCall {
            name: Some("Sleep".into()),
            input: Some(r#"{"seconds":45}"#.into()),
            ..AgentToolCall::default()
        });
        let bytes = rmp_serde::to_vec(&entry).unwrap();
        #[derive(Deserialize)]
        struct OldEntry {
            kind: EntryKind,
            text: String,
            ms: Option<u64>,
        }
        let old: OldEntry = beep_proto::lenient::from_slice(&bytes).unwrap();
        assert_eq!(old.kind, EntryKind::Tool);
        assert_eq!(old.text, "Sleep [completed]");
        assert_eq!(old.ms, None);
        assert_eq!(
            beep_proto::lenient::from_slice::<Entry>(&bytes).unwrap(),
            entry
        );
    }
}

#[test]
fn dated_entries_read_older_positional_entries() {
    use beep_proto::node::agent::{Entry, EntryKind};
    use serde::Serialize;
    #[derive(Serialize)]
    struct OldEntry {
        kind: EntryKind,
        text: String,
        ms: Option<u64>,
        tool: Option<beep_proto::AgentToolCall>,
    }
    let bytes = rmp_serde::to_vec(&OldEntry {
        kind: EntryKind::User,
        text: "hello".into(),
        ms: None,
        tool: None,
    })
    .unwrap();
    let entry: Entry = beep_proto::lenient::from_slice(&bytes).unwrap();
    assert_eq!(entry.sent_at, None);
    let dated = Entry {
        sent_at: Some(123),
        ..entry
    };
    let bytes = rmp_serde::to_vec(&dated).unwrap();
    assert_eq!(
        beep_proto::lenient::from_slice::<Entry>(&bytes).unwrap(),
        dated
    );
}

mod plan {
    use beep_proto::node::agent::{PlanEntry, PlanStatus};
    use serde::{Deserialize, Serialize};

    /// A plan step as nodes sent it before steps were dated.
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Older {
        content: String,
        #[serde(default)]
        status: PlanStatus,
    }

    #[test]
    fn a_dated_step_reads_on_both_sides_of_the_change() {
        let dated = vec![PlanEntry {
            content: "Build".to_owned(),
            status: PlanStatus::InProgress,
            started_at: Some(5),
            ended_at: None,
        }];
        let bytes = rmp_serde::to_vec(&dated).expect("encodes");
        let read: Vec<Older> = beep_proto::lenient::from_slice(&bytes).expect("decodes");
        assert_eq!(read[0].content, "Build");
        assert_eq!(read[0].status, PlanStatus::InProgress);

        let bytes = rmp_serde::to_vec(&read).expect("encodes");
        let read: Vec<PlanEntry> = beep_proto::lenient::from_slice(&bytes).expect("decodes");
        assert_eq!((read[0].started_at, read[0].ended_at), (None, None));
    }
}
