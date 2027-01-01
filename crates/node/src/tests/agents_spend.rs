//! Passes over fabricated logs of every agent.

use super::*;
use crate::logs::spend::billing;
use std::{collections::BTreeMap, fs, io::Write, path::Path};

fn claude_line(session: &str, message: &str, at: &str, input: u64) -> String {
    format!(
        "{{\"type\":\"assistant\",\"sessionId\":\"{session}\",\"cwd\":\"/srv/project\",\"timestamp\":\"{at}\",\"requestId\":\"req_{message}\",\"message\":{{\"id\":\"{message}\",\"model\":\"claude-opus-5\",\"usage\":{{\"input_tokens\":{input},\"output_tokens\":0,\"cache_read_input_tokens\":0,\"cache_creation_input_tokens\":0}}}}}}\n"
    )
}

fn append(path: &Path, text: &str) {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).expect("folders");
    }

    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .expect("a log line");
}

struct Fixture {
    _dir: tempfile::TempDir,
    roots: Roots,
    store: PathBuf,
    old_ledger: PathBuf,
    claude_main: PathBuf,
}

impl Fixture {
    fn spend(&self) -> Spend {
        Spend::at(
            self.roots.clone(),
            self.store.clone(),
            self.old_ledger.clone(),
        )
    }
}

/// Logs of Claude Code (a session and its subagent), Codex, pi and
/// OpenCode, all written now.
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("a temp folder");
    let root = dir.path();
    let claude_main = root.join("claude/projects/-srv-project/s1.jsonl");
    let line = claude_line("s1", "m1", "2026-11-03T08:10:00.000Z", 1_000_000);
    // Claude Code writes a message once per content block.
    append(
        &claude_main,
        &format!("{line}{line}{{\"type\":\"user\"}}\n"),
    );
    append(
        &root.join("claude/projects/-srv-project/s1/subagents/agent-a1.jsonl"),
        &claude_line("s1", "m2", "2026-11-03T08:20:00.000Z", 200_000),
    );
    append(
        &root.join("codex/sessions/2026/11/03/rollout-2026-11-03T08-00-00-t1.jsonl"),
        concat!(
            "{\"timestamp\":\"2026-11-03T08:00:00.000Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"t1\",\"cwd\":\"/srv/other\"}}\n",
            "{\"timestamp\":\"2026-11-03T08:00:01.000Z\",\"type\":\"turn_context\",\"payload\":{\"model\":\"gpt-6.1-sol\"}}\n",
            "{\"timestamp\":\"2026-11-03T08:01:00.000Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"info\":{\"total_token_usage\":{\"input_tokens\":1000000,\"cached_input_tokens\":0,\"output_tokens\":0,\"total_tokens\":1000000},\"last_token_usage\":{\"input_tokens\":1000000,\"cached_input_tokens\":0,\"output_tokens\":0,\"total_tokens\":1000000}}}}\n",
            "{\"timestamp\":\"2026-11-03T08:01:01.000Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"info\":{\"total_token_usage\":{\"input_tokens\":1000000,\"cached_input_tokens\":0,\"output_tokens\":0,\"total_tokens\":1000000},\"last_token_usage\":{\"input_tokens\":1000000,\"cached_input_tokens\":0,\"output_tokens\":0,\"total_tokens\":1000000}}}}\n",
        ),
    );
    append(
        &root.join("pi/--srv-project--/2026-11-03T08-00-00-000Z_p1.jsonl"),
        concat!(
            "{\"type\":\"session\",\"version\":3,\"id\":\"p1\",\"timestamp\":\"2026-11-03T08:00:00.000Z\",\"cwd\":\"/srv/project\"}\n",
            "{\"type\":\"message\",\"timestamp\":\"2026-11-03T08:05:00.000Z\",\"message\":{\"role\":\"assistant\",\"model\":\"example/model\",\"usage\":{\"input\":100,\"output\":10,\"cacheRead\":0,\"cacheWrite\":0,\"cost\":{\"total\":0.5}}}}\n",
        ),
    );
    append(
        &root.join("omp/--srv-project--/2026-11-03T08-00-00-000Z_o1.jsonl"),
        concat!(
            "{\"type\":\"title\",\"v\":1,\"title\":\"Slot\",\"pad\":\"      \"}\n",
            "{\"type\":\"session\",\"version\":3,\"id\":\"o1\",\"timestamp\":\"2026-11-03T08:00:00.000Z\",\"cwd\":\"/srv/project\"}\n",
            "{\"type\":\"message\",\"timestamp\":\"2026-11-03T08:05:00.000Z\",\"message\":{\"role\":\"assistant\",\"provider\":\"openrouter\",\"model\":\"example/model\",\"usage\":{\"input\":100,\"output\":10,\"cacheRead\":0,\"cacheWrite\":0,\"cost\":{\"total\":0.4}}}}\n",
            "{\"type\":\"model_usage\",\"timestamp\":\"2026-11-03T08:06:00.000Z\",\"provider\":\"openrouter\",\"model\":\"example/small\",\"usage\":{\"input\":50,\"output\":5,\"cacheRead\":0,\"cacheWrite\":0,\"cost\":{\"total\":0.15}}}\n",
        ),
    );
    append(
        &root.join("flsh/project/f1.jsonl"),
        concat!(
            "{\"type\":\"system\",\"sessionId\":\"f1\",\"metadata\":{\"model\":\"example/model\",\"working_dir\":\"/srv/project\",",
            "\"total_usage\":{\"input_tokens\":300,\"cached_input_tokens\":0,\"output_tokens\":0,\"total_cost\":\"0.8\"},\"usage_log\":[",
            "{\"at\":1793692900,\"model\":\"example/model\",\"input_tokens\":100,\"cached_input_tokens\":0,\"output_tokens\":0,\"cost\":\"0.1\",\"cost_known\":true},",
            "{\"at\":1793693000,\"model\":\"example/model\",\"input_tokens\":200,\"cached_input_tokens\":0,\"output_tokens\":0,\"cost\":\"0.7\",\"cost_known\":true}]}}\n",
        ),
    );
    let opencode = root.join("opencode/opencode.db");
    fs::create_dir_all(opencode.parent().expect("a folder")).expect("folders");
    databases::tests::opencode_database(&opencode);
    Fixture {
        roots: Roots {
            claude: Some(root.join("claude/projects")),
            codex: Some(root.join("codex/sessions")),
            pi: Some(root.join("pi")),
            omp: Some(root.join("omp")),
            grok: Some(root.join("grok")),
            flsh: Some(root.join("flsh")),
            opencode: Some(root.join("opencode")),
            agy: None,
            accounts: billing::AccountFiles::default(),
        },
        store: root.join("node/spend.sqlite"),
        old_ledger: root.join("cache/agent-spend.json"),
        claude_main,
        _dir: dir,
    }
}

/// Reads the logs until none are left, then every session changed after
/// `cursor`, which moves to the last one.
fn heard(spend: &Spend, cursor: &mut Option<SpendCursor>) -> Vec<SessionSpend> {
    while spend.pass().expect("a pass").more {}
    let mut reports = Vec::new();

    loop {
        let batch = spend.reports(cursor.as_ref(), false).expect("reports");

        if batch.is_empty() {
            return reports;
        }

        for (at, report) in batch {
            *cursor = Some(at);
            reports.push(report);
        }
    }
}

fn by_session(reports: &[SessionSpend]) -> BTreeMap<SessionId, &SessionSpend> {
    reports
        .iter()
        .map(|report| (report.session.clone(), report))
        .collect()
}

fn cost(report: &SessionSpend) -> f64 {
    report.hours.iter().map(|hour| hour.cost_usd).sum()
}

#[test]
fn every_session_is_reported_once_and_again_only_when_it_changed() {
    let fixture = fixture();
    let spend = fixture.spend();
    let mut cursor = None;
    let reports = heard(&spend, &mut cursor);
    let sessions = by_session(&reports);
    let mut names: Vec<(&str, &str)> = reports
        .iter()
        .map(|report| (report.agent.as_ref(), report.session.as_ref()))
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            ("claude", "s1"),
            ("codex", "t1"),
            ("flsh", "f1"),
            ("omp", "o1"),
            ("opencode", "ses_a"),
            ("opencode", "ses_b"),
            ("pi", "p1"),
        ]
    );
    // One copy of 1M input at $5, and the subagent's 0.2M.
    let claude = sessions["s1"];
    assert!((cost(claude) - 6.0).abs() < 1e-9, "{claude:?}");
    assert_eq!(claude.cwd, "/srv/project");
    assert_eq!(claude.since, 0);
    // The repeated count once, at $2 a million.
    let codex = sessions["t1"];
    assert!((cost(codex) - 2.0).abs() < 1e-9, "{codex:?}");
    assert_eq!(codex.cwd, "/srv/other");
    assert_eq!(codex.hours[0].model, "gpt-6.1-sol");
    assert_eq!(codex.hours[0].hour, 1_793_692_800);
    assert!((cost(sessions["p1"]) - 0.5).abs() < 1e-9);
    assert!((cost(sessions["o1"]) - 0.55).abs() < 1e-9);
    // 0.1 and 0.7 add up to a little less than the total of 0.8, and no turn is missing.
    let flsh = sessions["f1"];
    assert!((cost(flsh) - 0.8).abs() < 1e-9, "{flsh:?}");
    assert!(flsh.historical.is_empty(), "{flsh:?}");
    // However old.
    assert!((cost(sessions["ses_b"]) - 9.25).abs() < 1e-9);

    assert!(heard(&spend, &mut cursor).is_empty(), "nothing changed");

    append(
        &fixture.claude_main,
        &claude_line("s1", "m3", "2026-11-03T08:30:00.000Z", 1_000_000),
    );
    let reports = heard(&spend, &mut cursor);
    assert_eq!(reports.len(), 1);
    // The whole session, not just the new line: 1M + 0.2M + 1M at $5.
    assert!((cost(&reports[0]) - 11.0).abs() < 1e-9);

    // A restart keeps the record and what each caller heard of it.
    let again = fixture.spend();
    assert!(heard(&again, &mut cursor).is_empty());
    let mut other = cursor.clone().map(|mut cursor| {
        cursor.epoch = "another".into();
        cursor
    });
    let all = heard(&again, &mut other);
    assert_eq!(all.len(), 7, "another record's cursor starts over");
    append(
        &fixture.claude_main,
        &claude_line("s1", "m4", "2026-11-03T08:40:00.000Z", 1_000_000),
    );
    let reports = heard(&again, &mut cursor);
    assert_eq!(reports.len(), 1);
    assert!((cost(&reports[0]) - 16.0).abs() < 1e-9);
}

#[test]
fn every_session_is_kept_after_its_log_moves_or_is_deleted() {
    let fixture = fixture();
    let projects = fixture.roots.claude.clone().expect("a claude root");

    for n in 0..600 {
        let session = format!("many{n}");
        append(
            &projects.join(format!("-srv-many/{session}.jsonl")),
            &claude_line(&session, &session, "2026-11-03T08:10:00.000Z", 1_000_000),
        );
    }

    let spend = fixture.spend();
    assert!(spend.pass().expect("a pass").more, "a pass is bounded");
    let mut cursor = None;
    assert_eq!(heard(&spend, &mut cursor).len(), 607);

    fs::remove_file(projects.join("-srv-many/many0.jsonl")).expect("deleted");
    fs::create_dir_all(projects.join("-srv-moved")).expect("folders");
    fs::rename(
        projects.join("-srv-many/many1.jsonl"),
        projects.join("-srv-moved/many1.jsonl"),
    )
    .expect("moved");
    let again = fixture.spend();
    assert!(heard(&again, &mut cursor).is_empty());
    let all = heard(&again, &mut None);
    assert_eq!(all.len(), 607);
    let sessions = by_session(&all);

    for session in ["many0", "many1"] {
        let report = sessions[session];
        assert!((cost(report) - 5.0).abs() < 1e-9, "{report:?}");
    }
}

#[test]
fn a_session_refiled_in_another_folder_counts_once_and_there() {
    let fixture = fixture();
    let claude = fixture.roots.claude.clone().expect("a claude root");
    let pi = fixture.roots.pi.clone().expect("a pi root");
    let long = "/srv/project-with-a-longer-name";
    // More than the latest messages kept to tell copies.
    let lines: String = (0..2_000)
        .map(|n| {
            let message = format!("long{n}");
            claude_line("s8", &message, "2026-11-03T08:10:00.000Z", 1_000)
        })
        .collect();
    append(&claude.join("-srv-project/s8.jsonl"), &lines);
    let spend = fixture.spend();
    let before = heard(&spend, &mut None);
    let refile = |from: PathBuf, to: PathBuf| {
        let text = fs::read_to_string(&from).expect("a log");
        append(&to, &text.replace("/srv/project", long));
        fs::remove_file(from).expect("the old log goes");
    };
    refile(
        claude.join("-srv-project/s8.jsonl"),
        claude.join("-srv-project-with-a-longer-name/s8.jsonl"),
    );
    let name = "2026-11-03T08-00-00-000Z_p1.jsonl";
    refile(
        pi.join("--srv-project--").join(name),
        pi.join("--srv-project-with-a-longer-name--").join(name),
    );
    let after = heard(&spend, &mut None);

    for session in ["s8", "p1"] {
        let (before, after) = (by_session(&before)[session], by_session(&after)[session]);
        assert!((cost(before) - cost(after)).abs() < 1e-9, "{after:?}");
        assert_eq!(after.cwd, long);
    }
}

#[test]
fn a_session_that_comes_back_keeps_what_it_spent_here_before() {
    let fixture = fixture();
    let spend = fixture.spend();
    let path = fixture
        .roots
        .claude
        .clone()
        .expect("a claude root")
        .join("-work-app/s9.jsonl");
    let first = claude_line("s9", "m9", "2026-11-03T08:30:00.000Z", 1_000_000);
    append(&path, &first);
    let before = heard(&spend, &mut None);
    assert!(
        (cost(by_session(&before)["s9"]) - 5.0).abs() < 1e-9,
        "{before:?}"
    );
    // It ran elsewhere meanwhile and returns with that transcript: the
    // folder is written differently and a turn was added.
    let back = format!(
        "{}{}",
        first.replace("/srv/project", "/home/user/app"),
        claude_line("s9", "m10", "2026-11-03T08:40:00.000Z", 200_000)
    );
    fs::write(&path, back).expect("the transcript comes back");
    spend
        .mark_counted(Agent::Claude, &SessionId::from("s9"), &path)
        .expect("marked");
    let after = heard(&spend, &mut None);
    assert!(
        (cost(by_session(&after)["s9"]) - 5.0).abs() < 1e-9,
        "the hours it spent here stay, and the turn run elsewhere is not added: {after:?}"
    );
    append(
        &path,
        &claude_line("s9", "m11", "2026-11-03T08:50:00.000Z", 100_000),
    );
    let reports = heard(&spend, &mut None);
    assert!(
        (cost(by_session(&reports)["s9"]) - 5.5).abs() < 1e-9,
        "{reports:?}"
    );
}

#[test]
fn the_old_ledger_s_marks_survive_being_taken_in() {
    let fixture = fixture();
    // A session that moved here: its log is marked read, and nothing of it
    // was spent on this machine but an hour before it left.
    let path = fixture
        .roots
        .claude
        .clone()
        .expect("a claude root")
        .join("-work-app/s9.jsonl");
    let moved = claude_line("s9", "m9", "2026-11-03T08:30:00.000Z", 1_000_000);
    append(&path, &moved);
    let stamp = Stamp::of(&path).expect("a stamp");
    let part = |usd: f64| {
        serde_json::json!({"cwd": "/srv/project", "buckets": [[
            {"hour": 1_793_692_800_u64, "model": "claude-opus-5", "billing": "metered"},
            {"tokens": {"input": 1, "output": 0, "cache_read": 0, "cache_write": 0,
                "cache_write_long": 0}, "cost_usd": usd, "unpriced": 0},
        ]]})
    };
    // Read before its model had a price.
    let unpriced = serde_json::json!([
        {"hour": 1_793_692_800_u64, "model": "claude-opus-5-6", "billing": "metered"},
        {"tokens": {"input": 500_000, "output": 0, "cache_read": 0, "cache_write": 0,
            "cache_write_long": 0}, "cost_usd": 0.0, "unpriced": 500_000},
    ]);
    let mut here = part(1.0);
    here["buckets"]
        .as_array_mut()
        .expect("buckets")
        .push(unpriced);
    let old = serde_json::json!({
        "version": 1,
        "logs": {path.to_str().expect("text"): {
            "agent": "claude", "stamp": stamp, "read": stamp.len, "session": "s9",
            "cwd": null, "model": null, "total": null, "recent": [],
            "parts": {"s9": here},
        }},
        "databases": {"/gone/conversation.db": {
            "agent": "agy", "stamp": stamp, "parts": {}, "skipped": 3,
            "earlier": {"g1": part(2.0)},
        }},
    });
    append(&fixture.old_ledger, &old.to_string());
    let spend = fixture.spend();
    let reports = heard(&spend, &mut None);
    assert!((cost(by_session(&reports)["s9"]) - 3.0).abs() < 1e-9);
    assert!((cost(by_session(&reports)["g1"]) - 2.0).abs() < 1e-9);

    append(
        &path,
        &claude_line("s9", "m10", "2026-11-03T08:40:00.000Z", 200_000),
    );
    let reports = heard(&spend, &mut None);
    assert!((cost(by_session(&reports)["s9"]) - 4.0).abs() < 1e-9);
}

#[test]
fn a_grok_session_counts_once_as_it_is_refiled_and_comes_back() {
    let fixture = fixture();
    let root = fixture.roots.grok.clone().expect("a grok root");
    let write = |group: &str, id: &str, kind: &str, turns: &[(&str, i64)]| {
        let folder = root.join(group).join(id);
        fs::create_dir_all(&folder).expect("folders");
        let summary = format!(
            "{{\"info\":{{\"id\":\"{id}\",\"cwd\":\"/srv/{group}\"}},\"session_kind\":{kind}}}"
        );
        fs::write(folder.join("summary.json"), summary).expect("a summary");
        let turns: Vec<String> = turns
            .iter()
            .map(|(at, ticks)| {
                format!(
                    "{{\"endedAt\":\"{at}\",\"modelUsage\":{{\"grok-4.6\":{{\"inputTokens\":100,\"cachedReadTokens\":60,\"outputTokens\":5,\"costUsdTicks\":{ticks}}}}}}}"
                )
            })
            .collect();
        let usage = format!("{{\"turns\":[{}]}}", turns.join(","));
        fs::write(folder.join("usage.json"), usage).expect("a usage record");
        folder
    };
    let first = ("2026-11-03T08:10:00Z", 20_000_000_000);
    let folder = write("project", "g1", "null", &[first]);
    // The session that started it counts what this one spent.
    write("project", "g2", "\"subagent_fork\"", &[first]);
    let spend = fixture.spend();
    let before = heard(&spend, &mut None);
    assert!(
        (cost(by_session(&before)["g1"]) - 2.0).abs() < 1e-9,
        "{before:?}"
    );
    assert!(!by_session(&before).contains_key(&SessionId::from("g2")));

    // Refiled under another folder.
    let moved = root.join("other/g1");
    fs::create_dir_all(root.join("other")).expect("folders");
    fs::rename(folder, &moved).expect("the session moves");
    let after = heard(&spend, &mut None);
    assert!(
        after
            .iter()
            .filter(|report| report.session.as_ref() == "g1")
            .all(|report| (cost(report) - 2.0).abs() < 1e-9),
        "{after:?}"
    );

    // It comes back from another machine with no usage record, then runs on.
    fs::remove_file(moved.join("usage.json")).expect("no usage record");
    let updates = moved.join("updates.jsonl");
    fs::write(&updates, "").expect("a transcript");
    spend
        .mark_counted(Agent::Grok, &SessionId::from("g1"), &updates)
        .expect("marked");
    write(
        "other",
        "g1",
        "null",
        &[("2026-11-03T09:10:00Z", 5_000_000_000)],
    );
    let reports = heard(&spend, &mut None);
    assert!(
        (cost(by_session(&reports)["g1"]) - 2.5).abs() < 1e-9,
        "{reports:?}"
    );
}
