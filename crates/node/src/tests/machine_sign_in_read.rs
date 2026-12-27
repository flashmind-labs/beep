use super::*;

const CLAUDE_URL: &str = "https://claude.com/cai/oauth/authorize?code=true&client_id=00000000-0000-0000-0000-000000000000&response_type=code&redirect_uri=https%3A%2F%2Fplatform.claude.com%2Foauth%2Fcode%2Fcallback&scope=user%3Ainference&code_challenge=abc&code_challenge_method=S256&state=xyz";

/// What `claude auth login` 2.1 prints on pipes.
fn claude_login() -> String {
    format!(
        "Opening browser to sign in\u{2026}\nIf the browser didn't open, visit: {CLAUDE_URL}\nPaste code here if prompted > "
    )
}

#[test]
fn claude_gives_its_link_and_asks_for_a_code() {
    assert_eq!(
        prompt(Tool::Claude, &claude_login()),
        Some(State::Waiting {
            url: CLAUDE_URL.into(),
            code: None,
            asks_code: true,
        })
    );
    // The link's line has not ended yet.
    let half = format!("If the browser didn't open, visit: {}", &CLAUDE_URL[..60]);
    assert_eq!(prompt(Tool::Claude, &half), None);
}

#[test]
fn only_the_agents_own_links_are_passed_on() {
    let openai = hosts(Tool::Codex);
    assert!(link("https://auth.openai.com/codex/device", openai).is_some());
    assert!(link("(https://chatgpt.com/device).", openai).is_some());
    assert_eq!(link("http://auth.openai.com/codex/device", openai), None);
    assert_eq!(link("https://openai.com.example.net/device", openai), None);
    assert_eq!(
        link("https://example.com/claude.com", hosts(Tool::Claude)),
        None
    );
}
