//! Text helpers shared by the agents modules.

use regex::{Regex, RegexBuilder};

/// `text` cut to at most `max` bytes, on a character boundary.
pub(crate) fn cut(text: &str, max: usize) -> String {
    let mut out = String::new();
    push_cut(&mut out, text, max);
    out
}

pub(crate) fn push_cut(out: &mut String, text: &str, max: usize) {
    out.push_str(cut_str(text, max.saturating_sub(out.len())));
}

/// The start of `text` up to `max` bytes, on a character boundary.
pub(crate) fn cut_str(text: &str, max: usize) -> &str {
    &text[..text.floor_char_boundary(max)]
}

/// The longest session id accepted.
const MAX_ID: usize = 128;

/// An id that cannot name anything outside a store: letters, digits, `-`
/// and `_`, so no separator, no dot and no `..`.
pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The regex a log query searches with: `search` as given when `regex`,
/// else matched literally.
pub(crate) fn search_pattern(search: Option<&str>, regex: bool) -> anyhow::Result<Option<Regex>> {
    search
        .map(|search| {
            anyhow::ensure!(search.len() <= 4096, "search must be at most 4096 bytes");
            let pattern = if regex {
                search.to_owned()
            } else {
                regex::escape(search)
            };

            Ok(RegexBuilder::new(&pattern)
                .size_limit(1024 * 1024)
                .build()?)
        })
        .transpose()
}
