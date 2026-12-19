//! Center session conversation column: 44px Beep session header, bounded scrollable
//! transcript with full-width user prompt cards, collapsible thought/tool summaries,
//! single-line todo dock, and bottom composer anchor.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use beep_app::state::{TodoItem, TodoStatus, ToolStep};
use beep_app::{ChatEntry, ChatEntryKind, RowStatus, SessionDetail, TranscriptLoad, UsageSnapshot};
use gpui_kit::base::TextViewStyle;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, ElementId, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, RenderImage, RenderOnce,
    Rgba, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Window, WindowControlArea, div, img, px,
};

use crate::approval_card::{ApprovalAnswerCallback, ApprovalCardData, render_approval_card};
use crate::icons;
use crate::markdown::{
    AssistantMarkdownSegment, MarkdownLinkCallback, PromptPart, TranscriptImageRef,
    beep_markdown_style, cached_assistant_segments, cached_preprocessed_markdown,
    cached_prompt_parts, extract_transcript_images, transcript_markdown,
};
use crate::openui_view::{OpenUiActionCallback, render_openui_doc};
use crate::theme::{BeepPalette, RADIUS_SM, RADIUS_XS, mono_font, sans_font};
use crate::top_bar_popovers::{TopBarCluster, render_top_bar_right_cluster};

/// Fixed height of the Beep session header (`44px`).
pub const CHAT_HEADER_HEIGHT_PX: f32 = 44.0;

/// Fixed height of the unified full-width Beep session top bar (`42px`).
pub const SESSION_TOP_BAR_HEIGHT_PX: f32 = 42.0;

/// Maximum reading column width for prose legibility (`900px`).
pub const CHAT_COLUMN_MAX_WIDTH_PX: f32 = 900.0;

/// Default tail window rendered for very large transcripts before expanding history.
pub const MAX_INITIAL_VISIBLE_ENTRIES: usize = 36;

/// Width of the subtle context meter bar in the session header (`36px`, `.aguse .ctx`).
const CONTEXT_METER_WIDTH_PX: f32 = 36.0;

/// Height of the subtle context meter bar in the session header (`4px`, `.aguse .ctx`).
const CONTEXT_METER_HEIGHT_PX: f32 = 4.0;

/// Maximum cached sessions retained in the thread-local context meter MRU cache.
const CONTEXT_METER_CACHE_CAPACITY: usize = 32;

/// Maximum prepared transcript entries retained per thread-local render cache.
const PREPARED_ENTRY_CACHE_CAPACITY: usize = 128;

/// Callback invoked by chat pane header, banner, and dock buttons.
pub type ChatAction = Rc<dyn Fn(&mut Window, &mut App)>;

/// Load state of a transcript `[image: image-<key>]` attachment thumbnail.
#[derive(Clone)]
pub enum ChatImageStatus {
    Loaded(Arc<gpui_kit::RenderImage>),
    Loading,
    Missing,
}

/// Resolves the current [`ChatImageStatus`] for a 16-char lowercase hex image `key`.
pub type ChatImageResolver = Rc<dyn Fn(&str) -> ChatImageStatus>;

/// Callback invoked when a loaded transcript image tile is clicked (`(key, name, window, cx)`).
pub type ChatImageOpenCallback = Rc<dyn Fn(String, String, &mut Window, &mut gpui_kit::App)>;

/// Exact `ICON.image` vector glyph from original Beep (`icons.tsx`).
const SVG_IMAGE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="2"/><circle cx="9" cy="9" r="2"/><path d="M21 15l-3.1-3.1a2 2 0 0 0-2.8 0L6 21"/></svg>"##;

const PIC_TILE_MAX_WIDTH_PX: f32 = 160.0;
const PIC_TILE_MAX_HEIGHT_PX: f32 = 110.0;
const PIC_TILE_MIN_DIM_PX: f32 = 36.0;
const PIC_LOADING_WIDTH_PX: f32 = 120.0;
const PIC_LOADING_HEIGHT_PX: f32 = 80.0;

type ChatImageGlyphMap = HashMap<(u32, u32), Arc<RenderImage>>;

static CHAT_IMAGE_GLYPH_CACHE: OnceLock<RwLock<ChatImageGlyphMap>> = OnceLock::new();

fn cached_image_glyph_render_image(size_px: f32, color: Hsla) -> Option<Arc<RenderImage>> {
    let raster_px = if size_px.is_finite() && size_px > 0.0 {
        ((size_px * 2.0).round() as u32).clamp(2, 256)
    } else {
        28
    };
    let rgba = Rgba::from(color);
    let tint = [
        (rgba.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba.a.clamp(0.0, 1.0) * 255.0).round() as u8,
    ];
    let cache_key = (raster_px, u32::from_be_bytes(tint));
    let cache = CHAT_IMAGE_GLYPH_CACHE.get_or_init(|| RwLock::new(HashMap::new()));

    if let Some(hit) = cache
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&cache_key)
        .cloned()
    {
        return Some(hit);
    }

    let options = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(SVG_IMAGE, &options).ok()?;
    let src_w = tree.size().width();
    let src_h = tree.size().height();
    if !(src_w > 0.0 && src_h > 0.0) {
        return None;
    }
    let mut pixmap = resvg::tiny_skia::Pixmap::new(raster_px, raster_px)?;
    let scale = (raster_px as f32 / src_w).min(raster_px as f32 / src_h);
    let ox = (raster_px as f32 - src_w * scale) * 0.5;
    let oy = (raster_px as f32 - src_h * scale) * 0.5;
    let transform = resvg::tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, ox, oy);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    let mut raw = pixmap.take();
    let [tr, tg, tb, ta] = tint;
    for px_bytes in raw.as_chunks_mut::<4>().0 {
        let out_a = ((u32::from(px_bytes[3]) * u32::from(ta) + 127) / 255) as u8;
        if out_a == 0 {
            *px_bytes = [0, 0, 0, 0];
        } else {
            *px_bytes = [tb, tg, tr, out_a];
        }
    }
    let buffer = image::RgbaImage::from_raw(raster_px, raster_px, raw)?;
    let rendered = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
    let mut guard = cache
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    Some(Arc::clone(
        guard
            .entry(cache_key)
            .or_insert_with(|| Arc::clone(&rendered)),
    ))
}

fn render_image_glyph(size_px: f32, color: Hsla) -> AnyElement {
    if let Some(rendered) = cached_image_glyph_render_image(size_px, color) {
        img(rendered)
            .w(px(size_px))
            .h(px(size_px))
            .flex_shrink_0()
            .into_any_element()
    } else {
        div()
            .w(px(size_px))
            .h(px(size_px))
            .flex_shrink_0()
            .into_any_element()
    }
}

fn resolve_pic_tile_size(image: &RenderImage) -> (f32, f32) {
    let size = image.size(0);
    let raw_w = i32::from(size.width) as f32;
    let raw_h = i32::from(size.height) as f32;
    if !(raw_w > 0.0 && raw_h > 0.0) {
        return (PIC_LOADING_WIDTH_PX, PIC_LOADING_HEIGHT_PX);
    }
    let scale = (PIC_TILE_MAX_WIDTH_PX / raw_w)
        .min(PIC_TILE_MAX_HEIGHT_PX / raw_h)
        .min(1.0);
    let w = (raw_w * scale)
        .round()
        .clamp(PIC_TILE_MIN_DIM_PX.min(raw_w), PIC_TILE_MAX_WIDTH_PX);
    let h = (raw_h * scale)
        .round()
        .clamp(PIC_TILE_MIN_DIM_PX.min(raw_h), PIC_TILE_MAX_HEIGHT_PX);
    (w, h)
}

fn render_transcript_pics_row(
    id_prefix: &str,
    images: &[TranscriptImageRef],
    has_text_above: bool,
    palette: &BeepPalette,
    resolve_image: &Option<ChatImageResolver>,
    on_open_image: &Option<ChatImageOpenCallback>,
) -> AnyElement {
    let mut row = div()
        .debug_selector(|| "transcript-pics-row".into())
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0));
    if has_text_above {
        row = row.mt(px(4.0));
    }

    for (pic_idx, img_ref) in images.iter().enumerate() {
        let tile_id = ElementId::Name(SharedString::from(format!("{id_prefix}-pic-{pic_idx}")));
        let status = match (&img_ref.key, resolve_image) {
            (Some(key), Some(resolver)) => resolver(key.as_str()),
            _ => ChatImageStatus::Missing,
        };

        let tile = match (&img_ref.key, status) {
            (Some(key), ChatImageStatus::Loaded(render_img)) => {
                let (tile_w, tile_h) = resolve_pic_tile_size(&render_img);
                let mut loaded_tile = div()
                    .id(tile_id)
                    .debug_selector(|| "transcript-pic-loaded".into())
                    .w(px(tile_w))
                    .h(px(tile_h))
                    .max_w(px(PIC_TILE_MAX_WIDTH_PX))
                    .max_h(px(PIC_TILE_MAX_HEIGHT_PX))
                    .rounded(px(RADIUS_SM))
                    .border_1()
                    .border_color(palette.border)
                    .overflow_hidden()
                    .cursor_pointer()
                    .child(
                        gpui_kit::img(render_img)
                            .size_full()
                            .max_w(px(PIC_TILE_MAX_WIDTH_PX))
                            .max_h(px(PIC_TILE_MAX_HEIGHT_PX))
                            .object_fit(ObjectFit::Cover),
                    );
                if let Some(open_cb) = on_open_image.clone() {
                    let key_owned = key.clone();
                    let name_owned = img_ref.name.clone();
                    loaded_tile = loaded_tile.on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        open_cb(key_owned.clone(), name_owned.clone(), window, cx);
                    });
                }
                loaded_tile.into_any_element()
            }
            (Some(_), ChatImageStatus::Loading) => div()
                .id(tile_id)
                .debug_selector(|| "transcript-pic-loading".into())
                .w(px(PIC_LOADING_WIDTH_PX))
                .h(px(PIC_LOADING_HEIGHT_PX))
                .bg(palette.bg_surface)
                .rounded(px(RADIUS_SM))
                .border_1()
                .border_color(palette.border)
                .flex()
                .items_center()
                .justify_center()
                .child(render_image_glyph(16.0, palette.muted))
                .into_any_element(),
            _ => {
                let label = if img_ref.key.is_some() {
                    SharedString::from("Image")
                } else {
                    SharedString::from(img_ref.name.clone())
                };
                div()
                    .id(tile_id)
                    .debug_selector(|| "transcript-pic-missing".into())
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(RADIUS_SM))
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.bg_surface)
                    .font_family(sans_font())
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(palette.muted)
                    .child(render_image_glyph(14.0, palette.muted))
                    .child(label)
                    .into_any_element()
            }
        };

        row = row.child(tile);
    }

    row.into_any_element()
}

/// Callbacks invoked by interactive controls inside the chat pane.
pub struct ChatPaneHandlers {
    pub on_reopen_dock: ChatAction,
    pub on_toggle_diff: ChatAction,
    pub on_toggle_files: ChatAction,
    pub on_toggle_devices: ChatAction,
    pub on_toggle_terminal: ChatAction,
    pub on_toggle_preview: ChatAction,
    pub on_toggle_todos: ChatAction,
    pub on_show_all_entries: ChatAction,
    pub on_dismiss_error: ChatAction,
    pub on_answer_question: Option<ApprovalAnswerCallback>,
    pub on_openui_action: Option<OpenUiActionCallback>,
    pub on_link_click: Option<MarkdownLinkCallback>,
}

/// Imperative fold override broadcast to session tool/thought blocks (`⌘U`, `⌘Y`, `⇧⌘Y`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolFoldOverride {
    ExpandAll,
    CollapseAll,
    ToggleLast,
}

/// Applies an optional `(generation, ToolFoldOverride)` to a tool/thought block's
/// `(is_open, last_applied_generation)` state, returning the updated pair.
pub fn resolve_tool_fold_override(
    current_open: bool,
    last_applied_gen: u64,
    override_req: Option<(u64, ToolFoldOverride)>,
    is_last_block: bool,
) -> (bool, u64) {
    let Some((generation, mode)) = override_req else {
        return (current_open, last_applied_gen);
    };
    if generation == 0 || generation == last_applied_gen {
        return (current_open, last_applied_gen);
    }
    let next_open = match mode {
        ToolFoldOverride::ExpandAll => true,
        ToolFoldOverride::CollapseAll => false,
        ToolFoldOverride::ToggleLast => {
            if is_last_block {
                !current_open
            } else {
                current_open
            }
        }
    };
    (next_open, generation)
}

/// Returns `true` when a transcript entry matches a non-empty case-insensitive find query
/// across its markdown body or tool step labels/details.
pub fn chat_entry_matches_query(entry: &ChatEntry, query: &str) -> bool {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return false;
    }
    let needle_lower = trimmed.to_lowercase();
    entry_matches_lower_query(entry, &needle_lower)
}

fn entry_matches_lower_query(entry: &ChatEntry, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return false;
    }
    if entry.markdown.to_lowercase().contains(needle_lower) {
        return true;
    }
    if let ChatEntryKind::Assistant { tools, .. } = &entry.kind {
        return tools.iter().any(|step| {
            step.label.to_lowercase().contains(needle_lower)
                || step
                    .detail
                    .as_deref()
                    .is_some_and(|d| d.to_lowercase().contains(needle_lower))
        });
    }
    false
}

/// Props for the unified full-width `42px` Beep session top bar spanning Chat + Right Dock.
pub struct SessionTopBarProps<'a> {
    pub on_left: ChatAction,
    pub on_move: ChatAction,
    pub detail: Option<&'a SessionDetail>,
    pub draft_project_name: Option<&'a str>,
    pub draft_machine_name: Option<&'a str>,
    pub draft_agent: Option<&'a str>,
    pub new_session_mode: bool,
    pub dock_open: bool,
    pub usage: Option<&'a UsageSnapshot>,
    pub bell_count: usize,
    pub usage_open: bool,
    pub notifications_open: bool,
    pub on_open_usage: ChatAction,
    pub palette: &'a BeepPalette,
    pub on_reopen_dock: ChatAction,
    pub on_toggle_diff: ChatAction,
    pub on_open_notifications: ChatAction,
}

/// Snapshot props needed to render the main chat pane.
pub struct ChatPaneProps<'a> {
    pub detail: Option<&'a SessionDetail>,
    pub draft_project_name: Option<&'a str>,
    pub draft_machine_name: Option<&'a str>,
    pub draft_agent: Option<&'a str>,
    pub new_session_mode: bool,
    pub dock_open: bool,
    pub diff_open: bool,
    pub files_open: bool,
    pub devices_open: bool,
    pub terminal_open: bool,
    pub preview_open: bool,
    pub todos_expanded: bool,
    pub show_all_entries: bool,
    pub show_header: bool,
    pub find_bar: Option<AnyElement>,
    pub find_query: Option<&'a str>,
    pub tool_fold_override: Option<(u64, ToolFoldOverride)>,
    pub last_error: Option<&'a str>,
    pub scroll_handle: &'a ScrollHandle,
    pub composer_element: AnyElement,
    pub palette: &'a BeepPalette,
    pub resolve_image: Option<ChatImageResolver>,
    pub on_open_image: Option<ChatImageOpenCallback>,
    pub handlers: ChatPaneHandlers,
}

/// Summary shown inside the single-line collapsible todo dock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoDockSummary {
    pub completed: usize,
    pub total: usize,
    pub active_text: String,
}

/// Computes the todo dock summary, returning `None` when the dock should auto-hide
/// (empty list, or every item completed while the session is idle).
pub fn todo_dock_summary(todos: &[TodoItem], status: RowStatus) -> Option<TodoDockSummary> {
    if todos.is_empty() {
        return None;
    }

    let total = todos.len();
    let completed = todos
        .iter()
        .filter(|item| item.status == TodoStatus::Completed)
        .count();

    let session_active = matches!(status, RowStatus::Working | RowStatus::NeedsYou);
    if completed == total && !session_active {
        return None;
    }

    let active_text = todos
        .iter()
        .find(|item| item.status == TodoStatus::InProgress)
        .or_else(|| todos.iter().find(|item| item.status == TodoStatus::Pending))
        .map(|item| item.text.clone())
        .unwrap_or_else(|| "All items completed".to_owned());

    Some(TodoDockSummary {
        completed,
        total,
        active_text,
    })
}

/// Maximum character budget for human-readable secondary tool step details.
const MAX_CLEAN_TOOL_DETAIL_CHARS: usize = 48;

/// Formats the muted second line of the session header:
/// `"{project} · {branch} @ {machine}"` (omitting absent segments cleanly).
pub fn format_session_location(
    project: Option<&str>,
    branch: Option<&str>,
    machine: Option<&str>,
) -> String {
    let proj = project.map(str::trim).filter(|s| !s.is_empty());
    let br = branch.map(str::trim).filter(|s| !s.is_empty());
    let mach = machine
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("local");

    match (proj, br) {
        (Some(p), Some(b)) => format!("{p} · {b} @ {mach}"),
        (Some(p), None) => format!("{p} @ {mach}"),
        (None, Some(b)) => format!("{b} @ {mach}"),
        (None, None) => format!("@ {mach}"),
    }
}

/// Infers a worktree branch name when a session's `cwd` sits under `.worktrees/<branch>`.
pub fn infer_worktree_branch(cwd: Option<&Path>) -> Option<String> {
    let path = cwd?;
    let raw = path.to_string_lossy();
    let normalized: Cow<'_, str> = if raw.contains('\\') {
        Cow::Owned(raw.replace('\\', "/"))
    } else {
        raw
    };
    for marker in ["/.worktrees/", "/.claude/worktrees/"] {
        if let Some((_, after)) = normalized.split_once(marker) {
            let segment = after.split('/').next().unwrap_or("").trim();
            if !segment.is_empty() {
                return Some(segment.to_owned());
            }
        }
    }
    None
}

/// Semantic tool category used for quiet activity icons, verbs, and collapsed turn summaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolVerbKind {
    Read,
    Edited,
    Wrote,
    Searched,
    Delegated,
    Ran,
}

impl ToolVerbKind {
    const fn glyph(self) -> icons::UiGlyph {
        match self {
            Self::Read => icons::UiGlyph::File,
            Self::Edited | Self::Wrote => icons::UiGlyph::Changes,
            Self::Searched => icons::UiGlyph::Search,
            Self::Delegated => icons::UiGlyph::Subagents,
            Self::Ran => icons::UiGlyph::Terminals,
        }
    }

    const fn verb(self, running: bool, failed: bool) -> &'static str {
        if failed {
            return match self {
                Self::Read => "Read failed",
                Self::Edited => "Edit failed",
                Self::Wrote => "Write failed",
                Self::Searched => "Search failed",
                Self::Delegated => "Subagent failed",
                Self::Ran => "Failed",
            };
        }
        if running {
            match self {
                Self::Read => "Reading",
                Self::Edited => "Editing",
                Self::Wrote => "Writing",
                Self::Searched => "Searching",
                Self::Delegated => "Delegating",
                Self::Ran => "Running",
            }
        } else {
            match self {
                Self::Read => "Read",
                Self::Edited => "Edited",
                Self::Wrote => "Wrote",
                Self::Searched => "Searched",
                Self::Delegated => "Delegated",
                Self::Ran => "Ran",
            }
        }
    }

    const fn is_file_operation(self) -> bool {
        matches!(self, Self::Read | Self::Edited | Self::Wrote)
    }
}

struct ClassifiedToolStep {
    kind: ToolVerbKind,
    target: String,
    extra_detail: Option<String>,
}

fn classify_tool_kind_and_rest(clean_label: &str) -> (ToolVerbKind, &str) {
    let trimmed = clean_label.trim();
    let (first, rest) = match trimmed.split_once(char::is_whitespace) {
        Some((w, r)) => (w, r.trim()),
        None => (trimmed, ""),
    };
    let lower = first.to_ascii_lowercase();

    match lower.as_str() {
        "read" | "reading" | "read_file" | "view" | "view_file" | "open_file" => {
            (ToolVerbKind::Read, rest)
        }
        "edit" | "edited" | "editing" | "edit_file" | "multi_edit" | "replace" | "apply_patch"
        | "patch" => (ToolVerbKind::Edited, rest),
        "write" | "wrote" | "writing" | "write_file" | "create_file" => (ToolVerbKind::Wrote, rest),
        "search" | "searched" | "searching" | "grep" | "rg" | "glob" | "find" | "find_by_name"
        | "grep_search" | "search_web" | "list_dir" | "ls" => (ToolVerbKind::Searched, rest),
        "subagent" | "invoke_subagent" | "start_agent" | "task" | "delegate" | "delegated" => {
            (ToolVerbKind::Delegated, rest)
        }
        "bash" | "shell" | "sh" | "zsh" | "run" | "ran" | "running" | "run_command"
        | "exec_command" | "execute" | "terminal" => (ToolVerbKind::Ran, rest),
        _ => (ToolVerbKind::Ran, trimmed),
    }
}

fn classify_tool_step(clean_label: &str, clean_detail: Option<&str>) -> ClassifiedToolStep {
    let (kind, rest) = classify_tool_kind_and_rest(clean_label);
    let detail_trimmed = clean_detail.map(str::trim).filter(|s| !s.is_empty());

    match detail_trimmed {
        Some(det) if rest.is_empty() => {
            if let Some((first_line, more)) = det.split_once('\n') {
                let first_clean = first_line.trim();
                let more_clean = more.trim();
                ClassifiedToolStep {
                    kind,
                    target: if first_clean.is_empty() {
                        clean_label.to_owned()
                    } else {
                        first_clean.to_owned()
                    },
                    extra_detail: (!more_clean.is_empty()).then(|| more_clean.to_owned()),
                }
            } else {
                ClassifiedToolStep {
                    kind,
                    target: det.to_owned(),
                    extra_detail: None,
                }
            }
        }
        Some(det) => ClassifiedToolStep {
            kind,
            target: rest.to_owned(),
            extra_detail: Some(det.to_owned()),
        },
        None => ClassifiedToolStep {
            kind,
            target: if rest.is_empty() {
                clean_label.to_owned()
            } else {
                rest.to_owned()
            },
            extra_detail: None,
        },
    }
}

/// Summarizes finished tool calls by kind (`Thought · Read 2 files, edited 1 file, ran 1 command`),
/// keeping any actively running call outside the finished count.
pub fn format_thought_tool_summary(steps: &[ToolStep]) -> String {
    let mut reads = 0usize;
    let mut edits = 0usize;
    let mut searches = 0usize;
    let mut subagents = 0usize;
    let mut commands = 0usize;

    for step in steps.iter().filter(|step| !step.running) {
        let cleaned = clean_tool_label(&step.label);
        let (kind, _) = classify_tool_kind_and_rest(&cleaned);
        match kind {
            ToolVerbKind::Read => reads += 1,
            ToolVerbKind::Edited | ToolVerbKind::Wrote => edits += 1,
            ToolVerbKind::Searched => searches += 1,
            ToolVerbKind::Delegated => subagents += 1,
            ToolVerbKind::Ran => commands += 1,
        }
    }

    let mut clauses: Vec<String> = Vec::new();
    if edits > 0 {
        let noun = if edits == 1 { "file" } else { "files" };
        clauses.push(format!("edited {edits} {noun}"));
    }
    if reads > 0 {
        let noun = if reads == 1 { "file" } else { "files" };
        clauses.push(format!("read {reads} {noun}"));
    }
    if searches > 0 {
        let noun = if searches == 1 { "search" } else { "searches" };
        clauses.push(format!("ran {searches} {noun}"));
    }
    if subagents > 0 {
        let noun = if subagents == 1 {
            "subagent"
        } else {
            "subagents"
        };
        clauses.push(format!("started {subagents} {noun}"));
    }
    if commands > 0 {
        let noun = if commands == 1 { "command" } else { "commands" };
        clauses.push(format!("ran {commands} {noun}"));
    }

    if clauses.is_empty() {
        return "Thought".to_owned();
    }

    if let Some(first) = clauses.first_mut()
        && let Some(ch) = first.get_mut(0..1)
    {
        ch.make_ascii_uppercase();
    }

    format!("Thought · {}", clauses.join(", "))
}

/// Formats an elapsed turn duration in original Beep compact units (`18s`, `3m 54s`, `1h 04m`).
pub fn format_working_elapsed(elapsed_secs: u64) -> Option<String> {
    if elapsed_secs == 0 || elapsed_secs >= 86_400 {
        return None;
    }
    if elapsed_secs < 60 {
        Some(format!("{elapsed_secs}s"))
    } else if elapsed_secs < 3_600 {
        let mins = elapsed_secs / 60;
        let secs = elapsed_secs % 60;
        Some(format!("{mins}m {secs}s"))
    } else {
        let hours = elapsed_secs / 3_600;
        let mins = (elapsed_secs % 3_600) / 60;
        Some(format!("{hours}h {mins:02}m"))
    }
}

struct WorkingSinceSlot {
    session_id: String,
    turn_anchor: String,
    started_ms: i64,
    frozen_now_ms: i64,
}

thread_local! {
    static WORKING_SINCE_TRACKER: RefCell<Vec<WorkingSinceSlot>> =
        RefCell::new(Vec::with_capacity(16));
}

fn current_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn working_elapsed_between(started_ms: i64, now_ms: i64) -> Option<String> {
    if now_ms <= 0 || started_ms <= 0 {
        return None;
    }
    let elapsed_secs = ((now_ms - started_ms).max(0) / 1_000) as u64;
    format_working_elapsed(elapsed_secs)
}

fn resolve_working_timing(open: &SessionDetail) -> Option<(i64, i64)> {
    let now_ms = current_unix_ms();
    if now_ms <= 0 {
        return None;
    }

    let turn_anchor = open
        .entries
        .iter()
        .rfind(|e| matches!(e.kind, ChatEntryKind::User))
        .map(|e| e.id.as_str())
        .unwrap_or("initial");

    let pair = WORKING_SINCE_TRACKER.with(|tracker| {
        let mut slots = tracker.borrow_mut();
        if let Some(existing) = slots
            .iter()
            .find(|s| s.session_id == open.row.id && s.turn_anchor == turn_anchor)
        {
            return (existing.started_ms, existing.frozen_now_ms);
        }
        slots.retain(|s| s.session_id != open.row.id);
        let seed_ms = if open.row.updated_ms > 0
            && open.row.updated_ms <= now_ms
            && (now_ms - open.row.updated_ms) < 86_400_000
        {
            open.row.updated_ms
        } else {
            now_ms
        };
        if slots.len() >= 16 {
            slots.remove(0);
        }
        slots.push(WorkingSinceSlot {
            session_id: open.row.id.clone(),
            turn_anchor: turn_anchor.to_owned(),
            started_ms: seed_ms,
            frozen_now_ms: now_ms,
        });
        (seed_ms, now_ms)
    });

    Some(pair)
}

fn render_working_elapsed_lead(open: &SessionDetail, palette: &BeepPalette) -> AnyElement {
    let muted = palette.muted;
    let dim = palette.dim;
    let timing = resolve_working_timing(open);

    let build_lead = move |container: gpui_kit::Div, elapsed: Option<String>| {
        let mut row = container.child(div().flex_shrink_0().text_color(muted).child("Working"));
        if let Some(elapsed_str) = elapsed {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .text_size(px(11.5))
                    .text_color(dim)
                    .child(SharedString::from(elapsed_str)),
            );
        }
        row
    };

    let base = div().flex_shrink_0().flex().items_center().gap(px(7.0));

    if crate::status::still_animations_enabled() {
        let stable = timing
            .and_then(|(started_ms, frozen_now)| working_elapsed_between(started_ms, frozen_now));
        return build_lead(base, stable).into_any_element();
    }

    let started_ms = timing.map(|(started, _)| started);
    let anim = Animation::new(Duration::from_secs(1))
        .repeat_synced()
        .with_steps(1);

    base.with_animation("chat-working-elapsed", anim, move |container, _delta| {
        let live_elapsed =
            started_ms.and_then(|started| working_elapsed_between(started, current_unix_ms()));
        build_lead(container, live_elapsed)
    })
    .into_any_element()
}

fn clear_working_tracker(session_id: &str) {
    WORKING_SINCE_TRACKER.with(|tracker| {
        tracker.borrow_mut().retain(|s| s.session_id != session_id);
    });
}

/// Renders Beep's animated `5x5` Neural Spark dot-matrix (`14x14px`).
#[track_caller]
pub(crate) fn render_dot_matrix_5x5(color: Hsla, phase: usize) -> AnyElement {
    let caller = std::panic::Location::caller();
    let id = ElementId::NamedChild(
        Arc::new(ElementId::CodeLocation(*caller)),
        SharedString::from(format!("spark-{phase}")),
    );
    crate::status::render_neural_spark(id, 14.0, color)
}

/// Cleans a tool step label, collapsing multi-line whitespace, stripping raw JSON blobs,
/// and shortening long `.worktrees/<branch>/...` or deep host prefixes to crisp relative paths.
pub fn clean_tool_label(label: &str) -> String {
    let first_line = label
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if first_line.is_empty() {
        return "Tool".to_owned();
    }
    if is_json_like_blob(first_line) {
        return extract_human_value_from_json(first_line, None)
            .unwrap_or_else(|| "Tool".to_owned());
    }
    clean_tool_text(first_line)
}

/// Formats an optional tool step detail string into a single crisp human value (up to 48 chars),
/// stripping raw `{...}` / `[...]` JSON argument blobs and omitting details redundant with `label`.
pub fn format_clean_tool_detail(label: &str, detail: Option<&str>) -> Option<String> {
    let raw = detail?.trim();
    if raw.is_empty() {
        return None;
    }

    let cleaned_label = clean_tool_label(label);

    if is_json_like_blob(raw) {
        return extract_human_value_from_json(raw, Some(&cleaned_label));
    }

    let first_line = raw.lines().map(str::trim).find(|line| !line.is_empty())?;
    if is_json_like_blob(first_line) {
        return extract_human_value_from_json(first_line, Some(&cleaned_label));
    }

    let cleaned = clean_tool_text(first_line);
    if cleaned.is_empty() || is_redundant_with_label(&cleaned_label, &cleaned) {
        return None;
    }
    sanitize_final_tool_detail(&cleaned)
}

fn is_json_like_blob(text: &str) -> bool {
    let trimmed = text.trim_start();
    trimmed.starts_with('{')
        || trimmed.starts_with('[')
        || trimmed.contains("\"Path\":")
        || trimmed.contains("\"path\":")
        || trimmed.contains("\"file_path\":")
        || trimmed.contains("\"filePath\":")
        || trimmed.contains("\"CommandLine\":")
        || trimmed.contains("\"command\":")
        || trimmed.contains("\"Edits\":")
        || trimmed.contains("\"Replacement\":")
        || trimmed.contains("\"Target\":")
        || trimmed.contains("\"EndLine\":")
        || trimmed.contains("\"StartLine\":")
        || trimmed.contains("\":\"")
        || trimmed.contains("\": ")
}

fn extract_human_value_from_json(raw: &str, cleaned_label: Option<&str>) -> Option<String> {
    const COMMAND_KEYS: [&str; 6] = [
        "CommandLine",
        "command",
        "cmd",
        "toolSummary",
        "description",
        "ScriptPath",
    ];
    const PATH_KEYS: [&str; 8] = [
        "Path",
        "path",
        "file_path",
        "filePath",
        "notebook_path",
        "Directory",
        "cwd",
        "Cwd",
    ];
    const QUERY_KEYS: [&str; 9] = [
        "query",
        "Query",
        "pattern",
        "Pattern",
        "url",
        "Url",
        "Uri",
        "Role",
        "Description",
    ];

    let parsed = serde_json::from_str::<serde_json::Value>(raw).ok();
    let lookup_str = |keys: &[&str]| -> Option<String> {
        if let Some(serde_json::Value::Object(map)) = &parsed {
            for key in keys {
                if let Some(val) = map.get(*key).and_then(|v| v.as_str()) {
                    let trimmed = val.trim();
                    if !trimmed.is_empty() {
                        return Some(trimmed.to_owned());
                    }
                }
            }
        }
        for key in keys {
            if let Some(val) = extract_json_string_field_lenient(raw, key) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_owned());
                }
            }
        }
        None
    };

    let lookup_u64 = |keys: &[&str]| -> Option<u64> {
        if let Some(serde_json::Value::Object(map)) = &parsed {
            for key in keys {
                if let Some(num) = map.get(*key).and_then(|v| v.as_u64()) {
                    return Some(num);
                }
            }
        }
        for key in keys {
            if let Some(num) = extract_json_u64_field_lenient(raw, key) {
                return Some(num);
            }
        }
        None
    };

    if let Some(cmd) = lookup_str(&COMMAND_KEYS) {
        let cleaned = clean_tool_text(&cmd);
        if cleaned.is_empty() {
            return None;
        }
        if let Some(lbl) = cleaned_label
            && is_redundant_with_label(lbl, &cleaned)
        {
            return None;
        }
        return sanitize_final_tool_detail(&cleaned);
    }

    if let Some(path_val) = lookup_str(&PATH_KEYS) {
        let shortened = shorten_tool_path_str(&path_val);
        let basename = path_basename(&shortened);
        let start_line = lookup_u64(&["StartLine", "start_line", "offset"]);
        let end_line = lookup_u64(&["EndLine", "end_line"]);

        if let Some(lbl) = cleaned_label
            && !basename.is_empty()
            && contains_ascii_case_insensitive(lbl, basename)
        {
            return None;
        }

        let target = if shortened.chars().count() <= 36 {
            shortened
        } else {
            basename.to_owned()
        };
        if target.is_empty() {
            return None;
        }

        let formatted = match (start_line, end_line) {
            (Some(s), Some(e)) if !target.contains(':') => format!("{target}:{s}-{e}"),
            (None, Some(e)) if !target.contains(':') => format!("{target}:1-{e}"),
            (Some(s), None) if !target.contains(':') => format!("{target}:{s}"),
            _ => target,
        };
        return sanitize_final_tool_detail(&formatted);
    }

    if let Some(query_val) = lookup_str(&QUERY_KEYS) {
        let cleaned = clean_tool_text(&query_val);
        if cleaned.is_empty() {
            return None;
        }
        if let Some(lbl) = cleaned_label
            && is_redundant_with_label(lbl, &cleaned)
        {
            return None;
        }
        return sanitize_final_tool_detail(&cleaned);
    }

    None
}

fn extract_json_string_field_lenient(raw: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let mut search_from = 0usize;
    while let Some(rel) = raw[search_from..].find(&needle) {
        let after_key = search_from + rel + needle.len();
        let rest = raw[after_key..].trim_start();
        if let Some(after_colon) = rest.strip_prefix(':') {
            let val_rest = after_colon.trim_start();
            if let Some(str_body) = val_rest.strip_prefix('"') {
                let mut out = String::new();
                let mut chars = str_body.chars();
                while let Some(ch) = chars.next() {
                    if ch == '"' {
                        break;
                    }
                    if ch == '\\' {
                        match chars.next() {
                            Some('n' | 'r' | 't') => out.push(' '),
                            Some(escaped) => out.push(escaped),
                            None => break,
                        }
                    } else {
                        out.push(ch);
                    }
                }
                return Some(out);
            }
        }
        search_from = after_key;
    }
    None
}

fn extract_json_u64_field_lenient(raw: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{key}\"");
    let mut search_from = 0usize;
    while let Some(rel) = raw[search_from..].find(&needle) {
        let after_key = search_from + rel + needle.len();
        let rest = raw[after_key..].trim_start();
        if let Some(after_colon) = rest.strip_prefix(':') {
            let val_rest = after_colon.trim_start();
            let digits: String = val_rest
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if !digits.is_empty()
                && let Ok(num) = digits.parse::<u64>()
            {
                return Some(num);
            }
        }
        search_from = after_key;
    }
    None
}

fn clean_tool_text(input: &str) -> String {
    let mut tokens = Vec::new();
    for raw_tok in input.split_whitespace() {
        tokens.push(shorten_tool_token(raw_tok));
    }
    tokens.join(" ")
}

fn shorten_tool_token(token: &str) -> String {
    if token.contains("://") || (!token.contains('/') && !token.contains('\\')) {
        return token.to_owned();
    }
    let start = token
        .find(|c: char| !matches!(c, '(' | '[' | '"' | '\'' | '`'))
        .unwrap_or(0);
    let end = token
        .rfind(|c: char| !matches!(c, ')' | ']' | '"' | '\'' | '`' | ',' | ';'))
        .map(|idx| idx + token[idx..].chars().next().map_or(0, char::len_utf8))
        .unwrap_or(token.len());
    if start >= end {
        return token.to_owned();
    }
    let prefix = &token[..start];
    let core = &token[start..end];
    let suffix = &token[end..];
    format!("{prefix}{}{suffix}", shorten_tool_path_str(core))
}

fn shorten_tool_path_str(path: &str) -> String {
    if path.contains("://") {
        return path.to_owned();
    }
    let normalized: Cow<'_, str> = if path.contains('\\') {
        Cow::Owned(path.replace('\\', "/"))
    } else {
        Cow::Borrowed(path)
    };

    for marker in [
        "/.worktrees/",
        ".worktrees/",
        "/.claude/worktrees/",
        ".claude/worktrees/",
    ] {
        if let Some((before, after)) = normalized.split_once(marker)
            && (marker.starts_with('/') || before.is_empty())
            && let Some((_, rel)) = after.split_once('/')
        {
            let trimmed_rel = rel.trim_matches('/');
            if !trimmed_rel.is_empty() {
                return trimmed_rel.to_owned();
            }
        }
    }

    if normalized.starts_with('/') {
        let segs: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();
        if segs.len() >= 4 && matches!(segs[0], "home" | "Users") {
            return segs[3..].join("/");
        }
        if segs.len() == 3 && matches!(segs[0], "home" | "Users") {
            return segs[2].to_owned();
        }
        if segs.len() >= 3 && segs[0] == "srv" {
            return segs[2..].join("/");
        }
        if segs.len() > 3 {
            return segs[segs.len() - 3..].join("/");
        }
    }

    normalized.into_owned()
}

fn path_basename(path: &str) -> &str {
    let without_anchor = path
        .split_once('#')
        .map_or(path, |(p, _)| p)
        .split_once(':')
        .map_or(path, |(p, _)| p);
    without_anchor
        .rsplit('/')
        .find(|s| !s.is_empty())
        .unwrap_or(without_anchor)
}

fn contains_ascii_case_insensitive(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack
        .to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

fn is_redundant_with_label(cleaned_label: &str, candidate: &str) -> bool {
    cleaned_label.eq_ignore_ascii_case(candidate)
        || contains_ascii_case_insensitive(cleaned_label, candidate)
}

fn sanitize_final_tool_detail(candidate: &str) -> Option<String> {
    let trimmed = candidate.trim();
    if trimmed.is_empty() || is_json_like_blob(trimmed) {
        return None;
    }
    Some(truncate_clean_chars(trimmed, MAX_CLEAN_TOOL_DETAIL_CHARS))
}

fn truncate_clean_chars(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    let keep = max_chars.saturating_sub(3);
    let prefix: String = text.chars().take(keep).collect();
    format!("{prefix}...")
}

/// Returns `true` when a transcript entry's trimmed text is a `[conversation compacted]` marker.
pub fn is_conversation_compacted_text(text: &str) -> bool {
    let trimmed = text.trim();
    trimmed.eq_ignore_ascii_case("[conversation compacted]")
}

/// Renders the center session conversation pane.
pub fn render_chat_pane(props: ChatPaneProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let detail = if props.new_session_mode {
        None
    } else {
        props.detail
    };

    let mut root = div()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(palette.sheet)
        .flex()
        .flex_col();

    if props.show_header {
        root = root.child(render_header(
            detail,
            props.draft_project_name,
            props.draft_machine_name,
            props.draft_agent,
            props.new_session_mode,
            props.dock_open,
            &palette,
            &props.handlers,
        ));
    }

    if let Some(find_bar) = props.find_bar {
        root = root.child(div().flex_shrink_0().w_full().child(find_bar));
    }

    if let Some(error_text) = props.last_error {
        root = root.child(render_error_banner(
            error_text,
            &palette,
            Rc::clone(&props.handlers.on_dismiss_error),
        ));
    }

    let transcript = render_transcript_area(
        detail,
        props.draft_project_name,
        props.new_session_mode,
        props.show_all_entries,
        props.find_query,
        props.tool_fold_override,
        props.scroll_handle,
        &palette,
        Rc::clone(&props.handlers.on_show_all_entries),
        props.handlers.on_answer_question.clone(),
        props.handlers.on_openui_action.clone(),
        props.handlers.on_link_click.clone(),
        props.resolve_image,
        props.on_open_image,
    );
    root = root.child(transcript);

    let mut bottom_inner = div()
        .w_full()
        .max_w(px(CHAT_COLUMN_MAX_WIDTH_PX))
        .px(px(20.0))
        .pt(px(4.0))
        .pb(px(8.0))
        .flex()
        .flex_col();

    if let Some(open) = detail {
        if open.row.status == RowStatus::Working || open.row.is_running {
            let doing_detail = open
                .row
                .doing
                .as_deref()
                .map(str::trim)
                .filter(|d| !d.is_empty() && !d.eq_ignore_ascii_case("working"))
                .map(clean_tool_label);

            let mut working_row = div()
                .w_full()
                .min_w_0()
                .py(px(4.0))
                .mb(px(4.0))
                .flex()
                .items_center()
                .gap(px(7.0))
                .font_family(sans_font())
                .text_size(px(12.5))
                .line_height(px(18.0))
                .child(crate::status::render_neural_spark(
                    "chat-working-spark",
                    15.0,
                    palette.accent,
                ))
                .child(render_working_elapsed_lead(open, &palette));

            if let Some(doing_str) = doing_detail {
                working_row = working_row
                    .child(div().flex_shrink_0().text_color(palette.dim).child("·"))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(mono_font())
                            .text_size(px(11.5))
                            .text_color(palette.dim)
                            .child(SharedString::from(doing_str)),
                    );
            }

            bottom_inner = bottom_inner.child(working_row);
        } else {
            clear_working_tracker(&open.row.id);
        }
    }

    if let Some(open) = detail
        && let Some(summary) = todo_dock_summary(&open.todos, open.row.status)
    {
        bottom_inner = bottom_inner.child(render_todo_dock(
            &open.todos,
            &summary,
            props.todos_expanded,
            &palette,
            Rc::clone(&props.handlers.on_toggle_todos),
        ));
    }

    bottom_inner = bottom_inner.child(div().w_full().child(props.composer_element));

    let bottom_stack = div().flex_shrink_0().w_full().child(bottom_inner);

    root.child(bottom_stack).into_any_element()
}

struct SessionHeaderMeta<'a> {
    agent: &'a str,
    title_label: SharedString,
    location_label: SharedString,
    status: RowStatus,
    changed_files: usize,
    meter_ratio: f32,
    token_label: Option<SharedString>,
}

fn resolve_session_header_meta<'a>(
    detail: Option<&'a SessionDetail>,
    draft_project_name: Option<&str>,
    draft_machine_name: Option<&str>,
    draft_agent: Option<&'a str>,
    new_session_mode: bool,
) -> SessionHeaderMeta<'a> {
    match detail {
        Some(open) => {
            let project = open.row.project_name.as_deref().or_else(|| {
                open.row
                    .cwd
                    .as_deref()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
            });
            let explicit_branch = open.row.branch.as_deref().filter(|b| !b.is_empty());
            let inferred_branch = if explicit_branch.is_none() {
                infer_worktree_branch(open.row.cwd.as_deref())
            } else {
                None
            };
            let branch = explicit_branch.or(inferred_branch.as_deref());
            let location = format_session_location(project, branch, Some(&open.row.machine_name));
            let (meter_ratio, token_label) = cached_context_meter(&open.row.id, &open.entries);
            SessionHeaderMeta {
                agent: open.row.agent.as_str(),
                title_label: SharedString::from(open.row.title.clone()),
                location_label: SharedString::from(location),
                status: open.row.status,
                changed_files: open.row.changed_files,
                meter_ratio,
                token_label,
            }
        }
        None if new_session_mode => SessionHeaderMeta {
            agent: draft_agent.unwrap_or("claude"),
            title_label: SharedString::from("New session"),
            location_label: SharedString::from(format_session_location(
                draft_project_name,
                None,
                draft_machine_name,
            )),
            status: RowStatus::Idle,
            changed_files: 0,
            meter_ratio: 0.0,
            token_label: None,
        },
        None => SessionHeaderMeta {
            agent: "claude",
            title_label: SharedString::from("Beep"),
            location_label: SharedString::from(format_session_location(
                draft_project_name,
                None,
                draft_machine_name,
            )),
            status: RowStatus::Idle,
            changed_files: 0,
            meter_ratio: 0.0,
            token_label: None,
        },
    }
}

fn session_identity(meta: &SessionHeaderMeta<'_>, palette: &BeepPalette) -> gpui_kit::Div {
    div()
        .flex()
        .items_center()
        .gap(px(9.0))
        .min_w(px(138.0))
        .flex_auto()
        .flex_basis(px(168.0))
        .overflow_hidden()
        .child(icons::render_harness_icon_sized(meta.agent, 18.0, palette))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(1.0))
                .child(
                    div()
                        .truncate()
                        .font_family(sans_font())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(13.0))
                        .line_height(px(16.0))
                        .text_color(palette.fg)
                        .child(meta.title_label.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .font_family(mono_font())
                        .text_size(px(11.0))
                        .line_height(px(14.0))
                        .text_color(palette.muted)
                        .child(meta.location_label.clone()),
                ),
        )
}

fn context_meter_fill_color(ratio: f32, palette: &BeepPalette) -> Hsla {
    if ratio >= 0.90 {
        palette.err
    } else if ratio >= 0.75 {
        palette.warn
    } else {
        palette.accent
    }
}

fn session_stats(
    meta: &SessionHeaderMeta<'_>,
    palette: BeepPalette,
    files_id: &'static str,
    on_toggle_diff: ChatAction,
) -> gpui_kit::Div {
    let (label, color) = match meta.status {
        RowStatus::Working => ("WORKING", palette.accent),
        RowStatus::NeedsYou => ("WAITING FOR YOU", palette.hot),
        RowStatus::Failed => ("FAILED", palette.err),
        RowStatus::Unread => ("UNREAD", palette.accent),
        RowStatus::Idle => ("IDLE", palette.muted),
    };

    let mut stats = div()
        .flex()
        .min_w_0()
        .flex_shrink_0()
        .max_w(gpui_kit::relative(0.42))
        .items_center()
        .gap(px(10.0))
        .font_family(mono_font())
        .text_size(px(11.0))
        .text_color(palette.muted);

    if let Some(tokens) = &meta.token_label {
        let bar_fill = context_meter_fill_color(meta.meter_ratio, &palette);
        let meter = div()
            .w(px(CONTEXT_METER_WIDTH_PX))
            .h(px(CONTEXT_METER_HEIGHT_PX))
            .flex_shrink_0()
            .rounded(px(2.0))
            .bg(palette.dark_tint(0.12, palette.border_strong))
            .overflow_hidden()
            .child(
                div()
                    .w(px(if meta.meter_ratio > 0.0 {
                        (meta.meter_ratio.clamp(0.0, 1.0) * CONTEXT_METER_WIDTH_PX).max(1.5)
                    } else {
                        0.0
                    }))
                    .h_full()
                    .rounded(px(2.0))
                    .bg(bar_fill),
            );

        let context_pill = div()
            .min_w_0()
            .h(px(22.0))
            .px(px(7.0))
            .rounded(px(RADIUS_XS))
            .bg(palette.dark_tint(0.04, palette.bg_elevated))
            .flex()
            .items_center()
            .gap(px(7.0))
            .child(meter)
            .child(div().min_w_0().truncate().child(tokens.clone()));

        stats = stats.child(context_pill);
    }

    if meta.changed_files > 0 {
        stats = stats.child(
            div()
                .id(files_id)
                .h(px(22.0))
                .px(px(6.0))
                .whitespace_nowrap()
                .rounded(px(RADIUS_XS))
                .bg(palette.dark_tint(0.04, palette.bg_elevated))
                .cursor_pointer()
                .hover(move |s| s.bg(palette.hover).text_color(palette.fg))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    on_toggle_diff(window, cx);
                })
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(icons::changes(palette.muted))
                .child(meta.changed_files.to_string()),
        );
    }

    stats.child(
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .whitespace_nowrap()
            .gap(px(5.5))
            .text_size(px(10.5))
            .text_color(color)
            .child(div().size(px(5.5)).rounded_full().bg(color))
            .child(label),
    )
}

/// Renders the unified full-width `42px` Beep Session Top Bar (`#0f1011`, `1px` bottom border,
/// draggable) with left harness/title/location + context meter/files/status, and right live
/// inline `UsageSnapshot` pills + notification bell badge + reopen-dock button.
pub fn render_session_top_bar(props: SessionTopBarProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let detail = if props.new_session_mode {
        None
    } else {
        props.detail
    };
    let meta = resolve_session_header_meta(
        detail,
        props.draft_project_name,
        props.draft_machine_name,
        props.draft_agent,
        props.new_session_mode,
    );

    let left = div()
        .flex()
        .min_w_0()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .id("toggle-left-panel")
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(palette.muted)
                .hover(move |s| s.text_color(palette.fg))
                .child("Sidebar")
                .on_click(move |_, window, cx| (props.on_left)(window, cx)),
        )
        .child(session_identity(&meta, &palette));
    let stats = session_stats(
        &meta,
        palette,
        "session-top-bar-changed-files",
        props.on_toggle_diff,
    );

    let mut right = div()
        .flex()
        .items_center()
        .justify_end()
        .min_w_0()
        .max_w(gpui_kit::relative(0.5))
        .gap(px(12.0));

    if detail.is_some_and(|d| d.row.project_name.is_some()) {
        right = right.child(
            div()
                .id("session-move")
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(palette.muted)
                .hover(move |s| s.text_color(palette.fg))
                .child("Move...")
                .on_click(move |_, window, cx| (props.on_move)(window, cx)),
        );
    }

    let cluster = render_top_bar_right_cluster(
        &TopBarCluster {
            usage: props.usage,
            bell_count: props.bell_count,
            usage_open: props.usage_open,
            notifications_open: props.notifications_open,
            on_toggle_usage: props.on_open_usage,
            on_toggle_notifications: props.on_open_notifications,
        },
        &palette,
    );
    let hover_bg = palette.hover;

    if !props.dock_open {
        let on_reopen = props.on_reopen_dock;
        right = right.child(
            div()
                .id("session-top-bar-reopen-dock-btn")
                .w(px(26.0))
                .h(px(26.0))
                .flex_shrink_0()
                .rounded(px(RADIUS_XS))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .hover(move |s| s.bg(hover_bg))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    on_reopen(window, cx);
                })
                .child(icons::sidebar_toggle(palette.muted)),
        );
    }

    div()
        .id("session-top-bar")
        .h(px(SESSION_TOP_BAR_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(14.0))
        .bg(palette.bg_base)
        .border_b_1()
        .border_color(palette.dark_tint(0.06, palette.border))
        .window_control_area(WindowControlArea::Drag)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(left)
        .child(stats)
        .child(right.child(cluster))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_header(
    detail: Option<&SessionDetail>,
    draft_project_name: Option<&str>,
    draft_machine_name: Option<&str>,
    draft_agent: Option<&str>,
    new_session_mode: bool,
    dock_open: bool,
    palette: &BeepPalette,
    handlers: &ChatPaneHandlers,
) -> AnyElement {
    let palette = *palette;
    let meta = resolve_session_header_meta(
        detail,
        draft_project_name,
        draft_machine_name,
        draft_agent,
        new_session_mode,
    );
    let left = session_identity(&meta, &palette);
    let mut right = session_stats(
        &meta,
        palette,
        "chat-header-changed-files",
        Rc::clone(&handlers.on_toggle_diff),
    );

    if !dock_open {
        let on_reopen = Rc::clone(&handlers.on_reopen_dock);
        right = right.child(
            div()
                .id("chat-header-reopen-dock-btn")
                .w(px(24.0))
                .h(px(24.0))
                .flex_shrink_0()
                .rounded(px(RADIUS_XS))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .hover(move |s| s.bg(palette.hover))
                .on_click(move |_, window, cx| on_reopen(window, cx))
                .child(icons::sidebar_toggle(palette.muted)),
        );
    }

    div()
        .h(px(CHAT_HEADER_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(14.0))
        .bg(palette.sheet)
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(left)
        .child(right)
        .into_any_element()
}

struct ContextMeterCacheSlot {
    session_id: String,
    entry_count: usize,
    last_entry_id: String,
    last_entry_markdown_len: usize,
    value: (f32, Option<SharedString>),
}

thread_local! {
    static CONTEXT_METER_CACHE: RefCell<Vec<ContextMeterCacheSlot>> =
        RefCell::new(Vec::with_capacity(CONTEXT_METER_CACHE_CAPACITY));
    #[cfg(test)]
    static CONTEXT_METER_COMPUTE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn cached_context_meter(session_id: &str, entries: &[ChatEntry]) -> (f32, Option<SharedString>) {
    let Some(last) = entries.last() else {
        return (0.0, None);
    };

    let entry_count = entries.len();
    let last_id = last.id.as_str();
    let last_len = last.markdown.len();

    if let Some(hit) = CONTEXT_METER_CACHE.with(|cache| {
        let mut slots = cache.borrow_mut();
        let idx = slots.iter().rposition(|slot| {
            slot.entry_count == entry_count
                && slot.last_entry_markdown_len == last_len
                && slot.session_id == session_id
                && slot.last_entry_id == last_id
        })?;
        let last_slot_idx = slots.len() - 1;
        if idx == last_slot_idx {
            Some(slots[idx].value.clone())
        } else {
            let slot = slots.remove(idx);
            let value = slot.value.clone();
            slots.push(slot);
            Some(value)
        }
    }) {
        return hit;
    }

    #[cfg(test)]
    CONTEXT_METER_COMPUTE_COUNT.with(|c| c.set(c.get() + 1));

    let computed = estimate_context_meter(entries);
    CONTEXT_METER_CACHE.with(|cache| {
        let mut slots = cache.borrow_mut();
        if slots.len() >= CONTEXT_METER_CACHE_CAPACITY {
            slots.remove(0);
        }
        slots.push(ContextMeterCacheSlot {
            session_id: session_id.to_owned(),
            entry_count,
            last_entry_id: last_id.to_owned(),
            last_entry_markdown_len: last_len,
            value: computed.clone(),
        });
    });
    computed
}

fn estimate_context_meter(entries: &[ChatEntry]) -> (f32, Option<SharedString>) {
    if entries.is_empty() {
        return (0.0, None);
    }
    let total_chars: usize = entries.iter().map(|e| e.markdown.len()).sum();
    let est_tokens = (total_chars / 4).max(entries.len() * 24);
    // SessionDetail has no provider context limit or usage total.
    let ratio = (est_tokens as f32 / 128_000.0).min(1.0);
    let tokens = if est_tokens >= 1_000_000 {
        format!("{:.1}M", est_tokens as f64 / 1_000_000.0)
    } else if est_tokens >= 1_000 {
        format!("{:.1}k", est_tokens as f64 / 1_000.0)
    } else {
        est_tokens.to_string()
    };
    let label = if ratio < 0.01 {
        format!("<1% of 128k  ~{tokens} tokens")
    } else {
        format!("~{:.0}% of 128k  {tokens} tokens", ratio * 100.0)
    };
    (ratio, Some(label.into()))
}

fn render_error_banner(
    error_text: &str,
    palette: &BeepPalette,
    on_dismiss: ChatAction,
) -> AnyElement {
    let palette = *palette;

    div()
        .flex_shrink_0()
        .w_full()
        .px(px(16.0))
        .py(px(7.0))
        .bg(palette.diff_del_bg)
        .border_b_1()
        .border_color(palette.err.opacity(0.35))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(icons::alert(palette.err))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(sans_font())
                .text_size(px(12.5))
                .text_color(palette.err)
                .child(SharedString::from(error_text.to_owned())),
        )
        .child(
            div()
                .id("chat-error-dismiss")
                .w(px(22.0))
                .h(px(22.0))
                .flex_shrink_0()
                .rounded(px(RADIUS_XS))
                .cursor_pointer()
                .hover(move |s| s.bg(palette.hover))
                .flex()
                .items_center()
                .justify_center()
                .on_click(move |_, window, cx| on_dismiss(window, cx))
                .child(icons::close(palette.err)),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_transcript_area(
    detail: Option<&SessionDetail>,
    draft_project_name: Option<&str>,
    new_session_mode: bool,
    show_all_entries: bool,
    find_query: Option<&str>,
    tool_fold_override: Option<(u64, ToolFoldOverride)>,
    scroll_handle: &ScrollHandle,
    palette: &BeepPalette,
    on_show_all_entries: ChatAction,
    on_answer_question: Option<ApprovalAnswerCallback>,
    on_openui_action: Option<OpenUiActionCallback>,
    on_link_click: Option<MarkdownLinkCallback>,
    resolve_image: Option<ChatImageResolver>,
    on_open_image: Option<ChatImageOpenCallback>,
) -> AnyElement {
    let palette = *palette;

    let Some(open) = detail else {
        let heading = if new_session_mode {
            match draft_project_name {
                Some(name) => SharedString::from(format!("New session in {name}")),
                None => SharedString::from("Start a new session"),
            }
        } else {
            SharedString::from("No session selected")
        };
        let subtitle = if new_session_mode {
            "Type a prompt below. Prewarming starts as soon as you begin typing."
        } else {
            "Pick a session from the sidebar or start a new session."
        };

        return div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .p(px(24.0))
            .child(
                div()
                    .font_family(sans_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(14.5))
                    .text_color(palette.fg)
                    .child(heading),
            )
            .child(
                div()
                    .font_family(sans_font())
                    .text_size(px(13.5))
                    .text_color(palette.muted)
                    .child(subtitle),
            )
            .into_any_element();
    };

    if open.entries.is_empty() && open.pending_question.is_none() {
        let is_loading = matches!(open.load, TranscriptLoad::Loading);
        let (title, tone) = match &open.load {
            TranscriptLoad::Loading => (SharedString::from("Loading transcript..."), palette.muted),
            TranscriptLoad::Failed(err) => (
                SharedString::from(format!("Failed to load transcript: {err}")),
                palette.err,
            ),
            TranscriptLoad::Idle | TranscriptLoad::Loaded => {
                if open.row.status == RowStatus::Working || open.row.is_running {
                    (SharedString::from("Starting the agent..."), palette.muted)
                } else {
                    (
                        SharedString::from("No messages yet. Send a prompt below."),
                        palette.muted,
                    )
                }
            }
        };

        let mut row = div().flex().items_center().gap(px(8.0));
        if is_loading || open.row.status == RowStatus::Working || open.row.is_running {
            row = row.child(crate::status::render_neural_spark(
                "chat-loading-spark",
                15.0,
                palette.accent,
            ));
        }
        row = row.child(
            div()
                .font_family(sans_font())
                .text_size(px(13.0))
                .text_color(tone)
                .child(title),
        );

        return div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.0))
            .child(row)
            .into_any_element();
    }

    let hidden_count = hidden_transcript_entry_count(open.entries.len(), show_all_entries);
    let visible_entries = &open.entries[hidden_count..];

    let mut column = div()
        .w_full()
        .max_w(px(CHAT_COLUMN_MAX_WIDTH_PX))
        .px(px(20.0))
        .pt(px(14.0))
        .pb(px(18.0))
        .flex()
        .flex_col()
        .gap(px(14.0));

    if hidden_count > 0 {
        column = column.child(
            div().w_full().flex().justify_start().child(
                div()
                    .id("chat-show-earlier-entries")
                    .h(px(24.0))
                    .px(px(9.0))
                    .rounded(px(RADIUS_XS))
                    .bg(palette.dark_tint(0.06, palette.bg_elevated))
                    .cursor_pointer()
                    .hover(move |s| {
                        s.bg(palette.dark_tint(0.11, palette.bg_hover))
                            .text_color(palette.fg)
                    })
                    .flex()
                    .items_center()
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(palette.muted)
                    .on_click(move |_, window, cx| on_show_all_entries(window, cx))
                    .child(SharedString::from(format!(
                        "Show {hidden_count} earlier messages"
                    ))),
            ),
        );
    }

    let md_styles = beep_markdown_style(&palette);

    let find_needle_lower = find_query
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(str::to_lowercase);
    let last_tool_entry_idx = visible_entries.iter().rposition(
        |entry| matches!(&entry.kind, ChatEntryKind::Assistant { tools, .. } if !tools.is_empty()),
    );

    for (idx, entry) in visible_entries.iter().enumerate() {
        let is_last_tool_block = last_tool_entry_idx == Some(idx);
        let rendered = render_beep_transcript_entry(
            entry,
            tool_fold_override,
            is_last_tool_block,
            &palette,
            &md_styles,
            &on_openui_action,
            &on_link_click,
            &resolve_image,
            &on_open_image,
        );
        let match_hits = find_needle_lower
            .as_deref()
            .map_or(0, |needle| count_entry_query_occurrences(entry, needle));
        if match_hits > 0 {
            let badge_label = if match_hits == 1 {
                SharedString::from("1 match")
            } else {
                SharedString::from(format!("{match_hits} matches"))
            };
            let match_wash = if palette.dark {
                palette.warn.opacity(0.07)
            } else {
                palette.warn.opacity(0.11)
            };
            column = column.child(
                div()
                    .w_full()
                    .min_w_0()
                    .rounded(px(RADIUS_XS))
                    .pl(px(10.0))
                    .pr(px(8.0))
                    .py(px(4.0))
                    .border_l_2()
                    .border_color(palette.warn)
                    .bg(match_wash)
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div().w_full().flex().justify_end().child(
                            div()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(3.0))
                                .bg(palette.warn.opacity(0.16))
                                .font_family(mono_font())
                                .font_weight(FontWeight::MEDIUM)
                                .text_size(px(10.0))
                                .line_height(px(14.0))
                                .text_color(palette.warn)
                                .child(badge_label),
                        ),
                    )
                    .child(rendered),
            );
        } else {
            column = column.child(rendered);
        }
    }

    if let Some(question) = &open.pending_question {
        let card_data = ApprovalCardData::from(question);
        let answer_cb: ApprovalAnswerCallback =
            on_answer_question.unwrap_or_else(|| Rc::new(|_, _, _, _| {}));
        column = column.child(render_approval_card(&card_data, &palette, answer_cb));
    }

    if matches!(open.load, TranscriptLoad::Loading) {
        column = column.child(
            div()
                .py(px(2.0))
                .flex()
                .items_center()
                .gap(px(7.0))
                .font_family(sans_font())
                .text_size(px(12.0))
                .text_color(palette.muted)
                .child(crate::status::render_neural_spark(
                    "chat-syncing-spark",
                    14.0,
                    palette.accent,
                ))
                .child("Syncing latest updates..."),
        );
    }

    let scroll_inner = div()
        .id("chat-transcript-scroll")
        .size_full()
        .overflow_y_scroll()
        .track_scroll(scroll_handle)
        .child(column);

    div()
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(scroll_inner)
        .vertical_scrollbar(scroll_handle)
        .into_any_element()
}

fn count_entry_query_occurrences(entry: &ChatEntry, needle_lower: &str) -> usize {
    if needle_lower.is_empty() {
        return 0;
    }
    let mut hits = entry.markdown.to_lowercase().matches(needle_lower).count();
    if let ChatEntryKind::Assistant { tools, .. } = &entry.kind {
        for step in tools {
            hits += step.label.to_lowercase().matches(needle_lower).count();
            if let Some(detail) = &step.detail {
                hits += detail.to_lowercase().matches(needle_lower).count();
            }
        }
    }
    hits
}

const fn hidden_transcript_entry_count(total: usize, show_all_entries: bool) -> usize {
    if show_all_entries || total <= MAX_INITIAL_VISIBLE_ENTRIES {
        0
    } else {
        total - MAX_INITIAL_VISIBLE_ENTRIES
    }
}

fn hash_str_u64(value: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn hash_tool_steps_u64(steps: &[ToolStep]) -> u64 {
    let mut hasher = DefaultHasher::new();
    steps.len().hash(&mut hasher);
    for step in steps {
        step.id.hash(&mut hasher);
        step.label.hash(&mut hasher);
        step.detail.hash(&mut hasher);
        step.running.hash(&mut hasher);
        step.failed.hash(&mut hasher);
    }
    hasher.finish()
}

struct SimpleLru<K, V> {
    capacity: usize,
    clock: u64,
    map: HashMap<K, (V, u64)>,
}

impl<K, V> SimpleLru<K, V>
where
    K: Copy + Eq + Hash,
{
    fn with_capacity(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            capacity: cap,
            clock: 0,
            map: HashMap::with_capacity(cap),
        }
    }

    fn next_tick(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    fn get_if(&mut self, key: &K, matches: impl FnOnce(&V) -> bool) -> Option<&V> {
        let tick = self.next_tick();
        let slot = self.map.get_mut(key)?;
        if !matches(&slot.0) {
            return None;
        }
        slot.1 = tick;
        Some(&slot.0)
    }

    fn insert(&mut self, key: K, value: V) {
        let tick = self.next_tick();
        if let Some(slot) = self.map.get_mut(&key) {
            slot.0 = value;
            slot.1 = tick;
            return;
        }
        if self.map.len() >= self.capacity
            && let Some(evict_key) = self
                .map
                .iter()
                .min_by_key(|(_, (_, ts))| *ts)
                .map(|(k, _)| *k)
        {
            self.map.remove(&evict_key);
        }
        self.map.insert(key, (value, tick));
    }
}

#[derive(Clone, Copy)]
enum PromptBadgeTone {
    Hot,
    Accent,
    Err,
    Muted,
}

impl PromptBadgeTone {
    fn from_state(state_trimmed: &str) -> (&'static str, Self) {
        if state_trimmed.eq_ignore_ascii_case("asking") {
            ("Waiting on you", Self::Hot)
        } else if state_trimmed.eq_ignore_ascii_case("failed")
            || state_trimmed.eq_ignore_ascii_case("error")
        {
            ("Failed", Self::Err)
        } else if state_trimmed.eq_ignore_ascii_case("running")
            || state_trimmed.eq_ignore_ascii_case("working")
        {
            ("Working", Self::Accent)
        } else if state_trimmed.eq_ignore_ascii_case("stopped") {
            ("Stopped", Self::Muted)
        } else if state_trimmed.eq_ignore_ascii_case("finished")
            || state_trimmed.eq_ignore_ascii_case("done")
            || state_trimmed.eq_ignore_ascii_case("completed")
        {
            ("Done", Self::Muted)
        } else {
            ("", Self::Muted)
        }
    }

    const fn resolve(self, palette: &BeepPalette) -> Hsla {
        match self {
            Self::Hot => palette.hot,
            Self::Accent => palette.accent,
            Self::Err => palette.err,
            Self::Muted => palette.muted,
        }
    }
}

struct PreparedUserPrompt {
    id_prefix: SharedString,
    text: SharedString,
    images: Arc<[TranscriptImageRef]>,
}

struct PreparedChildPrompt {
    id: ElementId,
    toggle_id: ElementId,
    open_link_id: ElementId,
    session_href: Option<SharedString>,
    md_cache_id: SharedString,
    md_id: ElementId,
    pics_id_prefix: SharedString,
    default_open: bool,
    display_name: SharedString,
    state_badge: Option<(SharedString, PromptBadgeTone)>,
    text: SharedString,
    images: Arc<[TranscriptImageRef]>,
}

struct PreparedSessionPrompt {
    id: ElementId,
    toggle_id: ElementId,
    open_link_id: ElementId,
    session_href: Option<SharedString>,
    md_cache_id: SharedString,
    md_id: ElementId,
    pics_id_prefix: SharedString,
    label: SharedString,
    text: SharedString,
    images: Arc<[TranscriptImageRef]>,
}

struct PreparedContextPrompt {
    id: ElementId,
    toggle_id: ElementId,
    text: SharedString,
}

enum PreparedPromptItem {
    User(Arc<PreparedUserPrompt>),
    Child(Arc<PreparedChildPrompt>),
    Session(Arc<PreparedSessionPrompt>),
    Context(Arc<PreparedContextPrompt>),
}

struct PreparedPromptSlot {
    entry_id: String,
    source: Arc<[PromptPart]>,
    items: Arc<[PreparedPromptItem]>,
}

enum PreparedAssistantItem {
    Markdown {
        id: ElementId,
        markdown: SharedString,
    },
    OpenUi(usize),
}

struct PreparedAssistantTurn {
    entry_id: String,
    segments: Arc<[AssistantMarkdownSegment]>,
    items: Arc<[PreparedAssistantItem]>,
    images: Arc<[TranscriptImageRef]>,
    pics_id_prefix: SharedString,
}

struct PreparedToolLine {
    kind: ToolVerbKind,
    #[cfg(test)]
    label: SharedString,
    target: SharedString,
    #[cfg(test)]
    detail: Option<SharedString>,
    extra_detail: Option<SharedString>,
    clickable_path: Option<SharedString>,
    running: bool,
    failed: bool,
}

struct PreparedToolSteps {
    entry_id: String,
    block_id: ElementId,
    override_gen_id: ElementId,
    toggle_id: ElementId,
    active: Option<usize>,
    summary: SharedString,
    steps: Box<[PreparedToolLine]>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ToolStepsCacheKey {
    entry_id_hash: u64,
    step_count: usize,
    steps_hash: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct SharedTextCacheKey {
    entry_id_hash: u64,
    text_len: usize,
    text_hash: u64,
}

thread_local! {
    static PREPARED_PROMPT_CACHE: RefCell<SimpleLru<usize, PreparedPromptSlot>> =
        RefCell::new(SimpleLru::with_capacity(PREPARED_ENTRY_CACHE_CAPACITY));
    static PREPARED_ASSISTANT_CACHE: RefCell<
        SimpleLru<SharedTextCacheKey, Arc<PreparedAssistantTurn>>,
    > = RefCell::new(SimpleLru::with_capacity(PREPARED_ENTRY_CACHE_CAPACITY));
    static PREPARED_TOOLS_CACHE: RefCell<SimpleLru<ToolStepsCacheKey, Arc<PreparedToolSteps>>> =
        RefCell::new(SimpleLru::with_capacity(PREPARED_ENTRY_CACHE_CAPACITY));
    static ENTRY_SHARED_TEXT_CACHE: RefCell<SimpleLru<SharedTextCacheKey, SharedString>> =
        RefCell::new(SimpleLru::with_capacity(64));
}

fn cached_entry_shared_text(entry_id: &str, text: &str) -> SharedString {
    let key = SharedTextCacheKey {
        entry_id_hash: hash_str_u64(entry_id),
        text_len: text.len(),
        text_hash: hash_str_u64(text),
    };
    if let Some(hit) =
        ENTRY_SHARED_TEXT_CACHE.with(|cache| cache.borrow_mut().get_if(&key, |_| true).cloned())
    {
        return hit;
    }
    let shared = SharedString::from(text.to_owned());
    ENTRY_SHARED_TEXT_CACHE.with(|cache| cache.borrow_mut().insert(key, shared.clone()));
    shared
}

fn prepared_prompt_items(
    entry_id: &str,
    cached_parts: &Arc<[PromptPart]>,
) -> Arc<[PreparedPromptItem]> {
    let ptr_key = Arc::as_ptr(cached_parts) as *const () as usize;
    if let Some(hit) = PREPARED_PROMPT_CACHE.with(|cache| {
        cache
            .borrow_mut()
            .get_if(&ptr_key, |slot| {
                Arc::ptr_eq(&slot.source, cached_parts) && slot.entry_id == entry_id
            })
            .map(|slot| Arc::clone(&slot.items))
    }) {
        return hit;
    }

    let visible = visible_prompt_parts_slice(cached_parts);
    let mut items = Vec::with_capacity(visible.len());
    for (idx, part) in visible.into_iter().enumerate() {
        let item = match part {
            PromptPart::User(text) => {
                let extracted = extract_transcript_images(text);
                if extracted.text.is_empty() && extracted.images.is_empty() {
                    continue;
                }
                PreparedPromptItem::User(Arc::new(PreparedUserPrompt {
                    id_prefix: SharedString::from(format!("prompt-user-{entry_id}-{idx}")),
                    text: SharedString::from(extracted.text),
                    images: extracted.images.into(),
                }))
            }
            PromptPart::Child {
                id,
                name,
                state,
                text,
            } => {
                let base = format!("prompt-child-{entry_id}-{idx}");
                let toggle = SharedString::from(format!("{base}-toggle"));
                let open_link = SharedString::from(format!("{base}-open-link"));
                let md_cache_id = SharedString::from(format!("{base}-md"));
                let pics_id_prefix = SharedString::from(format!("{base}-pics"));
                let extracted = extract_transcript_images(text);
                let state_trimmed = state.trim();
                let default_open = state_trimmed.eq_ignore_ascii_case("asking");
                let display_name = if !name.trim().is_empty() {
                    SharedString::from(name.trim().to_owned())
                } else if !id.trim().is_empty() {
                    SharedString::from(id.trim().to_owned())
                } else {
                    SharedString::from("Subagent")
                };
                let state_badge = (!state_trimmed.is_empty()).then(|| {
                    let (pretty, tone) = PromptBadgeTone::from_state(state_trimmed);
                    let badge = if pretty.is_empty() {
                        SharedString::from(state_trimmed.to_owned())
                    } else {
                        SharedString::from(pretty)
                    };
                    (badge, tone)
                });
                let id_trimmed = id.trim();
                let session_href = (!id_trimmed.is_empty() && !id_trimmed.starts_with("uds:"))
                    .then(|| SharedString::from(format!("beep://session/{id_trimmed}")));
                PreparedPromptItem::Child(Arc::new(PreparedChildPrompt {
                    id: ElementId::Name(SharedString::from(base)),
                    toggle_id: ElementId::Name(toggle),
                    open_link_id: ElementId::Name(open_link),
                    session_href,
                    md_id: ElementId::Name(md_cache_id.clone()),
                    md_cache_id,
                    pics_id_prefix,
                    default_open,
                    display_name,
                    state_badge,
                    text: SharedString::from(extracted.text),
                    images: extracted.images.into(),
                }))
            }
            PromptPart::Session { id, name, text } => {
                let base = format!("prompt-session-{entry_id}-{idx}");
                let toggle = SharedString::from(format!("{base}-toggle"));
                let open_link = SharedString::from(format!("{base}-open-link"));
                let md_cache_id = SharedString::from(format!("{base}-md"));
                let pics_id_prefix = SharedString::from(format!("{base}-pics"));
                let extracted = extract_transcript_images(text);
                let source_name = if !name.trim().is_empty() {
                    name.trim()
                } else if !id.trim().is_empty() {
                    id.trim()
                } else {
                    "another session"
                };
                let id_trimmed = id.trim();
                let session_href = (!id_trimmed.is_empty() && !id_trimmed.starts_with("uds:"))
                    .then(|| SharedString::from(format!("beep://session/{id_trimmed}")));
                PreparedPromptItem::Session(Arc::new(PreparedSessionPrompt {
                    id: ElementId::Name(SharedString::from(base)),
                    toggle_id: ElementId::Name(toggle),
                    open_link_id: ElementId::Name(open_link),
                    session_href,
                    md_id: ElementId::Name(md_cache_id.clone()),
                    md_cache_id,
                    pics_id_prefix,
                    label: SharedString::from(format!("From {source_name}")),
                    text: SharedString::from(extracted.text),
                    images: extracted.images.into(),
                }))
            }
            PromptPart::Context(text) => {
                let base = format!("prompt-ctx-{entry_id}-{idx}");
                let toggle = SharedString::from(format!("{base}-toggle"));
                PreparedPromptItem::Context(Arc::new(PreparedContextPrompt {
                    id: ElementId::Name(SharedString::from(base)),
                    toggle_id: ElementId::Name(toggle),
                    text: SharedString::from(text.clone()),
                }))
            }
        };
        items.push(item);
    }

    let items: Arc<[PreparedPromptItem]> = items.into();
    PREPARED_PROMPT_CACHE.with(|cache| {
        cache.borrow_mut().insert(
            ptr_key,
            PreparedPromptSlot {
                entry_id: entry_id.to_owned(),
                source: Arc::clone(cached_parts),
                items: Arc::clone(&items),
            },
        );
    });
    items
}

fn prepared_assistant_turn(entry_id: &str, markdown: &str) -> Arc<PreparedAssistantTurn> {
    let key = SharedTextCacheKey {
        entry_id_hash: hash_str_u64(entry_id),
        text_len: markdown.len(),
        text_hash: hash_str_u64(markdown),
    };
    if let Some(hit) = PREPARED_ASSISTANT_CACHE.with(|cache| {
        cache
            .borrow_mut()
            .get_if(&key, |slot| slot.entry_id == entry_id)
            .cloned()
    }) {
        return hit;
    }

    let extracted = extract_transcript_images(markdown);
    let segments: Arc<[AssistantMarkdownSegment]> = if extracted.text.is_empty() {
        Arc::from([])
    } else {
        cached_assistant_segments(entry_id, &extracted.text)
    };

    let items: Arc<[PreparedAssistantItem]> = segments
        .iter()
        .enumerate()
        .map(|(seg_idx, segment)| match segment {
            AssistantMarkdownSegment::Markdown(processed) => PreparedAssistantItem::Markdown {
                id: ElementId::Name(SharedString::from(format!("chat-md-{entry_id}-{seg_idx}"))),
                markdown: SharedString::from(processed.clone()),
            },
            AssistantMarkdownSegment::OpenUi(_) => PreparedAssistantItem::OpenUi(seg_idx),
        })
        .collect::<Vec<_>>()
        .into();

    let prepared = Arc::new(PreparedAssistantTurn {
        entry_id: entry_id.to_owned(),
        segments,
        items,
        images: extracted.images.into(),
        pics_id_prefix: SharedString::from(format!("assistant-pics-{entry_id}")),
    });

    PREPARED_ASSISTANT_CACHE.with(|cache| {
        cache.borrow_mut().insert(key, Arc::clone(&prepared));
    });
    prepared
}

fn prepared_tool_steps(entry_id: &str, tools: &[ToolStep]) -> Arc<PreparedToolSteps> {
    let key = ToolStepsCacheKey {
        entry_id_hash: hash_str_u64(entry_id),
        step_count: tools.len(),
        steps_hash: hash_tool_steps_u64(tools),
    };
    if let Some(hit) = PREPARED_TOOLS_CACHE.with(|cache| {
        cache
            .borrow_mut()
            .get_if(&key, |slot| slot.entry_id == entry_id)
            .cloned()
    }) {
        return hit;
    }

    let base = format!("turn-tools-{entry_id}");
    let override_gen = SharedString::from(format!("{base}-override-gen"));
    let toggle = SharedString::from(format!("{base}-toggle"));
    let active = tools.iter().rposition(|step| step.running);
    let summary = SharedString::from(format_thought_tool_summary(tools));
    let lines: Box<[PreparedToolLine]> = tools
        .iter()
        .map(|step| {
            let clean_label = clean_tool_label(&step.label);
            let clean_detail = match step.detail.as_deref().map(str::trim) {
                Some(raw) if raw.contains('\n') && !raw.lines().any(is_json_like_blob) => Some(
                    raw.lines()
                        .map(clean_tool_text)
                        .collect::<Vec<_>>()
                        .join("\n"),
                ),
                detail => format_clean_tool_detail(&step.label, detail),
            };
            let classified = classify_tool_step(&clean_label, clean_detail.as_deref());
            let clickable_path = (classified.kind.is_file_operation()
                && looks_like_openable_file_target(&classified.target))
            .then(|| SharedString::from(classified.target.clone()));

            PreparedToolLine {
                kind: classified.kind,
                #[cfg(test)]
                label: SharedString::from(clean_label),
                target: SharedString::from(classified.target),
                #[cfg(test)]
                detail: clean_detail.map(SharedString::from),
                extra_detail: classified.extra_detail.map(SharedString::from),
                clickable_path,
                running: step.running,
                failed: step.failed,
            }
        })
        .collect::<Vec<_>>()
        .into_boxed_slice();

    let prepared = Arc::new(PreparedToolSteps {
        entry_id: entry_id.to_owned(),
        block_id: ElementId::Name(SharedString::from(base)),
        override_gen_id: ElementId::Name(override_gen),
        toggle_id: ElementId::Name(toggle),
        active,
        summary,
        steps: lines,
    });
    PREPARED_TOOLS_CACHE.with(|cache| {
        cache.borrow_mut().insert(key, Arc::clone(&prepared));
    });
    prepared
}

/// Renders one transcript entry with original Beep styling:
/// - Full-width prompt cards
/// - Collapsible hairline rows for `<beep-child>` and `<from-session>` protocol parts
/// - Collapsible `Thought · Ran N commands` and `14.5px` / `23px` prose for assistant replies
#[allow(clippy::too_many_arguments)]
fn render_beep_transcript_entry(
    entry: &ChatEntry,
    tool_fold_override: Option<(u64, ToolFoldOverride)>,
    is_last_tool_block: bool,
    palette: &BeepPalette,
    md_styles: &TextViewStyle,
    on_openui_action: &Option<OpenUiActionCallback>,
    on_link_click: &Option<MarkdownLinkCallback>,
    resolve_image: &Option<ChatImageResolver>,
    on_open_image: &Option<ChatImageOpenCallback>,
) -> AnyElement {
    if is_conversation_compacted_text(&entry.markdown)
        && !matches!(&entry.kind, ChatEntryKind::Assistant { tools, .. } if !tools.is_empty())
        && !matches!(entry.kind, ChatEntryKind::Error)
    {
        return render_compacted_divider(palette);
    }

    match &entry.kind {
        ChatEntryKind::User => render_beep_user_card(
            entry,
            palette,
            md_styles,
            on_link_click,
            resolve_image,
            on_open_image,
        ),
        ChatEntryKind::Assistant { tools, .. } => render_beep_assistant_turn(
            entry,
            tools,
            tool_fold_override,
            is_last_tool_block,
            palette,
            md_styles,
            on_openui_action,
            on_link_click,
            resolve_image,
            on_open_image,
        ),
        ChatEntryKind::SystemNote => render_beep_system_note(entry, palette),
        ChatEntryKind::Error => render_beep_error_card(entry, palette),
    }
}

/// Filters parsed [`PromptPart`] items for display: omits `<system-reminder>` / `<beep-context>`
/// whenever the entry contains any user, child, or cross-session content (matching original Beep),
/// while preserving standalone context entries behind a dim collapsible fold.
fn visible_prompt_parts_slice(parts: &[PromptPart]) -> Vec<&PromptPart> {
    let has_non_context = parts
        .iter()
        .any(|part| !matches!(part, PromptPart::Context(_)));
    if has_non_context {
        parts
            .iter()
            .filter(|part| !matches!(part, PromptPart::Context(_)))
            .collect()
    } else {
        parts.iter().collect()
    }
}

#[cfg(test)]
fn visible_prompt_parts(parts: Vec<PromptPart>) -> Vec<PromptPart> {
    visible_prompt_parts_slice(&parts)
        .into_iter()
        .cloned()
        .collect()
}

fn looks_like_openable_file_target(target: &str) -> bool {
    let trimmed = target.trim();
    if trimmed.is_empty()
        || trimmed.contains(char::is_whitespace)
        || trimmed.contains("://")
        || trimmed.starts_with('{')
    {
        return false;
    }
    let path_only = trimmed
        .split_once('#')
        .map_or(trimmed, |(p, _)| p)
        .split_once(':')
        .map_or(trimmed, |(p, _)| p);
    path_only.contains('.') || path_only.contains('/')
}

fn render_beep_user_card(
    entry: &ChatEntry,
    palette: &BeepPalette,
    md_styles: &TextViewStyle,
    on_link_click: &Option<MarkdownLinkCallback>,
    resolve_image: &Option<ChatImageResolver>,
    on_open_image: &Option<ChatImageOpenCallback>,
) -> AnyElement {
    let cached_parts = cached_prompt_parts(&entry.id, &entry.markdown);
    let parts = prepared_prompt_items(&entry.id, &cached_parts);
    let ts = entry
        .timestamp_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if parts.is_empty() {
        let fallback = entry.markdown.trim();
        if fallback.is_empty() {
            return div().into_any_element();
        }
        let extracted = extract_transcript_images(fallback);
        if extracted.text.is_empty() && extracted.images.is_empty() {
            return div().into_any_element();
        }
        let fallback_user = PreparedUserPrompt {
            id_prefix: SharedString::from(format!("prompt-user-fallback-{}", entry.id)),
            text: cached_entry_shared_text(&entry.id, &extracted.text),
            images: extracted.images.into(),
        };
        return render_user_prompt_bubble(
            &fallback_user,
            ts,
            palette,
            resolve_image,
            on_open_image,
        );
    }

    let last_user_idx = parts
        .iter()
        .rposition(|p| matches!(p, PreparedPromptItem::User(_)));
    let mut elements = Vec::with_capacity(parts.len());
    for (idx, part) in parts.iter().enumerate() {
        let el = match part {
            PreparedPromptItem::User(user) => render_user_prompt_bubble(
                user,
                if last_user_idx == Some(idx) { ts } else { None },
                palette,
                resolve_image,
                on_open_image,
            ),
            PreparedPromptItem::Child(prepared) => PromptChildRow {
                prepared: Arc::clone(prepared),
                palette: *palette,
                md_styles: md_styles.clone(),
                on_link_click: on_link_click.clone(),
                resolve_image: resolve_image.clone(),
                on_open_image: on_open_image.clone(),
            }
            .into_any_element(),
            PreparedPromptItem::Session(prepared) => PromptSessionRow {
                prepared: Arc::clone(prepared),
                palette: *palette,
                md_styles: md_styles.clone(),
                on_link_click: on_link_click.clone(),
                resolve_image: resolve_image.clone(),
                on_open_image: on_open_image.clone(),
            }
            .into_any_element(),
            PreparedPromptItem::Context(prepared) => PromptContextRow {
                prepared: Arc::clone(prepared),
                palette: *palette,
            }
            .into_any_element(),
        };
        elements.push(el);
    }

    if elements.len() == 1 {
        elements.pop().unwrap_or_else(|| div().into_any_element())
    } else {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .children(elements)
            .into_any_element()
    }
}

fn render_user_prompt_bubble(
    user: &PreparedUserPrompt,
    timestamp: Option<&str>,
    palette: &BeepPalette,
    resolve_image: &Option<ChatImageResolver>,
    on_open_image: &Option<ChatImageOpenCallback>,
) -> AnyElement {
    if user.images.is_empty() && is_conversation_compacted_text(user.text.as_ref()) {
        return render_compacted_divider(palette);
    }

    let card = if user.images.is_empty() {
        crate::markdown::prompt_card(user.text.clone(), palette)
    } else {
        let has_text = !user.text.is_empty();
        let mut box_el = div()
            .w_full()
            .rounded(px(RADIUS_SM))
            .bg(palette.dark_tint(0.07, palette.bg_elevated))
            .px(px(12.0))
            .py(px(9.0))
            .flex()
            .flex_col();
        if !palette.dark {
            box_el = box_el.border_1().border_color(palette.border);
        }
        if has_text {
            box_el = box_el.child(
                div()
                    .debug_selector(|| "prompt-user-text".into())
                    .w_full()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(13.5))
                    .line_height(px(20.0))
                    .text_color(palette.fg)
                    .child(user.text.clone()),
            );
        }
        box_el
            .child(render_transcript_pics_row(
                user.id_prefix.as_ref(),
                &user.images,
                has_text,
                palette,
                resolve_image,
                on_open_image,
            ))
            .into_any_element()
    };

    let Some(ts) = timestamp else {
        return card;
    };

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(card)
        .child(
            div()
                .w_full()
                .flex()
                .justify_end()
                .pr(px(2.0))
                .font_family(mono_font())
                .text_size(px(10.0))
                .line_height(px(13.0))
                .text_color(palette.dim)
                .child(SharedString::from(ts.to_owned())),
        )
        .into_any_element()
}

/// Compact collapsible subagent card (`<name> · <state>`) for `<beep-child>` replies.
#[derive(IntoElement)]
struct PromptChildRow {
    prepared: Arc<PreparedChildPrompt>,
    palette: BeepPalette,
    md_styles: TextViewStyle,
    on_link_click: Option<MarkdownLinkCallback>,
    resolve_image: Option<ChatImageResolver>,
    on_open_image: Option<ChatImageOpenCallback>,
}

impl RenderOnce for PromptChildRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        let prepared = self.prepared;
        let default_open = prepared.default_open;
        let open_state = window.use_keyed_state(prepared.id.clone(), cx, |_, _| default_open);
        let is_open = *open_state.read(cx);

        let toggle_state = open_state.clone();

        let mut left = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(icons::chevron(is_open, palette.dim))
            .child(icons::render_glyph(
                icons::UiGlyph::Subagents,
                12.5,
                palette.muted,
            ))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(12.5))
                    .text_color(palette.fg)
                    .child(prepared.display_name.clone()),
            );

        if let Some((badge_text, tone)) = &prepared.state_badge {
            let badge_color = tone.resolve(&palette);
            left = left.child(
                div()
                    .flex_shrink_0()
                    .px(px(5.0))
                    .py(px(1.0))
                    .rounded(px(3.0))
                    .bg(badge_color.opacity(0.12))
                    .font_family(mono_font())
                    .text_size(px(10.5))
                    .line_height(px(14.0))
                    .text_color(badge_color)
                    .child(badge_text.clone()),
            );
        }

        let mut header = div()
            .id(prepared.toggle_id.clone())
            .w_full()
            .h(px(28.0))
            .px(px(10.0))
            .cursor_pointer()
            .hover(move |s| s.bg(palette.hover))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .on_click(move |_, _, cx| {
                toggle_state.update(cx, |open, cx| {
                    *open = !*open;
                    cx.notify();
                });
            })
            .child(left);

        if let (Some(href), Some(link_cb)) =
            (prepared.session_href.clone(), self.on_link_click.clone())
        {
            let link_hover = palette.dark_tint(0.08, palette.bg_hover);
            header = header.child(
                div()
                    .id(prepared.open_link_id.clone())
                    .flex_shrink_0()
                    .h(px(20.0))
                    .px(px(6.0))
                    .rounded(px(3.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(link_hover).text_color(palette.fg))
                    .flex()
                    .items_center()
                    .gap(px(3.5))
                    .font_family(mono_font())
                    .text_size(px(10.5))
                    .text_color(palette.muted)
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        link_cb(href.as_ref(), window, cx);
                    })
                    .child("Open")
                    .child(icons::render_glyph(
                        icons::UiGlyph::ExternalLink,
                        10.5,
                        palette.dim,
                    )),
            );
        }

        let surface_bg = if palette.dark {
            palette.dark_tint(0.03, palette.bg_surface)
        } else {
            palette.bg_sidebar
        };

        let mut container = div()
            .w_full()
            .rounded(px(RADIUS_SM))
            .bg(surface_bg)
            .border_1()
            .border_color(palette.card_border())
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(header);

        if is_open && (!prepared.text.is_empty() || !prepared.images.is_empty()) {
            let mut body_col = div()
                .w_full()
                .border_t_1()
                .border_color(palette.border)
                .px(px(12.0))
                .py(px(9.0))
                .flex()
                .flex_col();
            let has_text = !prepared.text.is_empty();
            if has_text {
                let processed = cached_preprocessed_markdown(
                    prepared.md_cache_id.as_ref(),
                    prepared.text.as_ref(),
                );
                let mut body_view = transcript_markdown(
                    prepared.md_id.clone(),
                    processed,
                    self.md_styles,
                    &palette,
                );

                if let Some(link_cb) = self.on_link_click {
                    body_view = body_view.on_link_click(move |url, _event, window, cx| {
                        link_cb(url.as_ref(), window, cx);
                    });
                }
                body_col = body_col.child(body_view);
            }
            if !prepared.images.is_empty() {
                body_col = body_col.child(render_transcript_pics_row(
                    prepared.pics_id_prefix.as_ref(),
                    &prepared.images,
                    has_text,
                    &palette,
                    &self.resolve_image,
                    &self.on_open_image,
                ));
            }
            container = container.child(body_col);
        }

        container.into_any_element()
    }
}

/// Compact collapsible cross-session row (`From <name>`) for `<from-session>` messages.
#[derive(IntoElement)]
struct PromptSessionRow {
    prepared: Arc<PreparedSessionPrompt>,
    palette: BeepPalette,
    md_styles: TextViewStyle,
    on_link_click: Option<MarkdownLinkCallback>,
    resolve_image: Option<ChatImageResolver>,
    on_open_image: Option<ChatImageOpenCallback>,
}

impl RenderOnce for PromptSessionRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        let prepared = self.prepared;
        let open_state = window.use_keyed_state(prepared.id.clone(), cx, |_, _| false);
        let is_open = *open_state.read(cx);

        let toggle_state = open_state.clone();

        let left = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(icons::chevron(is_open, palette.dim))
            .child(icons::render_glyph(
                icons::UiGlyph::Subagents,
                12.5,
                palette.muted,
            ))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(12.5))
                    .text_color(palette.fg)
                    .child(prepared.label.clone()),
            );

        let mut header = div()
            .id(prepared.toggle_id.clone())
            .w_full()
            .h(px(28.0))
            .px(px(10.0))
            .cursor_pointer()
            .hover(move |s| s.bg(palette.hover))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .on_click(move |_, _, cx| {
                toggle_state.update(cx, |open, cx| {
                    *open = !*open;
                    cx.notify();
                });
            })
            .child(left);

        if let (Some(href), Some(link_cb)) =
            (prepared.session_href.clone(), self.on_link_click.clone())
        {
            let link_hover = palette.dark_tint(0.08, palette.bg_hover);
            header = header.child(
                div()
                    .id(prepared.open_link_id.clone())
                    .flex_shrink_0()
                    .h(px(20.0))
                    .px(px(6.0))
                    .rounded(px(3.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(link_hover).text_color(palette.fg))
                    .flex()
                    .items_center()
                    .gap(px(3.5))
                    .font_family(mono_font())
                    .text_size(px(10.5))
                    .text_color(palette.muted)
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        link_cb(href.as_ref(), window, cx);
                    })
                    .child("Open")
                    .child(icons::render_glyph(
                        icons::UiGlyph::ExternalLink,
                        10.5,
                        palette.dim,
                    )),
            );
        }

        let surface_bg = if palette.dark {
            palette.dark_tint(0.03, palette.bg_surface)
        } else {
            palette.bg_sidebar
        };

        let mut container = div()
            .w_full()
            .rounded(px(RADIUS_SM))
            .bg(surface_bg)
            .border_1()
            .border_color(palette.card_border())
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(header);

        if is_open && (!prepared.text.is_empty() || !prepared.images.is_empty()) {
            let mut body_col = div()
                .w_full()
                .border_t_1()
                .border_color(palette.border)
                .px(px(12.0))
                .py(px(9.0))
                .flex()
                .flex_col();
            let has_text = !prepared.text.is_empty();
            if has_text {
                let processed = cached_preprocessed_markdown(
                    prepared.md_cache_id.as_ref(),
                    prepared.text.as_ref(),
                );
                let mut body_view = transcript_markdown(
                    prepared.md_id.clone(),
                    processed,
                    self.md_styles,
                    &palette,
                );

                if let Some(link_cb) = self.on_link_click {
                    body_view = body_view.on_link_click(move |url, _event, window, cx| {
                        link_cb(url.as_ref(), window, cx);
                    });
                }
                body_col = body_col.child(body_view);
            }
            if !prepared.images.is_empty() {
                body_col = body_col.child(render_transcript_pics_row(
                    prepared.pics_id_prefix.as_ref(),
                    &prepared.images,
                    has_text,
                    &palette,
                    &self.resolve_image,
                    &self.on_open_image,
                ));
            }
            container = container.child(body_col);
        }

        container.into_any_element()
    }
}

/// Tiny dim collapsible fold (`Context`) shown only when an entry carries standalone context.
#[derive(IntoElement)]
struct PromptContextRow {
    prepared: Arc<PreparedContextPrompt>,
    palette: BeepPalette,
}

impl RenderOnce for PromptContextRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        let prepared = self.prepared;
        let open_state = window.use_keyed_state(prepared.id.clone(), cx, |_, _| false);
        let is_open = *open_state.read(cx);

        let toggle_state = open_state.clone();

        let header = div()
            .id(prepared.toggle_id.clone())
            .h(px(20.0))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(5.0))
            .text_color(palette.dim)
            .hover(move |s| s.text_color(palette.muted))
            .on_click(move |_, _, cx| {
                toggle_state.update(cx, |open, cx| {
                    *open = !*open;
                    cx.notify();
                });
            })
            .child(icons::chevron(is_open, palette.dim))
            .child(
                div()
                    .font_family(sans_font())
                    .text_size(px(11.5))
                    .child("Context"),
            );

        let mut container = div().w_full().flex().flex_col().gap(px(4.0)).child(header);

        if is_open && !prepared.text.is_empty() {
            container = container.child(
                div()
                    .w_full()
                    .rounded(px(RADIUS_SM))
                    .bg(palette.bg_surface)
                    .border_1()
                    .border_color(palette.border)
                    .px(px(10.0))
                    .py(px(6.0))
                    .font_family(mono_font())
                    .text_size(px(11.5))
                    .line_height(px(17.0))
                    .text_color(palette.muted)
                    .child(prepared.text.clone()),
            );
        }

        container.into_any_element()
    }
}

#[allow(clippy::too_many_arguments)]
fn render_beep_assistant_turn(
    entry: &ChatEntry,
    tools: &[ToolStep],
    tool_fold_override: Option<(u64, ToolFoldOverride)>,
    is_last_tool_block: bool,
    palette: &BeepPalette,
    md_styles: &TextViewStyle,
    on_openui_action: &Option<OpenUiActionCallback>,
    on_link_click: &Option<MarkdownLinkCallback>,
    resolve_image: &Option<ChatImageResolver>,
    on_open_image: &Option<ChatImageOpenCallback>,
) -> AnyElement {
    let mut root = div().w_full().min_w_0().flex().flex_col().gap(px(8.0));

    if !tools.is_empty() {
        root = root.child(SessionToolStepsBlock {
            prepared: prepared_tool_steps(&entry.id, tools),
            timestamp: entry.timestamp_label.clone().map(SharedString::from),
            fold_override: tool_fold_override,
            is_last_tool_block,
            on_link_click: on_link_click.clone(),
            palette: *palette,
        });
    }

    if is_conversation_compacted_text(&entry.markdown) {
        root = root.child(render_compacted_divider(palette));
        return root.into_any_element();
    }

    let prepared = prepared_assistant_turn(&entry.id, &entry.markdown);
    if !prepared.items.is_empty() || !prepared.images.is_empty() {
        let mut reply_col = div().w_full().min_w_0().flex().flex_col();
        let has_segments = !prepared.items.is_empty();

        if has_segments {
            let mut segments_col = div().w_full().min_w_0().flex().flex_col().gap(px(8.0));
            let mut fallback_openui_cb: Option<OpenUiActionCallback> = None;

            for item in prepared.items.iter() {
                match item {
                    PreparedAssistantItem::Markdown { id, markdown } => {
                        let mut view = transcript_markdown(
                            id.clone(),
                            markdown.clone(),
                            md_styles.clone(),
                            palette,
                        );

                        if let Some(link_cb) = on_link_click.clone() {
                            view = view.on_link_click(move |url, _event, window, cx| {
                                link_cb(url.as_ref(), window, cx);
                            });
                        }
                        segments_col = segments_col.child(view);
                    }
                    PreparedAssistantItem::OpenUi(seg_idx) => {
                        if let Some(AssistantMarkdownSegment::OpenUi(doc)) =
                            prepared.segments.get(*seg_idx)
                        {
                            let cb = match on_openui_action {
                                Some(existing) => Rc::clone(existing),
                                None => Rc::clone(fallback_openui_cb.get_or_insert_with(|| {
                                    Rc::new(
                                        |_: crate::openui_view::OpenUiAction,
                                         _: &mut Window,
                                         _: &mut App| {},
                                    )
                                })),
                            };
                            segments_col = segments_col.child(render_openui_doc(doc, palette, cb));
                        }
                    }
                }
            }
            reply_col = reply_col.child(segments_col);
        }

        if !prepared.images.is_empty() {
            reply_col = reply_col.child(render_transcript_pics_row(
                prepared.pics_id_prefix.as_ref(),
                &prepared.images,
                has_segments,
                palette,
                resolve_image,
                on_open_image,
            ));
        }

        root = root.child(reply_col);
    }

    root.into_any_element()
}

/// Quiet collapsible thought and tool-call group matching original Beep `.dthink` / `.dcoderen.tool.row`.
#[derive(IntoElement)]
struct SessionToolStepsBlock {
    prepared: Arc<PreparedToolSteps>,
    timestamp: Option<SharedString>,
    fold_override: Option<(u64, ToolFoldOverride)>,
    is_last_tool_block: bool,
    on_link_click: Option<MarkdownLinkCallback>,
    palette: BeepPalette,
}

impl RenderOnce for SessionToolStepsBlock {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        let prepared = self.prepared;

        let open_state = window.use_keyed_state(prepared.block_id.clone(), cx, |_, _| false);
        let gen_state = window.use_keyed_state(prepared.override_gen_id.clone(), cx, |_, _| 0u64);

        let current_open = *open_state.read(cx);
        let last_gen = *gen_state.read(cx);
        let (resolved_open, next_gen) = resolve_tool_fold_override(
            current_open,
            last_gen,
            self.fold_override,
            self.is_last_tool_block,
        );
        if next_gen != last_gen {
            gen_state.update(cx, |g, _| *g = next_gen);
            if resolved_open != current_open {
                open_state.update(cx, |open, _| *open = resolved_open);
            }
        }
        let is_open = resolved_open;

        let chevron = if is_open {
            icons::UiGlyph::ChevronDown
        } else {
            icons::UiGlyph::ChevronRight
        };
        let latest = prepared
            .active
            .or_else(|| prepared.steps.len().checked_sub(1));
        let toggle_state = open_state.clone();

        let header = div()
            .id(prepared.toggle_id.clone())
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .px(px(4.0))
            .py(px(2.0))
            .rounded(px(3.5))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_color(palette.muted)
            .hover(move |s| {
                s.bg(palette.dark_tint(0.04, palette.hover))
                    .text_color(palette.fg)
            })
            .on_click(move |_, _, cx| {
                toggle_state.update(cx, |open, cx| {
                    *open = !*open;
                    cx.notify();
                });
            })
            .child(icons::render_glyph(chevron, 11.0, palette.dim))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.5))
                    .line_height(px(18.0))
                    .child(prepared.summary.clone()),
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
                .min_w_0()
                .ml(px(9.0))
                .pl(px(10.0))
                .border_l_1()
                .border_color(palette.border)
                .flex()
                .flex_col()
                .gap(px(2.0));

            for (index, step) in prepared.steps.iter().enumerate() {
                let timestamp = self.timestamp.as_ref().filter(|_| latest == Some(index));
                let row_id = ElementId::Name(SharedString::from(format!(
                    "tool-step-row-{}-{index}",
                    prepared.entry_id
                )));
                list = list.child(render_beep_tool_command_line(
                    row_id,
                    step,
                    &palette,
                    timestamp,
                    &self.on_link_click,
                ));
                if let Some(extra) = &step.extra_detail {
                    list = list.child(
                        div()
                            .ml(px(18.0))
                            .mb(px(2.0))
                            .rounded(px(RADIUS_XS))
                            .bg(palette.bg_surface)
                            .border_1()
                            .border_color(palette.border)
                            .px(px(9.0))
                            .py(px(6.0))
                            .font_family(mono_font())
                            .text_size(px(11.5))
                            .line_height(px(17.0))
                            .text_color(palette.muted)
                            .child(extra.clone()),
                    );
                }
            }
            container = container.child(list);
        } else if let Some(active_idx) = prepared.active {
            let row_id = ElementId::Name(SharedString::from(format!(
                "tool-step-live-{}-{active_idx}",
                prepared.entry_id
            )));
            container = container.child(div().pl(px(4.0)).child(render_beep_tool_command_line(
                row_id,
                &prepared.steps[active_idx],
                &palette,
                self.timestamp.as_ref(),
                &self.on_link_click,
            )));
        }

        container.into_any_element()
    }
}

fn render_beep_tool_command_line(
    row_id: ElementId,
    step: &PreparedToolLine,
    palette: &BeepPalette,
    timestamp: Option<&SharedString>,
    on_link_click: &Option<MarkdownLinkCallback>,
) -> AnyElement {
    let verb = step.kind.verb(step.running, step.failed);
    let verb_color = if step.failed {
        palette.err
    } else if step.running {
        palette.fg
    } else {
        palette.muted
    };
    let target_color = if step.failed {
        palette.err.opacity(0.85)
    } else if step.running {
        palette.muted
    } else {
        palette.dim
    };
    let mark = if step.failed {
        icons::render_glyph(icons::UiGlyph::Alert, 11.5, palette.err)
    } else if step.running {
        crate::status::render_neural_spark(
            ElementId::NamedChild(Arc::new(row_id.clone()), "spark".into()),
            14.0,
            palette.accent,
        )
    } else {
        icons::render_glyph(icons::UiGlyph::Check, 11.0, palette.ok.opacity(0.8))
    };

    let mut target_el = div()
        .id(row_id)
        .flex_1()
        .min_w_0()
        .truncate()
        .font_family(mono_font())
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(target_color)
        .child(step.target.clone());

    if let (Some(path_href), Some(link_cb)) = (step.clickable_path.clone(), on_link_click.clone()) {
        let hover_link = palette.link;
        target_el = target_el
            .cursor_pointer()
            .hover(move |s| s.text_color(hover_link))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                link_cb(path_href.as_ref(), window, cx);
            });
    }

    div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .h(px(22.0))
        .flex()
        .items_center()
        .gap(px(6.5))
        .child(icons::render_glyph(step.kind.glyph(), 12.0, palette.dim))
        .child(
            div()
                .flex_shrink_0()
                .font_family(sans_font())
                .text_size(px(12.5))
                .line_height(px(18.0))
                .text_color(verb_color)
                .child(verb),
        )
        .child(target_el)
        .children(timestamp.map(|ts| {
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(10.5))
                .text_color(palette.dim)
                .child(ts.clone())
        }))
        .child(mark)
        .into_any_element()
}

fn render_compacted_divider(palette: &BeepPalette) -> AnyElement {
    div()
        .w_full()
        .min_w_0()
        .py(px(6.0))
        .flex()
        .items_center()
        .gap(px(12.0))
        .child(
            div()
                .flex_shrink_0()
                .font_family(sans_font())
                .text_size(px(12.0))
                .text_color(palette.muted)
                .child("Conversation compacted"),
        )
        .child(div().flex_1().h(px(1.0)).bg(palette.border))
        .into_any_element()
}

fn render_beep_system_note(entry: &ChatEntry, palette: &BeepPalette) -> AnyElement {
    let trimmed = entry.markdown.trim();
    if is_conversation_compacted_text(trimmed) {
        return render_compacted_divider(palette);
    }
    if let Some((first_line, rest)) = trimmed.split_once('\n')
        && is_conversation_compacted_text(first_line)
    {
        let trailing = rest.trim();
        if trailing.is_empty() {
            return render_compacted_divider(palette);
        }
        return div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(render_compacted_divider(palette))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .font_family(sans_font())
                    .text_size(px(12.0))
                    .text_color(palette.muted)
                    .child(cached_entry_shared_text(&entry.id, trailing)),
            )
            .into_any_element();
    }

    div()
        .w_full()
        .py(px(2.0))
        .font_family(sans_font())
        .text_size(px(12.0))
        .text_color(palette.muted)
        .child(cached_entry_shared_text(&entry.id, &entry.markdown))
        .into_any_element()
}

fn render_beep_error_card(entry: &ChatEntry, palette: &BeepPalette) -> AnyElement {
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
                .child(cached_entry_shared_text(&entry.id, &entry.markdown)),
        )
        .into_any_element()
}

fn render_todo_dock(
    todos: &[TodoItem],
    summary: &TodoDockSummary,
    expanded: bool,
    palette: &BeepPalette,
    on_toggle: ChatAction,
) -> AnyElement {
    let palette = *palette;
    let count_text = format!("Plan {}/{}", summary.completed, summary.total);

    let header = div()
        .id("chat-todo-dock-toggle")
        .w_full()
        .h(px(26.0))
        .px(px(10.0))
        .cursor_pointer()
        .hover(move |s| s.bg(palette.hover))
        .flex()
        .items_center()
        .gap(px(7.0))
        .on_click(move |_, window, cx| on_toggle(window, cx))
        .child(icons::chevron(expanded, palette.dim))
        .child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.muted)
                .child(SharedString::from(count_text)),
        )
        .child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child("·"),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(sans_font())
                .text_size(px(12.0))
                .text_color(palette.fg)
                .child(SharedString::from(summary.active_text.clone())),
        );

    let mut container = div()
        .w_full()
        .rounded(px(RADIUS_SM))
        .mb(px(6.0))
        .bg(palette.dark_tint(0.03, palette.bg_surface))
        .border_1()
        .border_color(palette.card_border())
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(header);

    if expanded {
        let mut items = div()
            .w_full()
            .border_t_1()
            .border_color(palette.border)
            .px(px(10.0))
            .py(px(5.0))
            .flex()
            .flex_col()
            .gap(px(3.0));

        for item in todos {
            let (mark_el, text_color) = match item.status {
                TodoStatus::Completed => (
                    icons::render_glyph(icons::UiGlyph::Check, 11.0, palette.ok),
                    palette.muted,
                ),
                TodoStatus::InProgress => (
                    div()
                        .w(px(7.0))
                        .h(px(7.0))
                        .rounded_full()
                        .bg(palette.needs_you)
                        .into_any_element(),
                    palette.fg,
                ),
                TodoStatus::Pending => (
                    div()
                        .w(px(9.0))
                        .h(px(9.0))
                        .rounded_full()
                        .border_1()
                        .border_color(palette.dim)
                        .into_any_element(),
                    palette.muted,
                ),
            };
            items = items.child(
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .w(px(12.0))
                            .h(px(12.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(mark_el),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(sans_font())
                            .text_size(px(12.0))
                            .text_color(text_color)
                            .child(SharedString::from(item.text.clone())),
                    ),
            );
        }

        container = container.child(items);
    }

    container.into_any_element()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        CHAT_COLUMN_MAX_WIDTH_PX, CHAT_HEADER_HEIGHT_PX, CONTEXT_METER_COMPUTE_COUNT,
        MAX_INITIAL_VISIBLE_ENTRIES, SESSION_TOP_BAR_HEIGHT_PX, TodoDockSummary, ToolFoldOverride,
        ToolVerbKind, cached_context_meter, chat_entry_matches_query, clean_tool_label,
        context_meter_fill_color, estimate_context_meter, format_clean_tool_detail,
        format_session_location, format_thought_tool_summary, format_working_elapsed,
        hidden_transcript_entry_count, infer_worktree_branch, is_conversation_compacted_text,
        prepared_tool_steps, resolve_tool_fold_override, todo_dock_summary, visible_prompt_parts,
    };
    use crate::markdown::{PromptPart, split_prompt_parts};
    use crate::theme::BeepPalette;
    use beep_app::state::{TodoItem, TodoStatus, ToolStep};
    use beep_app::{ChatEntry, ChatEntryKind, RowStatus};

    #[test]
    fn hides_todo_dock_when_empty_or_all_completed_and_idle() {
        assert_eq!(todo_dock_summary(&[], RowStatus::Working), None);

        let all_done = vec![
            TodoItem {
                text: "First".into(),
                status: TodoStatus::Completed,
            },
            TodoItem {
                text: "Second".into(),
                status: TodoStatus::Completed,
            },
        ];
        assert_eq!(todo_dock_summary(&all_done, RowStatus::Idle), None);
        assert_eq!(
            todo_dock_summary(&all_done, RowStatus::Working),
            Some(TodoDockSummary {
                completed: 2,
                total: 2,
                active_text: "All items completed".into(),
            })
        );
    }

    #[test]
    fn picks_in_progress_item_for_summary_line() {
        let items = vec![
            TodoItem {
                text: "Step one".into(),
                status: TodoStatus::Completed,
            },
            TodoItem {
                text: "Step two".into(),
                status: TodoStatus::InProgress,
            },
            TodoItem {
                text: "Step three".into(),
                status: TodoStatus::Pending,
            },
        ];

        assert_eq!(
            todo_dock_summary(&items, RowStatus::Working),
            Some(TodoDockSummary {
                completed: 1,
                total: 3,
                active_text: "Step two".into(),
            })
        );
    }

    #[test]
    fn formats_beep_session_header_location_and_thought_lines() {
        assert_eq!(CHAT_HEADER_HEIGHT_PX, 44.0);
        assert_eq!(CHAT_COLUMN_MAX_WIDTH_PX, 900.0);
        assert_eq!(
            format_session_location(Some("acme/widget"), Some("native-gpui"), Some("build-box")),
            "acme/widget · native-gpui @ build-box"
        );
        assert_eq!(
            format_session_location(Some("acme/widget"), None, Some("build-box")),
            "acme/widget @ build-box"
        );
        assert_eq!(
            infer_worktree_branch(Some(Path::new("/srv/project/.worktrees/fix-ui/apps"))),
            Some("fix-ui".to_owned())
        );

        let mut steps = vec![
            ToolStep {
                id: "1".into(),
                label: "Read".into(),
                detail: Some("src/lib.rs".into()),
                running: false,
                failed: false,
            },
            ToolStep {
                id: "2".into(),
                label: "Bash".into(),
                detail: Some("cargo test".into()),
                running: false,
                failed: false,
            },
        ];
        assert_eq!(
            format_thought_tool_summary(&steps),
            "Thought · Read 1 file, ran 1 command"
        );
        steps[1].running = true;
        let running = prepared_tool_steps("in-flight", &steps);
        assert_eq!(running.active, Some(1));
        assert_eq!(running.summary.as_ref(), "Thought · Read 1 file");
        assert_eq!(running.steps[0].kind, ToolVerbKind::Read);
        assert_eq!(running.steps[0].target.as_ref(), "src/lib.rs");
        assert_eq!(running.steps[0].extra_detail, None);
        assert_eq!(running.steps[1].kind, ToolVerbKind::Ran);
        assert_eq!(running.steps[1].target.as_ref(), "cargo test");
        assert_eq!(running.steps[1].detail.as_deref(), Some("cargo test"));

        assert_eq!(format_working_elapsed(0), None);
        assert_eq!(format_working_elapsed(18).as_deref(), Some("18s"));
        assert_eq!(format_working_elapsed(234).as_deref(), Some("3m 54s"));
        assert_eq!(format_working_elapsed(3840).as_deref(), Some("1h 04m"));

        let dark = BeepPalette::dark();
        assert_eq!(context_meter_fill_color(0.40, &dark), dark.accent);
        assert_eq!(context_meter_fill_color(0.80, &dark), dark.warn);
        assert_eq!(context_meter_fill_color(0.95, &dark), dark.err);
    }

    #[test]
    fn omits_system_reminders_paired_with_user_or_child_and_keeps_standalone_context() {
        let user_and_reminder =
            "<system-reminder>\nInternal rules\n</system-reminder>\nFix the inline code spacing.";
        assert_eq!(
            visible_prompt_parts(split_prompt_parts(user_and_reminder)),
            vec![PromptPart::User("Fix the inline code spacing.".to_owned())]
        );

        let child_and_reminder = "<system-reminder>\nContext\n</system-reminder>\n<beep-child id=\"c1\" name=\"UI Reviewer\" state=\"finished\">\nLooks good.\n</beep-child>";
        assert_eq!(
            visible_prompt_parts(split_prompt_parts(child_and_reminder)),
            vec![PromptPart::Child {
                id: "c1".to_owned(),
                name: "UI Reviewer".to_owned(),
                state: "finished".to_owned(),
                text: "Looks good.".to_owned(),
            }]
        );

        let standalone_ctx = "<beep-context>\nWorkspace tools\n</beep-context>";
        assert_eq!(
            visible_prompt_parts(split_prompt_parts(standalone_ctx)),
            vec![PromptPart::Context("Workspace tools".to_owned())]
        );
    }

    #[test]
    fn caps_initial_visible_transcript_window_at_36_entries() {
        assert_eq!(MAX_INITIAL_VISIBLE_ENTRIES, 36);
        assert_eq!(hidden_transcript_entry_count(0, false), 0);
        assert_eq!(hidden_transcript_entry_count(36, false), 0);
        assert_eq!(hidden_transcript_entry_count(37, false), 1);
        assert_eq!(hidden_transcript_entry_count(120, false), 84);
        assert_eq!(hidden_transcript_entry_count(120, true), 0);
    }

    #[test]
    fn caches_context_meter_and_invalidates_on_session_count_last_id_or_len() {
        fn entry(id: &str, len: usize) -> ChatEntry {
            ChatEntry {
                id: id.to_owned(),
                kind: ChatEntryKind::User,
                markdown: "x".repeat(len),
                timestamp_label: None,
            }
        }

        assert_eq!(cached_context_meter("s-empty", &[]), (0.0, None));

        let mut entries = vec![entry("e-1", 4_000), entry("e-2", 8_000)];
        let start_computes = CONTEXT_METER_COMPUTE_COUNT.with(std::cell::Cell::get);

        let first = cached_context_meter("sess-alpha", &entries);
        assert_eq!(first, estimate_context_meter(&entries));
        assert_eq!(first.0, 3_000.0 / 128_000.0);
        assert_eq!(first.1.as_deref(), Some("~2% of 128k  3.0k tokens"));
        let after_first = CONTEXT_METER_COMPUTE_COUNT.with(std::cell::Cell::get);
        assert_eq!(after_first, start_computes + 1);

        // Repeated frame with identical (session_id, len, last_id, last_markdown_len) hits cache.
        let hit = cached_context_meter("sess-alpha", &entries);
        assert_eq!(hit, first);
        assert_eq!(
            CONTEXT_METER_COMPUTE_COUNT.with(std::cell::Cell::get),
            after_first
        );

        // Streaming growth on last entry markdown length invalidates and recomputes accurately.
        entries[1].markdown.push_str(&"x".repeat(4_000));
        let after_stream = cached_context_meter("sess-alpha", &entries);
        assert_eq!(after_stream, estimate_context_meter(&entries));
        assert_ne!(after_stream, first);
        assert_eq!(
            CONTEXT_METER_COMPUTE_COUNT.with(std::cell::Cell::get),
            after_first + 1
        );

        // Appending a new entry invalidates by entries.len() and last_entry_id.
        entries.push(entry("e-3", 12_000));
        let after_append = cached_context_meter("sess-alpha", &entries);
        assert_eq!(after_append, estimate_context_meter(&entries));
        assert_eq!(
            CONTEXT_METER_COMPUTE_COUNT.with(std::cell::Cell::get),
            after_first + 2
        );

        // Changing last_entry_id with same entry count and length invalidates.
        entries[2].id = "e-3-replaced".to_owned();
        let after_id_swap = cached_context_meter("sess-alpha", &entries);
        assert_eq!(after_id_swap, estimate_context_meter(&entries));
        assert_eq!(
            CONTEXT_METER_COMPUTE_COUNT.with(std::cell::Cell::get),
            after_first + 3
        );

        // Switching session_id invalidates while retaining previous session in MRU cache.
        let other_sess = cached_context_meter("sess-beta", &entries);
        assert_eq!(other_sess, estimate_context_meter(&entries));
        assert_eq!(
            CONTEXT_METER_COMPUTE_COUNT.with(std::cell::Cell::get),
            after_first + 4
        );

        // Returning to sess-alpha is an O(1) cache hit with zero extra computation.
        let alpha_again = cached_context_meter("sess-alpha", &entries);
        assert_eq!(alpha_again, after_id_swap);
        assert_eq!(
            CONTEXT_METER_COMPUTE_COUNT.with(std::cell::Cell::get),
            after_first + 4
        );
    }

    #[test]
    fn cleans_tool_details_never_leaks_json_and_keeps_finished_failed_turns_collapsed() {
        // Complete JSON with Path + line bounds when label only names the tool.
        let read_detail = format_clean_tool_detail(
            "read_file",
            Some(
                r#"{"EndLine":160,"Path":"/srv/project/.worktrees/native-gpui/apps/gpui/src/chat_pane.rs","StartLine":1}"#,
            ),
        );
        assert_eq!(
            read_detail.as_deref(),
            Some("apps/gpui/src/chat_pane.rs:1-160")
        );

        // When label already names the target file, redundant JSON Path detail is omitted cleanly.
        assert_eq!(
            format_clean_tool_detail(
                "Read .worktrees/native-gpui/apps/gpui/src/chat_pane.rs",
                Some(
                    r#"{"EndLine":160,"Path":"/srv/project/.worktrees/native-gpui/apps/gpui/src/chat_pane.rs"}"#
                ),
            ),
            None
        );

        // Truncated 240-char CommandLine JSON extracts a single <=48-char human command with zero braces.
        let truncated_cmd = r#"{"CommandLine":"rg -n \"deferred\" /srv/project/.worktrees/native-gpui/apps/gpui/src/composer.rs /srv/project/.worktrees/native-gpui/apps/gpui/src/chat_pane.rs --color never"#;
        let cmd_detail = format_clean_tool_detail("run_command", Some(truncated_cmd))
            .expect("should extract short command from truncated JSON");
        assert!(!cmd_detail.starts_with('{'));
        assert!(!cmd_detail.contains("\":"));
        assert!(cmd_detail.chars().count() <= 48);
        assert!(cmd_detail.starts_with("rg -n \"deferred\" apps/gpui/src/composer.rs"));

        // Truncated Edits / array JSON blobs with no extra human summary never leak verbatim.
        assert_eq!(
            format_clean_tool_detail(
                "Edit apps/gpui/src/composer.rs",
                Some(r#"{"Edits":[{"Replacemen"#),
            ),
            None
        );
        assert_eq!(
            format_clean_tool_detail(
                "edit_file",
                Some(r#"[{"Target":"old","Replacement":"new"}]"#)
            ),
            None
        );

        // Worktree paths in labels shorten to crisp relative paths.
        assert_eq!(
            clean_tool_label("Edit /srv/project/.worktrees/native-gpui/apps/gpui/src/chat_pane.rs"),
            "Edit apps/gpui/src/chat_pane.rs"
        );

        // A failure alone does not force the group open.
        let finished_with_failure = vec![
            ToolStep {
                id: "1".into(),
                label: "Read /srv/project/.worktrees/native-gpui/apps/gpui/src/missing.rs".into(),
                detail: Some(
                    r#"{"Path":"/srv/project/.worktrees/native-gpui/apps/gpui/src/missing.rs"}"#
                        .into(),
                ),
                running: false,
                failed: true,
            },
            ToolStep {
                id: "2".into(),
                label: "Read /srv/project/.worktrees/native-gpui/apps/gpui/src/chat_pane.rs".into(),
                detail: None,
                running: false,
                failed: false,
            },
        ];
        assert_eq!(
            format_thought_tool_summary(&finished_with_failure),
            "Thought · Read 2 files"
        );
        let prepared = prepared_tool_steps("entry-failed-turn", &finished_with_failure);
        assert!(prepared.active.is_none());
        assert_eq!(prepared.summary.as_ref(), "Thought · Read 2 files");
        assert_eq!(
            prepared.steps[0].label.as_ref(),
            "Read apps/gpui/src/missing.rs"
        );
        assert_eq!(prepared.steps[0].kind, ToolVerbKind::Read);
        assert_eq!(
            prepared.steps[0].target.as_ref(),
            "apps/gpui/src/missing.rs"
        );
        assert_eq!(
            prepared.steps[0].clickable_path.as_deref(),
            Some("apps/gpui/src/missing.rs")
        );
        assert_eq!(prepared.steps[0].detail, None);

        // Conversation compacted markers match case-insensitively.
        assert!(is_conversation_compacted_text("[conversation compacted]"));
        assert!(is_conversation_compacted_text(
            "  [Conversation Compacted]\n"
        ));
        assert!(!is_conversation_compacted_text("Normal message"));
    }

    #[cfg(debug_assertions)]
    #[gpui_kit::test]
    fn unread_badge_overlays_the_bell_without_widening_it(cx: &mut gpui_kit::TestAppContext) {
        use super::{SessionTopBarProps, render_session_top_bar};
        use crate::theme::BeepPalette;
        use gpui_kit::{
            Context, IntoElement, ParentElement as _, Render, Styled as _, Window, div, px,
        };
        use std::rc::Rc;
        struct Header;
        impl Render for Header {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .w(px(760.0))
                    .child(render_session_top_bar(SessionTopBarProps {
                        on_left: Rc::new(|_, _| {}),
                        detail: None,
                        draft_project_name: None,
                        draft_machine_name: None,
                        draft_agent: None,
                        new_session_mode: true,
                        dock_open: true,
                        usage: None,
                        bell_count: 7,
                        usage_open: false,
                        notifications_open: false,
                        on_open_usage: Rc::new(|_, _| {}),
                        palette: &BeepPalette::dark(),
                        on_reopen_dock: Rc::new(|_, _| {}),
                        on_move: Rc::new(|_, _| {}),
                        on_toggle_diff: Rc::new(|_, _| {}),
                        on_open_notifications: Rc::new(|_, _| {}),
                    }))
            }
        }
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| Header);
        cx.run_until_parked();
        let bell = cx.debug_bounds("top-bar-notifications-btn").expect("bell");
        let badge = cx
            .debug_bounds("top-bar-notifications-count")
            .expect("unread count");
        assert_eq!(bell.size, gpui_kit::size(px(28.0), px(28.0)));
        assert_eq!(badge.size, gpui_kit::size(px(16.0), px(16.0)));
        assert_eq!(badge.top(), bell.top() - px(2.0));
        assert_eq!(badge.right(), bell.right() + px(3.0));
    }

    #[test]
    fn resolves_tool_fold_overrides_find_matches_and_top_bar_metrics() {
        assert_eq!(SESSION_TOP_BAR_HEIGHT_PX, 42.0);
        // No override or generation 0 preserves current open state.
        assert_eq!(resolve_tool_fold_override(false, 0, None, true), (false, 0));
        assert_eq!(
            resolve_tool_fold_override(false, 0, Some((0, ToolFoldOverride::ExpandAll)), true),
            (false, 0)
        );

        // Generation 1 ExpandAll opens every block; repeated frames at gen 1 preserve manual toggles.
        assert_eq!(
            resolve_tool_fold_override(false, 0, Some((1, ToolFoldOverride::ExpandAll)), false),
            (true, 1)
        );
        assert_eq!(
            resolve_tool_fold_override(false, 1, Some((1, ToolFoldOverride::ExpandAll)), false),
            (false, 1)
        );

        // Generation 2 ToggleLast flips only the last tool block.
        assert_eq!(
            resolve_tool_fold_override(true, 1, Some((2, ToolFoldOverride::ToggleLast)), false),
            (true, 2)
        );
        assert_eq!(
            resolve_tool_fold_override(true, 1, Some((2, ToolFoldOverride::ToggleLast)), true),
            (false, 2)
        );

        // Generation 3 CollapseAll folds every block.
        assert_eq!(
            resolve_tool_fold_override(true, 2, Some((3, ToolFoldOverride::CollapseAll)), false),
            (false, 3)
        );

        let entry = ChatEntry {
            id: "e-find".to_owned(),
            kind: ChatEntryKind::Assistant {
                agent: "claude".to_owned(),
                model: None,
                tools: vec![ToolStep {
                    id: "t-1".to_owned(),
                    label: "Read shortcuts.rs".to_owned(),
                    detail: Some("apps/gpui/src/shortcuts.rs:1-80".to_owned()),
                    running: false,
                    failed: false,
                }],
            },
            markdown: "Wired the inline find bar and usage pills.".to_owned(),
            timestamp_label: None,
        };
        assert!(!chat_entry_matches_query(&entry, "   "));
        assert!(chat_entry_matches_query(&entry, "INLINE FIND"));
        assert!(chat_entry_matches_query(&entry, "shortcuts.rs"));
        assert!(!chat_entry_matches_query(&entry, "nonexistent-token"));
    }

    #[test]
    fn working_elapsed_ticks_live_seconds_from_turn_start() {
        use super::working_elapsed_between;

        let started_ms = 1_700_000_000_000_i64;
        assert_eq!(working_elapsed_between(started_ms, started_ms + 400), None);
        assert_eq!(
            working_elapsed_between(started_ms, started_ms + 5_000).as_deref(),
            Some("5s")
        );
        assert_eq!(
            working_elapsed_between(started_ms, started_ms + 6_000).as_deref(),
            Some("6s")
        );
        assert_eq!(
            working_elapsed_between(started_ms, started_ms + 7_000).as_deref(),
            Some("7s")
        );
    }

    #[test]
    fn prepared_user_and_assistant_entries_strip_standalone_image_markers_and_cache_refs() {
        use std::sync::Arc;

        use super::{
            PreparedPromptItem, SVG_IMAGE, cached_image_glyph_render_image,
            prepared_assistant_turn, prepared_prompt_items, resolve_pic_tile_size,
        };
        use crate::markdown::{TranscriptImageRef, cached_prompt_parts};
        use crate::theme::BeepPalette;
        use gpui_kit::RenderImage;

        let options = resvg::usvg::Options::default();
        assert!(resvg::usvg::Tree::from_data(SVG_IMAGE, &options).is_ok());
        let palette = BeepPalette::dark();
        let glyph_14 = cached_image_glyph_render_image(14.0, palette.muted).expect("14px glyph");
        let glyph_16 = cached_image_glyph_render_image(16.0, palette.muted).expect("16px glyph");
        assert_eq!(
            (
                i32::from(glyph_14.size(0).width),
                i32::from(glyph_14.size(0).height)
            ),
            (28, 28)
        );
        assert_eq!(
            (
                i32::from(glyph_16.size(0).width),
                i32::from(glyph_16.size(0).height)
            ),
            (32, 32)
        );

        // Aspect-preserving thumbnail fitting within 160x110 max bounds
        let wide_buf = image::RgbaImage::new(320, 180);
        let wide_img = RenderImage::new([image::Frame::new(wide_buf)]);
        assert_eq!(resolve_pic_tile_size(&wide_img), (160.0, 90.0));

        let small_buf = image::RgbaImage::new(64, 48);
        let small_img = RenderImage::new([image::Frame::new(small_buf)]);
        assert_eq!(resolve_pic_tile_size(&small_img), (64.0, 48.0));

        // 1. User prompt with XML reminder + text + multiple images + inline mention
        let raw_prompt = "<system-reminder>\nRules\n</system-reminder>\nExplain the [image: image-inline] marker in this capture\n[image: image-edca83d523089cac]\n[image: diagram.png]";
        let parts = cached_prompt_parts("u-img-1", raw_prompt);
        let prepared = prepared_prompt_items("u-img-1", &parts);
        let prepared_hit = prepared_prompt_items("u-img-1", &parts);
        assert!(Arc::ptr_eq(&prepared, &prepared_hit));
        assert_eq!(prepared.len(), 1);
        match &prepared[0] {
            PreparedPromptItem::User(user) => {
                assert_eq!(
                    user.text.as_ref(),
                    "Explain the [image: image-inline] marker in this capture"
                );
                assert_eq!(
                    user.images.as_ref(),
                    &[
                        TranscriptImageRef {
                            key: Some("edca83d523089cac".to_owned()),
                            name: "image-edca83d523089cac".to_owned(),
                        },
                        TranscriptImageRef {
                            key: None,
                            name: "diagram.png".to_owned(),
                        },
                    ]
                );
            }
            _ => panic!("expected PreparedPromptItem::User"),
        }

        // 2. Image-only user prompt preserves image tile ref with empty text (zero empty text paragraph)
        let img_only_parts = cached_prompt_parts("u-img-only", "[image: image-0123456789abcdef]");
        let img_only_prepared = prepared_prompt_items("u-img-only", &img_only_parts);
        assert_eq!(img_only_prepared.len(), 1);
        match &img_only_prepared[0] {
            PreparedPromptItem::User(user) => {
                assert!(user.text.is_empty());
                assert_eq!(
                    user.images.as_ref(),
                    &[TranscriptImageRef {
                        key: Some("0123456789abcdef".to_owned()),
                        name: "image-0123456789abcdef".to_owned(),
                    }]
                );
            }
            _ => panic!("expected image-only PreparedPromptItem::User"),
        }

        // 3. Assistant turn with standalone `[image: ...]` strips marker from Markdown segments
        let assistant_a = prepared_assistant_turn(
            "a-img-1",
            "Rendered output:\n\n[image: image-edca83d523089cac]",
        );
        let assistant_b = prepared_assistant_turn(
            "a-img-1",
            "Rendered output:\n\n[image: image-edca83d523089cac]",
        );
        assert!(Arc::ptr_eq(&assistant_a, &assistant_b));
        assert_eq!(assistant_a.items.len(), 1);
        assert_eq!(
            assistant_a.images.as_ref(),
            &[TranscriptImageRef {
                key: Some("edca83d523089cac".to_owned()),
                name: "image-edca83d523089cac".to_owned(),
            }]
        );

        // 4. Image-only assistant turn produces 0 Markdown segments and 1 image ref
        let assistant_img_only =
            prepared_assistant_turn("a-img-only", "[image: image-edca83d523089cac]");
        assert!(assistant_img_only.items.is_empty());
        assert_eq!(assistant_img_only.images.len(), 1);
    }

    #[cfg(debug_assertions)]
    #[gpui_kit::test]
    fn transcript_image_tiles_flip_from_loading_to_loaded_and_open_on_click(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use std::cell::RefCell;
        use std::rc::Rc;
        use std::sync::Arc;

        use super::{ChatImageStatus, ChatPaneHandlers, ChatPaneProps, render_chat_pane};
        use crate::theme::BeepPalette;
        use beep_app::{
            ChatEntry, ChatEntryKind, RowStatus, SessionDetail, SessionRow, TranscriptLoad,
        };
        use gpui_kit::{
            Context, IntoElement, ParentElement as _, Render, RenderImage, ScrollHandle,
            Styled as _, Window, div, px,
        };

        let sample_img = Arc::new(RenderImage::new([image::Frame::new(
            image::RgbaImage::from_pixel(240, 120, image::Rgba([80, 140, 220, 255])),
        )]));
        let status_cell: Rc<RefCell<ChatImageStatus>> =
            Rc::new(RefCell::new(ChatImageStatus::Loading));
        let opened_calls: Rc<RefCell<Vec<(String, String)>>> = Rc::new(RefCell::new(Vec::new()));

        struct ChatPicHarness {
            detail: SessionDetail,
            scroll: ScrollHandle,
            status_cell: Rc<RefCell<ChatImageStatus>>,
            opened_calls: Rc<RefCell<Vec<(String, String)>>>,
        }

        impl Render for ChatPicHarness {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let palette = BeepPalette::dark();
                let status_cell = Rc::clone(&self.status_cell);
                let opened_calls = Rc::clone(&self.opened_calls);
                let noop: super::ChatAction = Rc::new(|_: &mut Window, _: &mut gpui_kit::App| {});

                div()
                    .w(px(760.0))
                    .h(px(520.0))
                    .flex()
                    .child(render_chat_pane(ChatPaneProps {
                        detail: Some(&self.detail),
                        draft_project_name: None,
                        draft_machine_name: None,
                        draft_agent: None,
                        new_session_mode: false,
                        dock_open: true,
                        diff_open: false,
                        files_open: false,
                        devices_open: false,
                        terminal_open: false,
                        preview_open: false,
                        todos_expanded: false,
                        show_all_entries: true,
                        show_header: false,
                        find_bar: None,
                        find_query: None,
                        tool_fold_override: None,
                        last_error: None,
                        scroll_handle: &self.scroll,
                        composer_element: div().into_any_element(),
                        palette: &palette,
                        resolve_image: Some(Rc::new(move |key| {
                            if key == "edca83d523089cac" {
                                status_cell.borrow().clone()
                            } else {
                                ChatImageStatus::Missing
                            }
                        })),
                        on_open_image: Some(Rc::new(move |key, name, _, _| {
                            opened_calls.borrow_mut().push((key, name));
                        })),
                        handlers: ChatPaneHandlers {
                            on_reopen_dock: Rc::clone(&noop),
                            on_toggle_diff: Rc::clone(&noop),
                            on_toggle_files: Rc::clone(&noop),
                            on_toggle_devices: Rc::clone(&noop),
                            on_toggle_terminal: Rc::clone(&noop),
                            on_toggle_preview: Rc::clone(&noop),
                            on_toggle_todos: Rc::clone(&noop),
                            on_show_all_entries: Rc::clone(&noop),
                            on_dismiss_error: noop,
                            on_answer_question: None,
                            on_openui_action: None,
                            on_link_click: None,
                        },
                    }))
            }
        }

        let detail = SessionDetail {
            row: SessionRow {
                is_idle: false,
                manager: false,
                id: "s-pic".to_owned(),
                machine_id: "m1".to_owned(),
                machine_name: "build-box".to_owned(),
                project_id: Some("p1".to_owned()),
                project_name: Some("acme/api".to_owned()),
                parent_id: None,
                title: "Image attachment test".to_owned(),
                agent: "claude".to_owned(),
                model: None,
                status: RowStatus::Idle,
                doing: None,
                updated_label: "now".to_owned(),
                updated_ms: 1_000,
                changed_files: 0,
                cwd: None,
                branch: Some("main".to_owned()),
                last_message_preview: None,
                last_command: None,
                is_running: false,
            },
            load: TranscriptLoad::Loaded,
            entries: vec![ChatEntry {
                id: "u-only-pic".to_owned(),
                kind: ChatEntryKind::User,
                markdown: "[image: image-edca83d523089cac]\n[image: sketch.png]".to_owned(),
                timestamp_label: None,
            }],
            todos: Vec::new(),
            can_reply: true,
            pending_question: None,
            queued_messages: Vec::new(),
            worktrees: Vec::new(),
            active_worktree: None,
            manual_worktree: false,
        };

        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply_beep_theme(true, cx);
        });
        let status_for_view = Rc::clone(&status_cell);
        let opened_for_view = Rc::clone(&opened_calls);
        let (view, cx) = cx.add_window_view(|_, _| ChatPicHarness {
            detail,
            scroll: ScrollHandle::new(),
            status_cell: status_for_view,
            opened_calls: opened_for_view,
        });
        cx.run_until_parked();

        // Image-only prompt omits empty text paragraph, shows 120x80 Loading placeholder + `.pic.none` pill.
        assert!(cx.debug_bounds("prompt-user-text").is_none());
        let loading_bounds = cx
            .debug_bounds("transcript-pic-loading")
            .expect("loading placeholder");
        assert_eq!(loading_bounds.size, gpui_kit::size(px(120.0), px(80.0)));
        assert!(cx.debug_bounds("transcript-pic-missing").is_some());
        assert!(cx.debug_bounds("transcript-pic-loaded").is_none());

        // Flipping resolver to Loaded immediately replaces the 120x80 placeholder on redraw.
        *status_cell.borrow_mut() = ChatImageStatus::Loaded(sample_img);
        view.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();

        assert!(cx.debug_bounds("transcript-pic-loading").is_none());
        let loaded_bounds = cx
            .debug_bounds("transcript-pic-loaded")
            .expect("loaded image tile");
        assert_eq!(loaded_bounds.size, gpui_kit::size(px(160.0), px(80.0)));

        cx.simulate_click(loaded_bounds.center(), Default::default());
        assert_eq!(
            opened_calls.borrow().as_slice(),
            &[(
                "edca83d523089cac".to_owned(),
                "image-edca83d523089cac".to_owned(),
            )]
        );
    }
}
