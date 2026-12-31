use super::*;
use rusqlite::Connection;
use std::fs;

#[test]
fn omp_encodes_folders_reads_title_slots_and_resolves_sqlite_billing() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let temp = dir.path().join("tmp");
    let outside = dir.path().join("srv/project");
    fs::create_dir_all(home.join("work/app")).unwrap();
    fs::create_dir_all(temp.join("scratch/job")).unwrap();
    fs::create_dir_all(&outside).unwrap();

    assert_eq!(folder_name_with(&home, Some(&home), Some(&temp)), "-");
    assert_eq!(
        folder_name_with(&home.join("work/app"), Some(&home), Some(&temp)),
        "-work-app"
    );
    assert_eq!(folder_name_with(&temp, Some(&home), Some(&temp)), "-tmp");
    assert_eq!(
        folder_name_with(&temp.join("scratch/job"), Some(&home), Some(&temp)),
        "-tmp-scratch-job"
    );
    let outside_slug = folder_name_with(&outside, Some(&home), Some(&temp));
    assert!(
        outside_slug.starts_with("--") && outside_slug.ends_with("--"),
        "{outside_slug}"
    );

    let agent = home.join(".omp/agent");
    let sessions_dir = agent.join("sessions/-work-app");
    fs::create_dir_all(&sessions_dir).unwrap();
    let session_file = sessions_dir.join("2026-11-03T08-00-00-000Z_omp-1.jsonl");
    fs::write(
        &session_file,
        concat!(
            "{\"type\":\"title\",\"v\":1,\"title\":\"Initial slot\",\"updatedAt\":\"2026-11-03T08:00:00.000Z\",\"pad\":\"                    \"}\n",
            "{\"type\":\"session\",\"version\":3,\"id\":\"omp-1\",\"timestamp\":\"2026-11-03T08:00:00.000Z\",\"cwd\":\"/srv/project\"}\n",
            "{\"type\":\"message\",\"id\":\"m1\",\"parentId\":null,\"timestamp\":\"2026-11-03T08:00:01.000Z\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"First prompt\"}]}}\n",
            "{\"type\":\"title_change\",\"id\":\"t2\",\"parentId\":\"m1\",\"timestamp\":\"2026-11-03T08:00:02.000Z\",\"title\":\"Latest title\"}\n",
        ),
    )
    .unwrap();

    let memos = Memos::default();
    let listed = sessions(&agent.join("sessions"), &memos);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].agent, Agent::Omp);
    assert_eq!(listed[0].id.as_ref(), "omp-1");
    assert_eq!(listed[0].cwd, Path::new("/srv/project"));
    assert_eq!(listed[0].title.as_deref(), Some("Initial slot"));
    assert_eq!(title(&session_file).as_deref(), Some("Latest title"));

    assert!(!has_credentials(&agent));
    let conn = Connection::open(agent.join("agent.db")).unwrap();
    conn.execute_batch(
        "CREATE TABLE auth_credentials (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            provider TEXT NOT NULL,
            credential_type TEXT NOT NULL,
            data TEXT NOT NULL,
            disabled_cause TEXT
        );
        INSERT INTO auth_credentials (provider, credential_type, data, disabled_cause)
        VALUES
            ('anthropic', 'oauth', 'redacted', NULL),
            ('openrouter', 'api_key', 'redacted', NULL),
            ('openai', 'oauth', 'redacted', 'revoked');",
    )
    .unwrap();
    drop(conn);

    assert!(has_credentials(&agent));
    let billing = provider_billing(&agent);
    assert_eq!(billing.get("anthropic"), Some(&Billing::Subscription));
    assert_eq!(billing.get("openrouter"), Some(&Billing::Metered));
    assert_eq!(billing.get("openai"), None);
}
