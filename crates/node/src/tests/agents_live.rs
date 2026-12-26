use super::content::{replayed, thought_line};
use super::limits::*;
use super::*;
use crate::agents::{compaction::COMPACTED_ENTRY, image_files};
use crate::logs::picture::Picture;
use crate::logs::subagent::{Run, RunStep};
use crate::text::cut;
use agent_client_protocol::v1::schema::{SessionUpdate, ToolCallStatus};
use base64::{Engine, engine::general_purpose::STANDARD};
use beep_proto::node::agent::{EntryKind, Status};
use beep_proto::watched;
use beep_proto::{AgentContext, image_key};
use serde_json::Value;
use serde_json::json;
use std::path::Path;
use std::time::Duration;

fn update(value: Value) -> SessionUpdate {
    serde_json::from_value(value).expect("a valid update")
}

fn live_titled(title: &str) -> Live {
    Live::new(
        SessionInfo {
            id: "a3f9c1".into(),
            agent: "claude".into(),
            cwd: "/srv/project".into(),
            title: Some(title.into()),
            ..SessionInfo::default()
        },
        Arc::default(),
        Arc::default(),
    )
}

fn live() -> Live {
    Live::new(
        SessionInfo {
            id: "a3f9c1".into(),
            agent: "claude".into(),
            cwd: "/srv/project".into(),
            ..SessionInfo::default()
        },
        Arc::default(),
        Arc::default(),
    )
}

fn live_agent(agent: &str) -> Live {
    Live::new(
        SessionInfo {
            id: "a3f9c1".into(),
            agent: agent.into(),
            cwd: "/srv/project".into(),
            ..SessionInfo::default()
        },
        Arc::default(),
        Arc::default(),
    )
}

fn thought(text: &str) -> SessionUpdate {
    update(json!({"sessionUpdate": "agent_thought_chunk",
        "content": {"type": "text", "text": text}}))
}

fn said(text: &str) -> SessionUpdate {
    update(json!({"sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": text}}))
}

#[test]
fn a_thought_is_an_entry_that_says_how_long_it_took() {
    let mut live = live();
    live.prompted("fix it");
    let start = Instant::now();
    live.apply_at(&thought("**Reading**\n\nThe test "), start);
    live.apply_at(&thought("expects the old text."), start);
    // Usage in the middle does not split it.
    live.apply_at(
        &update(json!({"sessionUpdate": "usage_update", "used": 10, "size": 100})),
        start + Duration::from_secs(3),
    );
    live.apply_at(&thought(" More."), start + Duration::from_secs(5));
    let (entries, _) = live.transcript(10);
    assert_eq!(entries[1].kind, EntryKind::Thought);
    assert_eq!(entries[1].ms, None, "not over yet");
    live.apply_at(&said("Fixed."), start + Duration::from_millis(12_400));
    live.apply_at(&thought("Now the docs.\n"), start + Duration::from_secs(13));
    live.end_thought(start + Duration::from_secs(15));
    let (entries, _) = live.transcript(10);
    let kinds: Vec<_> = entries.iter().map(|entry| entry.kind).collect();
    assert_eq!(
        kinds,
        [
            EntryKind::User,
            EntryKind::Thought,
            EntryKind::Agent,
            EntryKind::Thought
        ]
    );
    assert_eq!(
        entries[1].text,
        "**Reading**\n\nThe test expects the old text. More."
    );
    assert_eq!(entries[1].ms, Some(12_400));
    assert_eq!(entries[2].text, "Fixed.");
    assert_eq!(entries[3].text, "Now the docs.");
    // It started when the text before it arrived.
    assert_eq!(entries[3].ms, Some(2_600));
}

#[test]
fn a_flsh_notice_is_its_own_line_between_thoughts() {
    let mut live = live();
    live.prompted("fix it");
    let start = Instant::now();
    live.apply_at(&thought("Looking."), start);
    let retry = "LLM provider stream error (502): Network connection lost. Retrying in 2s (1/10).";
    live.apply_at(
        &update(json!({"sessionUpdate": "agent_thought_chunk",
            "content": {"type": "text", "text": retry},
            "_meta": {FLSH_NOTICE: true}})),
        start + Duration::from_secs(300),
    );
    assert_eq!(live.info.state.summary, retry);
    live.apply_at(&thought("Again."), start + Duration::from_secs(302));
    live.end_thought(start + Duration::from_secs(303));
    let (entries, _) = live.transcript(10);
    let kinds: Vec<_> = entries.iter().map(|entry| entry.kind).collect();
    assert_eq!(
        kinds,
        [
            EntryKind::User,
            EntryKind::Thought,
            EntryKind::Other,
            EntryKind::Thought
        ]
    );
    assert_eq!(entries[1].text, "Looking.");
    assert_eq!(entries[1].ms, Some(300_000), "ended by the notice");
    assert_eq!(entries[2].text, retry);
    assert_eq!(entries[3].text, "Again.");
    assert_eq!(entries[3].ms, Some(3_000), "timed from the notice");
}

#[test]
fn real_agents_thought_chunks_join_into_one_entry() {
    let mut live = live();
    live.prompted("is 391 prime?");
    let start = Instant::now();
    // Codex sends a summary's parts with a blank line before each.
    for chunk in ["\n\n", "**Computing 17 × 23**", "\n\n", "**Checking**"] {
        live.apply_at(&thought(chunk), start);
    }

    live.apply_at(&said("Not prime."), start + Duration::from_secs(2));
    // Claude Code's summarized thinking arrives cut mid-word.
    for chunk in ["I'm checking wh", "ether 391 is pr", "ime by factoring it."] {
        live.apply_at(&thought(chunk), start + Duration::from_secs(3));
    }

    live.apply_at(
        &update(json!({"sessionUpdate": "tool_call", "toolCallId": "t1",
            "title": "Read notes.md", "kind": "read", "status": "pending"})),
        start + Duration::from_secs(4),
    );
    let (entries, _) = live.transcript(10);
    let shown: Vec<_> = entries
        .iter()
        .map(|entry| (entry.kind, entry.text.as_str(), entry.ms))
        .collect();
    assert_eq!(
        shown[..4],
        [
            (EntryKind::User, "is 391 prime?", None),
            (
                EntryKind::Thought,
                "**Computing 17 × 23**\n\n**Checking**",
                Some(2000)
            ),
            (EntryKind::Agent, "Not prime.", None),
            (
                EntryKind::Thought,
                "I'm checking whether 391 is prime by factoring it.",
                Some(2000)
            ),
        ]
    );
}

#[test]
fn a_loaded_session_replays_its_prompts_and_answers() {
    let mut live = live();
    let chunk = |kind: &str, text: &str| {
        update(json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}}))
    };
    live.apply(&chunk("user_message_chunk", "Fix the "));
    live.apply(&chunk("user_message_chunk", "build"));
    live.apply(&chunk("agent_message_chunk", "Fixed."));
    let (entries, _) = live.transcript(10);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].kind, EntryKind::User);
    assert_eq!(entries[0].text, "Fix the build");
    assert_eq!(entries[1].text, "Fixed.");
    // Once running, prompts come from `prompted`, not the agent's echo.
    live.prompted("again");
    live.apply(&chunk("user_message_chunk", "again"));
    assert_eq!(live.transcript(10).0.len(), 3);
}

#[test]
fn interruption_replay_stays_apart_from_the_next_user_prompt() {
    let chunk = |kind: &str, text: &str| {
        update(json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}}))
    };
    for notice in [
        "[Request interrupted by user]",
        "[Request interrupted by user for tool use]",
    ] {
        for joined in [false, true] {
            let mut live = live_titled("A conversation");
            live.info.state.status = Status::Starting;
            if joined {
                live.apply(&chunk(
                    "user_message_chunk",
                    &format!("{notice}Use the other machine"),
                ));
            } else {
                live.apply(&chunk("user_message_chunk", notice));
                live.apply(&chunk("user_message_chunk", "Use the other machine"));
            }
            let (entries, _) = live.transcript(10);
            assert_eq!(entries.len(), 2);
            assert_eq!(entries[0].kind, EntryKind::Other);
            assert_eq!(entries[0].text, "Interrupted");
            assert_eq!(entries[1].kind, EntryKind::User);
            assert_eq!(entries[1].text, "Use the other machine");
        }
    }
}

#[test]
fn replayed_image_chunks_stay_apart_from_the_text_around_them() {
    let mut live = live();
    let png = b"\x89PNG\r\n\x1a\nshot";
    let data = STANDARD.encode(png);
    for text in [
        "Look at this".to_owned(),
        format!("[@image](data:image/png;base64,{data})"),
        "and this too".to_owned(),
    ] {
        live.apply(&update(json!({"sessionUpdate": "user_message_chunk",
            "content": {"type": "text", "text": text}})));
    }
    live.apply(&update(json!({"sessionUpdate": "user_message_chunk",
        "content": {"type": "image", "mimeType": "image/png", "data": data}})));
    live.apply(&update(json!({"sessionUpdate": "user_message_chunk",
        "content": {"type": "text", "text": "More detail"}})));
    let line = format!("[image: image-{}]", image_key(png));
    assert_eq!(
        live.transcript(10).0[0].text,
        format!("Look at this\n{line}\nand this too\n{line}\nMore detail")
    );
    assert_eq!(live.picture(&image_key(png)).unwrap().data, png);
    let mut found = Vec::new();
    assert_eq!(
        replayed("a [link](https://x.dev) stays", &mut found),
        "a [link](https://x.dev) stays"
    );
    assert!(found.is_empty());
}

#[test]
fn tool_records_are_released_with_discarded_entries_once_the_turn_ends() {
    let mut live = live();
    live.prompted("keep working");
    live.info.state.status = Status::Idle;

    for n in 0..TAIL_ENTRIES + 128 {
        let id = format!("t{n}");
        live.apply(&update(json!({
            "sessionUpdate": "tool_call", "toolCallId": id,
            "title": "Read a file", "status": "completed",
            "content": [{"type": "content", "content": {"type": "text", "text": "file contents"}}]
        })));
        live.codex_threads
            .insert(format!("thread{n}"), ToolCallId::new(id));
    }

    assert_eq!(live.transcript.len(), TAIL_ENTRIES);
    assert!(live.tools.len() <= TAIL_ENTRIES);
    assert!(live.codex_threads.len() <= TAIL_ENTRIES);
    assert!(!live.tools.contains_key(&ToolCallId::new("t0")));

    let last = format!("t{}", TAIL_ENTRIES + 127);
    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": last,
        "content": [{"type": "content", "content": {"type": "text", "text": "still updates"}}]
    })));
    assert!(live.transcript(1).0[0].text.contains("still updates"));
}

#[test]
fn the_tail_stays_within_its_bytes_and_a_running_call_outlives_its_entry() {
    let mut live = live();
    live.prompted("keep working");
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "slow", "title": "Run the build",
        "status": "in_progress"
    })));

    for _ in 0..(TAIL_BYTES / MAX_ENTRY) + 4 {
        live.push(EntryKind::Other, &"x".repeat(MAX_ENTRY));
    }

    let (entries, earlier) = live.transcript(TAIL_ENTRIES);
    let bytes: usize = entries.iter().map(|entry| entry.text.len()).sum();
    assert!(bytes <= TAIL_BYTES, "{bytes} bytes kept");
    assert!(earlier > 0);
    assert!(live.tools.contains_key(&ToolCallId::new("slow")));
}

#[test]
fn an_ended_session_frees_its_state_and_its_transcript_when_the_agent_keeps_it() {
    let mut live = live();
    live.agent_session = Some("native".into());
    live.prompted("hello");
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "t", "title": "Read a file",
        "status": "completed"
    })));

    live.release(false);
    assert!(live.tools.is_empty());
    assert_eq!(live.transcript(10).0.len(), 2);

    live.release(true);
    let (entries, earlier) = live.transcript(10);
    assert!(entries.is_empty());
    assert_eq!(earlier, 2);
}

#[test]
fn a_recovered_codex_card_is_not_made_again_after_its_entry_leaves_the_tail() {
    let mut live = live();
    live.prompted("check the code");
    let run = Run {
        session: Some("subagent:codex:child-1".into()),
        working: false,
        task: Some("check_code".into()),
        ..Default::default()
    };
    live.info.state.status = Status::Idle;
    assert!(live.recover_codex_children(std::slice::from_ref(&run)));

    for n in 0..TAIL_ENTRIES + 5 {
        live.push(EntryKind::Other, &format!("note {n}"));
    }

    assert!(live.codex_children(0).is_empty(), "the call was pruned");
    assert!(!live.recover_codex_children(std::slice::from_ref(&run)));
}

#[test]
fn a_running_turn_keeps_its_tools_cut_down_and_its_linked_images() {
    let mut live = live();
    live.prompted("plot it");
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "plot", "title": "python plot.py",
        "kind": "execute", "status": "completed",
        "rawInput": {"command": "python plot.py"},
        "content": [{"type": "content", "content": {"type": "text", "text": format!("saved plot.png\n{}", "x".repeat(5000))}}]
    })));
    live.apply(&said("The chart is chart.png"));

    for n in 0..TAIL_ENTRIES + 5 {
        live.push(EntryKind::Other, &format!("note {n}"));
    }

    let kept = &live.tools[&ToolCallId::new("plot")];
    assert_eq!(kept.output, "plot.png");
    assert!(kept.details.input.is_none());
    assert!(live.turn_links.iter().any(|link| link == "chart.png"));

    live.info.state.status = Status::Idle;
    live.push(EntryKind::Other, "after");
    assert!(!live.tools.contains_key(&ToolCallId::new("plot")));
}

#[test]
fn an_agent_without_a_file_to_read_keeps_a_longer_tail() {
    let mut live = Live::new(
        SessionInfo {
            id: "a3f9c1".into(),
            agent: "opencode".into(),
            cwd: "/srv/project".into(),
            ..SessionInfo::default()
        },
        Arc::default(),
        Arc::default(),
    );

    for n in 0..TAIL_ENTRIES * 2 {
        live.push(EntryKind::Other, &format!("note {n}"));
    }

    assert_eq!(live.transcript(KEPT_ENTRIES).0.len(), TAIL_ENTRIES * 2);
}

#[test]
fn a_tail_that_cannot_be_lined_up_with_its_file_is_kept_longer() {
    let mut live = live();
    assert!(live.keep_longer());
    assert!(!live.keep_longer(), "said once");

    for n in 0..TAIL_ENTRIES * 2 {
        live.push(EntryKind::Other, &format!("note {n}"));
    }

    assert_eq!(live.transcript(KEPT_ENTRIES).0.len(), TAIL_ENTRIES * 2);
}

#[test]
fn a_tool_result_image_shows_on_its_tool_and_goes_to_the_server() {
    let mut live = live();
    live.prompted("take a screenshot");
    let png = b"\x89PNG\r\n\x1a\nscreen".to_vec();
    live.apply(&update(json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "t1",
        "title": "Screenshot",
        "kind": "other",
        "status": "completed",
        "content": [
            {"type": "content", "content": {"type": "text", "text": "taken"}},
            {"type": "content", "content": {"type": "image", "mimeType": "image/png",
                "data": STANDARD.encode(&png)}}
        ]
    })));
    let line = format!("[image: image-{}]", image_key(&png));
    let (entries, _) = live.transcript(2);
    assert_eq!(
        entries[0].text,
        format!("Screenshot [completed]\ntaken\n{line}")
    );
    assert_eq!(entries[1].kind, EntryKind::Agent);
    assert_eq!(
        entries[1].text,
        format!("{line}\n"),
        "shown with the tools folded"
    );
    assert!(live.picture(&image_key(&png)).is_some());
}

#[test]
fn a_turn_the_agent_starts_on_its_own_is_a_new_message() {
    let mut live = live();
    let chunk = |id: &str, text: &str| {
        update(
            json!({"sessionUpdate": "agent_message_chunk", "messageId": id,
            "content": {"type": "text", "text": text}}),
        )
    };
    live.prompted("watch it");
    live.apply(&chunk("msg_1", "Still "));
    live.apply(&chunk("msg_1", "running."));
    // A background task woke the agent: no prompt, a new message.
    live.apply(&chunk("msg_2", "Done."));

    let (entries, _) = live.transcript(10);
    let said: Vec<&str> = entries.iter().map(|entry| entry.text.as_str()).collect();
    assert_eq!(said, ["watch it", "Still running.", "Done."]);
}

#[test]
fn a_turn_names_the_image_files_it_mentioned_and_wrote() {
    let mut live = live();
    live.apply(&update(json!({"sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": "Earlier: old.png"}})));
    live.prompted("plot it");
    live.apply(&update(json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "w1",
        "title": "Write plots/b.svg",
        "kind": "edit",
        "status": "completed",
        "locations": [{"path": "/srv/project/plots/b.svg"}]
    })));
    live.apply(&update(json!({"sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": "Saved `plots/a.png` and plots/b.svg."}})));
    let files = live.turn_files().expect("files named");
    assert_eq!(files.cwd, Path::new("/srv/project"));
    assert_eq!(
        files.paths,
        [
            PathBuf::from("/srv/project/plots/a.png"),
            PathBuf::from("/srv/project/plots/b.svg")
        ]
    );
    assert_eq!(files.entry, Some(3));
    let png = b"\x89PNG\r\n\x1a\nplot".to_vec();
    let picture = Picture {
        mime: "image/png".into(),
        data: png.clone(),
    };
    live.show_files(files.entry, vec![picture.clone(), picture]);
    let line = format!("[image: image-{}]", image_key(&png));
    let (entries, _) = live.transcript(1);
    assert_eq!(
        entries[0].text,
        format!("Saved `plots/a.png` and plots/b.svg.\n{line}"),
        "once"
    );
    live.prompted("nothing");
    assert_eq!(live.turn_files(), None);
}

/// A Read tool call of `path`, as Claude Code's ACP adapter sends it.
fn read_call(id: &str, path: &str) -> SessionUpdate {
    update(json!({
        "sessionUpdate": "tool_call",
        "toolCallId": id,
        "title": format!("Read {path}"),
        "kind": "read",
        "status": "pending",
        "locations": [{"path": path, "line": 1}],
        "rawInput": {"file_path": path}
    }))
}

/// Its result: `png` as an image block, or plain text without one.
fn read_done(id: &str, png: Option<&[u8]>) -> SessionUpdate {
    let content = match png {
        Some(png) => json!({"type": "image", "mimeType": "image/png",
            "data": STANDARD.encode(png)}),
        None => json!({"type": "text", "text": "(binary)"}),
    };
    update(json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": id,
        "status": "completed",
        "content": [{"type": "content", "content": content}]
    }))
}

fn agent_lines(live: &Live) -> Vec<String> {
    live.transcript(TAIL_ENTRIES)
        .0
        .into_iter()
        .filter(|entry| entry.kind == EntryKind::Agent)
        .map(|entry| entry.text)
        .collect()
}

#[test]
fn an_image_file_a_read_named_shows_when_inside_the_folder() {
    let root = std::env::temp_dir().join(format!("beep-live-reads-{}", std::process::id()));
    let cwd = root.join("project");
    std::fs::create_dir_all(cwd.join("sketches")).unwrap();
    let png = b"\x89PNG\r\n\x1a\nlineup".to_vec();
    std::fs::write(cwd.join("sketches/lineup.png"), &png).unwrap();
    std::fs::write(root.join("outside.png"), b"\x89PNG\r\n\x1a\nout").unwrap();
    let mut live = Live::new(
        SessionInfo {
            id: "b7e2d0".into(),
            cwd: cwd.display().to_string(),
            ..SessionInfo::default()
        },
        Arc::default(),
        Arc::default(),
    );
    live.prompted("look at them");
    let inside = cwd.join("sketches/lineup.png").display().to_string();
    let outside = root.join("outside.png").display().to_string();
    live.apply(&read_call("r1", &inside));
    live.apply(&read_done("r1", None));
    live.apply(&read_call("r2", &outside));
    live.apply(&read_done("r2", None));
    // Still running: its file is not read.
    live.apply(&read_call("r3", "notes.png"));
    live.apply(&update(json!({"sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": "Looked."}})));
    let files = live.turn_files().expect("files named");
    let pictures = image_files::read(&files.cwd, &files.paths);
    assert_eq!(pictures.len(), 1, "only the one inside the folder");
    assert_eq!(pictures[0].data, png);
    live.show_files(files.entry, pictures);
    let line = format!("[image: image-{}]", image_key(&png));
    assert_eq!(agent_lines(&live), [format!("Looked.\n{line}")]);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_turn_shows_each_tool_image_once_and_a_bounded_few() {
    let mut live = live();
    live.prompted("look twice");
    let png = b"\x89PNG\r\n\x1a\nsame".to_vec();
    live.apply(&read_call("r1", "/srv/project/a.png"));
    live.apply(&read_done("r1", Some(&png)));
    live.apply(&read_call("r2", "/srv/project/b.png"));
    live.apply(&read_done("r2", Some(&png)));
    let line = format!("[image: image-{}]", image_key(&png));
    assert_eq!(agent_lines(&live), [format!("{line}\n")]);
    // Nor again once the turn's files are read.
    let picture = Picture {
        mime: "image/png".into(),
        data: png.clone(),
    };
    live.show_files(None, vec![picture]);
    assert_eq!(agent_lines(&live).len(), 1);
    // The next turn may show as many as the cap.
    live.prompted("look at many");

    for n in 0..image_files::MAX_PER_TURN + 2 {
        let mut png = png.clone();
        png.push(u8::try_from(n).expect("a few"));
        let id = format!("m{n}");
        live.apply(&read_call(&id, &format!("/srv/project/{n}.png")));
        live.apply(&read_done(&id, Some(&png)));
    }

    assert_eq!(agent_lines(&live).len(), 1 + image_files::MAX_PER_TURN);
}

#[tokio::test]
async fn a_running_cost_is_counted_per_turn() {
    let usage = Arc::new(UsageHub::default());
    let turns = usage.turns.follow(iroh::SecretKey::generate().public());
    let mut live = Live::new(
        SessionInfo {
            id: "a3f9c1".into(),
            agent: "opencode".into(),
            cwd: "/srv/project".into(),
            ..SessionInfo::default()
        },
        Arc::default(),
        usage.clone(),
    );
    let cost = |amount: f64| {
        update(
            json!({"sessionUpdate": "usage_update", "used": 9, "size": 10,
            "cost": {"amount": amount, "currency": "USD"}}),
        )
    };
    live.apply(&cost(0.5));
    live.apply(&cost(1.25));
    assert_eq!(live.info.cost_usd, Some(1.25));
    live.spent(TurnTokens {
        total: 900,
        models: Vec::new(),
    });
    let first = next_turn(&turns).await;
    assert_eq!(first.cost_usd, Some(1.25));
    assert_eq!((first.tokens, first.agent.as_ref()), (900, "opencode"));
    live.apply(&cost(1.5));
    live.spent(TurnTokens::default());
    assert_eq!(next_turn(&turns).await.cost_usd, Some(0.25));
    // A turn that spent nothing is not counted.
    live.spent(TurnTokens::default());
    live.spent(TurnTokens {
        total: 5,
        models: Vec::new(),
    });
    let last = next_turn(&turns).await;
    assert_eq!((last.tokens, last.cost_usd), (5, None));
    assert_eq!((live.info.tokens, live.info.cost_usd), (905, Some(1.5)));
}

#[test]
fn usage_commands_and_compactions_are_kept() {
    let mut live = live();
    assert!(!live.apply(&update(
        json!({"sessionUpdate": "usage_update", "used": 900, "size": 1000})
    )));
    assert_eq!(
        live.info.context,
        Some(AgentContext {
            used: 900,
            size: 1000
        })
    );
    live.apply(&update(
        json!({"sessionUpdate": "available_commands_update",
        "availableCommands": [{"name": "compact", "description": "Compact"}]}),
    ));
    assert_eq!(live.commands.len(), 1);
    assert_eq!(live.commands[0].name, "compact");
    assert_eq!(live.commands[0].description, "Compact");
    let compaction = |status: &str| {
        update(
            json!({"sessionUpdate": "compaction_update", "compactionId": "c1", "status": status}),
        )
    };
    assert!(live.apply(&compaction("in_progress")));
    live.apply(&compaction("completed"));
    live.apply(&compaction("completed"));
    let (entries, _) = live.transcript(10);
    assert_eq!(entries.len(), 1, "shown once");
    assert_eq!(entries[0].kind, EntryKind::Compacted);
    assert_eq!(entries[0].text, COMPACTED_ENTRY);
    assert_eq!(live.info.context, None, "the usage before no longer holds");
    assert!(live.take_compacted());
    assert!(!live.take_compacted());
}

#[test]
fn cutting_keeps_characters_whole() {
    assert_eq!(cut("héllo", 2), "h");
    assert_eq!(cut("hi", 10), "hi");
}

#[test]
fn a_thought_shows_its_heading_or_first_whole_sentence() {
    assert_eq!(
        thought_line("**Planning the fix**\n\nI will"),
        Some("Planning the fix".into())
    );
    assert_eq!(
        thought_line("**Reading**\n\nok. **Running the tests** now"),
        Some("Running the tests".into())
    );
    assert_eq!(
        thought_line("Let me check `src/main.rs`. Then"),
        Some("Let me check src/main.rs.".into())
    );
    assert_eq!(thought_line("Looking at e.g"), None, "not whole yet");
    assert_eq!(thought_line("**Half"), None);
    assert_eq!(
        thought_line("First line\nsecond"),
        Some("First line".into())
    );
}

#[test]
fn a_subagents_calls_go_on_the_call_that_started_it() {
    let mut live = live();
    live.prompted("look around");
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "task", "title": "Explore the code",
        "status": "in_progress", "_meta": {"claudeCode": {"toolName": "Agent"}}
    })));
    let inner = |id: &str, title: &str| {
        update(json!({
            "sessionUpdate": "tool_call", "toolCallId": id, "title": title, "status": "in_progress",
            "_meta": {"claudeCode": {"toolName": "Read", "parentToolUseId": "task"}}
        }))
    };
    live.apply(&inner("r1", "Read src/main.rs"));
    live.apply(&inner("r2", "grep -n todo"));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "r1", "status": "completed",
        "_meta": {"claudeCode": {"parentToolUseId": "task"}}
    })));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "task", "status": "completed",
        "content": [{"type": "content", "content": {"type": "text", "text": "Found it"}}]
    })));
    let (entries, _) = live.transcript(10);
    assert_eq!(
        entries.len(),
        2,
        "the subagent's calls are not entries of their own"
    );
    assert_eq!(
        entries[1].text,
        "Explore the code [completed]\n[steps] 2\n[step completed] Read src/main.rs\n[step in_progress] grep -n todo\nFound it"
    );
}

#[test]
fn a_subagents_steps_keep_a_title_and_a_status_and_the_last_few() {
    let mut live = live();
    live.prompted("look around");
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "task", "title": "Explore the code",
        "status": "in_progress", "_meta": {"claudeCode": {"toolName": "Agent"}}
    })));

    for n in 0..MAX_STEPS + 5 {
        live.apply(&update(json!({
            "sessionUpdate": "tool_call", "toolCallId": format!("r{n}"),
            "title": format!("Read file {n}"), "status": "completed",
            "rawInput": {"file_path": "/srv/project/big"},
            "content": [{"type": "content", "content": {"type": "text", "text": "file contents"}}],
            "_meta": {"claudeCode": {"toolName": "Read", "parentToolUseId": "task"}}
        })));
    }

    let kept = &live.tools[&ToolCallId::new(format!("r{}", MAX_STEPS + 4))];
    assert_eq!(kept.title, format!("Read file {}", MAX_STEPS + 4));
    assert!(kept.output.is_empty());
    assert!(kept.details.input.is_none());
    assert_eq!(live.tools.len(), MAX_STEPS + 1);
    assert!(!live.tools.contains_key(&ToolCallId::new("r0")));

    let (entries, _) = live.transcript(10);
    assert!(entries[1].text.starts_with(&format!(
        "Explore the code [in_progress]\n[steps] {}\n",
        MAX_STEPS + 5
    )));
}

/// A background subagent keeps calling tools while the agent writes; its
/// calls add no entry, so the message stays one entry.
#[test]
fn a_subagents_call_does_not_split_the_message_being_written() {
    let mut live = live();
    live.prompted("look around");
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "task", "title": "Explore the code",
        "status": "in_progress", "_meta": {"claudeCode": {"toolName": "Agent"}}
    })));
    live.apply(&said("**Renderers,\n"));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "r1", "title": "Read src/main.rs",
        "status": "in_progress",
        "_meta": {"claudeCode": {"toolName": "Read", "parentToolUseId": "task"}}
    })));
    live.apply(&said("not arbitrary elements**"));
    let (entries, _) = live.transcript(10);
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[2].text, "**Renderers,\nnot arbitrary elements**");
}

/// Claude Code stamps no parent on the calls after an inline skill, only on
/// those of a skill that forks (`context: fork`), which runs as a subagent
/// and is titled as one.
#[test]
fn only_a_forked_skill_takes_the_calls_after_it() {
    let skill = |id: &str| {
        update(json!({
            "sessionUpdate": "tool_call", "toolCallId": id, "title": "Load skill: demo",
            "kind": "other", "status": "in_progress", "rawInput": {"skill": "demo"},
            "_meta": {"claudeCode": {"toolName": "Skill"}}
        }))
    };
    let bash = |parent: Option<&str>| {
        let mut meta = json!({"toolName": "Bash"});
        if let Some(parent) = parent {
            meta["parentToolUseId"] = json!(parent);
        }
        update(json!({
            "sessionUpdate": "tool_call", "toolCallId": "bash", "title": "echo step",
            "kind": "execute", "status": "in_progress", "_meta": {"claudeCode": meta}
        }))
    };

    let mut inline = live();
    inline.prompted("run the demo");
    inline.apply(&skill("load"));
    inline.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "load", "status": "completed"
    })));
    inline.apply(&bash(None));
    let (entries, _) = inline.transcript(10);
    assert_eq!(entries.len(), 3, "the next call is a step of the turn");
    assert_eq!(entries[1].text, "Load skill: demo [completed]");

    let mut forked = live();
    forked.prompted("run the demo");
    forked.apply(&skill("fork"));
    forked.apply(&bash(Some("fork")));
    let (entries, _) = forked.transcript(10);
    assert_eq!(entries.len(), 2, "the fork's call is its step");
    assert_eq!(
        entries[1].text,
        "Skill: demo (subagent) [in_progress]\n[steps] 1\n[step in_progress] echo step"
    );

    let mut background = live();
    background.prompted("run the demo");
    background.apply(&skill("bg"));
    background.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "bg", "status": "completed",
        "content": [{"type": "content", "content": {"type": "text",
            "text": "Skill \"demo\" launched (forked execution, running in the background)"}}]
    })));
    let (entries, _) = background.transcript(10);
    assert!(
        entries[1]
            .text
            .starts_with("Skill: demo (subagent) [completed]"),
        "{}",
        entries[1].text
    );
}

#[test]
fn a_codex_subagent_shows_on_its_spawn_and_takes_its_rollouts_steps() {
    let mut live = live();
    live.prompted("spawn a subagent that sleeps");
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "spawn", "title": "spawnAgent",
        "kind": "other", "status": "in_progress",
        "rawInput": {"prompt": "Sleep for 60 seconds", "senderThreadId": "root",
            "receiverThreadIds": [], "agentsStates": {}}
    })));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "spawn", "title": "spawnAgent",
        "status": "completed",
        "rawInput": {"prompt": "Sleep for 60 seconds", "senderThreadId": "root",
            "receiverThreadIds": ["t1"], "agentsStates": {"t1": {"status": "running"}}}
    })));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "act1", "title": "Start subagent sleep_test",
        "kind": "other", "status": "in_progress",
        "rawInput": {"agentThreadId": "t1", "agentPath": "/root/sleep_test",
            "activityKind": "started"}
    })));
    let (entries, _) = live.transcript(10);
    assert_eq!(entries.len(), 2, "the activity is not an entry of its own");
    assert_eq!(entries[1].text, "sleep_test [in_progress]\n[steps] 0");
    let children = live.codex_children(0);
    assert_eq!(children.len(), 1);
    assert_eq!(children[0].threads, ["t1"]);

    let run = Run {
        session: None,
        steps: vec![RunStep {
            title: "sleep".into(),
            done: true,
        }],
        count: 1,
        result: Some("Slept for a minute.".into()),
        working: false,
        name: Some("Kepler".into()),
        model: Some("child-model".into()),
        task: Some("sleep_test".into()),
    };
    let (at, text) = live.with_run(&children[0].call, &run).expect("its entry");
    assert_eq!(at, 1);
    assert_eq!(
        text,
        "sleep_test [completed]\n[steps] 1\n[step completed] sleep\n[agent] Kepler\n[model] child-model\nSlept for a minute."
    );

    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "act2", "title": "Complete subagent sleep_test",
        "kind": "other", "status": "completed",
        "rawInput": {"agentThreadId": "t1", "agentPath": "/root/sleep_test",
            "activityKind": "completed"}
    })));
    assert_eq!(
        live.transcript(10).0[1].text,
        "sleep_test [completed]\n[steps] 0"
    );
}

#[test]
fn a_codex_subagent_woken_past_a_full_tail_still_ends() {
    let mut live = live_agent("codex");
    let activity = |id: &str, kind: &str| {
        update(json!({
            "sessionUpdate": "tool_call", "toolCallId": id, "title": "sleep_test",
            "kind": "other", "status": "completed",
            "rawInput": {"agentThreadId": "t1", "agentPath": "/root/sleep_test",
                "activityKind": kind}
        }))
    };
    live.apply(&activity("start", "started"));
    live.apply(&activity("end1", "completed"));

    for at in 0..=TAIL_ENTRIES {
        live.apply(&update(json!({
            "sessionUpdate": "tool_call", "toolCallId": format!("read{at}"),
            "title": "Read README.md", "kind": "read", "status": "completed"
        })));
    }

    live.apply(&activity("wake", "interacted"));
    assert_eq!(live.info.state.subagents, 1);

    live.apply(&activity("end2", "completed"));
    assert_eq!(live.info.state.subagents, 0);
}

#[test]
fn an_idle_session_runs_until_its_subagents_end() {
    let mut live = live();
    live.prompted("spawn a subagent that sleeps");
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "spawn", "title": "spawnAgent",
        "kind": "other", "status": "completed",
        "rawInput": {"prompt": "Sleep for 60 seconds", "senderThreadId": "root",
            "receiverThreadIds": ["t1"], "agentsStates": {"t1": {"status": "running"}}}
    })));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "read", "title": "Read README.md",
        "kind": "read", "status": "completed"
    })));
    live.info.state.status = Status::Idle;
    assert_eq!(live.info.state.subagents, 1);
    assert!(live.info.state.runs(), "its subagent still runs");

    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "act1", "title": "Complete subagent sleep_test",
        "kind": "other", "status": "completed",
        "rawInput": {"agentThreadId": "t1", "agentPath": "/root/sleep_test",
            "activityKind": "completed"}
    })));
    assert_eq!(live.info.state.subagents, 0);
    assert!(!live.info.state.runs());
}

#[test]
fn a_session_looks_up_its_place_when_a_call_changes_the_folder() {
    let mut live = live();
    assert_eq!(
        live.place_wanted.take().as_deref(),
        Some(std::path::Path::new("/srv/project")),
        "the folder it started in"
    );
    // A read names a file, not where the agent works.
    live.apply(&read_call("r1", "/srv/other/a.rs"));
    assert_eq!(live.place_wanted, None);
    // A call that names a working folder moves it, once.
    let exec = |id: &str, workdir: &str| {
        update(json!({
            "sessionUpdate": "tool_call",
            "toolCallId": id,
            "title": "exec_command",
            "kind": "execute",
            "status": "pending",
            "rawInput": {"cmd": "ls", "workdir": workdir}
        }))
    };
    live.apply(&exec("e1", "/srv/project/.worktrees/fix"));
    assert_eq!(
        live.place_wanted.take().as_deref(),
        Some(std::path::Path::new("/srv/project/.worktrees/fix"))
    );
    live.apply(&exec("e2", "/srv/project/.worktrees/fix"));
    assert_eq!(live.place_wanted, None, "the same folder again");
    // An edit counts for the folder of its file.
    live.apply(&update(json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "w1",
        "title": "Edit lib.rs",
        "kind": "edit",
        "status": "pending",
        "locations": [{"path": "/srv/project/src/lib.rs"}]
    })));
    assert_eq!(
        live.place_wanted.take().as_deref(),
        Some(std::path::Path::new("/srv/project/src"))
    );
}

#[test]
fn a_resumed_session_takes_its_first_replayed_prompt_line_as_title() {
    let chunk = |kind: &str, text: &str| {
        update(json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}}))
    };
    let mut first = live();
    first.apply(&chunk("user_message_chunk", "Fix the "));
    assert_eq!(first.info.title.as_deref(), Some("Fix the"));
    first.apply(&chunk("user_message_chunk", "build\nit fails"));
    assert_eq!(first.info.title.as_deref(), Some("Fix the build"));
    first.apply(&chunk("agent_message_chunk", "Fixed."));
    first.apply(&chunk("user_message_chunk", "now the docs"));
    assert_eq!(
        first.info.title.as_deref(),
        Some("Fix the build"),
        "the first only"
    );

    // A title the session already has stays.
    let mut named = live_titled("Saved name");
    named.apply(&chunk("user_message_chunk", "Fix the build"));
    assert_eq!(named.info.title.as_deref(), Some("Saved name"));

    // So does one the agent gives while the prompt replays.
    let mut second = live();
    second.apply(&chunk("user_message_chunk", "Fix "));
    second.apply_at(
        &update(json!({"sessionUpdate": "session_info_update", "title": "Flaky CI"})),
        Instant::now(),
    );
    second.apply(&chunk("user_message_chunk", "the build"));
    assert_eq!(second.info.title.as_deref(), Some("Flaky CI"));
}

#[test]
fn a_session_the_agent_has_not_named_takes_its_first_prompt_line() {
    let mut live = live();
    assert_eq!(live.info.title, None, "no prompt yet");
    live.prompted("\n  Fix the flaky test  \nit fails on CI");
    assert_eq!(live.info.title.as_deref(), Some("Fix the flaky test"));
    live.prompted("something else");
    assert_eq!(live.info.title.as_deref(), Some("Fix the flaky test"));
    live.apply_at(
        &update(json!({"sessionUpdate": "session_info_update", "title": "Flaky CI"})),
        Instant::now(),
    );
    assert_eq!(live.info.title.as_deref(), Some("Flaky CI"));
    live.prompted("and more");
    assert_eq!(live.info.title.as_deref(), Some("Flaky CI"));
}

#[test]
fn steering_keeps_the_running_turns_files_and_start() {
    let mut live = live();
    live.prompted("make an image");
    live.turn_links.push("result.png".into());
    let start = live.turn_start;
    let began = live.turn_began;
    live.steered("make it blue");
    assert_eq!(live.turn_start, start);
    assert_eq!(live.turn_began, began);
    assert_eq!(live.turn_links, ["result.png"]);
    assert_eq!(live.transcript(10).0.last().unwrap().text, "make it blue");
}

#[test]
fn flsh_credit_snapshots_preserve_context_and_do_not_count_as_session_cost() {
    let usage = Arc::new(UsageHub::default());
    let mut live = Live::new(
        SessionInfo {
            agent: "flsh".into(),
            ..SessionInfo::default()
        },
        Arc::default(),
        usage.clone(),
    );
    live.apply(&update(
        json!({"sessionUpdate": "usage_update", "used": 123, "size": 1000}),
    ));
    let balance = |remaining: Option<&str>| {
        update(json!({
            "sessionUpdate": "usage_update", "used": 0, "size": 1000,
            "_meta": {"flsh/contextUsageAvailable": false, "flsh/credits": {
                "provider": "openrouter", "consumed": "0.1",
                "balance": {"scope": "api_key", "unit": "usd", "remaining": remaining,
                    "total": "10", "used": "2.75", "resets": "monthly"}
            }}
        }))
    };
    live.apply(&balance(Some("7.25")));
    assert_eq!(live.info.context.as_ref().unwrap().used, 123);
    assert_eq!(live.info.credits[0].remaining.as_deref(), Some("7.25"));
    assert_eq!(live.info.cost_usd, None);
    assert_eq!(live.unbilled, None);
    let plans = usage.plans();
    assert_eq!(
        watched::read(&plans, |plans| plans
            [&(beep_proto::AgentSlug::new("flsh"), None)]
            .credits[0]
            .remaining
            .clone())
        .as_deref(),
        Some("7.25")
    );
    live.apply(&balance(Some("0")));
    assert_eq!(
        watched::read(&plans, |plans| plans
            [&(beep_proto::AgentSlug::new("flsh"), None)]
            .credits
            .len()),
        1
    );
    assert_eq!(
        watched::read(&plans, |plans| plans
            [&(beep_proto::AgentSlug::new("flsh"), None)]
            .credits[0]
            .remaining
            .clone())
        .as_deref(),
        Some("0")
    );
    live.apply(&balance(None));
    assert_eq!(
        watched::read(&plans, |plans| plans
            [&(beep_proto::AgentSlug::new("flsh"), None)]
            .credits[0]
            .remaining
            .clone()),
        None
    );
    live.apply(&balance(Some("NaN")));
    assert_eq!(
        watched::read(&plans, |plans| plans
            [&(beep_proto::AgentSlug::new("flsh"), None)]
            .credits[0]
            .remaining
            .clone()),
        None
    );
}

#[tokio::test]
async fn flsh_keeps_counting_priced_calls_after_a_call_without_a_price() {
    let usage = Arc::new(UsageHub::default());
    let turns = usage.turns.follow(iroh::SecretKey::generate().public());
    let mut live = Live::new(
        SessionInfo {
            agent: "flsh".into(),
            ..SessionInfo::default()
        },
        Arc::default(),
        usage.clone(),
    );
    let subtotal = |amount: &str| {
        update(json!({
            "sessionUpdate": "usage_update", "used": 10, "size": 1000,
            "_meta": {"flsh/sessionUsage": {"total_cost": amount, "cost_unknown": true}}
        }))
    };

    live.apply(&update(json!({
        "sessionUpdate": "usage_update", "used": 10, "size": 1000,
        "cost": {"amount": 0.25, "currency": "USD"},
        "_meta": {"flsh/sessionUsage": {"total_cost": "0.25", "cost_unknown": false}}
    })));
    live.spent(TurnTokens::default());
    assert_eq!(next_turn(&turns).await.cost_usd, Some(0.25));

    live.apply(&subtotal("0.25"));
    live.apply(&subtotal("1.75"));
    live.apply(&subtotal("1.75"));
    live.apply(&subtotal("NaN"));
    assert_eq!(live.info.cost_usd, Some(1.75));

    live.spent(TurnTokens::default());
    assert_eq!(next_turn(&turns).await.cost_usd, Some(1.50));
    assert_eq!(live.info.cost_usd, Some(1.75));
}

#[tokio::test]
async fn flsh_session_tokens_are_counted_once_across_repeated_usage_updates() {
    let usage = Arc::new(UsageHub::default());
    let turns = usage.turns.follow(iroh::SecretKey::generate().public());
    let mut live = Live::new(
        SessionInfo {
            agent: "flsh".into(),
            ..SessionInfo::default()
        },
        Arc::default(),
        usage.clone(),
    );
    let totals = |input, output| {
        update(json!({
            "sessionUpdate": "usage_update", "used": 10, "size": 1000,
            "_meta": {"flsh/sessionUsage": {"input_tokens": input, "output_tokens": output, "tokens_unknown": false}}
        }))
    };
    live.apply(&totals(100_u64, 20_u64));
    live.apply(&totals(100, 20));
    live.spent(TurnTokens::default());
    assert_eq!(live.info.tokens, 120);
    assert_eq!(next_turn(&turns).await.tokens, 120);
    live.apply(&totals(250, 40));
    live.spent(TurnTokens::default());
    assert_eq!(live.info.tokens, 290);
    assert_eq!(next_turn(&turns).await.tokens, 170);
    live.apply(&totals(u64::MAX, 1));
    live.spent(TurnTokens::default());
    assert_eq!(live.info.tokens, 290);
}

#[test]
fn rate_limit_only_usage_updates_preserve_context_and_update_codex_plan() {
    let usage = Arc::new(UsageHub::default());
    let mut live = Live::new(
        SessionInfo {
            agent: "codex".into(),
            ..SessionInfo::default()
        },
        Arc::default(),
        usage.clone(),
    );
    live.apply(&update(json!({
        "sessionUpdate": "usage_update",
        "used": 1200,
        "size": 200_000
    })));
    live.apply(&update(json!({
        "sessionUpdate": "usage_update",
        "used": 0,
        "size": 0,
        "_meta": {
            "_codex/rateLimits": {
                "rateLimits": {
                    "planType": "pro",
                    "primary": {"windowDurationMins": 300, "usedPercent": 45, "resetsAt": 999}
                }
            }
        }
    })));

    assert_eq!(
        live.info.context.as_ref().map(|c| (c.used, c.size)),
        Some((1200, 200_000))
    );
    let plans = usage.plans();
    let plan = beep_proto::watched::read(&plans, |plans| {
        plans[&(beep_proto::AgentSlug::CODEX, None)].clone()
    });
    assert_eq!(plan.plan.as_deref(), Some("pro"));
    assert_eq!(plan.windows.len(), 1);
    assert_eq!(plan.windows[0].used_percent, 45.0);
}

#[test]
fn tool_details_keep_the_name_arguments_and_result_across_updates() {
    let mut live = live();
    live.prompted("check the build later");
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "wait", "title": "Timer to recheck the build",
        "status": "pending", "_meta": {"claudeCode": {"toolName": "Bash"}}
    })));
    let entries = live.transcript(10).0;
    let tool = entries.last().unwrap().tool.as_ref().unwrap();
    assert_eq!(tool.name.as_deref(), Some("Bash"));
    assert!(tool.input.is_none());
    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "wait", "status": "in_progress",
        "rawInput": {"command": "sleep 45", "description": "Timer to recheck the build"}
    })));
    let entries = live.transcript(10).0;
    let tool = entries.last().unwrap().tool.as_ref().unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(tool.input.as_ref().unwrap()).unwrap()["command"],
        "sleep 45"
    );
    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "wait", "status": "completed",
        "rawOutput": {"elapsed": 45}
    })));
    let entries = live.transcript(10).0;
    let tool = entries.last().unwrap().tool.as_ref().unwrap();
    assert_eq!(tool.name.as_deref(), Some("Bash"));
    assert_eq!(tool.result.as_deref(), Some(r#"{"elapsed":45}"#));
}

#[test]
fn a_description_does_not_invent_a_tool_name() {
    let mut live = live();
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "wait", "title": "Timer to recheck the build",
        "status": "completed", "rawInput": {"seconds": 45}
    })));
    let entries = live.transcript(10).0;
    let tool = entries.last().unwrap().tool.as_ref().unwrap();
    assert!(tool.name.is_none());
}

#[test]
fn a_replayed_compaction_summary_does_not_name_the_session() {
    let chunk = |text: &str| {
        update(json!({"sessionUpdate": "user_message_chunk",
            "content": {"type": "text", "text": text}}))
    };

    for title in [None, Some("Saved name")] {
        for pieces in [
            vec![
                "This session is being continued from a previous conversation that ran out of context.\nSummary below.",
            ],
            vec![
                "This session ",
                "is being continued from a previous conversation",
                " that ran out of context.\nSummary below.",
            ],
        ] {
            let mut session = title.map_or_else(live, live_titled);

            for piece in pieces {
                session.apply(&chunk(piece));
                assert_eq!(session.info.title.as_deref(), title);
            }

            session.apply(&said("Continuing."));
            session.apply(&chunk("Fix the build"));
            assert_eq!(
                session.info.title.as_deref(),
                Some(title.unwrap_or("Fix the build"))
            );
        }
    }
}

#[test]
fn omitted_codex_spawns_are_recovered_once_without_splitting_a_reply() {
    let mut live = live();
    live.prompted("check the code");
    live.apply(&said("Checking"));
    let run = Run {
        session: Some("subagent:codex:child-1".into()),
        working: true,
        task: Some("check_code".into()),
        ..Default::default()
    };
    assert!(
        !live.recover_codex_children(std::slice::from_ref(&run)),
        "wait for the reply boundary"
    );
    live.apply(&said(" now."));
    live.info.state.status = Status::Idle;
    assert!(live.recover_codex_children(std::slice::from_ref(&run)));
    assert!(!live.recover_codex_children(std::slice::from_ref(&run)));
    let (entries, _) = live.transcript(10);
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[1].text, "Checking now.");
    let children = live.codex_children(0);
    assert_eq!(children.len(), 1);
    assert_eq!(children[0].threads, ["child-1"]);
    let (at, text) = live
        .with_run(&children[0].call, &run)
        .expect("linked child");
    assert_eq!(at, 2);
    assert!(text.starts_with("check_code [in_progress]\n[steps] 0"));
    assert!(text.contains("[session] subagent:codex:child-1"));

    let finished = Run {
        working: false,
        result: Some("Checked.".into()),
        ..run
    };
    assert!(!live.recover_codex_children(std::slice::from_ref(&finished)));
    let (end_at, text) = live
        .with_run(&children[0].call, &finished)
        .expect("finished child");
    assert_eq!(end_at, at);
    assert!(text.starts_with("check_code [completed]"));
    assert!(text.ends_with("Checked."));
}

#[test]
fn recovered_children_do_not_duplicate_native_codex_spawns() {
    let mut live = live();
    live.apply(&update(
        json!({"sessionUpdate": "tool_call", "toolCallId": "native",
        "title": "spawnAgent", "rawInput": {"receiverThreadIds": ["child-1"]}}),
    ));
    assert!(!live.recover_codex_children(&[Run {
        session: Some("subagent:codex:child-1".into()),
        ..Default::default()
    }]));
    assert_eq!(live.codex_children(0).len(), 1);
}

#[test]
fn claude_and_opencode_spawns_accept_arguments_in_a_later_update() {
    for title in ["Agent", "Task", "task"] {
        let mut live = live();
        live.apply(&update(
            json!({"sessionUpdate": "tool_call", "toolCallId": "task",
            "title": title, "status": "in_progress"}),
        ));
        live.apply(&update(
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "task",
            "rawInput": {"subagent_type": "Explore", "prompt": "Find the loader"}}),
        ));
        let (entries, _) = live.transcript(10);
        assert!(
            entries[0].text.contains("[steps] 0\n[agent] Explore"),
            "{title}"
        );
    }
}

#[test]
fn recovery_reuses_cards_restored_after_a_restart() {
    let mut live = live();
    let run = Run {
        session: Some("subagent:codex:child-1".into()),
        task: Some("check_code".into()),
        working: true,
        ..Default::default()
    };
    live.restore(vec![run.entry()]);
    assert!(live.recover_codex_children(std::slice::from_ref(&run)));
    assert_eq!(live.transcript(10).0.len(), 1);
    let children = live.codex_children(0);
    assert_eq!(live.with_run(&children[0].call, &run).expect("card").0, 0);
}

#[test]
fn recovery_waits_for_a_native_spawn_to_name_its_thread() {
    let mut live = live();
    live.apply(&update(
        json!({"sessionUpdate": "tool_call", "toolCallId": "native",
        "title": "spawnAgent", "status": "in_progress",
        "rawInput": {"receiverThreadIds": []}}),
    ));
    let run = Run {
        session: Some("subagent:codex:child-1".into()),
        ..Default::default()
    };
    assert!(!live.recover_codex_children(std::slice::from_ref(&run)));
    live.apply(&update(
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "native",
        "status": "completed", "rawInput": {"receiverThreadIds": ["child-1"]}}),
    ));
    assert!(!live.recover_codex_children(std::slice::from_ref(&run)));
    assert_eq!(live.transcript(10).0.len(), 1);
}

#[test]
fn a_background_claude_subagent_stops_counting_when_its_task_ends() {
    use crate::agents::acp::AsyncTask;

    let mut live = live();
    live.prompted("research this in the background");
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "agent1", "title": "Task",
        "kind": "think", "status": "in_progress",
        "rawInput": {"subagent_type": "Explore", "description": "Research",
            "prompt": "Look around", "run_in_background": true}
    })));
    assert_eq!(live.info.state.subagents, 1);

    assert!(live.apply_task(AsyncTask::Spawned {
        async_task_id: "task1".into(),
        name: "Research".into(),
        task_type: "agent".into(),
        description: "Look around".into(),
        can_stop: true,
        output_file_path: None,
        tool_call_id: Some("agent1".into()),
    }));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "agent1", "status": "completed",
        "_meta": {"jetbrains": {"air": {"asyncTasks": {"backgrounded": true}}}}
    })));
    assert_eq!(live.info.state.subagents, 1, "its task still runs");

    assert!(live.apply_task(AsyncTask::StateUpdate {
        async_task_id: "task1".into(),
        state: "completed".into(),
        summary: None,
        output_file_path: None,
        tool_call_id: None,
    }));
    assert_eq!(live.info.state.subagents, 0, "its task ended");
}

#[test]
fn a_default_claude_subagent_is_linked_to_its_conversation() {
    let mut live = live();
    live.prompted("write the issue");
    // Claude Code leaves out `subagent_type` for its default agent.
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "agent1", "title": "Write the issue",
        "kind": "think", "status": "in_progress",
        "_meta": {"claudeCode": {"toolName": "Agent"}},
        "rawInput": {"description": "Write the issue", "prompt": "Open it", "model": "haiku"}
    })));

    assert_eq!(live.info.state.subagents, 1);
    assert_eq!(live.claude_children(0, 2), [(1, "agent1".to_owned())]);
}

#[test]
fn a_cancelled_turn_closes_the_subagent_calls_it_interrupted() {
    let mut live = live();
    live.prompted("research this");
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "agent1", "title": "Task",
        "kind": "think", "status": "in_progress",
        "rawInput": {"subagent_type": "Explore", "description": "Research",
            "prompt": "Look around"}
    })));
    assert_eq!(live.info.state.subagents, 1);

    assert!(!live.orphaned_subagents);

    live.close_interrupted_subagents();
    assert_eq!(live.info.state.subagents, 0);
    assert!(
        live.orphaned_subagents,
        "Stop all still ends the agent for the subagents the stop closed"
    );
    assert!(
        live.transcript(10)
            .0
            .iter()
            .any(|entry| entry.text.contains("[failed]")),
        "its entry no longer reads as running"
    );
}

#[test]
fn a_claude_subagent_launched_in_the_background_counts_until_its_turn_ends() {
    let mut live = live();
    live.prompted("research this in the background");
    let launched = |live: &mut Live, id: &str| {
        live.apply(&update(json!({
            "sessionUpdate": "tool_call", "toolCallId": id, "title": "Task",
            "kind": "think", "status": "pending",
            "rawInput": {"subagent_type": "Explore", "prompt": "Look around",
                "run_in_background": true}
        })));
        live.apply(&update(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": id,
            "_meta": {"claudeCode": {"toolResponse": {"status": "async_launched", "isAsync": true}}}
        })));
        live.apply(&update(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": id, "status": "completed"
        })));
    };
    launched(&mut live, "agent1");
    assert_eq!(
        live.info.state.subagents, 1,
        "its call returned, it runs on"
    );

    // A stop spares it.
    live.close_interrupted_subagents();
    assert_eq!(live.info.state.subagents, 1);

    // Claude Code's own turn after its report ends it.
    use crate::agents::acp::AsyncTask;
    assert!(!live.apply_task(AsyncTask::Spawned {
        async_task_id: "turn1".into(),
        name: "Claude is working".into(),
        task_type: "turn".into(),
        description: String::new(),
        can_stop: true,
        output_file_path: None,
        tool_call_id: None,
    }));
    assert_eq!(live.info.state.subagents, 1);
    assert!(live.apply_task(AsyncTask::StateUpdate {
        async_task_id: "turn1".into(),
        state: "completed".into(),
        summary: None,
        output_file_path: None,
        tool_call_id: None,
    }));
    assert_eq!(live.info.state.subagents, 0);

    // A turn that ends by itself ends them too: Claude Code held it for them.
    live.prompted("again");
    launched(&mut live, "agent2");
    assert_eq!(live.info.state.subagents, 1);
    live.end_background_subagents();
    assert_eq!(live.info.state.subagents, 0);
}

#[test]
fn a_turn_claude_code_starts_on_its_own_shows_as_working() {
    use crate::agents::acp::AsyncTask;
    let spawned = |id: &str| AsyncTask::Spawned {
        async_task_id: id.into(),
        name: "Claude is working".into(),
        task_type: "turn".into(),
        description: String::new(),
        can_stop: true,
        output_file_path: None,
        tool_call_id: None,
    };
    let ended = |id: &str| AsyncTask::StateUpdate {
        async_task_id: id.into(),
        state: "completed".into(),
        summary: None,
        output_file_path: None,
        tool_call_id: None,
    };
    let mut live = live();
    live.info.state.status = Status::Idle;

    assert!(live.apply_task(spawned("turn1")));
    assert_eq!(
        live.status(),
        Status::Working,
        "a background task's report woke it"
    );
    assert!(live.apply_task(ended("turn1")));
    assert_eq!(live.status(), Status::Idle);

    // A prompt folded into that turn ends before it: the turn goes on.
    live.apply_task(spawned("turn2"));
    live.prompted("so?");
    live.info.state.status = Status::Idle;
    assert!(live.show_autonomous_turn());
    assert_eq!(live.status(), Status::Working);
    live.apply_task(ended("turn2"));
    assert_eq!(live.status(), Status::Idle);

    // A prompt that runs past that turn's end keeps its own status.
    live.apply_task(spawned("turn3"));
    live.prompted("go on");
    live.apply_task(ended("turn3"));
    assert_eq!(live.status(), Status::Working);
}

#[test]
fn automatic_titles_are_cleaned_on_updates_and_restore() {
    let tagged =
        crate::tags::from_session("parent", "Parent task", "Fix the upload queue.\nDetails");
    let mut session = live_titled(&tagged);
    assert_eq!(session.info.title.as_deref(), Some("Fix the upload queue."));
    session.apply(&update(
        json!({"sessionUpdate": "session_info_update", "title": tagged}),
    ));
    assert_eq!(session.info.title.as_deref(), Some("Fix the upload queue."));
    session.apply(&update(
        json!({"sessionUpdate": "session_info_update", "title": "<from-session id=\"parent\""}),
    ));
    assert_eq!(session.info.title.as_deref(), Some("Fix the upload queue."));
    session.apply(&update(
        json!({"sessionUpdate": "session_info_update", "title": "task ".repeat(40)}),
    ));
    assert!(session.info.title.as_ref().unwrap().chars().count() <= 80);
}

#[test]
fn streamed_prompt_titles_wait_for_complete_headers() {
    let mut session = live();

    for chunk in [
        "<from-",
        "session id=\"parent\" name=\"Parent",
        " task\">\n",
        "Fix the upload queue.",
        "\n</from-session>",
    ] {
        session.apply(&update(json!({"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": chunk}})));
        if chunk.contains("queue") || chunk.contains("</from-session>") {
            assert_eq!(session.info.title.as_deref(), Some("Fix the upload queue."));
        } else {
            assert_eq!(session.info.title, None);
        }
    }
}

#[test]
fn recorded_times_survive_streaming_and_replay() {
    let mut live = live();
    live.prompted("fix it");
    live.apply_at(&said("Fixed"), Instant::now());
    let before = live.transcript(10).0;
    assert!(before.iter().all(|entry| entry.sent_at.is_some()));
    live.apply_at(&said("."), Instant::now());
    assert_eq!(live.transcript(10).0[1].sent_at, before[1].sent_at);

    let saved = live.transcript(10).0;
    let mut replay = live_titled("fix it");
    replay.info.state.status = Status::Starting;
    replay.apply_at(&update(json!({"sessionUpdate":"user_message_chunk", "content":{"type":"text","text":"fix it"}})), Instant::now());
    replay.apply_at(&said("Fixed."), Instant::now());
    assert!(
        replay
            .transcript(10)
            .0
            .iter()
            .all(|entry| entry.sent_at.is_none())
    );
    replay.restore_times(&saved);
    assert_eq!(replay.transcript(10).0, saved);
}

#[test]
fn recovery_context_does_not_name_a_conversation() {
    let mut live = live();
    live.prompted(&crate::tags::context(crate::agents::session::CONTINUE));
    assert!(live.info.title.is_none());
    assert!(crate::tags::own_words(&live.transcript(10).0[0].text).is_empty());
}

#[test]
fn replay_dates_match_the_saved_tail_when_prompts_repeat() {
    let mut replay = live();
    replay.info.state.status = Status::Starting;
    replay.push(EntryKind::User, "yes");
    replay.push(EntryKind::Agent, "Done.");
    replay.push(EntryKind::User, "yes");
    replay.push(EntryKind::Agent, "Done.");
    let mut saved = beep_proto::node::agent::Entry::new(EntryKind::User, "yes".into());
    saved.sent_at = Some(123);
    replay.restore_times(&[saved]);
    let entries = replay.transcript(10).0;
    assert_eq!(entries[0].sent_at, None);
    assert_eq!(entries[2].sent_at, Some(123));
}

#[test]
fn a_running_file_send_shows_the_bytes_sent_until_it_ends() {
    let mut live = live();
    live.prompted("send the build");
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "send", "title": "mcp__beep__files",
        "status": "in_progress", "_meta": {"claudeCode": {"toolName": "mcp__beep__files"}},
        "rawInput": {"action": "send", "machine": "build-box", "paths": ["app.apk"]}
    })));
    let sent = state::Sent {
        done: 400,
        total: 1200,
    };

    assert!(live.sending(sent));
    assert!(!live.sending(sent));
    let text = live.transcript(10).0.last().unwrap().text.clone();
    assert_eq!(
        text,
        "Beep: Send 1 file to build-box [in_progress]\n[sent] 400 1200"
    );

    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "send", "status": "completed"
    })));
    let text = live.transcript(10).0.last().unwrap().text.clone();
    assert_eq!(text, "Beep: Send 1 file to build-box [completed]");
}

#[test]
fn a_plan_step_keeps_when_it_ran_across_plan_updates() {
    let plan = |steps: &[(&str, &str)]| {
        let entries: Vec<Value> = steps
            .iter()
            .map(|(content, status)| json!({"content": content, "priority": "medium", "status": status}))
            .collect();
        update(json!({"sessionUpdate": "plan", "entries": entries}))
    };
    let mut live = live();

    // Loaded history is not dated: nobody knows when it ran.
    live.apply(&plan(&[("Build", "in_progress")]));
    assert_eq!(live.info.state.plan[0].started_at, None);

    live.info.state.status = Status::Idle;
    live.info.state.plan[0].started_at = Some(5);
    live.apply(&plan(&[
        ("Build", "completed"),
        ("Review", "in_progress"),
        ("Ship", "pending"),
        ("Skipped", "completed"),
    ]));
    let [build, review, ship, skipped] = &live.info.state.plan[..] else {
        panic!("four steps");
    };
    assert_eq!(build.started_at, Some(5));
    assert!(build.ended_at.is_some_and(|at| at > 5));
    assert!(review.started_at.is_some() && review.ended_at.is_none());
    assert_eq!((ship.started_at, ship.ended_at), (None, None));
    assert!(skipped.started_at.is_some() && skipped.started_at == skipped.ended_at);

    // A step taken up again runs once more.
    live.apply(&plan(&[("Build", "in_progress")]));
    assert_eq!(live.info.state.plan[0].started_at, Some(5));
    assert_eq!(live.info.state.plan[0].ended_at, None);
}

#[test]
fn image_only_prompts_wait_for_text_before_naming_the_session() {
    let marker = "[image: image-0123456789abcdef]";
    let mut started = live();
    started.prompted(marker);
    assert_eq!(started.info.title, None);
    assert_eq!(started.transcript.back().unwrap().text, marker);
    started.prompted("Fix the overlap");
    assert_eq!(started.info.title.as_deref(), Some("Fix the overlap"));

    let mut replayed = live();
    for text in ["[image: image-", "0123456789abcdef]\n"] {
        replayed.apply(&update(json!({
            "sessionUpdate": "user_message_chunk",
            "content": {"type": "text", "text": text}
        })));
        assert_eq!(replayed.info.title, None);
    }
    replayed.apply(&update(json!({
        "sessionUpdate": "user_message_chunk",
        "content": {"type": "text", "text": "Fix the overlap"}
    })));
    assert_eq!(replayed.info.title.as_deref(), Some("Fix the overlap"));
}

#[test]
fn flsh_agents_show_progress_and_stop_counting_when_finished() {
    let mut live = live();
    live.prompted("Check files");
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "flsh-agent:worker",
        "name": "flsh_agent", "title": "Check files", "status": "in_progress",
        "rawInput": {"flshAgent": true, "name": "worker", "model": "provider:model"}
    })));
    assert_eq!(live.info.state.subagents, 1);
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "flsh-agent:worker:read",
        "title": "read: src/lib.rs", "status": "in_progress",
        "_meta": {"flsh": {"parentToolUseId": "flsh-agent:worker"}}
    })));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "flsh-agent:worker:read",
        "status": "completed"
    })));
    let (entries, _) = live.transcript(10);
    assert_eq!(entries.len(), 2);
    assert!(
        entries[1]
            .text
            .contains("[step completed] read: src/lib.rs")
    );
    assert!(entries[1].text.contains("[agent] worker"));
    assert!(entries[1].text.contains("[model] provider:model"));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "flsh-agent:worker",
        "status": "completed", "content": [{"type": "content", "content": {"type": "text", "text": "Checked."}}]
    })));
    assert_eq!(live.info.state.subagents, 0);
    let (entries, _) = live.transcript(10);
    assert!(entries[1].text.starts_with("Check files [completed]"));
    assert!(entries[1].text.ends_with("Checked."));
}

#[test]
fn a_live_flsh_agent_call_names_the_conversation_flsh_would_save() {
    let uuid = "5f1c8a2e-7b3d-4e6f-9a0b-1c2d3e4f5a6b";
    let mut live = live();
    live.agent_session = Some("session_abc".into());
    live.prompted("Check files");
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": format!("flsh-agent:{uuid}"),
        "name": "flsh_agent", "title": "Check files", "status": "in_progress",
        "rawInput": {"flshAgent": true, "name": uuid}
    })));
    // The card links only once the node finds the file (`Stores::flsh_saved`).
    assert!(!live.transcript(10).0[1].text.contains("[session]"));
    let calls = live.linkable_calls(0);
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].saved.as_deref(),
        Some("subagent:flsh:session_abc:agent_5f1c8a2e7b3d4e6f9a0b1c2d3e4f5a6b")
    );

    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": format!("flsh-agent:{uuid}"),
        "status": "completed"
    })));
    assert_eq!(
        live.linkable_calls(0)[0].saved,
        calls[0].saved,
        "kept when it ends"
    );
}

#[test]
fn replayed_flsh_delegations_keep_the_agent_card() {
    let mut live = live();
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "delegate-1",
        "title": "delegate", "status": "in_progress",
        "rawInput": {"task": "Check files", "name": "worker", "model": "provider:model"}
    })));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "delegate-1",
        "status": "completed"
    })));
    let (entries, _) = live.transcript(10);
    assert_eq!(entries.len(), 1);
    assert!(entries[0].text.starts_with("Check files [completed]"));
    assert!(entries[0].text.contains("[agent] worker"));
}

#[test]
fn each_flsh_model_call_is_its_own_entry_as_in_its_log() {
    let mut live = Live::new(
        SessionInfo {
            agent: "flsh".into(),
            ..SessionInfo::default()
        },
        Arc::default(),
        Arc::default(),
    );
    let usage = |used: u64| {
        update(
            json!({"sessionUpdate": "usage_update", "used": used, "size": 1000,
            "_meta": {"flsh/sessionUsage": {}}}),
        )
    };
    live.apply(&thought("Four done."));
    live.apply(&usage(10));
    live.apply(&thought("All done."));
    live.apply(&said("Both agents are"));
    // A subagent's call, mid-reply, leaves the session's context alone.
    live.apply(&usage(10));
    live.apply(&said(" running."));
    live.apply(&usage(20));
    live.apply(&said("Both agents finished."));

    let (entries, _) = live.transcript(10);
    let texts: Vec<_> = entries
        .iter()
        .map(|entry| (entry.kind, entry.text.as_str()))
        .collect();
    assert_eq!(
        texts,
        [
            (EntryKind::Thought, "Four done."),
            (EntryKind::Thought, "All done."),
            (EntryKind::Agent, "Both agents are running."),
            (EntryKind::Agent, "Both agents finished."),
        ]
    );
}

#[test]
fn flsh_beep_mcp_calls_with_summarized_arguments_format_as_beep_calls() {
    let mut live = live();
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "start-1",
        "title": "mcp__beep__start_agent: background, cwd, harness, machine, prompt, title",
        "status": "in_progress"
    })));
    let (entries, _) = live.transcript(10);
    assert_eq!(entries[0].text, "Beep: Start an agent [in_progress]");

    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "start-1",
        "status": "completed",
        "content": [{"type": "content", "content": {"type": "text", "text": "{\"id\":\"a1@build-box\"}"}}]
    })));
    let (entries, _) = live.transcript(10);
    assert_eq!(
        entries[0].text,
        "Beep: Start an agent [completed]\n{\"id\":\"a1@build-box\"}"
    );
}

#[test]
fn a_late_flsh_agent_card_reuses_its_delegate_entry_without_splitting_a_table() {
    let uuid = "5f1c8a2e-7b3d-4e6f-9a0b-1c2d3e4f5a6b";
    let mut live = live();
    live.agent_session = Some("session_abc".into());
    live.prompted("Simplify the modules");
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "delegate-1",
        "title": "delegate: Delegating: Simplify src/a.rs...\nName: worker-a\nModel: provider:model",
        "status": "in_progress"
    })));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "delegate-1",
        "status": "completed",
        "content": [{"type": "content", "content": {"type": "text", "text": "Agent spawned: worker-a (5f1c8a2e)"}}]
    })));
    assert_eq!(live.info.state.subagents, 1);

    let first_half = "Running on disjoint files:\n\n| agent | files |\n|---|---|\n| worker";
    let second_half = "-a | `src/a.rs` |\n| worker-b | `src/b.rs` |";
    live.apply(&said(first_half));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": format!("flsh-agent:{uuid}"),
        "name": "flsh_agent", "title": "Simplify src/a.rs and keep tests green.",
        "status": "in_progress",
        "rawInput": {"flshAgent": true, "name": uuid, "model": "provider:model"}
    })));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": format!("flsh-agent:{uuid}:read"),
        "title": "read: src/a.rs", "status": "completed",
        "_meta": {"flsh": {"parentToolUseId": format!("flsh-agent:{uuid}")}}
    })));
    live.apply(&said(second_half));

    let whole = format!("{first_half}{second_half}");
    let (entries, _) = live.transcript(10);
    assert_eq!(entries.len(), 3, "{entries:?}");
    assert!(
        entries[1]
            .text
            .starts_with("Simplify src/a.rs and keep tests green. [in_progress]")
    );
    assert!(
        entries[1].text.contains("[agent] worker-a"),
        "{}",
        entries[1].text
    );
    assert!(entries[1].text.contains("[model] provider:model"));
    assert!(entries[1].text.contains("[step completed] read: src/a.rs"));
    assert!(!entries[1].text.contains("Agent spawned:"));
    assert_eq!(entries[2].kind, EntryKind::Agent);
    assert_eq!(entries[2].text, whole);
    assert_eq!(live.info.last_message, whole);
    assert_eq!(
        live.linkable_calls(0)[0].saved.as_deref(),
        Some("subagent:flsh:session_abc:agent_5f1c8a2e7b3d4e6f9a0b1c2d3e4f5a6b")
    );

    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": format!("flsh-agent:{uuid}"),
        "status": "completed",
        "content": [{"type": "content", "content": {"type": "text", "text": "Done."}}]
    })));
    assert_eq!(live.info.state.subagents, 0);
    assert!(
        live.transcript(10).0[1]
            .text
            .starts_with("Simplify src/a.rs and keep tests green. [completed]")
    );
}

#[test]
fn a_cancelled_turn_keeps_running_flsh_subagents_and_closes_unspawned_delegates() {
    let uuid = "5f1c8a2e-7b3d-4e6f-9a0b-1c2d3e4f5a6b";
    let mut live = live();
    live.prompted("Run the workers");

    // A live `flsh_agent` card already reporting progress.
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": format!("flsh-agent:{uuid}"),
        "name": "flsh_agent", "title": "First worker", "status": "in_progress",
        "rawInput": {"flshAgent": true, "name": uuid, "model": "provider:model"}
    })));
    // A `delegate` call whose background subagent already spawned, waiting for its first event.
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "delegate-spawned",
        "title": "delegate: Delegating: Second worker...\nName: worker-b",
        "status": "in_progress"
    })));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "delegate-spawned",
        "status": "completed",
        "content": [{"type": "content", "content": {"type": "text", "text": "Agent spawned: worker-b (a1b2c3d4)"}}]
    })));
    // An in-flight `delegate` call that has not spawned anything yet.
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "delegate-pending",
        "title": "delegate: Delegating: Third worker...\nName: worker-c",
        "status": "in_progress"
    })));
    assert_eq!(live.info.state.subagents, 3);

    live.close_interrupted_subagents();

    assert_eq!(live.info.state.subagents, 2);
    let (entries, _) = live.transcript(10);
    assert!(
        entries[1].text.starts_with("First worker [in_progress]"),
        "{}",
        entries[1].text
    );
    assert!(
        entries[2].text.contains("[in_progress]"),
        "{}",
        entries[2].text
    );
    assert!(entries[3].text.contains("[failed]"), "{}", entries[3].text);

    // Without an unspawned call, cancelling does not flag orphaned subagents either.
    let mut running_only = live_flsh_only(uuid);
    running_only.close_interrupted_subagents();
    assert_eq!(running_only.info.state.subagents, 1);
    assert!(!running_only.orphaned_subagents);
}

fn live_flsh_only(uuid: &str) -> Live {
    let mut live = live();
    live.prompted("Run one worker");
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": format!("flsh-agent:{uuid}"),
        "name": "flsh_agent", "title": "Worker", "status": "in_progress",
        "rawInput": {"flshAgent": true, "name": uuid}
    })));
    live
}

#[test]
fn an_unmatched_flsh_agent_card_mid_thought_or_reply_does_not_split_it() {
    let mut live = live();
    live.prompted("Check");
    live.apply(&thought("**Planning"));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "flsh-agent:one",
        "name": "flsh_agent", "title": "First task", "status": "in_progress",
        "rawInput": {"flshAgent": true, "name": "one"}
    })));
    live.apply(&thought(" the work**\nReady."));
    live.apply(&said("| name | file |\n|---|---|\n| work"));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "flsh-agent:two",
        "name": "flsh_agent", "title": "Second task", "status": "in_progress",
        "rawInput": {"flshAgent": true, "name": "two"}
    })));
    live.apply(&said("er | `src/lib.rs` |"));

    let (entries, _) = live.transcript(10);
    let kinds: Vec<_> = entries
        .iter()
        .map(|entry| (entry.kind, entry.text.lines().next().unwrap_or("")))
        .collect();
    assert_eq!(
        kinds,
        [
            (EntryKind::User, "Check"),
            (EntryKind::Tool, "First task [in_progress]"),
            (EntryKind::Thought, "**Planning the work**"),
            (EntryKind::Tool, "Second task [in_progress]"),
            (EntryKind::Agent, "| name | file |"),
        ]
    );
    assert_eq!(
        entries[4].text,
        "| name | file |\n|---|---|\n| worker | `src/lib.rs` |"
    );
}

#[test]
fn antigravity_window_keeps_native_invocation_ids_beside_beep_children() {
    let mut live = live();
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "call-native",
        "name": "invoke_subagent", "title": "Run invoke_subagent",
        "status": "completed", "kind": "execute"
    })));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "call-linked",
        "title": "Run mcp_beep_start_agent", "status": "completed",
        "rawInput": {"harness": "agy", "machine": "build-box", "prompt": "Build it"},
        "content": [{"type": "content", "content": {"type": "text", "text": "{\"id\":\"a1@build-box\"}"}}]
    })));
    assert_eq!(live.agy_calls(0, 2), [(0, "call-native".into())]);
    assert!(live.agy_calls(1, 1).is_empty());
    assert_eq!(
        live.transcript(2).0[1].text,
        "Beep: Start agy agent on build-box: Build it [completed]\n{\"id\":\"a1@build-box\"}"
    );
}

#[test]
fn an_orphan_subagent_call_never_leaks_into_the_parent_transcript() {
    let mut live = live();
    live.prompted("Audit modules");
    live.apply(&said("Working on "));
    // A subagent step whose parent tool card is absent from `self.tools`
    // (for instance already pruned) stays background and adds no parent entry.
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "flsh-agent:missing:exec-1",
        "title": "exec: cargo test", "status": "completed",
        "_meta": {"flsh": {"parentToolUseId": "flsh-agent:missing"}}
    })));
    live.apply(&said("the audit."));

    let (entries, _) = live.transcript(10);
    assert_eq!(entries.len(), 2, "{entries:?}");
    assert_eq!(entries[0].kind, EntryKind::User);
    assert_eq!(entries[1].kind, EntryKind::Agent);
    assert_eq!(entries[1].text, "Working on the audit.");
    assert!(
        !live
            .tools
            .contains_key(&ToolCallId::new("flsh-agent:missing:exec-1"))
    );
}

#[test]
fn communicate_that_resumes_a_stopped_flsh_subagent_reopens_its_card() {
    let uuid = "1859ccf4-ca02-4cee-8f8b-9e8e12caaa89";
    let card = format!("flsh-agent:{uuid}");
    let mut live = Live::new(
        SessionInfo {
            agent: "flsh".into(),
            ..SessionInfo::default()
        },
        Arc::default(),
        Arc::default(),
    );
    live.agent_session = Some("session_0b1c2d3e00004000800001234567890a".into());
    live.prompted("Shrink it");

    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "delegate-1",
        "title": "delegate: Delegating: Shrink the driver\nName: carbon\nModel: provider:model",
        "status": "in_progress"
    })));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "delegate-1",
        "status": "completed",
        "content": [{"type": "content", "content": {"type": "text", "text": "Agent spawned: carbon (1859ccf4)"}}]
    })));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": card,
        "name": "flsh_agent", "title": "Shrink the driver", "status": "in_progress",
        "rawInput": {"flshAgent": true, "name": uuid, "model": "provider:model"}
    })));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": card, "status": "failed"
    })));
    assert_eq!(live.info.state.subagents, 0);

    // A message queued for a running agent wakes nothing.
    for (id, text) in [
        (
            "communicate-1",
            format!(
                "Message queued for agent {uuid}. It answers once its current response is done."
            ),
        ),
        (
            "communicate-2",
            format!("Agent {uuid} resumed with your message."),
        ),
    ] {
        live.apply(&update(json!({
            "sessionUpdate": "tool_call", "toolCallId": id,
            "title": format!("communicate: Messaging agent {uuid}"), "status": "in_progress"
        })));
        live.apply(&update(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": id, "status": "completed",
            "content": [{"type": "content", "content": {"type": "text", "text": text}}]
        })));
        if id == "communicate-1" {
            assert_eq!(live.info.state.subagents, 0);
        }
    }

    assert_eq!(live.info.state.subagents, 1);
    let (entries, _) = live.transcript(10);
    assert!(
        entries
            .iter()
            .any(|entry| entry.text.starts_with("Shrink the driver [in_progress]")),
        "{entries:?}"
    );

    // Once the woken subagent ends, another update to the same call
    // does not reopen it.
    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": card, "status": "completed"
    })));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "communicate-2", "status": "completed"
    })));
    assert_eq!(live.info.state.subagents, 0);
}

#[test]
fn communicate_by_name_reopens_the_named_flsh_subagent_not_a_persona_twin() {
    let mut live = Live::new(
        SessionInfo {
            agent: "flsh".into(),
            ..SessionInfo::default()
        },
        Arc::default(),
        Arc::default(),
    );
    live.prompted("Review it");

    // `reviewer` is the name of the first and only the persona of the second.
    for (n, task, spawned) in [
        (
            1,
            "Check parser\nName: reviewer",
            "Agent spawned: reviewer (aaaaaaaa)",
        ),
        (
            2,
            "Check lexer\nPersona: reviewer",
            "Agent spawned: bbbbbbbb",
        ),
    ] {
        let id = format!("delegate-{n}");
        live.apply(&update(json!({
            "sessionUpdate": "tool_call", "toolCallId": id,
            "title": format!("delegate: Delegating: {task}"), "status": "in_progress"
        })));
        live.apply(&update(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": id, "status": "completed",
            "content": [{"type": "content", "content": {"type": "text", "text": spawned}}]
        })));
        live.apply(&update(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": id, "status": "failed"
        })));
    }
    assert_eq!(live.info.state.subagents, 0);

    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "communicate-1",
        "title": "communicate: Messaging agent reviewer", "status": "in_progress"
    })));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "communicate-1", "status": "completed",
        "content": [{"type": "content", "content": {"type": "text", "text": "Agent reviewer resumed with your message."}}]
    })));

    assert_eq!(live.info.state.subagents, 1);
    let delegate = |id: &str| live.tools[&ToolCallId::new(id)].status;
    assert_eq!(delegate("delegate-1"), ToolCallStatus::InProgress);
    assert_eq!(delegate("delegate-2"), ToolCallStatus::Failed);
}

#[test]
fn a_completed_flsh_subagent_survives_pruning_reopens_on_followup_and_overlays_history() {
    let uuid = "5f1c8a2e-7b3d-4e6f-9a0b-1c2d3e4f5a6b";
    let parent = "session_0b1c2d3e00004000800001234567890a";
    let session = format!("subagent:flsh:{parent}:agent_5f1c8a2e7b3d4e6f9a0b1c2d3e4f5a6b");
    let mut live = Live::new(
        SessionInfo {
            agent: "flsh".into(),
            ..SessionInfo::default()
        },
        Arc::default(),
        Arc::default(),
    );
    live.agent_session = Some(parent.into());
    live.prompted("Run worker");

    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "delegate-1",
        "title": "delegate: Delegating: Check parser\nName: parser-worker\nModel: provider:model",
        "status": "in_progress"
    })));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "delegate-1",
        "status": "completed",
        "content": [{"type": "content", "content": {"type": "text", "text": "Agent spawned: parser-worker (5f1c8a2e)"}}]
    })));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": format!("flsh-agent:{uuid}"),
        "name": "flsh_agent", "title": "Check parser", "status": "in_progress",
        "rawInput": {"flshAgent": true, "name": uuid, "model": "provider:model"}
    })));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": format!("flsh-agent:{uuid}:step-1"),
        "title": "exec: cargo check", "status": "completed",
        "_meta": {"flsh": {"parentToolUseId": format!("flsh-agent:{uuid}")}}
    })));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": format!("flsh-agent:{uuid}"),
        "status": "completed",
        "content": [{"type": "content", "content": {"type": "text", "text": "First pass done."}}]
    })));
    assert_eq!(live.info.state.subagents, 0);

    // Push the completed subagent past the live tail so `prune_tools` runs.
    for i in 0..TAIL_ENTRIES {
        live.prompted(&format!("turn {i}"));
        live.apply(&said("ok"));
    }
    assert!(live.dropped > 1);
    assert!(
        live.tools
            .contains_key(&ToolCallId::new(format!("flsh-agent:{uuid}")))
    );

    // A follow-up step from `communicate` (even without a reopened `flsh_agent`
    // tool call) reopens the card, increments steps, and never leaks to the tail.
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": format!("flsh-agent:{uuid}:step-2"),
        "title": "exec: cargo test", "status": "in_progress",
        "_meta": {"flsh": {"parentToolUseId": format!("flsh-agent:{uuid}")}}
    })));
    assert_eq!(live.info.state.subagents, 1);

    // Reopening via `flsh_agent` ToolCall preserves its name, steps, and entry slot.
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": format!("flsh-agent:{uuid}"),
        "name": "flsh_agent", "title": "Check parser", "status": "in_progress",
        "rawInput": {"flshAgent": true, "name": uuid, "model": "provider:model"}
    })));
    assert_eq!(live.info.state.subagents, 1);

    // Overlaying onto a history page replaces the static on-disk card with live state.
    let mut history = vec![beep_proto::node::agent::Entry::new(
        EntryKind::Tool,
        format!(
            "Check parser [completed]\n[steps] 1\n[agent] parser-worker\n[session] {session}\n[model] provider:model"
        ),
    )];
    live.overlay_flsh_cards(&mut history);
    assert!(
        history[0].text.starts_with("Check parser [in_progress]"),
        "{}",
        history[0].text
    );
    assert!(history[0].text.contains("[steps] 2"), "{}", history[0].text);
    assert!(
        history[0]
            .text
            .contains("[step in_progress] exec: cargo test"),
        "{}",
        history[0].text
    );
    assert!(
        history[0].text.contains("[agent] parser-worker"),
        "{}",
        history[0].text
    );
    assert!(
        history[0].text.contains(&format!("[session] {session}")),
        "{}",
        history[0].text
    );
}

/// The next finished turn, taken as a stream does: read, then sent.
async fn next_turn(
    turns: &crate::agents::alerts::Follow<'_, beep_proto::node::usage::TurnUsage>,
) -> beep_proto::node::usage::TurnUsage {
    let turn = turns.next().await;
    turns.sent();
    turn
}

#[test]
fn a_running_pi_subagent_records_its_child_file_from_progress() {
    let mut live = live();
    live.prompted("Scout");
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "pi-1",
        "name": "subagent", "title": "subagent", "status": "in_progress",
        "rawInput": {"agent": "worker", "task": "Look around"}
    })));
    assert_eq!(live.linkable_calls(0)[0].pi_file, None);

    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "pi-1",
        "rawOutput": {"content": [], "details": {"mode": "single",
            "results": [{"sessionFile": "/s/p/run-9/session.jsonl"}],
            "progress": [
                {"agent": "worker", "sessionFile": "/s/p/run-0/session.jsonl", "status": "running", "toolCount": 3},
                {"agent": "worker", "sessionFile": "/s/p/run-1/session.jsonl", "status": "running"}
            ]}}
    })));
    assert_eq!(
        live.linkable_calls(0)[0].pi_file.as_deref(),
        Some(Path::new("/s/p/run-0/session.jsonl"))
    );
    // pi sends none of the child's calls, so the card counts what progress reports.
    let (entries, _) = live.transcript(10);
    assert!(
        entries.iter().any(|entry| entry.text.contains("[steps] 3")),
        "{entries:?}"
    );
}

#[test]
fn agy_call_mcp_tool_titles_beep_and_non_beep_calls_live() {
    let mut live = live();
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "c1",
        "name": "call_mcp_tool", "title": "MCP Tool remote_run",
        "status": "in_progress", "kind": "execute",
        "rawInput": {
            "ServerName": "beep",
            "ToolName": "remote_run",
            "Arguments": {"machine": "build-box", "command": "cargo test -p app"}
        }
    })));
    assert_eq!(
        live.transcript(10).0[0].text,
        "Beep: Run on build-box: cargo test -p app [in_progress]"
    );
    assert_eq!(
        live.info.state.summary,
        "Beep: Run on build-box: cargo test -p app"
    );

    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "c1",
        "title": "MCP Tool remote_run", "status": "completed",
        "content": [{"type": "content", "content": {"type": "text", "text": "ok"}}]
    })));
    assert_eq!(
        live.transcript(10).0[0].text,
        "Beep: Run on build-box: cargo test -p app [completed]\nok"
    );

    // A non-Beep MCP tool via call_mcp_tool becomes mcp__<server>__<tool>, and
    // keeps that title across later updates carrying the raw "MCP Tool ..." title.
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "c2",
        "name": "call_mcp_tool", "title": "MCP Tool get_issue",
        "status": "in_progress", "kind": "execute",
        "rawInput": {
            "ServerName": "linear",
            "ToolName": "get_issue",
            "Arguments": {"id": "ENG-1"}
        }
    })));
    live.apply(&update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "c2",
        "title": "MCP Tool get_issue", "status": "completed"
    })));
    assert_eq!(
        live.transcript(10).0[1].text,
        "mcp__linear__get_issue [completed]"
    );

    // send_files progress attaches to a running call_mcp_tool invocation too.
    live.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "c3",
        "name": "call_mcp_tool", "title": "MCP Tool send_files",
        "status": "in_progress", "kind": "execute",
        "rawInput": {
            "ServerName": "beep",
            "ToolName": "send_files",
            "Arguments": {"machine": "build-box", "paths": ["/srv/app.bin"]}
        }
    })));
    assert!(live.sending(Sent {
        done: 50,
        total: 100
    }));
    assert_eq!(
        live.transcript(10).0[2].text,
        "Beep: Send 1 file to build-box [in_progress]\n[sent] 50 100"
    );
}
