use beep_mesh::machine::codex_login::plain;

/// What every Claude Code OAuth token starts with.
const TOKEN_PREFIX: &str = "sk-ant-oat";

/// The longest line of `claude`'s passed on as the reason it failed.
const REASON_CHARS: usize = 200;

/// Why `claude setup-token` ended without a token: the last line it
/// drew.
pub(super) fn ended_without_token(output: &str) -> String {
    let text = plain(output);
    let last = text
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or_default();
    if last.is_empty() {
        return "Claude Code ended without a token. Paste one instead.".into();
    }

    let short: String = last.chars().take(REASON_CHARS).collect();
    format!("Claude Code ended without a token: {short}")
}

fn token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

/// The OAuth token in `output`, once all of it is there: the line
/// after it must have come, as a token wrapped over several lines
/// goes on in the next.
pub(super) fn token(output: &str) -> Option<String> {
    let text = plain(output);
    let at = text.find(TOKEN_PREFIX)?;
    let mut lines = text[at..].lines();
    let mut token: String = lines
        .next()?
        .chars()
        .take_while(|c| token_char(*c))
        .collect();
    let mut ended = false;

    for line in lines {
        let line = line.trim();

        if !line.is_empty() && line.chars().all(token_char) {
            token.push_str(line);
            continue;
        }
        ended = true;
        break;
    }
    (ended && token.len() > TOKEN_PREFIX.len() + 20).then_some(token)
}

#[cfg(test)]
#[path = "../../tests/agents_accounts_parse.rs"]
mod tests;
