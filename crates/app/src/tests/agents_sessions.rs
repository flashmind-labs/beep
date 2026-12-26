use super::*;
use beep_mesh::MeshError;
use iroh::endpoint::WriteError;
use std::io;

#[test]
fn image_lines_stay_out_of_the_agents_html() {
    let said = EntryRow::from(AgentEntry {
        tool: None,
        sent_at: None,
        kind: AgentEntryKind::Agent {},
        text: "Saved chart.png\n[image: image-0123456789abcdef]".into(),
    });
    let html = said.html.unwrap();
    assert!(html.contains("Saved chart.png"), "{html}");
    assert!(!html.contains("image-0123"), "{html}");
    assert!(said.text.ends_with("[image: image-0123456789abcdef]"));
}

#[test]
fn what_the_agent_says_comes_as_clean_html() {
    let said = EntryRow::from(AgentEntry {
        tool: None,
        sent_at: None,
        kind: AgentEntryKind::Agent {},
        text: "See [sqlx #19](https://example.com/19) and `cargo test`.<script>x()</script>".into(),
    });
    let html = said.html.expect("an agent entry carries its HTML");
    {
        assert!(
            html.contains(r#"<a href="https://example.com/19""#),
            "{html}"
        );
        assert!(html.contains("<code>cargo test</code>"), "{html}");
    }
    assert!(!html.contains("<script"), "{html}");
    let tool = EntryRow::from(AgentEntry {
        tool: None,
        sent_at: None,
        kind: AgentEntryKind::Tool {},
        text: "Read file [completed]".into(),
    });
    assert_eq!(tool.html, None);
}

#[test]
fn what_the_user_wrote_comes_as_markdown_without_beeps_context() {
    let said = EntryRow::from(AgentEntry {
            tool: None,
        sent_at: None,
            kind: AgentEntryKind::User {},
            text: "<beep-context>\nBeep: the tools.\n</beep-context>\n# Review on ~/app\n\n<b>hi</b>\n[image: image-0123456789abcdef]".into(),
        });
    let html = said.html.expect("a user entry carries its HTML");
    assert!(html.contains("<h1>Review on ~/app</h1>"), "{html}");
    assert!(html.contains("&lt;b&gt;hi&lt;/b&gt;"), "{html}");
    assert!(!html.contains("Beep: the tools"), "{html}");
    assert!(!html.contains("image-0123"), "{html}");
}

#[test]
fn child_replies_have_their_own_html_without_changing_the_agents_prompt() {
    let text = "<beep-child id=\"k1\" state=\"finished\">\n[child k1 finished] **Passed**.\nReply with send_to_agent to continue it.\n</beep-child>\nThanks.";
    let row = EntryRow::from(AgentEntry {
        tool: None,
        sent_at: None,
        kind: AgentEntryKind::User {},
        text: text.into(),
    });
    assert_eq!(row.text, text);
    {
        assert_eq!(row.child_html, ["<p><strong>Passed</strong>.</p>\n"]);
        assert_eq!(row.html.as_deref(), Some("<p>Thanks.</p>\n"));
    }
}

#[test]
fn subagent_summary_output_comes_as_clean_markdown_html() {
    let summary = EntryRow::from(AgentEntry {
        tool: None,
        sent_at: None,
        kind: AgentEntryKind::Tool {},
        text: "Investigate timeout [completed]\n\
               [steps] 3\n\
               [step completed] Read src/main.rs\n\
               [agent] explorer\n\
               [model] example-flash\n\
               ## Cause\n\n\
               The worker **timed out** in `src/main.rs:42`.<script>x()</script>\n\
               [image: image-0123456789abcdef]"
            .into(),
    });
    let html = summary.html.expect("summary subagent carries its HTML");
    assert!(html.contains("<h2>Cause</h2>"), "{html}");
    assert!(html.contains("<strong>timed out</strong>"), "{html}");
    assert!(html.contains("<code>src/main.rs:42</code>"), "{html}");
    assert!(!html.contains("<script"), "{html}");
    assert!(!html.contains("image-0123"), "{html}");

    for skipped in [
        "Empty subagent [completed]\n[steps] 2\n[agent] explorer",
        "Native subagent [completed]\n[steps] 2\n[agent] explorer\n[session] subagent:codex:child\n## Done",
        "Child subagent [completed]\n[steps] 1\n[agent] codex on build-box\n[child] s1@build-box idle k1\n[spend] 100 0.01\n## Done",
    ] {
        let row = EntryRow::from(AgentEntry {
            tool: None,
            sent_at: None,
            kind: AgentEntryKind::Tool {},
            text: skipped.into(),
        });
        assert_eq!(row.html, None, "{skipped}");
    }
}

#[test]
fn a_dropped_link_reads_as_lost_and_a_missing_session_as_gone() {
    let stopped = io::Error::from(WriteError::Stopped(0u32.into()));
    let dropped = DesktopError::Mesh(MeshError::Link(stopped.into()));
    assert_eq!(ViewError::from(dropped), ViewError::Lost);
    let offline = DesktopError::Offline("build-box".into());
    assert_eq!(ViewError::from(offline), ViewError::Lost);
    let gone = DesktopError::Api(ApiError::NotFound {});
    assert_eq!(ViewError::from(gone), ViewError::Gone);
    let said = DesktopError::BadRequest("no such agent".into());
    assert_eq!(
        ViewError::from(said),
        ViewError::Failed {
            message: "no such agent".into()
        }
    );
}
