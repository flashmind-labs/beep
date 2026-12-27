//! Pure artifact path classification and Markdown local artifact link extraction.
//!
//! Maps file extensions to native preview targets (`Pdf`, `Model3d`, `Svg`, `Html`,
//! `Image`, `Sheet`, `Diff`, or `CodeText`) and extracts previewable local or relative paths
//! referenced in assistant Markdown replies.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Preview target category for a local file or assistant artifact path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArtifactKind {
    Pdf,
    Model3d,
    Svg,
    Html,
    Media(&'static str),
    Image,
    Sheet,
    Diff,
    CodeText,
}

impl ArtifactKind {
    /// True when the artifact opens in a dedicated rich preview pane rather than plain code/text.
    pub const fn is_previewable(self) -> bool {
        !matches!(self, Self::CodeText)
    }

    /// Short human-readable label for UI badges and toolbars.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Pdf => "PDF",
            Self::Model3d => "3D Model",
            Self::Svg => "SVG",
            Self::Html => "HTML",
            Self::Media(_) => "Media",
            Self::Image => "Image",
            Self::Sheet => "Spreadsheet",
            Self::Diff => "Diff",
            Self::CodeText => "Code",
        }
    }
}

/// Classifies `path` by its file extension (case-insensitive), ignoring trailing `#fragment`,
/// `?query`, or `:line` anchors when present on UTF-8 paths.
pub fn classify_artifact_path(path: &Path) -> ArtifactKind {
    let cleaned = path
        .to_str()
        .map(strip_artifact_anchor)
        .map(Path::new)
        .unwrap_or(path);

    let Some(ext) = cleaned.extension().and_then(|e| e.to_str()) else {
        return ArtifactKind::CodeText;
    };

    match ext.to_ascii_lowercase().as_str() {
        "pdf" => ArtifactKind::Pdf,
        "glb" | "gltf" | "obj" | "stl" => ArtifactKind::Model3d,
        "svg" => ArtifactKind::Svg,
        "html" | "htm" => ArtifactKind::Html,
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" => ArtifactKind::Image,
        "avif" => ArtifactKind::Media("image/avif"),
        "mp4" | "m4v" => ArtifactKind::Media("video/mp4"),
        "webm" => ArtifactKind::Media("video/webm"),
        "mov" => ArtifactKind::Media("video/quicktime"),
        "mp3" => ArtifactKind::Media("audio/mpeg"),
        "wav" => ArtifactKind::Media("audio/wav"),
        "m4a" => ArtifactKind::Media("audio/mp4"),
        "ogg" | "oga" | "opus" => ArtifactKind::Media("audio/ogg"),
        "flac" => ArtifactKind::Media("audio/flac"),
        "xlsx" | "csv" | "tsv" => ArtifactKind::Sheet,
        "diff" | "patch" => ArtifactKind::Diff,
        _ => ArtifactKind::CodeText,
    }
}

/// Strips trailing URL `#fragment`, `?query`, and `:line` / `:start-end` suffixes from a path string.
pub fn strip_artifact_anchor(raw: &str) -> &str {
    let without_hash = raw.split('#').next().unwrap_or(raw);
    let without_query = without_hash.split('?').next().unwrap_or(without_hash);

    if let Some((base, suffix)) = without_query.rsplit_once(':')
        && !base.is_empty()
        && !suffix.is_empty()
        && suffix.chars().all(|c| c.is_ascii_digit() || c == '-')
    {
        return base;
    }

    without_query
}

/// Extracts unique, ordered local or relative previewable artifact paths mentioned in `markdown`.
///
/// Recognizes:
/// - Inline Markdown links and images (`[label](path)`, `![alt](path)`, `[label](<path with spaces>)`)
/// - Reference-style link definitions (`[id]: path`)
/// - Inline code spans naming a previewable file path (`` `artifacts/diagram.svg` ``)
///
/// Ignores fenced code blocks, remote/scheme URLs (`http://`, `https://`, `beep://`, `mailto:`,
/// `data:`, `javascript:`), and non-previewable `CodeText` source links (`src/main.rs:42`).
pub fn extract_artifact_links(markdown: &str) -> Vec<PathBuf> {
    if markdown.trim().is_empty() {
        return Vec::new();
    }

    let mut results = Vec::new();
    let mut seen = HashSet::new();
    let mut active_fence: Option<(char, usize)> = None;

    for line in markdown.lines() {
        if let Some((fence_ch, fence_len)) = active_fence {
            let closes = parse_fence_line(line).is_some_and(|(ch, len, rest)| {
                ch == fence_ch && len >= fence_len && rest.trim().is_empty()
            });
            if closes {
                active_fence = None;
            }
            continue;
        }

        if let Some((ch, len, rest)) = parse_fence_line(line)
            && !(ch == '`' && rest.contains('`'))
        {
            active_fence = Some((ch, len));
            continue;
        }

        if let Some(ref_target) = parse_reference_definition(line) {
            push_candidate(ref_target, false, &mut seen, &mut results);
        }

        scan_prose_line(line, &mut seen, &mut results);
    }

    results
}

fn parse_fence_line(line: &str) -> Option<(char, usize, &str)> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == first).count();
    if count < 3 {
        return None;
    }
    Some((first, count, &trimmed[count..]))
}

fn parse_reference_definition(line: &str) -> Option<&str> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 || !trimmed.starts_with('[') {
        return None;
    }
    let close_bracket = trimmed.find("]:")?;
    if close_bracket <= 1 {
        return None;
    }
    let rest = trimmed[close_bracket + 2..].trim_start();
    if rest.is_empty() {
        return None;
    }
    extract_destination_token(rest).map(|(dest, _)| dest)
}

fn scan_prose_line(line: &str, seen: &mut HashSet<PathBuf>, results: &mut Vec<PathBuf>) {
    let bytes = line.as_bytes();
    let mut idx = 0usize;
    let mut saw_open_bracket = false;

    while idx < bytes.len() {
        match bytes[idx] {
            b'\\' => {
                idx = (idx + 2).min(bytes.len());
            }
            b'`' => {
                let tick_len = bytes[idx..].iter().take_while(|&&b| b == b'`').count();
                let content_start = idx + tick_len;
                if let Some(end_offset) = find_closing_backticks(&bytes[content_start..], tick_len)
                {
                    let span = &line[content_start..content_start + end_offset];
                    push_candidate(span, true, seen, results);
                    idx = content_start + end_offset + tick_len;
                } else {
                    idx = content_start;
                }
            }
            b'[' => {
                saw_open_bracket = true;
                idx += 1;
            }
            b']' if saw_open_bracket && bytes.get(idx + 1) == Some(&b'(') => {
                let after_paren = &line[idx + 2..];
                if let Some((dest, consumed)) = parse_parenthesized_destination(after_paren) {
                    push_candidate(dest, false, seen, results);
                    idx += 2 + consumed;
                } else {
                    idx += 2;
                }
            }
            _ => {
                idx += 1;
            }
        }
    }
}

fn find_closing_backticks(slice: &[u8], tick_len: usize) -> Option<usize> {
    let mut i = 0usize;
    while i < slice.len() {
        if slice[i] == b'`' {
            let run = slice[i..].iter().take_while(|&&b| b == b'`').count();
            if run == tick_len {
                return Some(i);
            }
            i += run;
        } else {
            i += 1;
        }
    }
    None
}

fn parse_parenthesized_destination(after_open_paren: &str) -> Option<(&str, usize)> {
    let trimmed = after_open_paren.trim_start();
    let leading_ws = after_open_paren.len() - trimmed.len();
    let (dest, after_dest_len) = extract_destination_token(trimmed)?;
    let remainder = &trimmed[after_dest_len..];

    // Advance to the closing `)` that ends the `[label](dest "optional title")` construct.
    let mut depth = 1usize;
    let mut in_quote: Option<u8> = None;
    let rem_bytes = remainder.as_bytes();
    let mut i = 0usize;
    while i < rem_bytes.len() {
        let b = rem_bytes[i];
        if b == b'\\' {
            i = (i + 2).min(rem_bytes.len());
            continue;
        }
        if let Some(q) = in_quote {
            if b == q {
                in_quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => in_quote = Some(b),
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some((dest, leading_ws + after_dest_len + i + 1));
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn extract_destination_token(input: &str) -> Option<(&str, usize)> {
    if let Some(inner) = input.strip_prefix('<') {
        let close = inner.find('>')?;
        return Some((&inner[..close], 1 + close + 1));
    }

    let bytes = input.as_bytes();
    let mut depth = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            i = (i + 2).min(bytes.len());
            continue;
        }
        if b.is_ascii_whitespace() {
            break;
        }
        match b {
            b'(' => depth += 1,
            b')' => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }

    (i > 0).then_some((&input[..i], i))
}

fn push_candidate(
    raw: &str,
    from_inline_code: bool,
    seen: &mut HashSet<PathBuf>,
    results: &mut Vec<PathBuf>,
) {
    let Some(path) = normalize_local_artifact_target(raw, from_inline_code) else {
        return;
    };
    if seen.insert(path.clone()) {
        results.push(path);
    }
}

fn normalize_local_artifact_target(raw: &str, from_inline_code: bool) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('?') {
        return None;
    }

    if from_inline_code && !is_clean_code_span_path(trimmed) {
        return None;
    }

    let local_str = if let Some(rest) = strip_case_insensitive_prefix(trimmed, "file://") {
        if strip_case_insensitive_prefix(rest, "localhost/").is_some() {
            &rest["localhost".len()..]
        } else {
            rest
        }
    } else {
        if has_external_scheme(trimmed) {
            return None;
        }
        trimmed
    };

    let clean = strip_artifact_anchor(local_str).trim();
    if clean.is_empty() {
        return None;
    }

    let path = Path::new(clean);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    if stem.is_empty() || stem == "." || stem == ".." {
        return None;
    }

    if !classify_artifact_path(path).is_previewable() {
        return None;
    }

    Some(path.to_path_buf())
}

fn is_clean_code_span_path(span: &str) -> bool {
    !span.chars().any(|c| {
        c.is_whitespace()
            || matches!(
                c,
                '*' | '"'
                    | '\''
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '<'
                    | '>'
                    | '|'
                    | ';'
                    | ','
                    | '='
                    | '$'
                    | '`'
            )
    })
}

fn strip_case_insensitive_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    if text.len() < prefix.len() || !text.is_char_boundary(prefix.len()) {
        return None;
    }
    text[..prefix.len()]
        .eq_ignore_ascii_case(prefix)
        .then_some(&text[prefix.len()..])
}

fn has_external_scheme(target: &str) -> bool {
    if target.starts_with("//") || target.contains("://") {
        return true;
    }

    let Some((scheme, rest)) = target.split_once(':') else {
        return false;
    };

    // Single-letter Windows drive prefix (`C:/...` or `C:\...`).
    if scheme.len() == 1
        && scheme.as_bytes()[0].is_ascii_alphabetic()
        && (rest.starts_with('/') || rest.starts_with('\\'))
    {
        return false;
    }

    // Relative path with a trailing `:line` or `:start-end` suffix (`out/fix.patch:18`).
    if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit() || c == '-') {
        return false;
    }

    let mut chars = scheme.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }

    // Known non-hierarchical URI schemes (without `//`) such as `mailto:`, `data:`, `javascript:`.
    !scheme.contains('.') && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-'))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{
        ArtifactKind, classify_artifact_path, extract_artifact_links, strip_artifact_anchor,
    };

    #[test]
    fn classifies_every_supported_extension_case_insensitively() {
        let cases: &[(&str, ArtifactKind)] = &[
            ("docs/spec.pdf", ArtifactKind::Pdf),
            ("docs/SPEC.PDF", ArtifactKind::Pdf),
            ("docs/spec.Pdf#page=3", ArtifactKind::Pdf),
            ("models/part.glb", ArtifactKind::Model3d),
            ("models/PART.GLB", ArtifactKind::Model3d),
            ("models/scene.gltf", ArtifactKind::Model3d),
            ("models/Scene.GlTf", ArtifactKind::Model3d),
            ("models/mesh.obj", ArtifactKind::Model3d),
            ("models/MESH.OBJ", ArtifactKind::Model3d),
            ("models/bracket.stl", ArtifactKind::Model3d),
            ("models/BRACKET.STL", ArtifactKind::Model3d),
            ("diagrams/flow.svg", ArtifactKind::Svg),
            ("diagrams/FLOW.SVG", ArtifactKind::Svg),
            ("previews/index.html", ArtifactKind::Html),
            ("previews/INDEX.HTML", ArtifactKind::Html),
            ("previews/page.htm", ArtifactKind::Html),
            ("previews/PAGE.HTM", ArtifactKind::Html),
            ("captures/home.png", ArtifactKind::Image),
            ("captures/HOME.PNG", ArtifactKind::Image),
            ("captures/photo.jpg", ArtifactKind::Image),
            ("captures/PHOTO.JPG", ArtifactKind::Image),
            ("captures/photo.jpeg", ArtifactKind::Image),
            ("captures/PHOTO.JPEG", ArtifactKind::Image),
            ("captures/hero.webp", ArtifactKind::Image),
            ("captures/HERO.WEBP", ArtifactKind::Image),
            ("captures/demo.gif", ArtifactKind::Image),
            ("captures/DEMO.GIF", ArtifactKind::Image),
            ("data/budget.xlsx", ArtifactKind::Sheet),
            ("data/PARTS.CSV", ArtifactKind::Sheet),
            ("data/log.tsv", ArtifactKind::Sheet),
            ("changes/fix.diff", ArtifactKind::Diff),
            ("changes/FIX.DIFF", ArtifactKind::Diff),
            ("changes/0001.patch", ArtifactKind::Diff),
            ("changes/0001.PATCH:24", ArtifactKind::Diff),
            ("src/main.rs", ArtifactKind::CodeText),
            ("apps/desktop/src/App.tsx", ArtifactKind::CodeText),
            ("sample.WEBM", ArtifactKind::Media("video/webm")),
            ("clip.m4a", ArtifactKind::Media("audio/mp4")),
            ("photo.avif", ArtifactKind::Media("image/avif")),
            ("README.md", ArtifactKind::CodeText),
            ("Cargo.toml", ArtifactKind::CodeText),
            ("Makefile", ArtifactKind::CodeText),
            (".pdf", ArtifactKind::CodeText),
        ];

        for &(raw, expected) in cases {
            assert_eq!(
                classify_artifact_path(Path::new(raw)),
                expected,
                "unexpected classification for {raw}"
            );
        }

        assert!(ArtifactKind::Pdf.is_previewable());
        assert!(ArtifactKind::Model3d.is_previewable());
        assert!(ArtifactKind::Svg.is_previewable());
        assert!(ArtifactKind::Html.is_previewable());
        assert!(ArtifactKind::Image.is_previewable());
        assert!(ArtifactKind::Diff.is_previewable());
        assert!(!ArtifactKind::CodeText.is_previewable());
        assert_eq!(ArtifactKind::Model3d.label(), "3D Model");
    }

    #[test]
    fn strips_fragments_queries_and_line_anchors() {
        assert_eq!(
            strip_artifact_anchor("reports/q4.pdf#page=2"),
            "reports/q4.pdf"
        );
        assert_eq!(
            strip_artifact_anchor("preview/app.html?dark=1#header"),
            "preview/app.html"
        );
        assert_eq!(
            strip_artifact_anchor("patches/fix.diff:12-28"),
            "patches/fix.diff"
        );
        assert_eq!(strip_artifact_anchor("models/part.glb"), "models/part.glb");
    }

    #[test]
    fn extracts_markdown_links_images_inline_paths_and_skips_external_or_fenced() {
        let reply = "\
Generated the preview artifacts:
- Architecture report: [Open PDF](artifacts/arch-report.pdf#page=2)
- Mesh export: [Housing](<exports/gear housing.GLB> \" Housing Mesh \")
- Diagram: ![System topology](./diagrams/mesh(1).svg)
- HTML mock: [UI Preview](previews/dashboard.html?theme=dark) and duplicate [again](previews/dashboard.html)
- Inline files: `captures/android-home.PNG` plus `.worktrees/fix/review.patch:19`
- Source code (not an artifact preview): [main](src/main.rs:42) and `crates/controller/src/state.rs`
- External links ignored: [Remote PDF](https://example.com/spec.pdf), [Session](beep://session/abc), [Data](data:image/png;base64,AAAA)

[ref-shot]: screens/simulator.webp

```markdown
[Ignored inside fence](fenced/ignored.pdf)
`fenced/ignored.stl`
```
";

        let extracted = extract_artifact_links(reply);
        assert_eq!(
            extracted,
            vec![
                PathBuf::from("artifacts/arch-report.pdf"),
                PathBuf::from("exports/gear housing.GLB"),
                PathBuf::from("./diagrams/mesh(1).svg"),
                PathBuf::from("previews/dashboard.html"),
                PathBuf::from("captures/android-home.PNG"),
                PathBuf::from(".worktrees/fix/review.patch"),
                PathBuf::from("screens/simulator.webp"),
            ]
        );
    }

    #[test]
    fn extracts_nested_badge_links_and_file_uris_while_rejecting_globs() {
        let md = "\
[![Thumb](thumbs/card.jpg)](reports/full.pdf)
Local URI: [ Diagram ](file:///srv/work/out/graph.svg)
Not paths: `*.pdf`, `render(\"test.png\")`, `.svg`, `#section`
";
        let extracted = extract_artifact_links(md);
        assert_eq!(
            extracted,
            vec![
                PathBuf::from("thumbs/card.jpg"),
                PathBuf::from("reports/full.pdf"),
                PathBuf::from("/srv/work/out/graph.svg"),
            ]
        );
    }
}
