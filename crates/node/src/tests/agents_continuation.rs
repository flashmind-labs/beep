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
    for agent in [Agent::Claude, Agent::Codex, Agent::Pi, Agent::Flsh] {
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
        drop(file);
        assert!(!path.exists());
    }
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
