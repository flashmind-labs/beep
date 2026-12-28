use super::*;

#[test]
fn what_the_agent_says_comes_as_clean_html() {
    let said = EntryRow::from(AgentEntry {
        tool: None,
        sent_at: None,
        kind: AgentEntryKind::Agent {},
        text: "See [sqlx #19](https://example.com/19) and `cargo test`.<script>x()</script>".into(),
        fold: None,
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
        fold: None,
    });
    assert_eq!(tool.html, None);
}
