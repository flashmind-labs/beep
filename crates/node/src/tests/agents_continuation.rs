use super::*;
use crate::logs::{claude::transcript::Digest, found::Stores};

fn history() -> Vec<Entry> {
    [
        (EntryKind::User, "First question"),
        (EntryKind::Agent, "A \"quoted\" answer\non two lines."),
        (EntryKind::User, "Next question"),
        (EntryKind::Agent, "Last answer"),
    ]
    .into_iter()
    .map(|(kind, text)| Entry::new(kind, text.into()))
    .collect()
}

#[test]
fn converted_sessions_round_trip_through_each_native_reader() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let expected = history();
    for agent in [
        Agent::Claude,
        Agent::Codex,
        Agent::Pi,
        Agent::Omp,
        Agent::Flsh,
        Agent::Agy,
    ] {
        let root = cwd.join(agent.as_ref());
        let (id, file) = write_history(agent, &root, cwd, &expected).unwrap();
        let actual = if agent == Agent::Claude {
            Digest::read(&fs::read_to_string(&file).unwrap()).entries
        } else {
            Stores::at(
                Some(&cwd.join("codex")),
                Some(&cwd.join("pi")),
                Some(&cwd.join("flsh")),
            )
            .with_omp(Some(&cwd.join("omp")))
            .with_agy(Some(&cwd.join("agy")))
            .transcript(&id, 100, None)
            .unwrap()
            .unwrap_or_else(|| panic!("no transcript for {agent}"))
            .entries
        };
        let messages = |entries: &[Entry]| {
            entries
                .iter()
                .map(|entry| (entry.kind, entry.text.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(messages(&actual), messages(&expected), "{agent}");
        let path = file.to_path_buf();
        if agent == Agent::Agy {
            fs::write(format!("{}-wal", path.display()), b"wal").unwrap();
            fs::write(format!("{}-shm", path.display()), b"shm").unwrap();
            fs::write(format!("{}-journal", path.display()), b"journal").unwrap();
        }
        drop(file);
        assert!(!path.exists());
        if agent == Agent::Agy {
            assert!(!PathBuf::from(format!("{}-wal", path.display())).exists());
            assert!(!PathBuf::from(format!("{}-shm", path.display())).exists());
            assert!(!PathBuf::from(format!("{}-journal", path.display())).exists());
        }
    }

    // Verify agy file:// URI formatting and flag resolution edge cases.
    assert_eq!(
        found::agy::file_uri(Path::new("/srv/my repo/")),
        "file:///srv/my%20repo"
    );
    assert_eq!(found::agy::file_uri(Path::new("/")), "file:///");
    assert_eq!(
        found::agy::file_uri(Path::new(r"C:\Users\me\my repo\")),
        "file:///c%3A/Users/me/my%20repo"
    );
    assert_eq!(found::agy::file_uri(Path::new(r"C:")), "file:///c%3A/");
    assert_eq!(
        found::agy::file_uri(Path::new(r"\\?\C:\Users\me")),
        "file:///c%3A/Users/me"
    );
    assert_eq!(
        found::agy::file_uri(Path::new(r"\\server\share\my repo\")),
        "file://server/share/my%20repo"
    );
    assert_eq!(
        found::agy::file_uri(Path::new(r"\\?\UNC\wsl.localhost\Ubuntu\home\me")),
        "file://wsl.localhost/Ubuntu/home/me"
    );
    assert!(
        url::Url::parse(&found::agy::file_uri(Path::new("/srv/my repo")))
            .unwrap()
            .to_file_path()
            .is_ok()
    );

    let mut kind = AgentKind {
        name: "agy".into(),
        ..AgentKind::default()
    };
    let home_var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    kind.env.insert(home_var.into(), cwd.display().to_string());
    kind.args = vec![
        "acp".into(),
        "-gemini-dir".into(),
        "~/first".into(),
        "--gemini_dir=~/second".into(),
        "-app-data-dir".into(),
        "custom-cli".into(),
        "--".into(),
        "--gemini-dir".into(),
        "ignored".into(),
    ];
    assert_eq!(
        agy_conversations_dir(&kind),
        Some(cwd.join("second").join("custom-cli").join("conversations"))
    );
    kind.args.push("--app-data-dir=/rooted".into());
    assert!(agy_conversations_dir(&kind).is_some()); // past `--`, ignored
    kind.args = vec!["acp".into(), "--app-data-dir=/rooted".into()];
    assert_eq!(agy_conversations_dir(&kind), None);
    kind.args = vec!["acp".into(), "--app-data-dir=../escape".into()];
    assert_eq!(agy_conversations_dir(&kind), None);
}

#[cfg(unix)]
#[tokio::test]
async fn a_continuation_waits_for_resume_and_removes_a_rejected_import() {
    use crate::agents::{Agents, tests::script};
    use beep_proto::{node::agent::Status, watched};
    use std::time::Duration;

    let adapter = r#"
read -r line
reply '{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"resume":{}}}}'
read -r line; log "$1"
if [ "$REJECT" = yes ]; then
    printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32602,"message":"invalid history"}}\n' "$(id)"
else
    reply '{}'
fi
while read -r line; do
    log "$1"
    reply '{"stopReason":"end_turn"}'
done
"#;
    for reject in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("requests");
        let mut kind = script("codex", adapter, &log);
        kind.env
            .insert("CODEX_HOME".into(), dir.path().display().to_string());
        if reject {
            kind.env.insert("REJECT".into(), "yes".into());
        }
        let agents = Agents::default();
        let session = agents
            .starter
            .start(
                &kind,
                dir.path().to_str(),
                Begin {
                    continues: Some("source".into()),
                    earlier: history(),
                    prompt: Some("Next step".into()),
                    ..Begin::default()
                },
            )
            .await
            .unwrap();
        let result = tokio::time::timeout(Duration::from_secs(10), session.named_info())
            .await
            .unwrap();
        let files = Stores::at(Some(dir.path()), None, None);
        if reject {
            assert!(result.unwrap_err().contains("invalid history"));
            assert!(files.sessions(None).is_empty());
            continue;
        }
        let info = result.unwrap();
        assert_eq!(files.sessions(None)[0].id, info.id);
        let mut live = session.live.clone();
        tokio::time::timeout(
            Duration::from_secs(10),
            watched::wait_for(&mut live, |live| {
                live.status() == Status::Idle && live.info.turns > 0
            }),
        )
        .await
        .unwrap()
        .unwrap();
        let messages = agents.transcripts.conversation(&info.id).await.unwrap();
        assert_eq!(messages.len(), 5);
        assert_eq!(messages[0].text, "First question");
        assert_eq!(messages[4].text, "Next step");
        let requests = fs::read_to_string(&log).unwrap();
        assert!(requests.contains("session/resume"));
        assert!(!requests.contains("First question"));
        session.close().await;
    }
}

#[cfg(unix)]
#[tokio::test]
async fn agy_continuation_loads_natively_and_falls_back_on_rejection() {
    use crate::agents::{Agents, tests::script};
    use beep_proto::{node::agent::Status, watched};
    use std::time::Duration;

    let adapter = r#"
read -r line
reply '{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"sessionCapabilities":{"load":{},"resume":{}},"_meta":{"antigravity":{"systemPrompt":{"append":true}}}}}'
read -r line; log "$1"
sid=$(printf '%s\n' "$line" | sed -n 's/.*"sessionId":"\([^"]*\)".*/\1/p')
[ -f "$CONV_DIR/$sid.db" ] || { printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32603,"message":"missing db"}}\n' "$(id)"; exit 1; }
if [ "$MODE" = auth ]; then
    printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32000,"message":"Authentication required"}}\n' "$(id)"
elif [ "$MODE" = reject ]; then
    : > "$CONV_DIR/$sid.db-wal"
    : > "$CONV_DIR/$sid.db-shm"
    : > "$CONV_DIR/$sid.db-journal"
    printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"Partial replay"}}}}\n' "$sid"
    printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32603,"message":"schema mismatch"}}\n' "$(id)"
    read -r line; log "$1"
    reply '{"sessionId":"fallback-session"}'
else
    printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"First question\\n\\nFollow-up user note"}}}}\n' "$sid"
    printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"First reply\\n\\nSecond reply"}}}}\n' "$sid"
    reply '{}'
fi
while read -r line; do
    log "$1"
    reply '{"stopReason":"end_turn"}'
done
"#;
    let consecutive_history = || {
        let mut entries = vec![
            Entry::new(EntryKind::User, "First question".into()),
            Entry::new(EntryKind::User, "Follow-up user note".into()),
            Entry::new(EntryKind::Agent, "First reply".into()),
            Entry::new(EntryKind::Agent, "Second reply".into()),
        ];
        entries[0].sent_at = Some(1_700_000_010);
        entries[1].sent_at = Some(1_700_000_020);
        entries[2].sent_at = Some(1_700_000_030);
        entries[3].sent_at = Some(1_700_000_040);
        entries
    };

    for mode in ["accept", "reject", "auth"] {
        let dir = tempfile::tempdir().unwrap();
        let gemini = dir.path().join("gemini");
        let conv_dir = gemini.join("antigravity-cli").join("conversations");
        let log = dir.path().join("requests");
        let mut kind = script("agy", adapter, &log);
        kind.args
            .extend(["--gemini-dir".into(), gemini.display().to_string()]);
        kind.env
            .insert("CONV_DIR".into(), conv_dir.display().to_string());
        kind.env.insert("MODE".into(), mode.into());
        let agents = Agents::default();
        *crate::lock(&agents.catalog.instructions) = Some("Keep replies brief.".into());
        let session = agents
            .starter
            .start(
                &kind,
                dir.path().to_str(),
                Begin {
                    continues: Some("source".into()),
                    earlier: consecutive_history(),
                    prompt: Some("Next step".into()),
                    ..Begin::default()
                },
            )
            .await
            .unwrap();

        if mode == "auth" {
            let err = tokio::time::timeout(Duration::from_secs(10), session.named_info())
                .await
                .unwrap()
                .unwrap_err();
            assert!(err.contains("Authentication required"), "{err}");
            assert_eq!(fs::read_dir(&conv_dir).unwrap().count(), 0);
            let requests = fs::read_to_string(&log).unwrap();
            assert!(!requests.contains("session/new"));
            continue;
        }

        let info = tokio::time::timeout(Duration::from_secs(10), session.named_info())
            .await
            .unwrap()
            .unwrap();
        let mut live = session.live.clone();
        tokio::time::timeout(
            Duration::from_secs(10),
            watched::wait_for(&mut live, |live| {
                live.status() == Status::Idle && live.info.turns > 0
            }),
        )
        .await
        .unwrap()
        .unwrap();

        if mode == "reject" {
            session
                .order(crate::agents::session::Command::Prompt(
                    crate::agents::acp::Prompt::from("Second step".to_owned()),
                ))
                .await
                .unwrap();
            tokio::time::timeout(
                Duration::from_secs(10),
                watched::wait_for(&mut live, |live| {
                    live.status() == Status::Idle && live.info.turns > 1
                }),
            )
            .await
            .unwrap()
            .unwrap();
        }

        let files = Stores::at(None, None, None).with_agy(Some(&conv_dir));
        let requests: Vec<Value> = fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let methods: Vec<&str> = requests
            .iter()
            .filter_map(|req| req["method"].as_str())
            .collect();
        let messages = agents.transcripts.conversation(&info.id).await.unwrap();
        assert_eq!(messages[0].text, "First question\n\nFollow-up user note");
        assert_eq!(messages[0].sent_at, Some(1_700_000_010));
        assert_eq!(messages[1].text, "First reply\n\nSecond reply");
        assert_eq!(messages[1].sent_at, Some(1_700_000_030));
        assert_eq!(messages[2].text, "Next step");

        if mode == "reject" {
            assert_eq!(info.id.as_ref(), "fallback-session");
            assert_eq!(session.info().title.as_deref(), Some("Next step"));
            assert!(files.sessions(Some(Agent::Agy)).is_empty());
            assert_eq!(fs::read_dir(&conv_dir).unwrap().count(), 0);
            assert_eq!(
                methods,
                vec![
                    "session/load",
                    "session/new",
                    "session/prompt",
                    "session/prompt"
                ]
            );
            let new_sys = requests[1]["params"]["_meta"]["antigravity"]["systemPrompt"]["append"]
                .as_str()
                .unwrap_or_default();
            assert!(new_sys.contains("Keep replies brief."), "{new_sys}");
            let first_prompt = requests[2].to_string();
            assert!(first_prompt.contains("First question"));
            assert!(first_prompt.contains("This chat continues Beep session"));
            let second_prompt = requests[3].to_string();
            assert!(!second_prompt.contains("First question"));
        } else {
            assert_eq!(messages.len(), 3);
            assert_eq!(files.sessions(Some(Agent::Agy))[0].id, info.id);
            assert_eq!(methods, vec!["session/load", "session/prompt"]);
            assert!(!requests[1].to_string().contains("First question"));
        }
        session.close().await;
    }
}
