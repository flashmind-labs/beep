//! What a tool call's content shows in its entry (`output`). An edit's diff
//! is a `[diff]` header with the file and counts, then the changed lines
//! marked `-` and `+` with a little context, as in a unified diff.

use crate::logs::picture::{Picture, picture_of};
use crate::text::cut;
use agent_client_protocol::v1::schema::{ContentBlock, EmbeddedResourceResource, ToolCallContent};
use std::path::Path;

/// The longest entry kept.
pub(crate) const MAX_CALL_ENTRY: usize = 16 * 1024;
/// Unchanged lines kept around a change.
const CONTEXT: usize = 2;
/// The most lines one diff shows.
const MAX_LINES: usize = 80;
/// The longest line kept.
const MAX_LINE: usize = 300;

/// What a tool call's `content` shows.
pub(crate) struct Output {
    /// Its text, cut to an entry's length.
    pub(crate) text: String,
    /// The images among it.
    pub(crate) pictures: Vec<Picture>,
    /// The files it links to.
    pub(crate) links: Vec<String>,
}

/// What a tool call's `content` shows: its text, images and links. An
/// edit's diff shows its changed lines, its path relative to `cwd`.
pub(crate) fn output(content: &[ToolCallContent], cwd: &Path) -> Output {
    let mut pictures = Vec::new();
    let mut links = Vec::new();
    let text = content
        .iter()
        .filter_map(|item| match item {
            ToolCallContent::Content(content) => match &content.content {
                ContentBlock::Text(text) => Some(text.text.clone()),
                ContentBlock::Image(image) => {
                    pictures.extend(picture_of(&image.mime_type, &image.data));
                    None
                }
                ContentBlock::Resource(resource) => {
                    if let EmbeddedResourceResource::BlobResourceContents(blob) = &resource.resource
                    {
                        let mime = blob.mime_type.as_deref().unwrap_or("");
                        pictures.extend(picture_of(mime, &blob.blob));
                    }

                    None
                }
                ContentBlock::ResourceLink(link) => {
                    links.push(link.uri.clone());
                    None
                }
                _ => None,
            },
            ToolCallContent::Diff(diff) => Some(diff_text(
                cwd,
                &diff.path,
                diff.old_text.as_deref(),
                &diff.new_text,
            )),
            ToolCallContent::Terminal(_) => Some("(ran in a terminal)".into()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    Output {
        text: cut(&text, MAX_CALL_ENTRY),
        pictures,
        links,
    }
}

/// The text of a diff of `path`, shown relative to `cwd` when inside it:
///
/// ```text
/// [diff] src/login.rs +2 -1
///  fn check() {
/// -    old();
/// +    new();
/// +    more();
///  }
/// ```
///
/// The counts are every line added and removed; past `MAX_LINES` the rest
/// is one `… N more lines` line. A new file (`old` is `None`) is all
/// additions.
fn diff_text(cwd: &Path, path: &Path, old: Option<&str>, new: &str) -> String {
    let shown = path.strip_prefix(cwd).unwrap_or(path).display().to_string();
    let old: Vec<&str> = old.map(|text| text.lines().collect()).unwrap_or_default();
    let new: Vec<&str> = new.lines().collect();
    let same_start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let same_end = old[same_start..]
        .iter()
        .rev()
        .zip(new[same_start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let removed = &old[same_start..old.len() - same_end];
    let added = &new[same_start..new.len() - same_end];
    let before = &new[same_start.saturating_sub(CONTEXT)..same_start];
    let after_start = new.len() - same_end;
    let after = &new[after_start..(after_start + CONTEXT).min(new.len())];
    let lines = before
        .iter()
        .map(|line| (' ', *line))
        .chain(removed.iter().map(|line| ('-', *line)))
        .chain(added.iter().map(|line| ('+', *line)))
        .chain(after.iter().map(|line| (' ', *line)));
    let mut text = format!("[diff] {shown} +{} -{}", added.len(), removed.len());
    let total = before.len() + removed.len() + added.len() + after.len();

    for (mark, line) in lines.take(MAX_LINES) {
        text.push('\n');
        text.push(mark);
        text.push_str(crate::text::cut_str(line, MAX_LINE));
    }

    if total > MAX_LINES {
        text.push_str(&format!("\n… {} more lines", total - MAX_LINES));
    }

    text
}
