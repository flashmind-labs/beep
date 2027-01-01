use beep_mesh::machine::codex_login::{is_code, plain};
use beep_proto::node::sign_in::{State, Tool};

/// The longest line of the agent's passed on as the reason it failed.
const REASON_CHARS: usize = 200;

/// Where each agent sends the user: only these links are passed on.
fn hosts(tool: Tool) -> &'static [&'static str] {
    match tool {
        Tool::Claude => &["claude.com", "claude.ai", "anthropic.com"],
        Tool::Codex | Tool::Opencode => &["openai.com", "chatgpt.com"],
        Tool::Agy => &["accounts.google.com"],
        Tool::Grok => &["x.ai"],
    }
}

/// The link (and code) in what the agent printed so far, once the
/// lines that hold them are complete.
pub(super) fn prompt(tool: Tool, output: &str) -> Option<State> {
    let text = plain(output);
    // Only whole lines: the rest may still be on its way.
    let done = &text[..text.rfind('\n')?];
    let words = || done.split_whitespace();
    let url = words().find_map(|word| link(word, hosts(tool)))?;

    match tool {
        Tool::Claude | Tool::Agy => Some(State::Waiting {
            url,
            code: None,
            asks_code: true,
        }),
        Tool::Codex | Tool::Opencode | Tool::Grok => {
            let code = words()
                .map(|word| word.trim_end_matches(['.', ',']))
                .find(|word| is_code(word))?;
            Some(State::Waiting {
                url,
                code: Some(code.to_owned()),
                asks_code: false,
            })
        }
    }
}

/// `word` when it is an https link to one of `hosts` or under them.
pub(super) fn link(word: &str, hosts: &[&str]) -> Option<String> {
    let word = word.trim_matches(['.', ',', ')', '(', '"', '\'', '<', '>']);
    let rest = word.strip_prefix("https://")?;
    let host = rest
        .split(['/', '?', '#', ':'])
        .next()?
        .to_ascii_lowercase();
    let theirs = hosts
        .iter()
        .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")));
    let clean = word.chars().all(|c| c.is_ascii_graphic());
    (theirs && clean).then(|| word.to_owned())
}

/// What Claude Code asks with, on the line its answer then goes on.
const CLAUDE_ASKS: &str = "Paste code here if prompted >";

/// Why the sign-in ended: the last line the agent printed in words.
pub(super) fn failure(name: &str, output: &str) -> String {
    action_failure(name, "sign in", output)
}

/// Why a sign-out failed: the last line the agent printed in words.
pub(super) fn sign_out_failure(name: &str, output: &str) -> String {
    action_failure(name, "sign out", output)
}

fn action_failure(name: &str, action: &str, output: &str) -> String {
    let text = plain(output);
    let last = text
        .lines()
        .map(|line| {
            let line = line.trim();
            line.strip_prefix(CLAUDE_ASKS).map_or(line, str::trim)
        })
        // Not Antigravity's JSON events either: its reason is the line before.
        .rfind(|line| !line.is_empty() && !line.starts_with("WARNING") && !line.starts_with('{'))
        .unwrap_or_default();
    if last.is_empty() {
        return format!("{name} could not {action}.");
    }

    let short: String = last.chars().take(REASON_CHARS).collect();
    format!("{name} could not {action}: {short}")
}

#[cfg(test)]
#[path = "../../tests/machine_sign_in_read.rs"]
mod tests;
