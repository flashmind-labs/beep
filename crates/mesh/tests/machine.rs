//! What `machine` makes of an app's asks and a node's answers, with no node
//! on the other end.

mod agent {
    use beep_mesh::machine::{Makes, checkout_for};
    use beep_proto::{ApiError, node::agent::CheckoutPlan};

    #[test]
    fn a_named_branch_needs_a_branch_name_and_a_node_that_makes_it() {
        let named = |branch: &str| {
            Some(CheckoutPlan::NamedWorktree {
                base: Some("main".into()),
                branch: branch.into(),
            })
        };
        let new = Makes {
            checkouts: true,
            branches: true,
        };
        let plain = Makes {
            checkouts: true,
            branches: false,
        };
        assert!(
            checkout_for(new, "box", named("issue-52-crash"))
                .unwrap()
                .is_some()
        );
        for bad in [
            "", "-b", "a..b", "HEAD", "x~1", "a/.b", "a.lock", "a//b", "a b",
        ] {
            assert!(
                matches!(
                    checkout_for(new, "box", named(bad)),
                    Err(ApiError::BadRequest { .. })
                ),
                "{bad:?} is refused"
            );
        }
        let Err(ApiError::BadRequest { message }) = checkout_for(plain, "old-box", named("ok"))
        else {
            panic!("a bad request");
        };
        assert!(message.contains("old-box is too old"), "{message}");
    }
}

mod listing {
    use beep_mesh::machine::entries_for;
    use beep_proto::{AgentEntryKind, Fold, node::agent};

    #[test]
    fn only_an_app_that_reads_thoughts_gets_them() {
        let entries = vec![
            agent::Entry::new(agent::EntryKind::User, "go".into()),
            agent::Entry {
                tool: None,
                sent_at: None,
                kind: agent::EntryKind::Thought,
                text: "hmm".into(),
                ms: Some(4000),
                fold: None,
            },
            agent::Entry::new(agent::EntryKind::Agent, "done".into()),
            agent::Entry {
                fold: Some(Fold {
                    len: 3,
                    ..Fold::default()
                }),
                ..agent::Entry::new(agent::EntryKind::Folded, String::new())
            },
        ];
        let kinds = |thoughts| -> Vec<AgentEntryKind> {
            entries_for(entries.clone(), thoughts)
                .into_iter()
                .map(|entry| entry.kind)
                .collect()
        };
        assert_eq!(kinds(true).len(), 4);
        assert_eq!(
            kinds(false),
            [
                AgentEntryKind::User {},
                AgentEntryKind::Agent {},
                AgentEntryKind::Folded {}
            ]
        );
        let folded = entries_for(entries.clone(), false).pop();
        assert_eq!(
            folded.and_then(|entry| entry.fold).map(|fold| fold.len),
            Some(3)
        );
    }
}

mod terminals {
    use beep_mesh::machine::terminals::{Kept, ended_for_good};
    use beep_proto::TerminalState;

    fn kept(pty: bool) -> Kept<'static> {
        Kept {
            task: 3,
            pty,
            command: "npm run dev",
        }
    }

    #[test]
    fn only_an_ended_interactive_terminal_is_dropped() {
        assert!(ended_for_good(&kept(true), &TerminalState::Stopped {}));
        assert!(!ended_for_good(&kept(true), &TerminalState::Offline {}));
        assert!(!ended_for_good(
            &kept(false),
            &TerminalState::Exited { code: Some(1) }
        ));
    }
}
