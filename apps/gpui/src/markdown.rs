//! Transcript message rendering with native GPUI Markdown, native OpenUI blocks,
//! and compact collapsible tool steps.

use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use beep_controller::state::ToolStep;
use beep_controller::{ChatEntry, ChatEntryKind};
use gpui_kit::base::{
    MarkdownExtensions, MarkdownNode, MarkdownParseContext, MarkdownPlugin, SelectableText,
    TextView, TextViewStyle, markdown_ast::Node,
};
use gpui_kit::{
    AnyElement, App, ClipboardItem, ElementId, FontStyle, FontWeight, HighlightStyle, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, Window, div, px, rems, rgb,
};

use crate::icons;
use crate::openui_view::{OpenUiActionCallback, OpenUiDoc, parse_openui_block, render_openui_doc};
use crate::theme::{BeepPalette, RADIUS_MD, RADIUS_SM, RADIUS_XS, mono_font, sans_font};

/// Maximum entries retained per thread-local transcript Markdown/prompt parse cache.
const MARKDOWN_CACHE_CAPACITY: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct TranscriptCacheKey {
    entry_id_hash: u64,
    text_len: usize,
    text_hash: u64,
}

impl TranscriptCacheKey {
    fn new(entry_id: &str, text: &str) -> Self {
        Self {
            entry_id_hash: hash_str_u64(entry_id),
            text_len: text.len(),
            text_hash: hash_str_u64(text),
        }
    }
}

fn hash_str_u64(s: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    s.hash(&mut hasher);
    hasher.finish()
}

struct BoundedLruCache<K, V> {
    capacity: usize,
    clock: u64,
    entries: HashMap<K, (V, u64)>,
}

impl<K, V> BoundedLruCache<K, V>
where
    K: Copy + Eq + Hash,
    V: Clone,
{
    fn with_capacity(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            capacity: cap,
            clock: 0,
            entries: HashMap::with_capacity(cap),
        }
    }

    fn next_tick(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    fn get(&mut self, key: &K) -> Option<V> {
        let tick = self.next_tick();
        let (value, last_used) = self.entries.get_mut(key)?;
        *last_used = tick;
        Some(value.clone())
    }

    fn insert(&mut self, key: K, value: V) {
        let tick = self.next_tick();
        if let Some((slot, last_used)) = self.entries.get_mut(&key) {
            *slot = value;
            *last_used = tick;
            return;
        }

        if self.entries.len() >= self.capacity
            && let Some(evict_key) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, last_used))| *last_used)
                .map(|(k, _)| *k)
        {
            self.entries.remove(&evict_key);
        }

        self.entries.insert(key, (value, tick));
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

thread_local! {
    static ASSISTANT_SEGMENTS_CACHE: RefCell<
        BoundedLruCache<TranscriptCacheKey, Arc<[AssistantMarkdownSegment]>>,
    > = RefCell::new(BoundedLruCache::with_capacity(MARKDOWN_CACHE_CAPACITY));
    static PROMPT_PARTS_CACHE: RefCell<BoundedLruCache<TranscriptCacheKey, Arc<[PromptPart]>>> =
        RefCell::new(BoundedLruCache::with_capacity(MARKDOWN_CACHE_CAPACITY));
    static PREPROCESSED_MD_CACHE: RefCell<BoundedLruCache<TranscriptCacheKey, SharedString>> =
        RefCell::new(BoundedLruCache::with_capacity(MARKDOWN_CACHE_CAPACITY));
}

/// Returns cached [`AssistantMarkdownSegment`] items with `preprocess_beep_markdown` already
/// applied to every `Markdown` segment, computing once per `(entry_id, markdown)` snapshot and
/// returning an O(1) `Arc::clone` on subsequent frames.
pub fn cached_assistant_segments(
    entry_id: &str,
    markdown: &str,
) -> Arc<[AssistantMarkdownSegment]> {
    let key = TranscriptCacheKey::new(entry_id, markdown);
    if let Some(hit) = ASSISTANT_SEGMENTS_CACHE.with(|cache| cache.borrow_mut().get(&key)) {
        return hit;
    }

    let computed: Arc<[AssistantMarkdownSegment]> = split_assistant_markdown(markdown)
        .into_iter()
        .map(|segment| match segment {
            AssistantMarkdownSegment::Markdown(md_text) => {
                AssistantMarkdownSegment::Markdown(preprocess_beep_markdown(&md_text))
            }
            AssistantMarkdownSegment::OpenUi(doc) => AssistantMarkdownSegment::OpenUi(doc),
        })
        .collect::<Vec<_>>()
        .into();

    ASSISTANT_SEGMENTS_CACHE.with(|cache| {
        cache.borrow_mut().insert(key, Arc::clone(&computed));
    });
    computed
}

/// Returns cached [`PromptPart`] items for a user prompt entry, parsing XML protocol tags once
/// per `(entry_id, text)` snapshot and returning an O(1) `Arc::clone` on subsequent frames.
pub fn cached_prompt_parts(entry_id: &str, text: &str) -> Arc<[PromptPart]> {
    let key = TranscriptCacheKey::new(entry_id, text);
    if let Some(hit) = PROMPT_PARTS_CACHE.with(|cache| cache.borrow_mut().get(&key)) {
        return hit;
    }

    let computed: Arc<[PromptPart]> = split_prompt_parts(text).into();
    PROMPT_PARTS_CACHE.with(|cache| {
        cache.borrow_mut().insert(key, Arc::clone(&computed));
    });
    computed
}

/// Returns cached `preprocess_beep_markdown` output as a [`SharedString`] for secondary Markdown
/// bodies (such as expanded `<beep-child>` and `<from-session>` rows).
pub fn cached_preprocessed_markdown(entry_id: &str, markdown: &str) -> SharedString {
    let key = TranscriptCacheKey::new(entry_id, markdown);
    if let Some(hit) = PREPROCESSED_MD_CACHE.with(|cache| cache.borrow_mut().get(&key)) {
        return hit;
    }

    let computed = SharedString::from(preprocess_beep_markdown(markdown));
    PREPROCESSED_MD_CACHE.with(|cache| {
        cache.borrow_mut().insert(key, computed.clone());
    });
    computed
}

/// Optional callback invoked when a Markdown hyperlink is clicked inside an assistant turn.
pub type MarkdownLinkCallback = Arc<dyn Fn(&str, &mut Window, &mut App) + Send + Sync>;

/// Contiguous segment of an assistant message: standard Markdown prose/code or a validated
/// declarative [`OpenUiDoc`] parsed from a fenced ```` ```openui ```` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssistantMarkdownSegment {
    Markdown(String),
    OpenUi(OpenUiDoc),
}

enum ActiveFence<'a> {
    Other {
        ch: char,
        len: usize,
    },
    OpenUi {
        ch: char,
        len: usize,
        raw_lines: Vec<&'a str>,
        body_lines: Vec<&'a str>,
    },
}

/// Splits assistant Markdown around top-level ```` ```openui ```` fenced blocks.
///
/// Valid `openui` blocks produce [`AssistantMarkdownSegment::OpenUi`]; malformed or unclosed
/// `openui` blocks fall back gracefully into [`AssistantMarkdownSegment::Markdown`] so
/// `TextView::markdown` renders the raw code block without losing output.
pub fn split_assistant_markdown(markdown: &str) -> Vec<AssistantMarkdownSegment> {
    if markdown.trim().is_empty() {
        return Vec::new();
    }

    let mut segments = Vec::new();
    let mut prose_lines: Vec<&str> = Vec::new();
    let mut active_fence: Option<ActiveFence<'_>> = None;

    for line in markdown.lines() {
        match active_fence.take() {
            None => {
                if let Some((ch, len, rest)) = parse_fence_line(line)
                    && !(ch == '`' && rest.contains('`'))
                {
                    let lang = rest.split_whitespace().next().unwrap_or("");
                    if lang.eq_ignore_ascii_case("openui") {
                        active_fence = Some(ActiveFence::OpenUi {
                            ch,
                            len,
                            raw_lines: vec![line],
                            body_lines: Vec::new(),
                        });
                        continue;
                    }
                    prose_lines.push(line);
                    active_fence = Some(ActiveFence::Other { ch, len });
                    continue;
                }
                prose_lines.push(line);
            }
            Some(ActiveFence::Other { ch, len }) => {
                prose_lines.push(line);
                let closes = parse_fence_line(line)
                    .is_some_and(|(c, l, rest)| c == ch && l >= len && rest.trim().is_empty());
                if !closes {
                    active_fence = Some(ActiveFence::Other { ch, len });
                }
            }
            Some(ActiveFence::OpenUi {
                ch,
                len,
                mut raw_lines,
                mut body_lines,
            }) => {
                let closes = parse_fence_line(line)
                    .is_some_and(|(c, l, rest)| c == ch && l >= len && rest.trim().is_empty());
                if closes {
                    raw_lines.push(line);
                    let inner = body_lines.join("\n");
                    match parse_openui_block(&inner) {
                        Ok(doc) => {
                            flush_prose_segment(&mut prose_lines, &mut segments);
                            segments.push(AssistantMarkdownSegment::OpenUi(doc));
                        }
                        Err(_) => {
                            prose_lines.extend(raw_lines);
                        }
                    }
                } else {
                    raw_lines.push(line);
                    body_lines.push(line);
                    active_fence = Some(ActiveFence::OpenUi {
                        ch,
                        len,
                        raw_lines,
                        body_lines,
                    });
                }
            }
        }
    }

    if let Some(ActiveFence::OpenUi { raw_lines, .. }) = active_fence {
        prose_lines.extend(raw_lines);
    }
    flush_prose_segment(&mut prose_lines, &mut segments);

    segments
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

fn flush_prose_segment(prose_lines: &mut Vec<&str>, segments: &mut Vec<AssistantMarkdownSegment>) {
    if prose_lines.is_empty() {
        return;
    }
    let joined = prose_lines.join("\n");
    prose_lines.clear();
    if !joined.trim().is_empty() {
        segments.push(AssistantMarkdownSegment::Markdown(joined));
    }
}

/// Renders a single transcript entry according to its kind.
pub fn render_chat_entry(entry: &ChatEntry, palette: &BeepPalette) -> AnyElement {
    render_chat_entry_interactive(entry, palette, None, None)
}

/// Renders a transcript entry with optional interactive callbacks for native OpenUI action buttons
/// and Markdown hyperlinks.
pub fn render_chat_entry_interactive(
    entry: &ChatEntry,
    palette: &BeepPalette,
    on_openui_action: Option<OpenUiActionCallback>,
    on_link_click: Option<MarkdownLinkCallback>,
) -> AnyElement {
    match &entry.kind {
        ChatEntryKind::User => render_user_entry(entry, palette),
        ChatEntryKind::Assistant {
            agent,
            model,
            tools,
        } => render_assistant_entry(
            entry,
            agent,
            model.as_deref(),
            tools,
            palette,
            on_openui_action,
            on_link_click,
        ),
        ChatEntryKind::SystemNote => render_system_note(entry, palette),
        ChatEntryKind::Error => render_error_entry(entry, palette),
    }
}

fn emphasis_color(palette: &BeepPalette) -> Hsla {
    if palette.dark {
        rgb(0xF0F2F5).into()
    } else {
        palette.fg
    }
}

fn inline_code_colors(palette: &BeepPalette) -> (Hsla, Hsla) {
    if palette.dark {
        (palette.fg, Hsla::from(rgb(0xFFFFFF)).opacity(0.07))
    } else {
        (palette.fg, Hsla::from(rgb(0x000000)).opacity(0.06))
    }
}

fn fence_surface_colors(palette: &BeepPalette) -> (Hsla, Hsla, Hsla) {
    if palette.dark {
        (
            palette.bg_surface,
            palette.bg_elevated,
            palette.card_border(),
        )
    } else {
        (palette.bg_sidebar, palette.bg_elevated, palette.border)
    }
}

/// Transcript styles matching original Beep `.dcoderen.agent.md` typography and spacing.
pub fn beep_markdown_style(palette: &BeepPalette) -> TextViewStyle {
    let link = palette.link;
    let heading = emphasis_color(palette);
    let (code_fg, code_bg) = inline_code_colors(palette);
    let (fence_bg, _, fence_border) = fence_surface_colors(palette);
    let code_block = StyleRefinement::default()
        .bg(fence_bg)
        .border_1()
        .border_color(fence_border)
        .rounded(px(RADIUS_SM))
        .px(px(12.0))
        .py(px(9.0))
        .font_family(mono_font())
        .text_size(px(12.0))
        .line_height(px(18.0));

    TextViewStyle::default()
        .with_foreground(palette.fg)
        .with_muted_foreground(palette.muted)
        .with_link(link)
        .with_link_hover(link)
        .with_selection(palette.accent.opacity(0.32))
        .with_code_background(fence_bg)
        .with_border(palette.border)
        .with_paragraph_gap(rems(12.0 / 16.0))
        .with_list_style(
            StyleRefinement::default()
                .min_w(px(18.0))
                .pr(px(6.0))
                // GPUI adds a quarter em before each subsequent item; keep 4px net gap.
                .pb(px(4.0 - 14.0 * 0.25))
                .text_color(palette.muted),
        )
        .with_blockquote_style(
            StyleRefinement::default()
                .border_l_2()
                .border_color(palette.border_strong)
                .pl(px(10.0))
                .py(px(1.0))
                .text_color(palette.muted),
        )
        .with_heading(move |level| {
            let (size, line_height, pt_px, pb_px) = match level {
                1 => (px(16.5), px(24.0), px(8.0), px(4.0)),
                2 => (px(15.5), px(22.5), px(7.0), px(4.0)),
                3 => (px(14.5), px(21.5), px(6.0), px(3.0)),
                _ => (px(14.0), px(20.5), px(4.0), px(2.0)),
            };
            StyleRefinement::default()
                .text_size(size)
                .text_color(heading)
                .line_height(line_height)
                .font_weight(FontWeight::SEMIBOLD)
                .pt(pt_px)
                .pb(pb_px)
        })
        .with_code_block(code_block)
        .with_table(
            StyleRefinement::default()
                .rounded(px(RADIUS_XS))
                .text_size(px(13.0))
                .line_height(px(19.0)),
        )
        .with_table_head(
            StyleRefinement::default()
                .bg(palette.dark_tint(0.025, palette.bg_sidebar))
                .font_family(mono_font())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(palette.muted),
        )
        .with_table_cell(StyleRefinement::default().px(px(10.0)).py(px(6.0)))
        .with_table_row_hover(palette.bg_hover)
        .with_inline_code(HighlightStyle {
            background_color: Some(code_bg),
            color: Some(code_fg),
            font_weight: Some(FontWeight::NORMAL),
            font_style: Some(FontStyle::Normal),
            ..Default::default()
        })
        .with_inline_code_style(beep_inline_code_style(palette))
        .with_dark(palette.dark)
}

/// Borderless translucent inline code pill matching `.dcoderen.agent.md :not(pre) > code`.
pub fn beep_inline_code_style(palette: &BeepPalette) -> StyleRefinement {
    let (fg, bg) = inline_code_colors(palette);
    StyleRefinement::default()
        .font_family(mono_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(12.5))
        .text_color(fg)
        .bg(bg)
        .rounded(px(RADIUS_SM))
        .px(px(4.5))
        .py(px(1.0))
}

// Inline plugins wrap as one unit. Leave long or mixed-format emphasis to TextView.
struct LeadIn(Hsla);

impl MarkdownPlugin for LeadIn {
    fn name(&self) -> &str {
        "lead-in"
    }

    fn parse(&self, node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let Node::Strong(strong) = node else {
            return None;
        };
        let [Node::Text(text)] = strong.children.as_slice() else {
            return None;
        };
        let prefix = cx
            .source()
            .get(..node.position()?.start.offset)?
            .rsplit('\n')
            .next()?
            .trim();
        if !matches!(prefix, "" | "-" | "*" | "+") && !prefix.ends_with('.') {
            return None;
        }
        if text.value.len() > 36 || text.value.contains('\n') {
            return None;
        }
        Some(MarkdownNode::new(self.name(), ()).text(text.value.clone()))
    }

    fn render(&self, node: &MarkdownNode, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(self.0)
            .child(node.as_text().to_owned())
    }
}

struct CodeFence {
    language: SharedString,
    code: SharedString,
}

fn transcript_extensions(palette: BeepPalette) -> MarkdownExtensions {
    let (fence_bg, header_bg, fence_border) = fence_surface_colors(&palette);
    MarkdownExtensions::default()
        .plugin(LeadIn(emphasis_color(&palette)))
        .block_parser(|node, cx| {
            let Node::Code(block) = node else { return None };
            let language = block
                .lang
                .as_deref()
                .and_then(|lang| lang.split_whitespace().next())
                .unwrap_or("")
                .to_owned();
            let code = SharedString::from(block.value.clone());
            Some(
                MarkdownNode::new(
                    "code-fence",
                    CodeFence {
                        language: language.into(),
                        code: code.clone(),
                    },
                )
                .text(code)
                .markdown(cx.node_source(node)?.to_owned()),
            )
        })
        .block_renderer("code-fence", move |node, window, cx| {
            let Some(fence) = node.data::<CodeFence>() else {
                return div().child(node.as_text().to_owned());
            };
            let offset = node.source_range().map_or(0, |span| span.start);
            let copied_state = window.use_keyed_state(("fence-copied", offset), cx, |_, _| false);
            let is_copied = *copied_state.read(cx);
            let copy_code = fence.code.clone();
            let copy_state = copied_state.clone();
            let copy_btn_id =
                ElementId::Name(SharedString::from(format!("fence-copy-btn-{offset}")));
            let copy_hover_bg = palette.dark_tint(0.08, palette.bg_hover);

            let copy_btn = div()
                .id(copy_btn_id)
                .flex_shrink_0()
                .h(px(18.0))
                .px(px(6.0))
                .rounded(px(RADIUS_SM))
                .cursor_pointer()
                .hover(move |s| s.bg(copy_hover_bg).text_color(palette.fg))
                .flex()
                .items_center()
                .justify_center()
                .font_family(mono_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(10.5))
                .line_height(px(14.0))
                .text_color(if is_copied { palette.ok } else { palette.dim })
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_code.to_string()));
                    copy_state.update(cx, |copied, cx| {
                        *copied = true;
                        cx.notify();
                    });
                })
                .child(if is_copied { "Copied" } else { "Copy" });

            div()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .border_1()
                .border_color(fence_border)
                .rounded(px(RADIUS_SM))
                .bg(fence_bg)
                .font_family(mono_font())
                .child(
                    div()
                        .w_full()
                        .h(px(24.0))
                        .debug_selector(|| "fence-language".into())
                        .px(px(12.0))
                        .bg(header_bg)
                        .border_b_1()
                        .border_color(palette.border)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(11.0))
                                .line_height(px(16.0))
                                .text_color(palette.muted)
                                .child(fence.language.clone()),
                        )
                        .child(copy_btn),
                )
                .child(
                    div()
                        .w_full()
                        .px(px(12.0))
                        .py(px(9.0))
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(palette.fg)
                        .child(
                            SelectableText::new(("fence", offset), fence.code.clone())
                                .selection_color(palette.accent.opacity(0.32)),
                        ),
                )
        })
        .parser_revision(2)
}

pub(crate) fn transcript_markdown(
    id: ElementId,
    text: SharedString,
    style: TextViewStyle,
    palette: &BeepPalette,
) -> TextView {
    TextView::markdown(id, text)
        .selectable(true)
        .style(style)
        .markdown_extensions(transcript_extensions(*palette))
        .w_full()
        .font_family(sans_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(14.0))
        .line_height(px(23.0))
        .text_color(palette.fg)
}

/// Segment of a user prompt entry split around Beep and Claude protocol XML tags
/// (`<system-reminder>`, `<beep-context>`, `<from-session>`, `<beep-child>`,
/// `<cross-session-message>`, and `<agent-message>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptPart {
    User(String),
    Context(String),
    Session {
        id: String,
        name: String,
        text: String,
    },
    Child {
        id: String,
        name: String,
        state: String,
        text: String,
    },
}

const PROMPT_TAG_NAMES: [&str; 6] = [
    "system-reminder",
    "beep-context",
    "from-session",
    "beep-child",
    "cross-session-message",
    "agent-message",
];

/// Reference to a standalone `[image: <name>]` attachment line extracted from transcript text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptImageRef {
    /// 16-char lowercase hex key when the marker is `[image: image-<16-hex>]`.
    pub key: Option<String>,
    /// Raw name inside `[image: <name>]` (e.g. `image-edca83d523089cac` or `photo.png`).
    pub name: String,
}

/// Cleaned transcript text with standalone `[image: <name>]` lines stripped out in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedPromptImages {
    pub text: String,
    pub images: Vec<TranscriptImageRef>,
}

/// Extracts standalone `[image: <name>]` lines from transcript text (matching original Beep's
/// `imageLines`), stripping removed marker lines and stray surrounding blank lines while keeping
/// inline prose mentions untouched.
pub fn extract_transcript_images(text: &str) -> ExtractedPromptImages {
    if !text.contains("[image: ") {
        return ExtractedPromptImages {
            text: text.trim_end().to_owned(),
            images: Vec::new(),
        };
    }

    let mut kept: Vec<&str> = Vec::new();
    let mut images: Vec<TranscriptImageRef> = Vec::new();
    let mut prev_removed = false;

    for raw_line in text.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some(img_ref) = parse_transcript_image_line(line) {
            images.push(img_ref);
            prev_removed = true;
        } else {
            if prev_removed
                && line.trim().is_empty()
                && kept.last().is_some_and(|prev| prev.trim().is_empty())
            {
                continue;
            }
            kept.push(line);
            prev_removed = false;
        }
    }

    if images.is_empty() {
        return ExtractedPromptImages {
            text: text.trim_end().to_owned(),
            images,
        };
    }

    let start = kept
        .iter()
        .position(|line| !line.trim().is_empty())
        .unwrap_or(kept.len());
    let end = kept
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .map_or(0, |idx| idx + 1);
    let cleaned = if start < end {
        kept[start..end].join("\n").trim_end().to_owned()
    } else {
        String::new()
    };

    ExtractedPromptImages {
        text: cleaned,
        images,
    }
}

fn parse_transcript_image_line(line: &str) -> Option<TranscriptImageRef> {
    let trimmed = line.trim();
    let inner = trimmed.strip_prefix("[image: ")?.strip_suffix(']')?;
    let name = inner.trim();
    if name.is_empty() || name.contains(']') {
        return None;
    }
    Some(TranscriptImageRef {
        key: parse_image_hex_key(name),
        name: name.to_owned(),
    })
}

fn parse_image_hex_key(name: &str) -> Option<String> {
    let hex = name.strip_prefix("image-")?;
    if hex.len() == 16
        && hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Some(hex.to_owned())
    } else {
        None
    }
}

/// Splits a prompt transcript entry into [`PromptPart`] segments, faithfully ported from
/// original Beep `promptParts` (`apps/desktop/src/stores/agents/promptparts-state.ts`).
pub fn split_prompt_parts(text: &str) -> Vec<PromptPart> {
    let mut parts = Vec::new();
    let push_user = |s: &str, out: &mut Vec<PromptPart>| {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            out.push(PromptPart::User(trimmed.to_owned()));
        }
    };

    let mut rest = text;

    loop {
        let mut search_from = 0usize;
        let found = loop {
            let Some((rel_idx, tag)) = find_next_prompt_open_tag(&rest[search_from..]) else {
                break None;
            };
            let idx = search_from + rel_idx;

            // Backticked mentions like `` `<beep-child>` `` in user prose are not protocol tags.
            if idx > 0 && rest.as_bytes()[idx - 1] == b'`' {
                search_from = idx + 1 + tag.len();
                continue;
            }

            // Users write about `<system-reminder>` too: only a closed one is Beep's.
            if tag == "system-reminder" && !rest[idx..].contains("</system-reminder>") {
                search_from = idx + 1 + tag.len();
                continue;
            }

            // Bare `<tag>` in user prose without attributes and without a closing tag stays user text.
            let after_name = idx + 1 + tag.len();
            if let Some(rel_gt) = rest[after_name..].find('>') {
                let head = &rest[after_name..after_name + rel_gt];
                let body = &rest[after_name + rel_gt + 1..];
                let close = format!("</{tag}>");
                if head.trim().is_empty() && !body.contains(&close) {
                    search_from = after_name + rel_gt + 1;
                    continue;
                }
            }

            break Some((idx, tag));
        };

        let Some((idx, tag)) = found else {
            push_user(rest, &mut parts);
            return parts;
        };

        push_user(&rest[..idx], &mut parts);

        let after_name = idx + 1 + tag.len();
        let Some(rel_head_end) = rest[after_name..].find('>') else {
            push_user(&rest[idx..], &mut parts);
            return parts;
        };

        let head_end = after_name + rel_head_end;
        let head = &rest[after_name..head_end];
        let body = &rest[head_end + 1..];
        let close = format!("</{tag}>");

        let (inner, next_rest) = match body.find(&close) {
            Some(end) => (body[..end].trim(), &body[end + close.len()..]),
            None => (body.trim(), ""),
        };
        rest = next_rest;

        let part = match tag {
            "system-reminder" | "beep-context" => PromptPart::Context(inner.to_owned()),
            "beep-child" => PromptPart::Child {
                id: extract_tag_attribute(head, "id"),
                name: extract_tag_attribute(head, "name"),
                state: extract_tag_attribute(head, "state"),
                text: inner.to_owned(),
            },
            "from-session" => PromptPart::Session {
                id: extract_tag_attribute(head, "id"),
                name: extract_tag_attribute(head, "name"),
                text: inner.to_owned(),
            },
            _ => PromptPart::Session {
                id: extract_tag_attribute(head, "from"),
                name: extract_tag_attribute(head, "from-name"),
                text: inner.to_owned(),
            },
        };
        parts.push(part);
    }
}

fn find_next_prompt_open_tag(haystack: &str) -> Option<(usize, &'static str)> {
    let bytes = haystack.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let after_lt = &haystack[i + 1..];
            for &tag in &PROMPT_TAG_NAMES {
                if let Some(rem) = after_lt.strip_prefix(tag)
                    && matches!(rem.as_bytes().first(), Some(b' ' | b'>'))
                {
                    return Some((i, tag));
                }
            }
        }
        i += 1;
    }
    None
}

fn extract_tag_attribute(head: &str, name: &str) -> String {
    let needle = format!(" {name}=\"");
    let Some(start) = head.find(&needle) else {
        return String::new();
    };
    let val_start = start + needle.len();
    let Some(val_end) = head[val_start..].find('"') else {
        return String::new();
    };
    unescape_xml_attr(&head[val_start..val_start + val_end])
}

fn unescape_xml_attr(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_owned();
    }
    raw.replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Rewrites standalone backticked relative file-path code spans and bare anchored file paths
/// (`src/main.rs:42`, `apps/gpui/src/lib.rs#L10-L20`) outside fenced code blocks and existing
/// Markdown links into compact clickable `[basename:line](full/path:line)` links.
pub fn preprocess_beep_markdown(md: &str) -> String {
    if !md.contains('`') && !md.contains(':') && !md.contains("#L") {
        return md.to_owned();
    }

    let mut out = String::with_capacity(md.len());
    let mut active_fence: Option<(char, usize)> = None;

    for raw_line in md.split_inclusive('\n') {
        let (line, ending) = split_line_ending(raw_line);

        if let Some((fence_ch, fence_len)) = active_fence {
            out.push_str(line);
            out.push_str(ending);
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
            out.push_str(line);
            out.push_str(ending);
            continue;
        }

        if is_reference_link_definition(line)
            || (!line.contains('`') && !line.contains(':') && !line.contains("#L"))
        {
            out.push_str(line);
            out.push_str(ending);
            continue;
        }

        rewrite_prose_line_file_spans(line, &mut out);
        out.push_str(ending);
    }

    out
}

fn split_line_ending(raw_line: &str) -> (&str, &str) {
    if let Some(stripped) = raw_line.strip_suffix("\r\n") {
        (stripped, "\r\n")
    } else if let Some(stripped) = raw_line.strip_suffix('\n') {
        (stripped, "\n")
    } else {
        (raw_line, "")
    }
}

fn is_reference_link_definition(line: &str) -> bool {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 || !trimmed.starts_with('[') {
        return false;
    }
    trimmed.find("]:").is_some_and(|idx| idx > 1)
}

fn rewrite_prose_line_file_spans(line: &str, out: &mut String) {
    let bytes = line.as_bytes();
    let mut idx = 0usize;

    while idx < bytes.len() {
        match bytes[idx] {
            b'\\' => {
                let step = 1 + line[idx + 1..].chars().next().map_or(0, char::len_utf8);
                out.push_str(&line[idx..idx + step]);
                idx += step;
            }
            b'!' if bytes.get(idx + 1) == Some(&b'[') => {
                if let Some(consumed) = try_consume_markdown_link(&line[idx + 1..]) {
                    out.push_str(&line[idx..idx + 1 + consumed]);
                    idx += 1 + consumed;
                } else {
                    out.push('!');
                    idx += 1;
                }
            }
            b'[' => {
                if let Some(consumed) = try_consume_markdown_link(&line[idx..]) {
                    out.push_str(&line[idx..idx + consumed]);
                    idx += consumed;
                } else {
                    out.push('[');
                    idx += 1;
                }
            }
            b'`' => {
                let tick_len = bytes[idx..].iter().take_while(|&&b| b == b'`').count();
                let content_start = idx + tick_len;
                if let Some(end_offset) = find_matching_backticks(&bytes[content_start..], tick_len)
                {
                    let span = &line[content_start..content_start + end_offset];
                    let span_end = content_start + end_offset + tick_len;
                    if let Some(rewritten) = rewrite_file_code_span(span) {
                        out.push_str(&rewritten);
                    } else {
                        out.push_str(&line[idx..span_end]);
                    }
                    idx = span_end;
                } else {
                    out.push_str(&line[idx..content_start]);
                    idx = content_start;
                }
            }
            _ => {
                let at_token_boundary =
                    idx == 0 || matches!(bytes[idx - 1], b' ' | b'\t' | b'(' | b'<' | b'"' | b'\'');
                if at_token_boundary
                    && let Some((consumed, rewritten)) =
                        try_rewrite_bare_anchored_path(&line[idx..])
                {
                    out.push_str(&rewritten);
                    idx += consumed;
                    continue;
                }
                let step = line[idx..].chars().next().map_or(1, char::len_utf8);
                out.push_str(&line[idx..idx + step]);
                idx += step;
            }
        }
    }
}

fn try_rewrite_bare_anchored_path(slice: &str) -> Option<(usize, String)> {
    let raw_end = slice
        .find(|c: char| {
            c.is_whitespace() || matches!(c, '`' | '[' | ']' | '(' | ')' | '<' | '>' | '"' | '\'')
        })
        .unwrap_or(slice.len());
    if raw_end < 5 {
        return None;
    }

    let candidate = slice[..raw_end].trim_end_matches(['.', ',', ';', '!', '?']);
    let candidate = candidate.strip_suffix(':').unwrap_or(candidate);
    if !candidate.contains(':') && !candidate.contains("#L") {
        return None;
    }

    let (path_part, anchor) = split_path_and_anchor(candidate)?;
    if anchor.is_empty() {
        return None;
    }
    let basename = path_part.rsplit('/').next()?;
    if !has_known_file_extension(basename) {
        return None;
    }

    let rewritten = rewrite_file_code_span(candidate)?;
    Some((candidate.len(), rewritten))
}

fn find_matching_backticks(slice: &[u8], tick_len: usize) -> Option<usize> {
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

/// Checks if `input` starts with a complete `[label](dest)` or `[label][ref]` Markdown link
/// and returns its total byte length so existing links are preserved verbatim.
fn try_consume_markdown_link(input: &str) -> Option<usize> {
    let bytes = input.as_bytes();
    if bytes.first() != Some(&b'[') {
        return None;
    }

    let mut i = 1usize;
    let mut bracket_depth = 1usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += 1 + input[i + 1..].chars().next().map_or(0, char::len_utf8);
            }
            b'`' => {
                let run = bytes[i..].iter().take_while(|&&b| b == b'`').count();
                let after_ticks = i + run;
                if let Some(close_off) = find_matching_backticks(&bytes[after_ticks..], run) {
                    i = after_ticks + close_off + run;
                } else {
                    i = after_ticks;
                }
            }
            b'[' => {
                bracket_depth += 1;
                i += 1;
            }
            b']' => {
                bracket_depth -= 1;
                i += 1;
                if bracket_depth == 0 {
                    break;
                }
            }
            _ => {
                i += 1;
            }
        }
    }

    if bracket_depth != 0 {
        return None;
    }

    match bytes.get(i) {
        Some(&b'(') => {
            let mut j = i + 1;
            let mut paren_depth = 1usize;
            let mut in_quote: Option<u8> = None;
            while j < bytes.len() {
                let b = bytes[j];
                if b == b'\\' {
                    j += 1 + input[j + 1..].chars().next().map_or(0, char::len_utf8);
                    continue;
                }
                if let Some(q) = in_quote {
                    if b == q {
                        in_quote = None;
                    }
                } else {
                    match b {
                        b'"' | b'\'' => in_quote = Some(b),
                        b'(' => paren_depth += 1,
                        b')' => {
                            paren_depth -= 1;
                            if paren_depth == 0 {
                                return Some(j + 1);
                            }
                        }
                        _ => {}
                    }
                }
                j += 1;
            }
            None
        }
        Some(&b'[') => {
            let mut j = i + 1;
            while j < bytes.len() {
                match bytes[j] {
                    b'\\' => {
                        j += 1 + input[j + 1..].chars().next().map_or(0, char::len_utf8);
                    }
                    b']' => return Some(j + 1),
                    _ => j += 1,
                }
            }
            None
        }
        _ => None,
    }
}

fn split_path_and_anchor(span: &str) -> Option<(&str, &str)> {
    if let Some((before_hash, frag)) = span.split_once('#') {
        if !is_valid_hash_line_anchor(frag) || before_hash.contains(':') {
            return None;
        }
        Some((before_hash, &span[before_hash.len()..]))
    } else if let Some((before_colon, after_colon)) = span.split_once(':') {
        if !is_valid_colon_line_anchor(after_colon) {
            return None;
        }
        Some((before_colon, &span[before_colon.len()..]))
    } else {
        Some((span, ""))
    }
}

fn rewrite_file_code_span(span: &str) -> Option<String> {
    if span.is_empty()
        || span.chars().any(|c| c.is_whitespace() || c.is_control())
        || span.contains("://")
        || span.starts_with('/')
        || span.starts_with('~')
        || span.starts_with('-')
    {
        return None;
    }

    let (path_part, anchor) = split_path_and_anchor(span)?;

    if path_part.starts_with('/') || path_part.ends_with('/') || path_part.contains("//") {
        return None;
    }

    let first_ch = path_part.chars().next()?;
    if !(first_ch.is_ascii_alphanumeric() || first_ch == '.' || first_ch == '_') {
        return None;
    }

    let mut seg_count = 0usize;
    let mut first_seg = "";
    let mut basename = "";
    for seg in path_part.split('/') {
        if seg.is_empty()
            || !seg
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'))
        {
            return None;
        }
        if seg_count == 0 {
            first_seg = seg;
        }
        basename = seg;
        seg_count += 1;
    }

    if (seg_count < 2 && (anchor.is_empty() || !has_known_file_extension(basename)))
        || basename == "."
        || basename == ".."
    {
        return None;
    }

    if first_seg.eq_ignore_ascii_case("localhost")
        || (first_seg != "."
            && first_seg != ".."
            && first_seg.chars().all(|c| c.is_ascii_digit() || c == '.'))
    {
        return None;
    }

    if !basename.chars().any(|c| c.is_ascii_alphabetic()) {
        return None;
    }

    if !has_known_file_extension(basename) && anchor.is_empty() {
        return None;
    }

    let label = format!("{basename}{anchor}");
    Some(format!("[{label}]({span})"))
}

fn is_valid_hash_line_anchor(frag: &str) -> bool {
    let Some(rest) = frag.strip_prefix('L') else {
        return false;
    };
    if let Some((start, end)) = rest.split_once('-') {
        let end_digits = end.strip_prefix('L').unwrap_or(end);
        is_non_empty_digits(start) && is_non_empty_digits(end_digits)
    } else {
        is_non_empty_digits(rest)
    }
}

fn is_valid_colon_line_anchor(spec: &str) -> bool {
    if let Some((line, col_or_range)) = spec.split_once(':') {
        is_non_empty_digits(line) && is_line_or_range_digits(col_or_range)
    } else {
        is_line_or_range_digits(spec)
    }
}

fn is_line_or_range_digits(s: &str) -> bool {
    if let Some((start, end)) = s.split_once('-') {
        is_non_empty_digits(start) && is_non_empty_digits(end)
    } else {
        is_non_empty_digits(s)
    }
}

fn is_non_empty_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn has_known_file_extension(basename: &str) -> bool {
    let Some((stem, ext)) = basename.rsplit_once('.') else {
        return false;
    };
    if stem.is_empty() || ext.is_empty() {
        return false;
    }
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "rs" | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "mjs"
            | "cjs"
            | "py"
            | "pyi"
            | "go"
            | "swift"
            | "kt"
            | "kts"
            | "java"
            | "c"
            | "h"
            | "cc"
            | "cpp"
            | "cxx"
            | "hpp"
            | "hh"
            | "m"
            | "mm"
            | "cs"
            | "rb"
            | "php"
            | "sh"
            | "bash"
            | "zsh"
            | "fish"
            | "ps1"
            | "toml"
            | "json"
            | "jsonc"
            | "json5"
            | "jsonl"
            | "yaml"
            | "yml"
            | "md"
            | "mdx"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "sass"
            | "less"
            | "sql"
            | "lua"
            | "txt"
            | "log"
            | "csv"
            | "tsv"
            | "xml"
            | "plist"
            | "svg"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "bmp"
            | "ico"
            | "pdf"
            | "glb"
            | "gltf"
            | "obj"
            | "stl"
            | "diff"
            | "patch"
            | "lock"
            | "proto"
            | "graphql"
            | "gql"
            | "wgsl"
            | "glsl"
            | "metal"
            | "zig"
            | "nim"
            | "ex"
            | "exs"
            | "erl"
            | "hs"
            | "ml"
            | "mli"
            | "r"
            | "jl"
            | "dart"
            | "vue"
            | "svelte"
            | "astro"
            | "prisma"
            | "dockerfile"
            | "mk"
            | "cmake"
            | "gradle"
            | "nix"
            | "tf"
            | "hcl"
            | "conf"
            | "ini"
            | "cfg"
            | "env"
            | "wasm"
    )
}

pub(crate) fn prompt_card(text: SharedString, palette: &BeepPalette) -> AnyElement {
    let mut card = div()
        .w_full()
        .rounded(px(RADIUS_MD))
        .bg(palette.dark_tint(0.07, palette.bg_elevated))
        .px(px(12.0))
        .py(px(9.0))
        .font_family(sans_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(13.5))
        .line_height(px(20.0))
        .text_color(palette.fg)
        .child(text);

    if !palette.dark {
        card = card.border_1().border_color(palette.border);
    }

    card.into_any_element()
}

fn render_user_entry(entry: &ChatEntry, palette: &BeepPalette) -> AnyElement {
    let bubble = prompt_card(SharedString::from(entry.markdown.clone()), palette);
    let mut column = div()
        .w_full()
        .flex()
        .flex_col()
        .items_end()
        .gap(px(4.0))
        .child(bubble);

    if let Some(ts) = &entry.timestamp_label {
        column = column.child(
            div()
                .pr(px(4.0))
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child(SharedString::from(ts.clone())),
        );
    }

    column.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_assistant_entry(
    entry: &ChatEntry,
    agent: &str,
    model: Option<&str>,
    tools: &[ToolStep],
    palette: &BeepPalette,
    on_openui_action: Option<OpenUiActionCallback>,
    on_link_click: Option<MarkdownLinkCallback>,
) -> AnyElement {
    let mut meta_left = div().flex().items_center().gap(px(6.0)).min_w_0().child(
        div()
            .font_family(sans_font())
            .text_size(px(12.0))
            .text_color(palette.muted)
            .child(SharedString::from(agent.to_owned())),
    );

    if let Some(model_name) = model.filter(|m| !m.is_empty()) {
        meta_left = meta_left.child(
            div()
                .min_w_0()
                .truncate()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(palette.dim)
                .child(SharedString::from(model_name.to_owned())),
        );
    }

    let mut header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(meta_left);

    if let Some(ts) = &entry.timestamp_label {
        header = header.child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child(SharedString::from(ts.clone())),
        );
    }

    // Full-width plain prose: no outer card border or fill.
    let mut root = div().w_full().flex().flex_col().gap(px(6.0)).child(header);

    if !tools.is_empty() {
        root = root.child(ToolStepsBlock {
            id: ElementId::Name(SharedString::from(format!("tools-{}", entry.id))),
            steps: tools.to_vec(),
            palette: *palette,
        });
    }

    let segments = cached_assistant_segments(&entry.id, &entry.markdown);
    if !segments.is_empty() {
        let openui_cb: OpenUiActionCallback = on_openui_action.unwrap_or_else(|| {
            Rc::new(|_: crate::openui_view::OpenUiAction, _: &mut Window, _: &mut App| {})
        });

        for (seg_idx, segment) in segments.iter().enumerate() {
            match segment {
                AssistantMarkdownSegment::Markdown(processed) => {
                    let md_id = ElementId::Name(SharedString::from(format!(
                        "chat-md-{}-{seg_idx}",
                        entry.id
                    )));
                    let mut view = transcript_markdown(
                        md_id,
                        processed.clone().into(),
                        beep_markdown_style(palette),
                        palette,
                    );

                    if let Some(link_cb) = on_link_click.clone() {
                        view = view.on_link_click(move |url, _event, window, cx| {
                            link_cb(url.as_ref(), window, cx);
                        });
                    }
                    root = root.child(view);
                }
                AssistantMarkdownSegment::OpenUi(doc) => {
                    root = root.child(render_openui_doc(doc, palette, Rc::clone(&openui_cb)));
                }
            }
        }
    }

    root.into_any_element()
}

fn render_system_note(entry: &ChatEntry, palette: &BeepPalette) -> AnyElement {
    let mut row = div()
        .w_full()
        .py(px(4.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(sans_font())
                .text_size(px(12.5))
                .text_color(palette.muted)
                .child(SharedString::from(entry.markdown.clone())),
        );

    if let Some(ts) = &entry.timestamp_label {
        row = row.child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child(SharedString::from(ts.clone())),
        );
    }

    row.into_any_element()
}

fn render_error_entry(entry: &ChatEntry, palette: &BeepPalette) -> AnyElement {
    div()
        .w_full()
        .rounded(px(RADIUS_SM))
        .bg(palette.err.opacity(0.07))
        .border_1()
        .border_color(palette.err.opacity(0.45))
        .px(px(12.0))
        .py(px(10.0))
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(palette.err)
                .child("The turn did not finish"),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .font_family(sans_font())
                .text_size(px(12.5))
                .line_height(px(18.0))
                .text_color(palette.err)
                .child(SharedString::from(entry.markdown.clone())),
        )
        .into_any_element()
}

/// Compact collapsible group of `ToolStep` rows inside an assistant turn.
#[derive(IntoElement)]
struct ToolStepsBlock {
    id: ElementId,
    steps: Vec<ToolStep>,
    palette: BeepPalette,
}

impl RenderOnce for ToolStepsBlock {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        if self.steps.len() == 1 {
            return render_tool_step_row(&self.steps[0], &palette);
        }

        let default_open = self.steps.iter().any(|step| step.running);
        let open_state = window.use_keyed_state(self.id.clone(), cx, |_, _| default_open);
        let is_open = *open_state.read(cx);

        let summary = tool_group_summary(&self.steps);
        let summary_dot_color = if self.steps.iter().any(|s| s.running) {
            palette.accent
        } else {
            palette.dim
        };

        let toggle_id = ElementId::Name(SharedString::from(format!("{}-toggle", self.id)));
        let toggle_state = open_state.clone();
        let header = div()
            .id(toggle_id)
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .h(px(24.0))
            .px(px(8.0))
            .rounded(px(RADIUS_SM))
            .cursor_pointer()
            .hover(move |s| s.bg(palette.hover))
            .flex()
            .items_center()
            .gap(px(8.0))
            .on_click(move |_, _, cx| {
                toggle_state.update(cx, |open, cx| {
                    *open = !*open;
                    cx.notify();
                });
            })
            .child(icons::chevron(is_open, palette.dim))
            .child(
                div()
                    .w(px(6.0))
                    .h(px(6.0))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(summary_dot_color),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(sans_font())
                    .text_size(px(12.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(summary)),
            );

        let mut container = div()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(header);

        if is_open {
            let mut list = div()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .pl(px(14.0))
                .border_l_1()
                .border_color(palette.border)
                .flex()
                .flex_col()
                .gap(px(2.0));

            for step in &self.steps {
                list = list.child(render_tool_step_row(step, &palette));
            }
            container = container.child(list);
        }

        container.into_any_element()
    }
}

fn render_tool_step_row(step: &ToolStep, palette: &BeepPalette) -> AnyElement {
    let dot_color = if step.failed {
        palette.err
    } else if step.running {
        palette.accent
    } else {
        palette.dim
    };

    let has_detail = step.detail.as_deref().is_some_and(|d| !d.trim().is_empty());
    let mut label_el = div()
        .min_w_0()
        .truncate()
        .font_family(sans_font())
        .text_size(px(12.0))
        .text_color(if step.failed {
            palette.err
        } else {
            palette.muted
        })
        .child(SharedString::from(step.label.clone()));
    if !has_detail {
        label_el = label_el.flex_1();
    }

    let mut row = div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(RADIUS_SM))
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .w(px(6.0))
                .h(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(dot_color),
        )
        .child(label_el);

    if let Some(detail) = step.detail.as_deref().filter(|d| !d.trim().is_empty()) {
        row = row.child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(mono_font())
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(palette.dim)
                .child(SharedString::from(detail.to_owned())),
        );
    }

    row.into_any_element()
}

fn tool_group_summary(steps: &[ToolStep]) -> String {
    let count = steps.len();
    if let Some(active) = steps.iter().rev().find(|s| s.running) {
        return format!("{count} steps: {}", active.label);
    }
    if let Some(failed) = steps.iter().rev().find(|s| s.failed) {
        return format!("{count} steps: {} failed", failed.label);
    }
    match steps.last() {
        Some(last) => format!("{count} steps: {}", last.label),
        None => "0 steps".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AssistantMarkdownSegment, PromptPart, beep_inline_code_style, beep_markdown_style,
        preprocess_beep_markdown, split_assistant_markdown, split_prompt_parts, tool_group_summary,
    };
    use crate::theme::{BeepPalette, mono_font};
    use beep_controller::state::ToolStep;
    use gpui_kit::{EdgesRefinement, FontStyle, FontWeight, Hsla, px, rems, rgb};

    #[test]
    fn transcript_style_uses_semantic_colors_and_borderless_inline_code() {
        let dark = BeepPalette::dark();
        let style = beep_markdown_style(&dark);

        assert!(style.is_dark());
        assert_eq!(style.foreground(), dark.fg);
        assert_eq!(style.list_style().text.color, Some(dark.muted));
        assert_eq!(style.heading(1).text.color, Some(Hsla::from(rgb(0xF0F2F5))));

        let light_palette = BeepPalette::light();
        let light = beep_markdown_style(&light_palette);
        assert_eq!(light.link(), light_palette.link);
        assert_eq!(
            light.inline_code().background_color,
            Some(Hsla::from(rgb(0)).opacity(0.06))
        );

        assert_eq!(style.paragraph_gap(), rems(12.0 / 16.0));
        assert_eq!(style.link(), dark.link);
        assert_eq!(
            style.inline_code().background_color,
            Some(Hsla::from(rgb(0xFFFFFF)).opacity(0.07))
        );
        assert_eq!(style.inline_code().font_style, Some(FontStyle::Normal));
        assert_eq!(style.code_block().background, Some(dark.bg_surface.into()));
        assert_eq!(
            style.code_block().border_color,
            Some(Hsla::from(rgb(0xFFFFFF)).opacity(0.07))
        );

        assert_eq!(style.code_block().text.font_family, Some(mono_font()));
        assert_eq!(style.code_block().text.font_size, Some(px(12.0).into()));
        assert_eq!(style.code_block().text.line_height, Some(px(18.0).into()));

        let inline_style = beep_inline_code_style(&dark);
        assert_eq!(inline_style.text.font_family, Some(mono_font()));
        assert_eq!(inline_style.text.font_size, Some(px(12.5).into()));
        assert_eq!(inline_style.border_widths, EdgesRefinement::default());
        assert_eq!(inline_style.border_color, None);
        assert_eq!(inline_style.padding.left, Some(px(4.5).into()));
        assert_eq!(inline_style.padding.top, Some(px(1.0).into()));

        let h1 = style.heading(1);
        assert_eq!(h1.text.font_size, Some(px(16.5).into()));
        assert_eq!(h1.text.line_height, Some(px(24.0).into()));
        assert_eq!(h1.text.font_weight, Some(FontWeight::SEMIBOLD));

        let h2 = style.heading(2);
        assert_eq!(h2.text.font_size, Some(px(15.5).into()));
        assert_eq!(h2.text.line_height, Some(px(22.5).into()));
        assert_eq!(h2.text.font_weight, Some(FontWeight::SEMIBOLD));

        let h3 = style.heading(3);
        assert_eq!(h3.text.font_size, Some(px(14.5).into()));
        assert_eq!(h3.text.line_height, Some(px(21.5).into()));
        assert_eq!(h3.text.font_weight, Some(FontWeight::SEMIBOLD));

        for level in 4..=6 {
            let h = style.heading(level);
            assert_eq!(h.text.font_size, Some(px(14.0).into()));
            assert_eq!(h.text.line_height, Some(px(20.5).into()));
            assert_eq!(h.text.font_weight, Some(FontWeight::SEMIBOLD));
        }
    }

    #[cfg(debug_assertions)]
    #[gpui_kit::test]
    fn named_fence_header_spans_the_code_block(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{
            Context, IntoElement, ParentElement as _, Render, Styled as _, Window, div,
        };
        struct Transcript;
        impl Render for Transcript {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let palette = BeepPalette::dark();
                div().w(px(360.0)).child(super::transcript_markdown(
                    "test-transcript".into(),
                    "- **Build** with `cargo`\n\n```rust\nlet value = 2;\n```".into(),
                    beep_markdown_style(&palette),
                    &palette,
                ))
            }
        }
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| Transcript);
        cx.run_until_parked();
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
        let header = cx.debug_bounds("fence-language").expect("language header");
        assert_eq!(header.size.width, px(358.0));
        assert_eq!(header.size.height, px(24.0));
    }

    #[test]
    fn anchored_filenames_are_links_and_plain_tokens_remain_code() {
        assert_eq!(
            preprocess_beep_markdown("`lib.rs:42` `main.rs` `host:42`"),
            "[lib.rs:42](lib.rs:42) `main.rs` `host:42`"
        );
        assert_eq!(
            preprocess_beep_markdown(
                "Check src/main.rs:42, (apps/gpui/src/lib.rs#L10-L20), and https://example.com:8080/a.rs."
            ),
            "Check [main.rs:42](src/main.rs:42), ([lib.rs#L10-L20](apps/gpui/src/lib.rs#L10-L20)), and https://example.com:8080/a.rs."
        );
    }

    #[test]
    fn split_prompt_parts_parses_child_session_reminder_and_mixed_user_text() {
        let mixed = "\
<beep-context>
Beep: the tools.
</beep-context>
<from-session id=\"p1\" name=\"Fix &quot;it&quot;\">
Run the tests.
</from-session>
ok, let's keep going";
        assert_eq!(
            split_prompt_parts(mixed),
            vec![
                PromptPart::Context("Beep: the tools.".to_owned()),
                PromptPart::Session {
                    id: "p1".to_owned(),
                    name: "Fix \"it\"".to_owned(),
                    text: "Run the tests.".to_owned(),
                },
                PromptPart::User("ok, let's keep going".to_owned()),
            ]
        );

        let child_prompt = "\
<beep-child id=\"k1@box\" name=\"Fix &lt;it&gt;\" state=\"finished\">
Done: all checks green.
</beep-child>";
        assert_eq!(
            split_prompt_parts(child_prompt),
            vec![PromptPart::Child {
                id: "k1@box".to_owned(),
                name: "Fix <it>".to_owned(),
                state: "finished".to_owned(),
                text: "Done: all checks green.".to_owned(),
            }]
        );

        let user_with_reminder =
            "<system-reminder>\nRules\n</system-reminder>\nhi\n<beep-context>Old</beep-context>";
        assert_eq!(
            split_prompt_parts(user_with_reminder),
            vec![
                PromptPart::Context("Rules".to_owned()),
                PromptPart::User("hi".to_owned()),
                PromptPart::Context("Old".to_owned()),
            ]
        );

        let unclosed_mention =
            "Hermes skips <system-reminder> and `<beep-child>` tags, so it works";
        assert_eq!(
            split_prompt_parts(unclosed_mention),
            vec![PromptPart::User(unclosed_mention.to_owned())]
        );

        let claude_cross = "\
<cross-session-message from=\"uds:/srv/one.sock\" from-name=\"build-42\" from-mode=\"bypass\">
Rebase first.
</cross-session-message>
<agent-message from=\"a1\">
Done.
</agent-message>
thanks";
        assert_eq!(
            split_prompt_parts(claude_cross),
            vec![
                PromptPart::Session {
                    id: "uds:/srv/one.sock".to_owned(),
                    name: "build-42".to_owned(),
                    text: "Rebase first.".to_owned(),
                },
                PromptPart::Session {
                    id: "a1".to_owned(),
                    name: String::new(),
                    text: "Done.".to_owned(),
                },
                PromptPart::User("thanks".to_owned()),
            ]
        );
    }

    #[test]
    fn preprocess_beep_markdown_shortens_file_code_spans_and_skips_fences_links_and_tokens() {
        let input = "\
Updated (`.worktrees/native-gpui/apps/gpui/src/projects_view.rs:1781`, `crates/controller/src/controller.rs:42`, and `apps/gpui/src/markdown.rs#L196-L240`).
Keep `cargo test -p beep-gpui`, `a706b6a34`, `origin/native-gpui`, `f53195ef8^:apps/desktop/src/filelinks.ts`, and `https://example.com/a/b.rs` untouched.
Existing links stay intact: [custom](crates/controller/src/lib.rs:10) and [`apps/gpui/src/theme.rs:45`](apps/gpui/src/theme.rs:45).

```rust
let p = `.worktrees/native-gpui/apps/gpui/src/projects_view.rs:1781`;
```";

        let expected = "\
Updated ([projects_view.rs:1781](.worktrees/native-gpui/apps/gpui/src/projects_view.rs:1781), [controller.rs:42](crates/controller/src/controller.rs:42), and [markdown.rs#L196-L240](apps/gpui/src/markdown.rs#L196-L240)).
Keep `cargo test -p beep-gpui`, `a706b6a34`, `origin/native-gpui`, `f53195ef8^:apps/desktop/src/filelinks.ts`, and `https://example.com/a/b.rs` untouched.
Existing links stay intact: [custom](crates/controller/src/lib.rs:10) and [`apps/gpui/src/theme.rs:45`](apps/gpui/src/theme.rs:45).

```rust
let p = `.worktrees/native-gpui/apps/gpui/src/projects_view.rs:1781`;
```";

        assert_eq!(preprocess_beep_markdown(input), expected);
    }

    #[test]
    fn summarizes_tool_groups_by_running_failed_or_last() {
        let done = vec![
            ToolStep {
                id: "1".into(),
                label: "Read file".into(),
                detail: Some("src/main.rs".into()),
                running: false,
                failed: false,
                started_at_secs: None,
            },
            ToolStep {
                id: "2".into(),
                label: "Run tests".into(),
                detail: None,
                running: false,
                failed: false,
                started_at_secs: None,
            },
        ];
        assert_eq!(tool_group_summary(&done), "2 steps: Run tests");

        let running = vec![ToolStep {
            id: "1".into(),
            label: "Search repo".into(),
            detail: None,
            running: true,
            failed: false,
            started_at_secs: None,
        }];
        assert_eq!(tool_group_summary(&running), "1 steps: Search repo");
    }

    #[test]
    fn splits_valid_openui_fences_and_falls_back_cleanly_on_invalid_blocks() {
        let valid = "Build report:\n```openui\nroot = Callout(\"All checks green\", \"ok\")\n```\nReady to merge.";
        let segments = split_assistant_markdown(valid);
        assert_eq!(segments.len(), 3);
        assert!(
            matches!(&segments[0], AssistantMarkdownSegment::Markdown(s) if s == "Build report:")
        );
        assert!(matches!(&segments[1], AssistantMarkdownSegment::OpenUi(_)));
        assert!(
            matches!(&segments[2], AssistantMarkdownSegment::Markdown(s) if s == "Ready to merge.")
        );

        let malformed = "Intro\n```openui\n{{{not valid openui\n```\nOutro";
        let fallback = split_assistant_markdown(malformed);
        assert_eq!(fallback.len(), 1);
        assert!(matches!(
            &fallback[0],
            AssistantMarkdownSegment::Markdown(s) if s.contains("```openui") && s.contains("Outro")
        ));

        let nested_in_four_backticks =
            "````markdown\n```openui\nroot = Callout(\"Example\", \"ok\")\n```\n````";
        let nested = split_assistant_markdown(nested_in_four_backticks);
        assert_eq!(nested.len(), 1);
        assert!(matches!(&nested[0], AssistantMarkdownSegment::Markdown(_)));
    }

    #[test]
    fn preserves_comma_and_punctuation_spacing_between_consecutive_file_links() {
        assert_eq!(
            preprocess_beep_markdown("(`a/foo.rs:1`, `b/bar.rs:2`)"),
            "([foo.rs:1](a/foo.rs:1), [bar.rs:2](b/bar.rs:2))"
        );
        assert_eq!(
            preprocess_beep_markdown("`a/foo.rs:1`, `b/bar.rs:2`, `c/baz.rs:3`"),
            "[foo.rs:1](a/foo.rs:1), [bar.rs:2](b/bar.rs:2), [baz.rs:3](c/baz.rs:3)"
        );
        assert_eq!(
            preprocess_beep_markdown("See `a/foo.rs:1`; `b/bar.rs:2`: `c/baz.rs:3`."),
            "See [foo.rs:1](a/foo.rs:1); [bar.rs:2](b/bar.rs:2): [baz.rs:3](c/baz.rs:3)."
        );
    }

    #[test]
    fn caches_assistant_segments_and_prompt_parts_with_lru_eviction() {
        use std::sync::Arc;

        use super::{
            ASSISTANT_SEGMENTS_CACHE, MARKDOWN_CACHE_CAPACITY, PROMPT_PARTS_CACHE,
            cached_assistant_segments, cached_preprocessed_markdown, cached_prompt_parts,
        };

        let md =
            "Touched (`a/foo.rs:1`, `b/bar.rs:2`)\n```openui\nroot = Callout(\"ok\", \"ok\")\n```";
        let first = cached_assistant_segments("assistant-1", md);
        let second = cached_assistant_segments("assistant-1", md);
        assert!(
            Arc::ptr_eq(&first, &second),
            "repeat frame lookup should return identical Arc pointer"
        );
        assert_eq!(first.len(), 2);
        assert_eq!(
            first[0],
            AssistantMarkdownSegment::Markdown(
                "Touched ([foo.rs:1](a/foo.rs:1), [bar.rs:2](b/bar.rs:2))".to_owned()
            )
        );
        assert!(matches!(first[1], AssistantMarkdownSegment::OpenUi(_)));

        // Streaming update with same entry_id but different markdown misses and updates cleanly.
        let updated = cached_assistant_segments("assistant-1", "Updated `a/foo.rs:9`");
        assert!(!Arc::ptr_eq(&first, &updated));
        assert_eq!(
            updated.as_ref(),
            &[AssistantMarkdownSegment::Markdown(
                "Updated [foo.rs:9](a/foo.rs:9)".to_owned()
            )]
        );

        let prompt = "<system-reminder>\nRules\n</system-reminder>\nShip `a/foo.rs:1`";
        let parts_a = cached_prompt_parts("user-1", prompt);
        let parts_b = cached_prompt_parts("user-1", prompt);
        assert!(Arc::ptr_eq(&parts_a, &parts_b));
        assert_eq!(
            parts_a.as_ref(),
            &[
                PromptPart::Context("Rules".to_owned()),
                PromptPart::User("Ship `a/foo.rs:1`".to_owned()),
            ]
        );

        let pre_a = cached_preprocessed_markdown("child-1", "Fixed `a/foo.rs:1`, `b/bar.rs:2`");
        let pre_b = cached_preprocessed_markdown("child-1", "Fixed `a/foo.rs:1`, `b/bar.rs:2`");
        assert_eq!(
            pre_a.as_ref(),
            "Fixed [foo.rs:1](a/foo.rs:1), [bar.rs:2](b/bar.rs:2)"
        );
        assert_eq!(pre_a.as_ptr(), pre_b.as_ptr());

        // Inserting > MARKDOWN_CACHE_CAPACITY entries enforces the cap and evicts LRU entries.
        for idx in 0..(MARKDOWN_CACHE_CAPACITY + 32) {
            let id = format!("evict-entry-{idx}");
            let body = format!("Line {idx} in `src/file_{idx}.rs:1`");
            let _ = cached_assistant_segments(&id, &body);
            let _ = cached_prompt_parts(&id, &body);
        }
        ASSISTANT_SEGMENTS_CACHE.with(|cache| {
            assert_eq!(cache.borrow().len(), MARKDOWN_CACHE_CAPACITY);
        });
        PROMPT_PARTS_CACHE.with(|cache| {
            assert_eq!(cache.borrow().len(), MARKDOWN_CACHE_CAPACITY);
        });
    }

    #[test]
    fn extract_transcript_images_parses_standalone_markers_and_preserves_inline_mentions() {
        use super::{ExtractedPromptImages, TranscriptImageRef, extract_transcript_images};

        // 1. Text + single 16-hex keyed image
        let single = extract_transcript_images(
            "Inspect the rail padding in this screenshot\n[image: image-edca83d523089cac]",
        );
        assert_eq!(
            single,
            ExtractedPromptImages {
                text: "Inspect the rail padding in this screenshot".to_owned(),
                images: vec![TranscriptImageRef {
                    key: Some("edca83d523089cac".to_owned()),
                    name: "image-edca83d523089cac".to_owned(),
                }],
            }
        );

        // 2. Multiple images (leading, middle, trailing) with blank lines cleaned
        let multiple = extract_transcript_images(
            "\n[image: image-0123456789abcdef]\n\nBefore and after:\n\n[image: photo.png]\n\nLooks crisp.\n\n  [image: image-fedcba9876543210]  \n",
        );
        assert_eq!(
            multiple,
            ExtractedPromptImages {
                text: "Before and after:\n\nLooks crisp.".to_owned(),
                images: vec![
                    TranscriptImageRef {
                        key: Some("0123456789abcdef".to_owned()),
                        name: "image-0123456789abcdef".to_owned(),
                    },
                    TranscriptImageRef {
                        key: None,
                        name: "photo.png".to_owned(),
                    },
                    TranscriptImageRef {
                        key: Some("fedcba9876543210".to_owned()),
                        name: "image-fedcba9876543210".to_owned(),
                    },
                ],
            }
        );

        // 3. Image-only prompt produces empty text with zero residual blank lines
        let image_only = extract_transcript_images("  [image: image-edca83d523089cac]\n");
        assert_eq!(
            image_only,
            ExtractedPromptImages {
                text: String::new(),
                images: vec![TranscriptImageRef {
                    key: Some("edca83d523089cac".to_owned()),
                    name: "image-edca83d523089cac".to_owned(),
                }],
            }
        );

        // 4. Inline prose mentions and multi-token lines remain untouched
        let inline_prose =
            "Explain the [image: image-edca83d523089cac] marker\n[image: a] and [image: b]";
        assert_eq!(
            extract_transcript_images(inline_prose),
            ExtractedPromptImages {
                text: inline_prose.to_owned(),
                images: Vec::new(),
            }
        );

        // 5. Non-hex, uppercase hex, or wrong-length names fall back to `key: None`
        let fallbacks = extract_transcript_images(
            "[image: image-EDCA83D523089CAC]\n[image: image-short]\n[image: image-edca83d523089cag]\n[image: mockup-v2.webp]",
        );
        assert_eq!(
            fallbacks,
            ExtractedPromptImages {
                text: String::new(),
                images: vec![
                    TranscriptImageRef {
                        key: None,
                        name: "image-EDCA83D523089CAC".to_owned(),
                    },
                    TranscriptImageRef {
                        key: None,
                        name: "image-short".to_owned(),
                    },
                    TranscriptImageRef {
                        key: None,
                        name: "image-edca83d523089cag".to_owned(),
                    },
                    TranscriptImageRef {
                        key: None,
                        name: "mockup-v2.webp".to_owned(),
                    },
                ],
            }
        );
    }
}
