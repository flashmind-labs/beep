//! Prompt composer with multi-line soft-wrapping textarea and two-column model/machine pickers.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use beep_app::state::{
    ImageAttachment, MachineSummary, ModelChoice, SendPromptRequest, StartSessionRequest,
};
use beep_app::{ControllerHandle, RowStatus, VoiceState, VoiceStatus};
use gpui_kit::base::animation::cubic_bezier;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputEvent, InputState, Paste, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, AnyWindowHandle, App, AppContext as _,
    ClipboardEntry, ClipboardItem, Context, Div, Entity, EventEmitter, ExternalPaths, FocusHandle,
    Focusable as _, Hsla, Image, ImageFormat, InteractiveElement as _, IntoElement, KeyDownEvent,
    Keystroke, ObjectFit, ParentElement as _, PathPromptOptions, Render, ScrollHandle,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, StyledImage as _,
    Subscription, Window, deferred, div, img, px, rgb,
};

use crate::icons::{self, HarnessKind, classify_harness};
use crate::theme::{BeepPalette, RADIUS_XS, mono_font, sans_font};
use crate::voice_view::{VoiceControls, VoiceControlsEvent, VoiceUiState};

/// Destination for submitted composer prompts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposerTarget {
    Existing {
        machine_id: String,
        session_id: String,
    },
    NewDraft {
        project_id: Option<String>,
        cwd: Option<PathBuf>,
    },
}

/// Floating dropdown menu currently open above the composer bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComposerMenu {
    Model,
    Machine,
}

/// Events emitted by [`Composer`] to its parent workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposerEvent {
    Submitted,
    AttachFiles,
}

/// Maximum number of image attachments queued on a single composer prompt.
pub const MAX_ATTACHMENTS: usize = 8;

/// Maximum encoded byte size per attached image (`10 MiB`).
pub const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;

/// Upper bound on raw uncompressed clipboard/disk image bytes decoded for PNG conversion (`64 MiB`).
const MAX_RAW_DECODE_BYTES: u64 = 64 * 1024 * 1024;

/// Pop-in / fade-in animation duration matching Beep's `--dur-pop` (`140ms`).
const POP_ANIM_MS: u64 = 140;

/// Core harnesses shown in the left rail of the two-column model picker, matching `agentpick.ts`.
const CORE_RAIL_AGENTS: &[&str] = &["claude", "codex", "agy", "flsh", "opencode", "pi"];

/// Supported thinking / reasoning effort option for a coding-agent harness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffortLevel {
    pub value: &'static str,
    pub label: &'static str,
}

const EFFORTS_CLAUDE_AGY: &[EffortLevel] = &[
    EffortLevel {
        value: "low",
        label: "Low",
    },
    EffortLevel {
        value: "medium",
        label: "Medium",
    },
    EffortLevel {
        value: "high",
        label: "High",
    },
    EffortLevel {
        value: "xhigh",
        label: "Extra high",
    },
    EffortLevel {
        value: "max",
        label: "Max",
    },
];

const EFFORTS_CODEX: &[EffortLevel] = &[
    EffortLevel {
        value: "none",
        label: "None",
    },
    EffortLevel {
        value: "minimal",
        label: "Minimal",
    },
    EffortLevel {
        value: "low",
        label: "Low",
    },
    EffortLevel {
        value: "medium",
        label: "Medium",
    },
    EffortLevel {
        value: "high",
        label: "High",
    },
    EffortLevel {
        value: "xhigh",
        label: "Extra high",
    },
    EffortLevel {
        value: "max",
        label: "Max",
    },
    EffortLevel {
        value: "ultra",
        label: "Ultra",
    },
];

const EFFORTS_PI: &[EffortLevel] = &[
    EffortLevel {
        value: "off",
        label: "Off",
    },
    EffortLevel {
        value: "minimal",
        label: "Minimal",
    },
    EffortLevel {
        value: "low",
        label: "Low",
    },
    EffortLevel {
        value: "medium",
        label: "Medium",
    },
    EffortLevel {
        value: "high",
        label: "High",
    },
    EffortLevel {
        value: "xhigh",
        label: "Extra high",
    },
    EffortLevel {
        value: "max",
        label: "Max",
    },
];

const EFFORTS_FLSH: &[EffortLevel] = &[
    EffortLevel {
        value: "off",
        label: "Off",
    },
    EffortLevel {
        value: "low",
        label: "Low",
    },
    EffortLevel {
        value: "medium",
        label: "Medium",
    },
    EffortLevel {
        value: "high",
        label: "High",
    },
];

/// Returns the supported thinking / reasoning effort levels for `agent` (1:1 with `effortsOf` in
/// `agentpick.ts` and `beep_proto::node::agent::models::efforts`).
pub fn efforts_for_agent(agent: &str) -> &'static [EffortLevel] {
    match classify_harness(agent) {
        HarnessKind::Claude | HarnessKind::Antigravity => EFFORTS_CLAUDE_AGY,
        HarnessKind::Codex => EFFORTS_CODEX,
        HarnessKind::Pi => EFFORTS_PI,
        HarnessKind::Flsh => EFFORTS_FLSH,
        HarnessKind::OpenCode | HarnessKind::Hermes | HarnessKind::Other => &[],
    }
}

/// Returns `true` when `agent` supports Fast mode (`codex` in `agentpicker-view.tsx`).
pub fn supports_fast_mode(agent: &str) -> bool {
    classify_harness(agent) == HarnessKind::Codex
}

/// Retains `effort` when `agent` supports that effort level, otherwise falls back to `None`
/// (1:1 with `keepEffort` in `agentpick.ts`).
pub fn keep_effort_for_agent(agent: &str, effort: Option<&str>) -> Option<String> {
    let raw = effort?.trim();
    if raw.is_empty() {
        return None;
    }
    efforts_for_agent(agent)
        .iter()
        .find(|level| level.value.eq_ignore_ascii_case(raw))
        .map(|level| level.value.to_owned())
}

/// Formats the composer model pill text with an optional thinking-level prefix (e.g.
/// `"High Gemini 4 Neon"`, `"Medium Claude Opus 5.5"`), matching `pillDetail` in `agentpick.ts`.
pub fn format_model_pill_label(model_label: &str, agent: &str, effort: Option<&str>) -> String {
    let trimmed = model_label.trim();
    let base = if trimmed.is_empty() {
        "Default"
    } else {
        trimmed
    };
    let effort_prefix = effort
        .map(str::trim)
        .filter(|val| !val.is_empty())
        .and_then(|val| {
            efforts_for_agent(agent)
                .iter()
                .find(|level| level.value.eq_ignore_ascii_case(val))
                .map(|level| level.label)
        });
    match effort_prefix {
        Some(prefix) => format!("{prefix} {base}"),
        None => base.to_owned(),
    }
}

/// Lowercases search text and normalizes `-` and `_` to `.`, matching `searchText` in
/// `agentpick.ts` so `"5.5"` matches `"claude-opus-5-5"`.
pub fn normalize_model_search_text(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '-' | '_' => '.',
            other => other.to_ascii_lowercase(),
        })
        .collect()
}

/// Canonical harness slug for rail deduplication and session startup.
pub fn canonical_agent_id(agent: &str) -> String {
    match classify_harness(agent) {
        HarnessKind::Claude => "claude".to_owned(),
        HarnessKind::Codex => "codex".to_owned(),
        HarnessKind::Antigravity => "agy".to_owned(),
        HarnessKind::Flsh => "flsh".to_owned(),
        HarnessKind::OpenCode => "opencode".to_owned(),
        HarnessKind::Pi => "pi".to_owned(),
        HarnessKind::Hermes => "hermes".to_owned(),
        HarnessKind::Other => {
            let trimmed = agent.trim();
            if trimmed.is_empty() {
                "claude".to_owned()
            } else {
                trimmed.to_ascii_lowercase()
            }
        }
    }
}

fn rail_rank(agent: &str) -> usize {
    let canon = canonical_agent_id(agent);
    CORE_RAIL_AGENTS
        .iter()
        .position(|item| *item == canon)
        .unwrap_or(CORE_RAIL_AGENTS.len())
}

/// One row in the left column harness rail of the two-column model picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessRailItem {
    pub agent: String,
    pub label: String,
    pub installed: bool,
    pub active: bool,
    pub enabled: bool,
}

/// Builds the left-column harness rail items matching `railOf` in `agentpick.ts`, prioritizing
/// installed/known harnesses on the target machine first while keeping all core harnesses visible.
pub fn build_harness_rail(
    models: &[ModelChoice],
    active_agent: &str,
    is_existing_session: bool,
) -> Vec<HarnessRailItem> {
    let active_canon = canonical_agent_id(active_agent);
    let mut candidate_agents: Vec<String> = CORE_RAIL_AGENTS
        .iter()
        .map(|agent| (*agent).to_owned())
        .collect();

    for choice in models {
        let canon = canonical_agent_id(&choice.agent);
        if !candidate_agents.iter().any(|existing| existing == &canon) {
            candidate_agents.push(canon);
        }
    }
    if !candidate_agents
        .iter()
        .any(|existing| existing == &active_canon)
    {
        candidate_agents.push(active_canon.clone());
    }

    let mut installed_items = Vec::new();
    let mut uninstalled_items = Vec::new();

    for agent in candidate_agents {
        let active = agent == active_canon;
        let installed =
            models.iter().any(|m| matches_agent(m, &agent)) || (is_existing_session && active);
        let enabled = if is_existing_session { active } else { true };
        let item = HarnessRailItem {
            label: display_agent_name(&agent),
            agent,
            installed,
            active,
            enabled,
        };
        if installed {
            installed_items.push(item);
        } else {
            uninstalled_items.push(item);
        }
    }

    installed_items.extend(uninstalled_items);
    installed_items
}

/// Filters `(catalog_index, &ModelChoice)` rows for the two-column model picker right column.
///
/// When `query` is empty, returns models matching `active_agent`. When `query` is non-empty,
/// filters case-insensitively across every query word against model label, model ID, and (when
/// `allow_cross_harness` is `true`) harness name across all catalog harnesses.
pub fn filter_picker_models<'a>(
    models: &'a [ModelChoice],
    active_agent: &str,
    query: &str,
    allow_cross_harness: bool,
) -> Vec<(usize, &'a ModelChoice)> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return models
            .iter()
            .enumerate()
            .filter(|(_, choice)| matches_agent(choice, active_agent))
            .collect();
    }

    let normalized_query = normalize_model_search_text(trimmed);
    let words: Vec<&str> = normalized_query.split_whitespace().collect();

    let mut matched: Vec<(usize, &'a ModelChoice)> = models
        .iter()
        .enumerate()
        .filter(|(_, choice)| {
            if !allow_cross_harness && !matches_agent(choice, active_agent) {
                return false;
            }
            let haystack = if allow_cross_harness {
                normalize_model_search_text(&format!(
                    "{} {} {} {}",
                    choice.label,
                    choice.model_id,
                    choice.agent,
                    display_agent_name(&choice.agent)
                ))
            } else {
                normalize_model_search_text(&format!("{} {}", choice.label, choice.model_id))
            };
            words.iter().all(|word| haystack.contains(word))
        })
        .collect();

    if allow_cross_harness {
        matched.sort_by_key(|(idx, choice)| {
            let is_active_harness = matches_agent(choice, active_agent);
            (!is_active_harness, rail_rank(&choice.agent), *idx)
        });
    }

    matched
}

/// One pending image attachment queued in the composer with its thumbnail preview handle.
#[derive(Debug, Clone)]
pub struct PendingImage {
    pub id: u64,
    pub attachment: ImageAttachment,
    pub preview: Option<Arc<Image>>,
}

/// Returns `true` when `ext` (with or without a leading `.`) is a supported image extension.
pub fn is_supported_image_ext(ext: &str) -> bool {
    matches!(
        ext.trim()
            .trim_start_matches('.')
            .to_ascii_lowercase()
            .as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "tiff" | "tif"
    )
}

/// Formats a dropped or attached non-image path as an `@path` mention, relativizing against
/// `workdir` when inside it and quoting paths that contain whitespace.
pub fn format_path_mention(path: &Path, workdir: Option<&Path>) -> String {
    let display_path = workdir
        .filter(|base| !base.as_os_str().is_empty() && path.is_absolute())
        .and_then(|base| path.strip_prefix(base).ok())
        .filter(|rel| !rel.as_os_str().is_empty())
        .unwrap_or(path);
    let raw = display_path.to_string_lossy();
    if raw.chars().any(char::is_whitespace) {
        let escaped = raw.replace('"', "\\\"");
        format!("@\"{escaped}\"")
    } else {
        format!("@{raw}")
    }
}

fn convert_image_bytes_to_png(
    bytes: &[u8],
    hint: Option<image::ImageFormat>,
) -> Result<Vec<u8>, String> {
    if bytes.is_empty() {
        return Err("Cannot attach an empty image.".to_owned());
    }
    let decoded = match hint {
        Some(fmt) => image::load_from_memory_with_format(bytes, fmt)
            .or_else(|_| image::load_from_memory(bytes)),
        None => image::load_from_memory(bytes),
    }
    .map_err(|err| format!("Unsupported or corrupt image ({err})."))?;

    let mut png_bytes = Vec::new();
    decoded
        .write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
        .map_err(|err| format!("Could not convert image to PNG ({err})."))?;
    Ok(png_bytes)
}

fn png_file_name(original_name: &str) -> String {
    let stem = Path::new(original_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("image");
    format!("{stem}.png")
}

fn decode_file_attachment(path: &Path) -> Result<(ImageAttachment, ImageFormat), String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let orig_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("image.png")
        .to_owned();

    let needs_png_conversion = matches!(ext.as_str(), "bmp" | "tiff" | "tif");
    let meta =
        std::fs::metadata(path).map_err(|err| format!("Could not read {orig_name} ({err})."))?;
    if meta.len() == 0 {
        return Err(format!("{orig_name} is empty."));
    }
    if needs_png_conversion {
        if meta.len() > MAX_RAW_DECODE_BYTES {
            return Err(format!("{orig_name} exceeds the 10 MiB attachment limit."));
        }
    } else if meta.len() > MAX_IMAGE_BYTES as u64 {
        return Err(format!("{orig_name} exceeds the 10 MiB attachment limit."));
    }

    let raw_bytes =
        std::fs::read(path).map_err(|err| format!("Could not read {orig_name} ({err})."))?;
    if raw_bytes.is_empty() {
        return Err(format!("{orig_name} is empty."));
    }

    let (name, mime, format, data) = match ext.as_str() {
        "png" => (
            orig_name,
            "image/png".to_owned(),
            ImageFormat::Png,
            raw_bytes,
        ),
        "jpg" | "jpeg" => (
            orig_name,
            "image/jpeg".to_owned(),
            ImageFormat::Jpeg,
            raw_bytes,
        ),
        "webp" => (
            orig_name,
            "image/webp".to_owned(),
            ImageFormat::Webp,
            raw_bytes,
        ),
        "gif" => (
            orig_name,
            "image/gif".to_owned(),
            ImageFormat::Gif,
            raw_bytes,
        ),
        "bmp" => {
            let png = convert_image_bytes_to_png(&raw_bytes, Some(image::ImageFormat::Bmp))?;
            (
                png_file_name(&orig_name),
                "image/png".to_owned(),
                ImageFormat::Png,
                png,
            )
        }
        "tiff" | "tif" => {
            let png = convert_image_bytes_to_png(&raw_bytes, Some(image::ImageFormat::Tiff))?;
            (
                png_file_name(&orig_name),
                "image/png".to_owned(),
                ImageFormat::Png,
                png,
            )
        }
        _ => return Err(format!("{orig_name} is not a supported image format.")),
    };

    if data.len() > MAX_IMAGE_BYTES {
        return Err(format!("{name} exceeds the 10 MiB attachment limit."));
    }

    Ok((ImageAttachment { name, mime, data }, format))
}

fn decode_clipboard_image(img: &Image, id: u64) -> Result<(ImageAttachment, ImageFormat), String> {
    if img.bytes.is_empty() {
        return Err("Clipboard image is empty.".to_owned());
    }

    let (ext, mime, format, data) = match img.format {
        ImageFormat::Png => ("png", "image/png", ImageFormat::Png, img.bytes.clone()),
        ImageFormat::Jpeg => ("jpg", "image/jpeg", ImageFormat::Jpeg, img.bytes.clone()),
        ImageFormat::Webp => ("webp", "image/webp", ImageFormat::Webp, img.bytes.clone()),
        ImageFormat::Gif => ("gif", "image/gif", ImageFormat::Gif, img.bytes.clone()),
        ImageFormat::Tiff => {
            if img.bytes.len() as u64 > MAX_RAW_DECODE_BYTES {
                return Err("Pasted image exceeds the 10 MiB attachment limit.".to_owned());
            }
            let png = convert_image_bytes_to_png(&img.bytes, Some(image::ImageFormat::Tiff))?;
            ("png", "image/png", ImageFormat::Png, png)
        }
        ImageFormat::Bmp => {
            if img.bytes.len() as u64 > MAX_RAW_DECODE_BYTES {
                return Err("Pasted image exceeds the 10 MiB attachment limit.".to_owned());
            }
            let png = convert_image_bytes_to_png(&img.bytes, Some(image::ImageFormat::Bmp))?;
            ("png", "image/png", ImageFormat::Png, png)
        }
        ImageFormat::Ico | ImageFormat::Pnm => {
            if img.bytes.len() as u64 > MAX_RAW_DECODE_BYTES {
                return Err("Pasted image exceeds the 10 MiB attachment limit.".to_owned());
            }
            let png = convert_image_bytes_to_png(&img.bytes, None)?;
            ("png", "image/png", ImageFormat::Png, png)
        }
        ImageFormat::Svg => {
            return Err("SVG clipboard images are not supported.".to_owned());
        }
    };

    if data.len() > MAX_IMAGE_BYTES {
        return Err("Pasted image exceeds the 10 MiB attachment limit.".to_owned());
    }

    let attachment = ImageAttachment {
        name: format!("pasted-image-{id}.{ext}"),
        mime: mime.to_owned(),
        data,
    };
    Ok((attachment, format))
}

/// Human-friendly harness display name used in `"Message {agent}"` placeholders and rail rows.
pub fn display_agent_name(agent: &str) -> String {
    match classify_harness(agent) {
        HarnessKind::Claude => "Claude".to_owned(),
        HarnessKind::Codex => "Codex".to_owned(),
        HarnessKind::Antigravity => "Antigravity".to_owned(),
        HarnessKind::Hermes => "Hermes".to_owned(),
        HarnessKind::Pi => "Pi".to_owned(),
        HarnessKind::Flsh => "flsh".to_owned(),
        HarnessKind::OpenCode => "OpenCode".to_owned(),
        HarnessKind::Other => {
            let trimmed = agent.trim();
            if trimmed.is_empty() {
                "agent".to_owned()
            } else {
                trimmed.to_owned()
            }
        }
    }
}

fn model_index(models: &[ModelChoice], selected: &ModelChoice) -> Option<usize> {
    models
        .iter()
        .position(|m| m.agent == selected.agent && m.model_id == selected.model_id)
}

fn matches_agent(choice: &ModelChoice, agent: &str) -> bool {
    let kind = classify_harness(agent);
    choice.agent.trim().eq_ignore_ascii_case(agent.trim())
        || (kind != HarnessKind::Other && classify_harness(&choice.agent) == kind)
}

/// Filters `(catalog_index, ModelChoice)` items for `agent_filter`, falling back to all `models`
/// when `agent_filter` is `None` or has no matching entries in `models`.
pub fn available_models_for_agent(
    models: &[ModelChoice],
    agent_filter: Option<&str>,
) -> Vec<(usize, ModelChoice)> {
    if let Some(agent) = agent_filter.map(str::trim).filter(|a| !a.is_empty()) {
        let filtered: Vec<_> = models
            .iter()
            .enumerate()
            .filter(|(_, m)| matches_agent(m, agent))
            .map(|(idx, m)| (idx, m.clone()))
            .collect();
        if !filtered.is_empty() {
            return filtered;
        }
    }
    models
        .iter()
        .enumerate()
        .map(|(idx, m)| (idx, m.clone()))
        .collect()
}

#[derive(Debug, Clone)]
struct ComposerPickerState {
    target: ComposerTarget,
    draft_agent: Option<String>,
    selected_model: Option<ModelChoice>,
    highlighted_model: Option<ModelChoice>,
    selected_machine_id: Option<String>,
    open_menu: Option<ComposerMenu>,
}

impl ComposerPickerState {
    fn new(target: ComposerTarget, machines: &[MachineSummary]) -> Self {
        let default_machine = machines.iter().find(|m| m.is_local).map(|m| m.id.clone());
        Self {
            target,
            draft_agent: None,
            selected_model: None,
            highlighted_model: None,
            selected_machine_id: default_machine,
            open_menu: None,
        }
    }

    fn toggle_menu(&mut self, menu: ComposerMenu) -> Option<ComposerMenu> {
        self.highlighted_model = None;
        if self.open_menu == Some(menu) {
            self.open_menu = None;
        } else {
            self.open_menu = Some(menu);
        }
        self.open_menu
    }

    fn close_menu(&mut self) -> bool {
        self.highlighted_model = None;
        self.open_menu.take().is_some()
    }

    fn handle_keystroke(&mut self, ks: &Keystroke) -> bool {
        if self.open_menu.is_some()
            && !ks.modifiers.platform
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && (ks.key.eq_ignore_ascii_case("escape") || ks.key.eq_ignore_ascii_case("esc"))
        {
            self.close_menu()
        } else {
            false
        }
    }

    fn select_model(&mut self, model_idx: usize, models: &[ModelChoice]) -> bool {
        self.close_menu();
        let Some(choice) = models.get(model_idx) else {
            return false;
        };
        if matches!(self.target, ComposerTarget::NewDraft { .. }) {
            self.draft_agent = Some(canonical_agent_id(&choice.agent));
            self.selected_model = Some(choice.clone());
        }
        true
    }

    fn select_draft_agent(&mut self, agent: &str, models: &[ModelChoice]) -> bool {
        if !matches!(self.target, ComposerTarget::NewDraft { .. }) {
            return false;
        }
        let canon = canonical_agent_id(agent);
        self.highlighted_model = None;
        self.draft_agent = Some(canon.clone());
        if let Some(current) = &self.selected_model
            && matches_agent(current, &canon)
        {
            return true;
        }
        self.selected_model = models.iter().find(|m| matches_agent(m, &canon)).cloned();
        true
    }

    fn select_machine(&mut self, machine_id: String, machines: &[MachineSummary]) -> bool {
        let updated = if machines.iter().any(|m| m.id == machine_id) {
            self.selected_machine_id = Some(machine_id);
            true
        } else {
            false
        };
        self.open_menu = None;
        updated
    }

    fn set_target(&mut self, target: ComposerTarget) -> bool {
        if self.target == target {
            return false;
        }
        self.close_menu();
        self.target = target;
        true
    }

    fn cycle_machine(&mut self, machines: &[MachineSummary]) {
        if machines.is_empty() {
            return;
        }
        let next_idx = self
            .selected_machine_id
            .as_deref()
            .and_then(|id| machines.iter().position(|m| m.id == id))
            .map(|idx| (idx + 1) % machines.len())
            .unwrap_or(0);
        self.selected_machine_id = Some(machines[next_idx].id.clone());
    }

    fn active_draft_agent(&self, models: &[ModelChoice]) -> String {
        if let Some(agent) = self.draft_agent.as_deref().filter(|a| !a.is_empty()) {
            return agent.to_owned();
        }
        self.selected_model
            .as_ref()
            .or_else(|| models.first())
            .map(|m| canonical_agent_id(&m.agent))
            .unwrap_or_else(|| "claude".to_owned())
    }

    fn draft_model_index(&self, models: &[ModelChoice]) -> Option<usize> {
        if let Some(choice) = &self.selected_model
            && let Some(idx) = model_index(models, choice)
        {
            return Some(idx);
        }
        if let Some(agent) = self.draft_agent.as_deref().filter(|a| !a.is_empty()) {
            return models.iter().position(|m| matches_agent(m, agent));
        }
        (!models.is_empty()).then_some(0)
    }

    fn current_model_choice<'a>(&self, models: &'a [ModelChoice]) -> Option<&'a ModelChoice> {
        self.draft_model_index(models)
            .and_then(|idx| models.get(idx))
    }

    fn resolved_agent_and_model(&self, models: &[ModelChoice]) -> (String, Option<String>) {
        match self.current_model_choice(models) {
            Some(choice) => (choice.agent.clone(), Some(choice.model_id.clone())),
            None => (self.active_draft_agent(models), None),
        }
    }

    fn resolved_machine_id(&self, machines: &[MachineSummary]) -> String {
        if let Some(id) = self.selected_machine_id.as_deref()
            && machines.iter().any(|m| m.id == id)
        {
            return id.to_owned();
        }
        machines
            .iter()
            .find(|m| m.is_local)
            .or_else(|| machines.first())
            .map(|m| m.id.clone())
            .unwrap_or_default()
    }

    fn resolved_machine_label(&self, machines: &[MachineSummary]) -> (String, bool) {
        let selected = self
            .selected_machine_id
            .as_deref()
            .and_then(|id| machines.iter().find(|m| m.id == id))
            .or_else(|| machines.iter().find(|m| m.is_local))
            .or_else(|| machines.first());

        match selected {
            Some(machine) => (machine.name.clone(), machine.online),
            None => ("local".to_owned(), true),
        }
    }
}

/// Compact bottom prompt composer entity.
pub struct Composer {
    controller: ControllerHandle,
    window_handle: AnyWindowHandle,
    input: Entity<TextareaState>,
    search_input: Entity<InputState>,
    search_query: String,
    placeholder: SharedString,
    voice_controls: Entity<VoiceControls>,
    picker: ComposerPickerState,
    selected_effort: Option<String>,
    selected_fast: Option<bool>,
    menu_focus: FocusHandle,
    menu_scroll: ScrollHandle,
    pending_images: Vec<PendingImage>,
    next_attachment_id: u64,
    pending_mentions: Vec<String>,
    attachment_notice: Option<String>,
    prewarmed: bool,
    show_more_hints: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ComposerEvent> for Composer {}

impl Composer {
    /// Creates a new compact composer bound to `controller`.
    pub fn new(
        controller: ControllerHandle,
        target: ComposerTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_placeholder = SharedString::from("Message Claude");
        let placeholder_for_input = initial_placeholder.clone();
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(placeholder_for_input)
                .soft_wrap(true)
                .auto_grow(1, 8)
                .submit_on_enter(true)
        });

        let sub = cx.subscribe_in(
            &input,
            window,
            |this, state, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let text = state.read(cx).value().to_string();
                    this.handle_draft_change(&text, cx);
                }
                InputEvent::PressEnter { shift, .. } => {
                    if !shift {
                        this.submit(window, cx);
                    }
                }
                InputEvent::Focus | InputEvent::Blur => cx.notify(),
            },
        );

        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("Search models..."));
        let search_sub = cx.subscribe_in(
            &search_input,
            window,
            |this, state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.search_query = state.read(cx).value().to_string();
                    this.picker.highlighted_model = None;
                    cx.notify();
                }
            },
        );

        let initial_voice = controller.voice_state();
        let voice_controls = cx.new(|cx| {
            let mut vc = VoiceControls::new();
            vc.apply_voice_state(&initial_voice, cx);
            vc
        });

        let voice_sub = cx.subscribe_in(
            &voice_controls,
            window,
            |this, _vc, event: &VoiceControlsEvent, window, cx| match event {
                VoiceControlsEvent::StartListening => {
                    if !matches!(
                        this.controller.voice_state().status,
                        VoiceStatus::Listening | VoiceStatus::Transcribing
                    ) {
                        this.controller.toggle_dictation();
                    }
                }
                VoiceControlsEvent::StopListening | VoiceControlsEvent::Cancel => {
                    if matches!(
                        this.controller.voice_state().status,
                        VoiceStatus::Listening | VoiceStatus::Transcribing
                    ) {
                        this.controller.toggle_dictation();
                    }
                }
                VoiceControlsEvent::InsertTranscript(text) => {
                    this.insert_transcript_text(text, window, cx);
                }
            },
        );

        let picker = ComposerPickerState::new(target, &controller.machines_arc());
        let window_handle = window.window_handle();

        Self {
            controller,
            window_handle,
            input,
            search_input,
            search_query: String::new(),
            placeholder: initial_placeholder,
            voice_controls,
            picker,
            selected_effort: None,
            selected_fast: None,
            menu_focus: cx.focus_handle(),
            menu_scroll: ScrollHandle::new(),
            pending_images: Vec::new(),
            next_attachment_id: 1,
            pending_mentions: Vec::new(),
            attachment_notice: None,
            prewarmed: false,
            show_more_hints: false,
            _subscriptions: vec![sub, search_sub, voice_sub],
        }
    }

    /// Returns whichever composer dropdown popover is currently open.
    pub fn open_menu(&self) -> Option<ComposerMenu> {
        self.picker.open_menu
    }

    /// Opens or closes `menu`, auto-focusing model search when the model picker opens.
    pub fn toggle_menu(&mut self, menu: ComposerMenu, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.toggle_menu(menu).is_some() {
            self.menu_scroll = ScrollHandle::new();
            if menu == ComposerMenu::Model {
                self.reset_search_input(window, cx);
                let (agent, _, _) = self.active_session_meta();
                if !self
                    .controller
                    .models_arc()
                    .iter()
                    .any(|m| matches_agent(m, &agent))
                {
                    let machine = match &self.picker.target {
                        ComposerTarget::Existing { machine_id, .. } => machine_id.clone(),
                        ComposerTarget::NewDraft { .. } => self.resolved_machine_id(),
                    };
                    self.controller.refresh_models_for_session(machine, agent);
                }
                self.search_input
                    .update(cx, |state, cx| state.focus(window, cx));
            } else {
                self.menu_focus.focus(window, cx);
            }
        } else {
            self.reset_search_input(window, cx);
            self.input.update(cx, |state, cx| state.focus(window, cx));
        }
        cx.notify();
    }

    /// Toggles the elevated two-column model picker above the composer (`⇧⌘M`).
    pub fn toggle_model_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_menu(ComposerMenu::Model, window, cx);
    }

    /// Focuses the composer's prompt text input.
    pub fn focus_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |state, cx| state.focus(window, cx));
    }

    /// Returns `true` when the composer's prompt text input currently holds window focus.
    pub fn is_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.input.read(cx).focus_handle(cx).is_focused(window)
    }

    /// Returns `true` when the composer prompt has no non-whitespace text and no pending images.
    pub fn is_draft_empty(&self, cx: &App) -> bool {
        self.input.read(cx).value().trim().is_empty() && self.pending_images.is_empty()
    }

    /// Closes any open composer dropdown popover, returning `true` when one was open.
    pub fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        if self.picker.close_menu() {
            self.clear_search_deferred(cx);
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Selects a specific `ModelChoice` by its catalog index in `controller.models_arc()` and closes the menu.
    pub fn select_model(&mut self, model_idx: usize, cx: &mut Context<Self>) {
        let models = self.controller.models_arc();
        let prev_agent = self.picker.resolved_agent_and_model(&models).0;
        if self.picker.select_model(model_idx, &models) {
            self.clear_search_deferred(cx);
            let choice = &models[model_idx];
            match &self.picker.target {
                ComposerTarget::Existing {
                    machine_id,
                    session_id,
                } => {
                    if self
                        .existing_session_agent_and_model()
                        .is_some_and(|(agent, _, _)| matches_agent(choice, &agent))
                    {
                        let effort = self.active_effort_for(&choice.agent);
                        let fast = self.active_fast_for(&choice.agent);
                        self.controller.configure_session(
                            machine_id.clone(),
                            session_id.clone(),
                            Some(choice.model_id.clone()),
                            effort,
                            fast,
                        );
                    }
                }
                ComposerTarget::NewDraft { .. } => {
                    if !matches_agent(choice, &prev_agent) {
                        self.selected_effort =
                            keep_effort_for_agent(&choice.agent, self.selected_effort.as_deref());
                        if !supports_fast_mode(&choice.agent) {
                            self.selected_fast = None;
                        }
                    }
                }
            }
            if self.prewarmed {
                self.controller.cancel_prewarm();
                self.prewarmed = false;
            }
        }
        cx.notify();
    }

    /// Selects a specific mesh machine by `machine_id` for new draft sessions and closes the menu.
    pub fn select_machine(&mut self, machine_id: String, cx: &mut Context<Self>) {
        let machines = self.controller.machines_arc();
        self.picker.select_machine(machine_id, &machines);
        cx.notify();
    }

    /// Updates where submitted prompts are sent (an open session or a new draft).
    pub fn set_target(&mut self, target: ComposerTarget, cx: &mut Context<Self>) {
        let is_new_draft = matches!(target, ComposerTarget::NewDraft { .. });
        if !self.picker.set_target(target) {
            return;
        }
        self.clear_search_deferred(cx);
        self.attachment_notice = None;
        if let ComposerTarget::Existing {
            machine_id,
            session_id,
        } = &self.picker.target
        {
            self.selected_effort = self.controller.session_effort(machine_id, session_id);
            self.selected_fast = self.controller.session_fast(machine_id, session_id);
        }
        if self.prewarmed && !is_new_draft {
            self.controller.cancel_prewarm();
            self.prewarmed = false;
        }
        cx.notify();
    }

    /// Cycles to the next available agent/model choice from the controller.
    pub fn cycle_model(&mut self, cx: &mut Context<Self>) {
        if let Some(idx) = self.next_model_index(&self.controller.models_arc(), 1) {
            self.select_model(idx, cx);
        }
    }

    /// Cycles to the next known machine in the mesh.
    pub fn cycle_machine(&mut self, cx: &mut Context<Self>) {
        let machines = self.controller.machines_arc();
        if machines.is_empty() {
            return;
        }
        self.picker.cycle_machine(&machines);
        cx.notify();
    }

    /// Synchronizes voice dictation controls with [`AppEvent::VoiceChanged`] updates.
    pub fn sync_voice_state(&mut self, voice: &VoiceState, cx: &mut Context<Self>) {
        self.voice_controls
            .update(cx, |vc, cx| vc.apply_voice_state(voice, cx));
        cx.notify();
    }

    /// Returns `(machine_id, agent, model)` currently selected in the composer for new sessions.
    pub fn new_session_defaults(&self) -> (String, String, Option<String>) {
        let (agent, model) = self.resolved_agent_and_model();
        (self.resolved_machine_id(), agent, model)
    }

    /// Returns the number of pending image attachments currently queued in the composer.
    pub fn pending_image_count(&self) -> usize {
        self.pending_images.len()
    }

    /// Returns the slice of pending image attachments currently queued in the composer.
    pub fn pending_images(&self) -> &[PendingImage] {
        &self.pending_images
    }

    /// Returns the current inline attachment validation notice, if any.
    pub fn attachment_notice(&self) -> Option<&str> {
        self.attachment_notice.as_deref()
    }

    /// Removes a single pending image attachment by `id`.
    pub fn remove_attachment(&mut self, id: u64, cx: &mut Context<Self>) {
        let before = self.pending_images.len();
        self.pending_images.retain(|item| item.id != id);
        if self.pending_images.len() != before {
            let text = self.input.read(cx).value().to_string();
            self.handle_draft_change(&text, cx);
        }
    }

    /// Clears all pending image attachments and dismisses any inline attachment notice.
    pub fn clear_attachments(&mut self, cx: &mut Context<Self>) {
        let had_any = !self.pending_images.is_empty() || self.attachment_notice.is_some();
        self.pending_images.clear();
        self.attachment_notice = None;
        if had_any {
            let text = self.input.read(cx).value().to_string();
            self.handle_draft_change(&text, cx);
        }
    }

    /// Attaches dropped or selected external `paths`: supported image files become pending
    /// thumbnail attachments, and non-image files or folders insert `@path` references into the
    /// composer prompt. Returns the total count of attached images and inserted path mentions.
    pub fn attach_external_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) -> usize {
        if paths.is_empty() {
            return 0;
        }

        let workdir = self.active_local_workdir();
        let mut attached_count = 0usize;
        let mut new_mentions = Vec::new();
        let mut latest_error: Option<String> = None;

        for path in paths {
            let is_dir = std::fs::metadata(path).is_ok_and(|meta| meta.is_dir());
            let is_image = !is_dir
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(is_supported_image_ext);

            if is_image {
                if self.pending_images.len() >= MAX_ATTACHMENTS {
                    latest_error = Some(format!(
                        "Maximum of {MAX_ATTACHMENTS} image attachments reached."
                    ));
                    continue;
                }
                match decode_file_attachment(path) {
                    Ok((attachment, format)) => {
                        let id = self.alloc_attachment_id();
                        let preview =
                            Some(Arc::new(Image::from_bytes(format, attachment.data.clone())));
                        self.pending_images.push(PendingImage {
                            id,
                            attachment,
                            preview,
                        });
                        attached_count += 1;
                    }
                    Err(err) => {
                        latest_error = Some(err);
                    }
                }
            } else {
                let mention = format_path_mention(path, workdir.as_deref());
                new_mentions.push(mention);
                attached_count += 1;
            }
        }

        if let Some(err) = latest_error {
            self.attachment_notice = Some(err);
        } else if attached_count > 0 {
            self.attachment_notice = None;
        }

        if !new_mentions.is_empty() {
            self.enqueue_or_insert_mentions(new_mentions, cx);
        }

        let current_text = self.input.read(cx).value().to_string();
        self.handle_draft_change(&current_text, cx);
        attached_count
    }

    /// Inspects the OS clipboard for image entries or copied external file paths.
    /// Returns `true` when clipboard media/paths were handled (including validation errors on an
    /// image entry), or `false` when normal plain-text paste should proceed.
    pub fn try_paste_clipboard_media(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        self.try_paste_clipboard_item(&item, window, cx)
    }

    fn try_paste_clipboard_item(
        &mut self,
        item: &ClipboardItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let entries = item.entries();
        let has_string_entry = entries
            .iter()
            .any(|entry| matches!(entry, ClipboardEntry::String(_)));
        let mut handled_images = false;
        let mut latest_error: Option<String> = None;

        for entry in entries {
            if let ClipboardEntry::Image(clipboard_img) = entry {
                if matches!(clipboard_img.format, ImageFormat::Svg) && has_string_entry {
                    continue;
                }
                handled_images = true;
                if self.pending_images.len() >= MAX_ATTACHMENTS {
                    latest_error = Some(format!(
                        "Maximum of {MAX_ATTACHMENTS} image attachments reached."
                    ));
                    continue;
                }
                let next_id = self.next_attachment_id;
                match decode_clipboard_image(clipboard_img, next_id) {
                    Ok((attachment, format)) => {
                        let id = self.alloc_attachment_id();
                        let preview =
                            Some(Arc::new(Image::from_bytes(format, attachment.data.clone())));
                        self.pending_images.push(PendingImage {
                            id,
                            attachment,
                            preview,
                        });
                    }
                    Err(err) => {
                        latest_error = Some(err);
                    }
                }
            }
        }

        if handled_images {
            if let Some(err) = latest_error {
                self.attachment_notice = Some(err);
            } else {
                self.attachment_notice = None;
            }
            let current_text = self.input.read(cx).value().to_string();
            self.handle_draft_change(&current_text, cx);
            return true;
        }

        let mut external_paths = Vec::new();
        for entry in entries {
            if let ClipboardEntry::ExternalPaths(ext) = entry {
                external_paths.extend(ext.paths().iter().cloned());
            }
        }
        if !external_paths.is_empty() {
            let count = self.attach_external_paths(&external_paths, cx);
            self.flush_pending_mentions(window, cx);
            if count > 0 {
                self.focus_input(window, cx);
                return true;
            }
        }

        false
    }

    /// Opens the native OS file chooser to attach images or insert `@path` file references.
    pub fn prompt_attach_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(SharedString::from("Attach images or files")),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(result) = receiver.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(Some(paths)) if !paths.is_empty() => {
                    this.attach_external_paths(&paths, cx);
                    this.flush_pending_mentions(window, cx);
                    this.focus_input(window, cx);
                }
                Ok(_) => {}
                Err(err) => {
                    if !this.try_paste_clipboard_media(window, cx) {
                        this.attachment_notice = Some(format!("Could not open file picker: {err}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn reset_search_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_query.clear();
        self.search_input
            .update(cx, |state, cx| state.clean(window, cx));
    }

    fn clear_search_deferred(&mut self, cx: &mut Context<Self>) {
        if self.search_query.is_empty() {
            return;
        }
        self.search_query.clear();
        let search_input = self.search_input.clone();
        let window_handle = self.window_handle;
        let _ = window_handle.update(cx, |_, window, cx| {
            search_input.update(cx, |state, cx| state.clean(window, cx));
        });
    }

    fn select_rail_harness(&mut self, agent: &str, window: &mut Window, cx: &mut Context<Self>) {
        let models = self.controller.models_arc();
        if !self.picker.select_draft_agent(agent, &models) {
            return;
        }
        self.selected_effort = keep_effort_for_agent(agent, self.selected_effort.as_deref());
        if !supports_fast_mode(agent) {
            self.selected_fast = None;
        }
        self.reset_search_input(window, cx);
        self.menu_scroll = ScrollHandle::new();
        self.search_input
            .update(cx, |state, cx| state.focus(window, cx));

        let machine = self.resolved_machine_id();
        self.controller
            .refresh_models_for_session(machine, canonical_agent_id(agent));

        if self.prewarmed {
            self.controller.cancel_prewarm();
            self.prewarmed = false;
        }
        cx.notify();
    }

    fn select_effort(&mut self, effort: Option<String>, cx: &mut Context<Self>) {
        let (agent, _, _) = self.active_session_meta();
        let normalized = effort.and_then(|e| keep_effort_for_agent(&agent, Some(&e)));
        self.selected_effort = normalized.clone();

        if let ComposerTarget::Existing {
            machine_id,
            session_id,
        } = &self.picker.target
        {
            let current_model = self
                .existing_session_agent_and_model()
                .and_then(|(_, model, _)| model);
            let fast = self.active_fast_for(&agent);
            self.controller.configure_session(
                machine_id.clone(),
                session_id.clone(),
                current_model,
                normalized,
                fast,
            );
        }
        cx.notify();
    }

    fn toggle_fast_mode(&mut self, cx: &mut Context<Self>) {
        let (agent, _, _) = self.active_session_meta();
        if !supports_fast_mode(&agent) {
            return;
        }
        let next_fast = !self.active_fast_for(&agent).unwrap_or(false);
        self.selected_fast = Some(next_fast);

        if let ComposerTarget::Existing {
            machine_id,
            session_id,
        } = &self.picker.target
        {
            let current_model = self
                .existing_session_agent_and_model()
                .and_then(|(_, model, _)| model);
            let effort = self.active_effort_for(&agent);
            self.controller.configure_session(
                machine_id.clone(),
                session_id.clone(),
                current_model,
                effort,
                Some(next_fast),
            );
        }
        cx.notify();
    }

    fn active_effort_for(&self, agent: &str) -> Option<String> {
        let raw = match &self.picker.target {
            ComposerTarget::Existing {
                machine_id,
                session_id,
            } => self
                .controller
                .session_effort(machine_id, session_id)
                .or_else(|| self.selected_effort.clone()),
            ComposerTarget::NewDraft { .. } => self.selected_effort.clone(),
        };
        keep_effort_for_agent(agent, raw.as_deref())
    }

    fn active_fast_for(&self, agent: &str) -> Option<bool> {
        if !supports_fast_mode(agent) {
            return None;
        }
        match &self.picker.target {
            ComposerTarget::Existing {
                machine_id,
                session_id,
            } => self
                .controller
                .session_fast(machine_id, session_id)
                .or(self.selected_fast),
            ComposerTarget::NewDraft { .. } => self.selected_fast,
        }
    }

    fn alloc_attachment_id(&mut self) -> u64 {
        let id = self.next_attachment_id;
        self.next_attachment_id = self.next_attachment_id.saturating_add(1);
        id
    }

    fn active_local_workdir(&self) -> Option<PathBuf> {
        match &self.picker.target {
            ComposerTarget::Existing {
                machine_id,
                session_id,
            } => {
                let is_local = self
                    .controller
                    .machines_arc()
                    .iter()
                    .any(|m| &m.id == machine_id && m.is_local);
                if !is_local {
                    return None;
                }
                self.controller
                    .open_session_arc()
                    .filter(|open| &open.row.machine_id == machine_id && &open.row.id == session_id)
                    .and_then(|open| {
                        open.active_worktree
                            .clone()
                            .or_else(|| open.row.cwd.clone())
                    })
            }
            ComposerTarget::NewDraft { project_id, cwd } => cwd.clone().or_else(|| {
                project_id.as_deref().and_then(|pid| {
                    self.controller
                        .projects_arc()
                        .iter()
                        .find(|p| p.id == pid)
                        .and_then(|p| p.local_path.clone())
                })
            }),
        }
    }

    fn enqueue_or_insert_mentions(&mut self, mentions: Vec<String>, cx: &mut Context<Self>) {
        if mentions.is_empty() {
            return;
        }
        let joined = mentions.join(" ");
        let input = self.input.clone();
        let window_handle = self.window_handle;
        let inserted_now = window_handle
            .update(cx, |_, window, cx| {
                input.update(cx, |state, cx| {
                    Self::insert_mention_piece(state, &joined, window, cx);
                });
            })
            .is_ok();

        if !inserted_now {
            self.pending_mentions.extend(mentions);
            let weak = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = window_handle.update(cx, |_, window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.flush_pending_mentions(window, cx);
                    });
                });
            });
        }
    }

    fn flush_pending_mentions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_mentions.is_empty() {
            return;
        }
        let joined = std::mem::take(&mut self.pending_mentions).join(" ");
        self.input.update(cx, |state, cx| {
            Self::insert_mention_piece(state, &joined, window, cx);
        });
    }

    fn insert_mention_piece(
        state: &mut TextareaState,
        joined: &str,
        window: &mut Window,
        cx: &mut Context<TextareaState>,
    ) {
        let existing = state.value().to_string();
        let piece = if !existing.is_empty() && !existing.ends_with(char::is_whitespace) {
            format!(" {joined} ")
        } else {
            format!("{joined} ")
        };
        state.insert(piece, window, cx);
    }

    fn insert_transcript_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        self.input.update(cx, |state, cx| {
            let existing = state.value().to_string();
            let piece = if !existing.is_empty() && !existing.ends_with(char::is_whitespace) {
                format!(" {trimmed}")
            } else {
                trimmed.to_owned()
            };
            state.insert(piece, window, cx);
            state.focus(window, cx);
        });
        let updated = self.input.read(cx).value().to_string();
        self.handle_draft_change(&updated, cx);
    }

    /// Sends the current prompt text and/or pending images to the active session or a new session.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_pending_mentions(window, cx);
        let raw = self.input.read(cx).value().to_string();
        let trimmed = raw.trim().to_owned();
        if trimmed.is_empty() && self.pending_images.is_empty() {
            return;
        }

        let images: Vec<ImageAttachment> = self
            .pending_images
            .drain(..)
            .map(|item| item.attachment)
            .collect();
        self.attachment_notice = None;
        self.picker.close_menu();
        self.reset_search_input(window, cx);
        self.input.update(cx, |state, cx| state.clean(window, cx));
        self.prewarmed = false;

        match self.picker.target.clone() {
            ComposerTarget::Existing {
                machine_id,
                session_id,
            } => {
                let pending_free_text_id = self
                    .controller
                    .open_session_arc()
                    .filter(|open| open.row.machine_id == machine_id && open.row.id == session_id)
                    .and_then(|open| {
                        open.pending_question
                            .as_ref()
                            .filter(|q| q.allow_free_text)
                            .map(|q| q.id.clone())
                    });

                if let Some(question_id) = pending_free_text_id
                    && images.is_empty()
                {
                    self.controller
                        .answer_question(machine_id, session_id, question_id, trimmed);
                } else {
                    self.controller.send_prompt(SendPromptRequest {
                        machine_id,
                        session_id,
                        text: trimmed,
                        images,
                    });
                }
            }
            ComposerTarget::NewDraft { project_id, cwd } => {
                let (agent, model) = self.resolved_agent_and_model();
                let machine_id = self.resolved_machine_id();
                let effort = self.active_effort_for(&agent);
                let fast = self.active_fast_for(&agent);
                self.controller.start_session_with_options(
                    StartSessionRequest {
                        machine_id,
                        project_id,
                        cwd,
                        agent,
                        model,
                        prompt: trimmed,
                        images,
                    },
                    effort,
                    fast,
                );
            }
        }

        cx.emit(ComposerEvent::Submitted);
        cx.notify();
    }

    fn handle_draft_change(&mut self, text: &str, cx: &mut Context<Self>) {
        if let ComposerTarget::NewDraft { cwd, .. } = &self.picker.target {
            let empty = text.trim().is_empty()
                && self.pending_images.is_empty()
                && self.pending_mentions.is_empty();
            if empty {
                if self.prewarmed {
                    self.prewarmed = false;
                    self.controller.cancel_prewarm();
                }
            } else if !self.prewarmed {
                self.prewarmed = true;
                let (agent, _) = self.resolved_agent_and_model();
                self.controller.prewarm_draft(cwd.clone(), agent);
            }
        }
        cx.notify();
    }

    fn handle_paste_action(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_input_focused(window, cx) && self.try_paste_clipboard_media(window, cx) {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let is_paste_shortcut = (ks.modifiers.platform || ks.modifiers.control)
            && !ks.modifiers.alt
            && !ks.modifiers.shift
            && ks.key.eq_ignore_ascii_case("v");
        if is_paste_shortcut && self.is_input_focused(window, cx) {
            if self.try_paste_clipboard_media(window, cx) {
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }

        if self.picker.handle_keystroke(ks) {
            self.reset_search_input(window, cx);
            self.input.update(cx, |state, cx| state.focus(window, cx));
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }

        if self.picker.open_menu == Some(ComposerMenu::Model)
            && !ks.modifiers.platform
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && !ks.modifiers.shift
        {
            let key = ks.key.as_str();
            if key.eq_ignore_ascii_case("down") || key.eq_ignore_ascii_case("arrowdown") {
                self.step_open_model_selection(1, cx);
                window.prevent_default();
                cx.stop_propagation();
                return;
            } else if key.eq_ignore_ascii_case("up") || key.eq_ignore_ascii_case("arrowup") {
                self.step_open_model_selection(-1, cx);
                window.prevent_default();
                cx.stop_propagation();
                return;
            } else if key.eq_ignore_ascii_case("enter") || key.eq_ignore_ascii_case("return") {
                let models = self.controller.models_arc();
                let picked_idx = self
                    .picker
                    .highlighted_model
                    .as_ref()
                    .and_then(|choice| model_index(&models, choice))
                    .or_else(|| {
                        let (visible, active) = self.model_options(&models);
                        active
                            .filter(|idx| visible.iter().any(|(v_idx, _)| v_idx == idx))
                            .or_else(|| visible.first().map(|(idx, _)| *idx))
                    });
                if let Some(idx) = picked_idx {
                    self.select_model(idx, cx);
                } else {
                    self.picker.close_menu();
                    self.reset_search_input(window, cx);
                }
                self.input.update(cx, |state, cx| state.focus(window, cx));
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }

        if self.picker.open_menu.is_none() && self.is_input_focused(window, cx) {
            let is_enter =
                ks.key.eq_ignore_ascii_case("enter") || ks.key.eq_ignore_ascii_case("return");
            if is_enter {
                if !ks.modifiers.shift
                    && !ks.modifiers.alt
                    && !ks.modifiers.control
                    && !ks.modifiers.platform
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    self.submit(window, cx);
                } else if ks.modifiers.alt
                    && !ks.modifiers.shift
                    && !ks.modifiers.control
                    && !ks.modifiers.platform
                {
                    self.input
                        .update(cx, |state, cx| state.insert("\n", window, cx));
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }
        }
    }

    fn step_open_model_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let models = self.controller.models_arc();
        self.picker.highlighted_model = self
            .next_model_index(&models, delta)
            .map(|idx| models[idx].clone());
        cx.notify();
    }

    fn next_model_index(&self, models: &[ModelChoice], delta: isize) -> Option<usize> {
        let (visible, active) = self.model_options(models);
        if visible.is_empty() {
            return None;
        }
        let position = visible.iter().position(|(idx, _)| Some(*idx) == active);
        let next = match position {
            Some(pos) => (pos as isize + delta).rem_euclid(visible.len() as isize) as usize,
            None if delta < 0 => visible.len() - 1,
            None => 0,
        };
        if visible.len() > MENU_ROWS {
            self.menu_scroll.scroll_to_item(next);
        }
        Some(visible[next].0)
    }

    fn existing_session_agent_and_model(&self) -> Option<(String, Option<String>, bool)> {
        let ComposerTarget::Existing {
            machine_id,
            session_id,
        } = &self.picker.target
        else {
            return None;
        };
        let open = self.controller.open_session_arc();
        let sessions = self.controller.sessions_arc();
        let matches =
            |row: &beep_app::SessionRow| &row.machine_id == machine_id && &row.id == session_id;
        let row = open
            .as_ref()
            .map(|detail| &detail.row)
            .filter(|row| matches(row))
            .or_else(|| sessions.iter().find(|row| matches(row)))?;
        let running = row.is_running || row.status == RowStatus::Working;
        let model = row
            .model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_owned);
        Some((row.agent.clone(), model, running))
    }

    fn selected_catalog_index(
        &self,
        models: &[ModelChoice],
        visible: &[(usize, &ModelChoice)],
    ) -> Option<usize> {
        match self.existing_session_agent_and_model() {
            Some((_, Some(model), _)) => visible
                .iter()
                .find(|(_, m)| {
                    m.model_id.eq_ignore_ascii_case(&model) || m.label.eq_ignore_ascii_case(&model)
                })
                .map(|(idx, _)| *idx),
            Some((agent, None, _)) => visible
                .iter()
                .find(|(_, m)| matches_agent(m, &agent))
                .map(|(idx, _)| *idx),
            None => self.picker.draft_model_index(models),
        }
    }

    fn model_options<'a>(
        &self,
        models: &'a [ModelChoice],
    ) -> (Vec<(usize, &'a ModelChoice)>, Option<usize>) {
        let session = self.existing_session_agent_and_model();
        let is_open_picker = self.picker.open_menu == Some(ComposerMenu::Model);
        let visible: Vec<(usize, &'a ModelChoice)> = match &self.picker.target {
            ComposerTarget::Existing { .. } => {
                let active_agent = session
                    .as_ref()
                    .map(|(agent, _, _)| agent.as_str())
                    .unwrap_or("claude");
                let query = if is_open_picker {
                    self.search_query.as_str()
                } else {
                    ""
                };
                filter_picker_models(models, active_agent, query, false)
            }
            ComposerTarget::NewDraft { .. } => {
                if is_open_picker {
                    let active_agent = self.picker.active_draft_agent(models);
                    filter_picker_models(models, &active_agent, &self.search_query, true)
                } else {
                    models.iter().enumerate().collect()
                }
            }
        };

        let selected = self.selected_catalog_index(models, &visible);
        let active = self
            .picker
            .highlighted_model
            .as_ref()
            .and_then(|choice| model_index(models, choice))
            .filter(|idx| visible.iter().any(|(v_idx, _)| v_idx == idx))
            .or(selected);
        (visible, active)
    }

    fn resolved_agent_and_model(&self) -> (String, Option<String>) {
        self.picker
            .resolved_agent_and_model(&self.controller.models_arc())
    }

    fn active_session_meta(&self) -> (String, String, bool) {
        let models = self.controller.models_arc();
        if let Some((agent, model, running)) = self.existing_session_agent_and_model() {
            let label = model
                .map(|id| {
                    models
                        .iter()
                        .find(|m| matches_agent(m, &agent) && m.model_id.eq_ignore_ascii_case(&id))
                        .map(|m| m.label.clone())
                        .unwrap_or(id)
                })
                .unwrap_or_else(|| display_agent_name(&agent));
            return (agent, label, running);
        }
        match self.picker.current_model_choice(&models) {
            Some(choice) => (choice.agent.clone(), choice.label.clone(), false),
            None => {
                let agent = self.picker.active_draft_agent(&models);
                let label = display_agent_name(&agent);
                (agent, label, false)
            }
        }
    }

    fn resolved_machine_id(&self) -> String {
        self.picker
            .resolved_machine_id(&self.controller.machines_arc())
    }

    fn resolved_machine_label(&self) -> (String, bool) {
        self.picker
            .resolved_machine_label(&self.controller.machines_arc())
    }

    fn active_queued_messages(&self) -> Option<(String, String, Vec<String>)> {
        let ComposerTarget::Existing {
            machine_id,
            session_id,
        } = &self.picker.target
        else {
            return None;
        };
        let open = self.controller.open_session_arc()?;
        if &open.row.machine_id != machine_id || &open.row.id != session_id {
            return None;
        }
        if open.queued_messages.is_empty() {
            return None;
        }
        Some((
            machine_id.clone(),
            session_id.clone(),
            open.queued_messages.clone(),
        ))
    }

    fn edit_queued_steer(
        &mut self,
        machine_id: &str,
        session_id: &str,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(removed) = self.controller.remove_queued_steer(
            machine_id.to_owned(),
            session_id.to_owned(),
            index,
        ) else {
            return;
        };
        let updated = self.input.update(cx, |state, cx| {
            let existing = state.value().to_string();
            let combined = if existing.trim().is_empty() {
                removed
            } else if existing.ends_with(char::is_whitespace) {
                format!("{existing}{removed}")
            } else {
                format!("{existing} {removed}")
            };
            state.set_value(combined.clone(), window, cx);
            state.focus(window, cx);
            combined
        });
        self.handle_draft_change(&updated, cx);
    }

    fn drop_queued_steer_at(
        &mut self,
        machine_id: &str,
        session_id: &str,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        if self
            .controller
            .remove_queued_steer(machine_id.to_owned(), session_id.to_owned(), index)
            .is_some()
        {
            cx.notify();
        }
    }

    fn render_steer_queue_bar(
        &self,
        machine_id: String,
        session_id: String,
        queued_messages: &[String],
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (label_fg, msg_fg, when_fg, action_fg, action_hover_fg) = if palette.dark {
            (
                Hsla::from(rgb(0x7a808c)),
                Hsla::from(rgb(0xcfd4dc)),
                Hsla::from(rgb(0x6e737e)),
                Hsla::from(rgb(0x9aa0aa)),
                Hsla::from(rgb(0xffffff)),
            )
        } else {
            (
                palette.muted,
                palette.fg,
                palette.dim,
                palette.muted,
                palette.fg,
            )
        };

        let mut queue_box = div()
            .id("composer-steer-queue")
            .debug_selector(|| "composer-steer-queue".into())
            .w_full()
            .mb(px(6.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(palette.dark_tint(0.10, palette.border))
            .bg(palette.dark_tint(0.03, palette.bg_surface))
            .px(px(12.0))
            .py(px(6.0))
            .flex()
            .flex_col()
            .gap(px(4.0));

        for (idx, msg) in queued_messages.iter().enumerate() {
            let single_line = msg.replace(['\r', '\n'], " ");
            let mid_edit = machine_id.clone();
            let sid_edit = session_id.clone();
            let mid_remove = machine_id.clone();
            let sid_remove = session_id.clone();
            let hover_bg = palette.hover;

            let row = div()
                .id(("composer-steer-row", idx))
                .w_full()
                .min_h(px(20.0))
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(mono_font())
                        .text_size(px(11.5))
                        .text_color(label_fg)
                        .child("Steer"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .truncate()
                        .font_family(sans_font())
                        .text_size(px(12.5))
                        .text_color(msg_fg)
                        .child(SharedString::from(single_line)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .font_family(mono_font())
                                .text_size(px(11.0))
                                .text_color(when_fg)
                                .child("after the current step"),
                        )
                        .child(
                            div()
                                .id(("composer-steer-edit", idx))
                                .debug_selector(move || format!("composer-steer-edit-{idx}"))
                                .cursor_pointer()
                                .font_family(mono_font())
                                .text_size(px(11.5))
                                .text_color(action_fg)
                                .hover(move |s| s.text_color(action_hover_fg))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.edit_queued_steer(&mid_edit, &sid_edit, idx, window, cx);
                                }))
                                .child("Edit"),
                        )
                        .child(
                            div()
                                .id(("composer-steer-remove", idx))
                                .debug_selector(move || format!("composer-steer-remove-{idx}"))
                                .size(px(18.0))
                                .rounded(px(RADIUS_XS))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(move |s| s.bg(hover_bg))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.drop_queued_steer_at(&mid_remove, &sid_remove, idx, cx);
                                }))
                                .child(icons::render_glyph(icons::UiGlyph::Close, 11.0, action_fg)),
                        ),
                );
            queue_box = queue_box.child(row);
        }

        queue_box
    }

    fn render_attachment_strip(
        &self,
        palette: &BeepPalette,
        muted: Hsla,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let chip_border = palette.dark_tint(0.10, palette.border);
        let chip_bg = palette.dark_tint(0.04, palette.bg_surface);
        let thumb_bg = palette.dark_tint(0.06, palette.bg_elevated);
        let hover_bg = palette.hover;

        let mut strip = div()
            .id("composer-attachments")
            .debug_selector(|| "composer-attachments".into())
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .pt(px(2.0));

        for item in &self.pending_images {
            let att_id = item.id;
            let name = item.attachment.name.clone();
            let fallback_color = muted;
            let thumb: AnyElement = if let Some(preview) = item.preview.clone() {
                img(preview)
                    .w(px(38.0))
                    .h(px(38.0))
                    .object_fit(ObjectFit::Cover)
                    .with_fallback(move || {
                        icons::render_glyph(icons::UiGlyph::Artifacts, 15.0, fallback_color)
                    })
                    .into_any_element()
            } else {
                icons::render_glyph(icons::UiGlyph::Artifacts, 15.0, muted)
            };

            let chip = div()
                .id(("composer-att-chip", att_id))
                .debug_selector(move || format!("composer-att-chip-{att_id}"))
                .h(px(48.0))
                .max_w(px(220.0))
                .pl(px(5.0))
                .pr(px(6.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(chip_border)
                .bg(chip_bg)
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .w(px(38.0))
                        .h(px(38.0))
                        .flex_shrink_0()
                        .rounded(px(4.0))
                        .overflow_hidden()
                        .bg(thumb_bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(thumb),
                )
                .child(
                    div()
                        .min_w_0()
                        .max_w(px(132.0))
                        .truncate()
                        .font_family(mono_font())
                        .text_size(px(11.5))
                        .text_color(palette.fg)
                        .child(SharedString::from(name)),
                )
                .child(
                    div()
                        .id(("composer-att-remove", att_id))
                        .debug_selector(move || format!("composer-att-remove-{att_id}"))
                        .size(px(18.0))
                        .flex_shrink_0()
                        .rounded(px(RADIUS_XS))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(move |s| s.bg(hover_bg))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.remove_attachment(att_id, cx);
                        }))
                        .child(icons::render_glyph(icons::UiGlyph::Close, 11.0, muted)),
                )
                .with_animation(
                    ("composer-att-fade", att_id),
                    Animation::new(Duration::from_millis(POP_ANIM_MS))
                        .with_easing(cubic_bezier(0.23, 1.0, 0.32, 1.0)),
                    |el, delta| el.opacity(delta),
                );

            strip = strip.child(chip);
        }

        strip
    }

    fn render_model_menu_popover(
        &self,
        fallback_agent: &str,
        fallback_label: &str,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let models = self.controller.models_arc();
        let is_existing = matches!(self.picker.target, ComposerTarget::Existing { .. });
        let active_agent = if is_existing {
            fallback_agent.to_owned()
        } else {
            self.picker.active_draft_agent(&models)
        };

        let (background, hairline, rail_active_bg, rail_hover_bg, row_hover_bg, dim, muted) =
            if palette.dark {
                (
                    Hsla::from(rgb(0x141519)).opacity(0.99),
                    Hsla::from(rgb(0xffffff)).opacity(0.10),
                    Hsla::from(rgb(0xffffff)).opacity(0.085),
                    Hsla::from(rgb(0xffffff)).opacity(0.05),
                    Hsla::from(rgb(0xffffff)).opacity(0.06),
                    Hsla::from(rgb(0x666b76)),
                    Hsla::from(rgb(0x9aa0aa)),
                )
            } else {
                (
                    palette.bg_surface,
                    palette.border_strong,
                    palette.active_pill,
                    palette.hover,
                    palette.hover,
                    palette.dim,
                    palette.muted,
                )
            };

        // Left column: Harness Rail (`146px`, right hairline divider).
        let rail_items = build_harness_rail(&models, &active_agent, is_existing);
        let mut rail_col = div()
            .id("composer-harness-rail")
            .debug_selector(|| "composer-harness-rail".into())
            .w(px(146.0))
            .flex_shrink_0()
            .border_r_1()
            .border_color(hairline)
            .py(px(8.0))
            .px(px(6.0))
            .flex()
            .flex_col()
            .gap(px(3.0));

        for (idx, item) in rail_items.into_iter().enumerate() {
            let agent_slug = item.agent.clone();
            let debug_agent = item.agent.clone();
            let fg_color = if item.active {
                palette.fg
            } else if item.installed {
                muted
            } else {
                dim
            };

            let mut rail_btn = div()
                .id(("composer-rail-item", idx))
                .debug_selector(move || format!("composer-rail-{debug_agent}"))
                .w_full()
                .h(px(30.0))
                .px(px(8.0))
                .rounded(px(6.0))
                .relative()
                .flex()
                .items_center()
                .gap(px(8.0))
                .when(item.active, |el| el.bg(rail_active_bg))
                .when(!item.enabled, |el| el.opacity(0.38))
                .child(
                    div()
                        .w(px(2.0))
                        .h(px(14.0))
                        .ml(px(-4.0))
                        .rounded_full()
                        .when(item.active, |bar| bar.bg(palette.accent)),
                )
                .child(icons::render_harness_icon(&item.agent, palette))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(sans_font())
                        .text_size(px(12.5))
                        .text_color(fg_color)
                        .child(SharedString::from(item.label)),
                );

            if item.enabled && !item.active {
                let hover_fg = palette.fg;
                rail_btn = rail_btn
                    .cursor_pointer()
                    .hover(move |s| s.bg(rail_hover_bg).text_color(hover_fg))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_rail_harness(&agent_slug, window, cx);
                    }));
            } else if item.enabled && item.active {
                rail_btn = rail_btn.cursor_pointer();
            }

            rail_col = rail_col.child(rail_btn);
        }

        // Right column top: Search bar (`34px`, bottom hairline divider).
        let has_query = !self.search_query.is_empty();
        let search_bar = div()
            .id("composer-model-search-bar")
            .debug_selector(|| "composer-model-search-bar".into())
            .w_full()
            .h(px(34.0))
            .flex_shrink_0()
            .px(px(10.0))
            .border_b_1()
            .border_color(hairline)
            .flex()
            .items_center()
            .gap(px(7.0))
            .child(icons::render_glyph(icons::UiGlyph::Search, 13.0, dim))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.search_input)
                        .appearance(false)
                        .bordered(false)
                        .xsmall()
                        .w_full()
                        .font_family(sans_font())
                        .text_size(px(12.5))
                        .text_color(palette.fg),
                ),
            )
            .when(has_query, |bar| {
                bar.child(
                    div()
                        .id("composer-model-search-clear")
                        .size(px(18.0))
                        .flex_shrink_0()
                        .rounded(px(RADIUS_XS))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(move |s| s.bg(row_hover_bg))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.reset_search_input(window, cx);
                            this.search_input
                                .update(cx, |state, cx| state.focus(window, cx));
                            cx.notify();
                        }))
                        .child(icons::render_glyph(icons::UiGlyph::Close, 11.0, muted)),
                )
            });

        // Right column middle: Model list (`max_h(264px)`, `overflow_y_scrollbar()`).
        let (visible, active_idx) = self.model_options(&models);
        let selected_idx = self.selected_catalog_index(&models, &visible);
        let show_row_harness_badge = !is_existing
            && (!self.search_query.trim().is_empty()
                || visible
                    .iter()
                    .any(|(_, choice)| !matches_agent(choice, &active_agent)));

        let mut rows_col = div()
            .w_full()
            .p(px(5.0))
            .flex()
            .flex_col()
            .gap(px(MENU_GAP));

        if visible.is_empty() {
            if !self.search_query.trim().is_empty() {
                rows_col = rows_col.child(
                    div()
                        .id("composer-model-empty")
                        .w_full()
                        .h(px(36.0))
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .font_family(sans_font())
                        .text_size(px(12.0))
                        .text_color(dim)
                        .child("No model matches."),
                );
            } else {
                let default_label = if is_existing {
                    fallback_label
                } else {
                    "Default"
                };
                rows_col = rows_col.child(
                    picker_model_row(
                        None,
                        default_label,
                        Some("default"),
                        false,
                        true,
                        true,
                        palette,
                    )
                    .id("composer-model-default-fallback")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.picker.close_menu();
                        this.reset_search_input(window, cx);
                        this.focus_input(window, cx);
                        cx.notify();
                    })),
                );
            }
        } else {
            for (catalog_idx, choice) in visible {
                let is_flsh = classify_harness(&choice.agent) == HarnessKind::Flsh;
                let detail = (!is_flsh && !choice.model_id.eq_ignore_ascii_case(&choice.label))
                    .then_some(choice.model_id.as_str());
                let is_selected = selected_idx == Some(catalog_idx);
                let is_highlighted = active_idx == Some(catalog_idx);
                let badge = show_row_harness_badge
                    .then(|| icons::render_harness_icon_sized(&choice.agent, 14.0, palette));
                let catalog = models.clone();
                let model_id_debug = choice.model_id.clone();
                let hover_choice = choice.clone();

                rows_col = rows_col.child(
                    picker_model_row(
                        badge,
                        &choice.label,
                        detail,
                        is_flsh,
                        is_selected,
                        is_highlighted,
                        palette,
                    )
                    .id(("composer-model-option", catalog_idx))
                    .debug_selector(move || model_id_debug.clone())
                    .cursor_pointer()
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.picker.highlighted_model.as_ref() != Some(&hover_choice) {
                            this.picker.highlighted_model = Some(hover_choice.clone());
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(idx) =
                            model_index(&this.controller.models_arc(), &catalog[catalog_idx])
                        {
                            this.select_model(idx, cx);
                        }
                        this.reset_search_input(window, cx);
                        this.focus_input(window, cx);
                    })),
                );
            }
        }

        let scroll_list = div()
            .id("composer-model-menu-list")
            .w_full()
            .max_h(px(264.0))
            .overflow_y_scrollbar()
            .child(rows_col);

        // Right column bottom: Thinking / Effort segmented control + Fast toggle footer.
        let effort_levels = efforts_for_agent(&active_agent);
        let has_fast = supports_fast_mode(&active_agent);
        let footer = if !effort_levels.is_empty() || has_fast {
            let active_effort = self.active_effort_for(&active_agent);
            let active_fast = self.active_fast_for(&active_agent).unwrap_or(false);
            let seg_track_bg = if palette.dark {
                Hsla::from(rgb(0xffffff)).opacity(0.04)
            } else {
                palette.bg_elevated
            };
            let seg_active_bg = palette
                .accent
                .opacity(if palette.dark { 0.22 } else { 0.15 });
            let seg_active_border = palette.accent.opacity(0.50);

            let mut foot = div()
                .id("composer-model-thinking-footer")
                .debug_selector(|| "composer-model-thinking-footer".into())
                .w_full()
                .flex_shrink_0()
                .border_t_1()
                .border_color(hairline)
                .px(px(10.0))
                .py(px(8.0))
                .flex()
                .flex_col()
                .gap(px(7.0));

            if !effort_levels.is_empty() {
                let mut pills = div()
                    .w_full()
                    .p(px(2.0))
                    .rounded(px(6.0))
                    .bg(seg_track_bg)
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(2.0));

                for (idx, level) in effort_levels.iter().enumerate() {
                    let level_val = level.value;
                    let level_lbl = level.label;
                    let is_on = active_effort
                        .as_deref()
                        .is_some_and(|cur| cur.eq_ignore_ascii_case(level_val));
                    let fg_hover = palette.fg;

                    pills = pills.child(
                        div()
                            .id(("composer-effort-pill", idx))
                            .debug_selector(move || format!("composer-effort-{level_val}"))
                            .h(px(22.0))
                            .px(px(7.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .border_1()
                            .border_color(if is_on {
                                seg_active_border
                            } else {
                                Hsla::default().opacity(0.0)
                            })
                            .when(is_on, |el| el.bg(seg_active_bg))
                            .when(!is_on, |el| {
                                el.hover(move |s| s.bg(row_hover_bg).text_color(fg_hover))
                            })
                            .font_family(sans_font())
                            .text_size(px(11.5))
                            .text_color(if is_on { palette.fg } else { muted })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next = if !is_existing && is_on {
                                    None
                                } else {
                                    Some(level_val.to_owned())
                                };
                                this.select_effort(next, cx);
                            }))
                            .child(level_lbl),
                    );
                }

                foot = foot.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .child(
                            div()
                                .font_family(mono_font())
                                .text_size(px(11.0))
                                .text_color(muted)
                                .child("Thinking"),
                        )
                        .child(pills),
                );
            }

            if has_fast {
                let switch_bg = if active_fast {
                    palette.accent
                } else if palette.dark {
                    Hsla::from(rgb(0xffffff)).opacity(0.14)
                } else {
                    palette.border_strong
                };
                let thumb_bg = Hsla::from(rgb(0xffffff));

                foot = foot.child(
                    div()
                        .id("composer-fast-toggle")
                        .debug_selector(|| "composer-fast-toggle".into())
                        .w_full()
                        .h(px(24.0))
                        .px(px(2.0))
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_fast_mode(cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .font_family(mono_font())
                                        .text_size(px(11.0))
                                        .text_color(if active_fast { palette.fg } else { muted })
                                        .child("Fast"),
                                )
                                .child(
                                    div()
                                        .font_family(mono_font())
                                        .text_size(px(10.5))
                                        .text_color(dim)
                                        .child("Higher usage"),
                                ),
                        )
                        .child(
                            div()
                                .w(px(28.0))
                                .h(px(16.0))
                                .p(px(2.0))
                                .rounded_full()
                                .bg(switch_bg)
                                .flex()
                                .items_center()
                                .when(active_fast, |sw| sw.justify_end())
                                .child(div().size(px(12.0)).rounded_full().bg(thumb_bg)),
                        ),
                );
            }

            Some(foot)
        } else {
            None
        };

        let right_col = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(search_bar)
            .child(scroll_list)
            .when_some(footer, |col, foot| col.child(foot));

        div()
            .id("composer-model-menu")
            .debug_selector(|| "composer-model-menu".into())
            .absolute()
            .bottom(px(36.0))
            .right(px(0.0))
            .w(px(476.0))
            .rounded(px(10.0))
            .bg(background)
            .border_1()
            .border_color(hairline)
            .shadow_lg()
            .overflow_hidden()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                if this.picker.close_menu() {
                    this.reset_search_input(window, cx);
                    cx.notify();
                }
            }))
            .flex()
            .flex_row()
            .child(rail_col)
            .child(right_col)
            .with_animation(
                "composer-model-menu-pop",
                Animation::new(Duration::from_millis(POP_ANIM_MS))
                    .with_easing(cubic_bezier(0.23, 1.0, 0.32, 1.0)),
                |panel, delta| panel.opacity(delta),
            )
            .into_any_element()
    }

    fn render_machine_menu_popover(
        &self,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let machines = self.controller.machines_arc();
        let selected = self.picker.resolved_machine_id(&machines);
        let mut list = self.menu_list("composer-machine-menu-list", machines.len());
        let dot = |online| {
            div()
                .size(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(if online { palette.ok } else { palette.dim })
                .into_any_element()
        };
        if machines.is_empty() {
            list = list.child(menu_row(dot(true), "local", None, true, palette));
        }
        for (idx, machine) in machines.iter().enumerate() {
            let id = machine.id.clone();
            let detail = if !machine.online {
                Some("offline")
            } else {
                machine.is_local.then_some("local")
            };
            list = list.child(
                menu_row(
                    dot(machine.online),
                    &machine.name,
                    detail,
                    id == selected,
                    palette,
                )
                .id(("composer-machine-option", idx))
                .debug_selector(|| machine.id.clone())
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_machine(id.clone(), cx);
                    this.focus_input(window, cx);
                })),
            );
        }
        self.menu_panel("composer-machine-menu", "MACHINE", 224.0, list, palette, cx)
    }

    fn menu_list(&self, id: &'static str, count: usize) -> Stateful<Div> {
        // Deferred scroll masks need a definite viewport. Short menus size to their rows.
        div()
            .id(id)
            .w_full()
            .flex()
            .flex_col()
            .gap(px(MENU_GAP))
            .when(count > MENU_ROWS, |list| {
                let height = (ROW_HEIGHT + MENU_GAP) * MENU_ROWS as f32 - MENU_GAP;
                list.h(px(height))
                    .overflow_y_scroll()
                    .track_scroll(&self.menu_scroll)
            })
    }

    fn menu_panel(
        &self,
        id: &'static str,
        heading: &'static str,
        width: f32,
        list: Stateful<Div>,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (background, border, dim) = if palette.dark {
            (
                Hsla::from(rgb(0x18191E)).opacity(0.98),
                Hsla::from(rgb(0xffffff)).opacity(0.11),
                Hsla::from(rgb(0x666b76)),
            )
        } else {
            (palette.bg_surface, palette.border_strong, palette.dim)
        };
        div()
            .id(id)
            .absolute()
            .bottom(px(36.0))
            .right(px(0.0))
            .w(px(width))
            .p(px(5.0))
            .rounded(px(9.0))
            .bg(background)
            .border_1()
            .border_color(border)
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.close_menu(cx);
            }))
            .child(
                div()
                    .px(px(9.0))
                    .py(px(4.0))
                    .font_family(mono_font())
                    .text_size(px(10.0))
                    .text_color(dim)
                    .child(heading),
            )
            .child(list)
            .with_animation(
                (gpui_kit::ElementId::from(id), "pop"),
                Animation::new(Duration::from_millis(POP_ANIM_MS))
                    .with_easing(cubic_bezier(0.23, 1.0, 0.32, 1.0)),
                |panel, delta| panel.opacity(delta),
            )
            .into_any_element()
    }
}

const MENU_ROWS: usize = 14;
const ROW_HEIGHT: f32 = 30.0;
const MENU_GAP: f32 = 2.0;

fn picker_model_row(
    badge: Option<AnyElement>,
    label: &str,
    detail: Option<&str>,
    use_mono_label: bool,
    selected: bool,
    highlighted: bool,
    palette: &BeepPalette,
) -> Div {
    let (fg, selected_fill, hi_fill) = if palette.dark {
        (
            Hsla::from(rgb(0xe6e8ec)),
            palette.accent.opacity(0.14),
            Hsla::from(rgb(0xffffff)).opacity(0.065),
        )
    } else {
        (palette.fg, palette.accent.opacity(0.12), palette.hover)
    };
    let label_owned = label.to_owned();
    let label_debug = label.to_owned();

    div()
        .w_full()
        .min_w_0()
        .h(px(ROW_HEIGHT))
        .flex_shrink_0()
        .px(px(9.0))
        .rounded(px(6.0))
        .flex()
        .items_center()
        .gap(px(7.0))
        .when(selected, |row| row.bg(selected_fill))
        .when(!selected && highlighted, |row| row.bg(hi_fill))
        .hover(move |row| row.bg(if selected { selected_fill } else { hi_fill }))
        .when_some(badge, |row, icon| row.child(icon))
        .child(
            div()
                .debug_selector(move || format!("picker-label-{label_debug}"))
                .min_w_0()
                .truncate()
                .font_family(if use_mono_label {
                    mono_font()
                } else {
                    sans_font()
                })
                .text_size(px(12.5))
                .text_color(fg)
                .child(label_owned),
        )
        .child(div().flex_1())
        .when_some(detail, |row, text| {
            row.child(
                div()
                    .min_w_0()
                    .max_w(px(108.0))
                    .truncate()
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child(text.to_owned()),
            )
        })
        .child(
            div()
                .size(px(14.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .when(selected, |slot| {
                    slot.child(icons::render_glyph(
                        icons::UiGlyph::Check,
                        12.0,
                        palette.accent,
                    ))
                }),
        )
}

fn menu_row(
    icon: AnyElement,
    label: &str,
    detail: Option<&str>,
    selected: bool,
    palette: &BeepPalette,
) -> Div {
    let (fg, fill) = if palette.dark {
        (
            Hsla::from(rgb(0xe6e8ec)),
            Hsla::from(rgb(0xffffff)).opacity(0.065),
        )
    } else {
        (palette.fg, palette.hover)
    };
    div()
        .w_full()
        .min_w_0()
        .h(px(ROW_HEIGHT))
        .flex_shrink_0()
        .px(px(9.0))
        .rounded(px(6.0))
        .flex()
        .items_center()
        .gap(px(7.0))
        .when(selected, |row| row.bg(fill))
        .hover(move |row| row.bg(fill))
        .child(icon)
        .child(
            div()
                .debug_selector(|| format!("picker-label-{label}"))
                .min_w_0()
                .truncate()
                .font_family(sans_font())
                .text_size(px(12.5))
                .text_color(fg)
                .child(label.to_owned()),
        )
        .when_some(detail, |row, text| {
            row.child(
                div()
                    .min_w_0()
                    .max_w(px(95.0))
                    .truncate()
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child(text.to_owned()),
            )
        })
        .child(div().flex_1())
        .child(
            div()
                .size(px(14.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .when(selected, |slot| slot.child(icons::check(palette.accent))),
        )
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.pending_mentions.is_empty() {
            self.flush_pending_mentions(window, cx);
        }
        let palette = BeepPalette::current(cx);
        let has_text = !self.input.read(cx).value().trim().is_empty();
        let has_images = !self.pending_images.is_empty();
        let has_content = has_text || has_images;
        let (agent_id, model_name, session_running) = self.active_session_meta();
        let active_effort = self.active_effort_for(&agent_id);
        let pill_model_label =
            format_model_pill_label(&model_name, &agent_id, active_effort.as_deref());

        let desired_placeholder =
            SharedString::from(format!("Message {}", display_agent_name(&agent_id)));
        if self.placeholder != desired_placeholder {
            self.placeholder = desired_placeholder.clone();
            self.input.update(cx, |state, cx| {
                state.set_placeholder(desired_placeholder, window, cx);
            });
        }

        let bar_bg = if palette.dark {
            Hsla::from(rgb(0x141519)).opacity(0.96)
        } else {
            palette.elevated
        };
        let bar_border = if self.is_input_focused(window, cx) {
            palette.accent.opacity(0.50)
        } else if palette.dark {
            Hsla::from(rgb(0xffffff)).opacity(0.09)
        } else {
            palette.border
        };

        let muted = if palette.dark {
            Hsla::from(rgb(0x8a8f98))
        } else {
            palette.muted
        };
        let hint_color = if palette.dark {
            Hsla::from(rgb(0x5e636d))
        } else {
            palette.dim
        };
        let attach_btn = div()
            .h(px(26.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .child(
                div()
                    .id("composer-attach-btn")
                    .debug_selector(|| "composer-attach-btn".into())
                    .w(px(24.0))
                    .h(px(24.0))
                    .flex_shrink_0()
                    .rounded(px(RADIUS_XS))
                    .cursor_pointer()
                    .hover(move |s| s.bg(palette.hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.prompt_attach_files(window, cx);
                    }))
                    .child(icons::render_glyph(icons::UiGlyph::Plus, 15.0, muted)),
            );

        let weak_for_paste = cx.weak_entity();
        let input_el = div()
            .flex_1()
            .min_w_0()
            .min_h(px(26.0))
            .flex()
            .items_center()
            .child(
                Textarea::new(&self.input)
                    .appearance(false)
                    .bordered(false)
                    .xsmall()
                    .w_full()
                    .font_family(sans_font())
                    .text_size(px(14.0))
                    .text_color(palette.fg)
                    .on_paste(move |item, window, cx| {
                        weak_for_paste.upgrade().is_some_and(|entity| {
                            entity.update(cx, |this, cx| {
                                this.try_paste_clipboard_item(item, window, cx)
                            })
                        })
                    }),
            );

        let mut right_controls = div()
            .relative()
            .h(px(26.0))
            .flex()
            .items_center()
            .gap(px(5.0))
            .flex_shrink_0();

        if matches!(self.picker.target, ComposerTarget::NewDraft { .. }) {
            let (machine_label, machine_online) = self.resolved_machine_label();
            let machine_menu_open = self.picker.open_menu == Some(ComposerMenu::Machine);

            let mut machine_btn = div()
                .id("composer-machine-cycle")
                .debug_selector(|| "machine-picker".into())
                .h(px(24.0))
                .px(px(6.0))
                .rounded(px(RADIUS_XS))
                .cursor_pointer()
                .when(machine_menu_open, |s| s.bg(palette.active_pill))
                .hover(move |s| s.bg(palette.hover))
                .flex()
                .items_center()
                .gap(px(5.0))
                .child(
                    div()
                        .w(px(6.0))
                        .h(px(6.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(if machine_online {
                            palette.ok
                        } else {
                            palette.dim
                        }),
                )
                .child(
                    div()
                        .max_w(px(120.0))
                        .min_w_0()
                        .truncate()
                        .font_family(mono_font())
                        .text_size(px(12.5))
                        .text_color(if machine_menu_open {
                            palette.fg
                        } else {
                            palette.muted
                        })
                        .child(SharedString::from(machine_label)),
                )
                .child(icons::chevron_down(palette.dim));

            if !machine_menu_open {
                machine_btn = machine_btn.on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_menu(ComposerMenu::Machine, window, cx);
                }));
            }

            let mut machine_anchor = div().relative().flex_shrink_0().child(machine_btn);
            if machine_menu_open {
                let popover = self.render_machine_menu_popover(&palette, cx);
                machine_anchor = machine_anchor.child(deferred(popover).with_priority(20));
            }
            right_controls = right_controls.child(machine_anchor);
        }

        let model_menu_open = self.picker.open_menu == Some(ComposerMenu::Model);
        let mut model_btn = div()
            .id("composer-model-cycle")
            .debug_selector(|| "model-picker".into())
            .h(px(24.0))
            .px(px(6.0))
            .rounded(px(RADIUS_XS))
            .cursor_pointer()
            .when(model_menu_open, |s| s.bg(palette.active_pill))
            .hover(move |s| s.bg(palette.hover).text_color(palette.fg))
            .flex()
            .items_center()
            .gap(px(5.0))
            .flex_shrink_0()
            .child(icons::render_harness_icon_sized(&agent_id, 14.0, &palette))
            .child(
                div()
                    .debug_selector(|| "composer-model-pill-label".into())
                    .max_w(px(220.0))
                    .min_w_0()
                    .truncate()
                    .font_family(sans_font())
                    .text_size(px(12.5))
                    .text_color(if model_menu_open {
                        palette.fg
                    } else {
                        palette.muted
                    })
                    .child(SharedString::from(pill_model_label)),
            )
            .child(icons::chevron_down(palette.dim));

        if !model_menu_open {
            model_btn = model_btn.on_click(cx.listener(|this, _, window, cx| {
                this.toggle_menu(ComposerMenu::Model, window, cx);
            }));
        }

        right_controls = right_controls.child(model_btn);
        if model_menu_open {
            let popover = self.render_model_menu_popover(&agent_id, &model_name, &palette, cx);
            right_controls = right_controls.child(deferred(popover).with_priority(20));
        }

        let (voice_is_quiet_idle, voice_unavailable) = {
            let vc = self.voice_controls.read(cx);
            let unavail = matches!(vc.state(), VoiceUiState::Unavailable(_));
            let quiet =
                (matches!(vc.state(), VoiceUiState::Idle) || unavail) && !vc.has_ready_transcript();
            (quiet, unavail)
        };

        if voice_is_quiet_idle {
            let mic_color = if voice_unavailable {
                palette.dim.opacity(0.45)
            } else {
                muted
            };
            let mut mic_btn = div()
                .id("composer-mic-toggle")
                .w(px(24.0))
                .h(px(24.0))
                .flex_shrink_0()
                .rounded(px(RADIUS_XS))
                .flex()
                .items_center()
                .justify_center()
                .child(icons::mic(mic_color));
            if !voice_unavailable {
                mic_btn = mic_btn
                    .cursor_pointer()
                    .hover(move |s| s.bg(palette.hover))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.voice_controls
                            .update(cx, |vc, cx| vc.toggle_microphone(cx));
                    }));
            }
            right_controls = right_controls.child(mic_btn);
        } else {
            right_controls = right_controls.child(self.voice_controls.clone());
        }

        let show_stop = !has_content && session_running;
        let enabled = has_content || show_stop;
        let (action_bg, action_fg) = if enabled {
            (Hsla::from(rgb(0xe6e8ec)), Hsla::from(rgb(0x141519)))
        } else if palette.dark {
            (Hsla::from(rgb(0xffffff)).opacity(0.06), palette.dim)
        } else {
            (palette.active_pill, palette.dim)
        };
        let send_or_stop_btn = div()
            .id("composer-send-btn")
            .debug_selector(|| "composer-action".into())
            .size(px(26.0))
            .flex_shrink_0()
            .rounded(px(6.0))
            .bg(action_bg)
            .flex()
            .items_center()
            .justify_center()
            .when(enabled, |button| {
                button
                    .cursor_pointer()
                    .hover(move |s| s.bg(action_bg.opacity(0.9)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if show_stop {
                            if let ComposerTarget::Existing {
                                machine_id,
                                session_id,
                            } = &this.picker.target
                            {
                                this.controller
                                    .stop_session(machine_id.clone(), session_id.clone());
                            }
                        } else {
                            this.submit(window, cx);
                        }
                    }))
            })
            .child(if show_stop {
                icons::stop(action_fg)
            } else {
                icons::send(action_fg)
            });

        right_controls = right_controls.child(send_or_stop_btn);

        let main_row = div()
            .w_full()
            .flex()
            .flex_row()
            .items_end()
            .gap(px(8.0))
            .child(attach_btn)
            .child(input_el)
            .child(right_controls);

        let drop_accent = palette.accent;
        let drop_tint = palette
            .accent
            .opacity(if palette.dark { 0.08 } else { 0.06 });
        let mut container = div()
            .id("composer-card")
            .w_full()
            .min_h(px(44.0))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(6.0))
            .rounded(px(10.0))
            .shadow_sm()
            .bg(bar_bg)
            .border_1()
            .border_color(bar_border)
            .drag_over::<ExternalPaths>(move |style, _, _, _| {
                style.border_color(drop_accent).bg(drop_tint)
            })
            .px(px(12.0))
            .py(px(7.0));

        if has_images {
            container = container.child(self.render_attachment_strip(&palette, muted, cx));
        }

        if let Some(notice) = self.attachment_notice.clone() {
            let notice_err = palette.err;
            let notice_hover = palette.hover;
            container = container.child(
                div()
                    .id("composer-attachment-notice")
                    .w_full()
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(notice_err.opacity(0.32))
                    .bg(notice_err.opacity(0.10))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(icons::alert(notice_err))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(sans_font())
                                    .text_size(px(12.0))
                                    .text_color(notice_err)
                                    .child(SharedString::from(notice)),
                            ),
                    )
                    .child(
                        div()
                            .id("composer-attachment-notice-dismiss")
                            .size(px(18.0))
                            .flex_shrink_0()
                            .rounded(px(RADIUS_XS))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(move |s| s.bg(notice_hover))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.attachment_notice = None;
                                cx.notify();
                            }))
                            .child(icons::render_glyph(icons::UiGlyph::Close, 11.0, notice_err)),
                    ),
            );
        }

        container = container.child(main_row);

        let hints_left_text = if self.show_more_hints {
            "⇧Tab mode   ⌘. stop   esc back   ⌘2 files   ⌘3 changes   ⌘4 artifacts"
        } else {
            "⇧Tab mode   ⌘. stop   esc back"
        };
        let hints_right_text = if self.show_more_hints {
            "Show less"
        } else {
            "Show more"
        };

        let hints_bar = div()
            .w_full()
            .h(px(22.0))
            .px(px(4.0))
            .pt(px(5.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(hint_color)
                    .child(hints_left_text),
            )
            .child(
                div()
                    .id("composer-hints-show-more")
                    .flex_shrink_0()
                    .cursor_pointer()
                    .font_family(mono_font())
                    .text_size(px(11.0))
                    .text_color(hint_color)
                    .hover(move |s| s.text_color(palette.muted))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_more_hints = !this.show_more_hints;
                        cx.notify();
                    }))
                    .child(hints_right_text),
            );

        let steer_queue = self
            .active_queued_messages()
            .map(|(mid, sid, msgs)| self.render_steer_queue_bar(mid, sid, &msgs, &palette, cx));

        let root_drop_accent = palette.accent;
        let root_drop_tint = palette.accent.opacity(0.04);
        div()
            .id("composer-root")
            .relative()
            .w_full()
            .rounded(px(10.0))
            .track_focus(&self.menu_focus)
            .capture_action(cx.listener(Self::handle_paste_action))
            .capture_key_down(cx.listener(Self::handle_key_down))
            .drag_over::<ExternalPaths>(move |style, _, _, _| {
                style.border_color(root_drop_accent).bg(root_drop_tint)
            })
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                if this.attach_external_paths(paths.paths(), cx) > 0 {
                    this.flush_pending_mentions(window, cx);
                    this.focus_input(window, cx);
                }
            }))
            .flex()
            .flex_col()
            .when_some(steer_queue, |root, queue| root.child(queue))
            .child(container)
            .child(hints_bar)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ComposerMenu, ComposerPickerState, ComposerTarget, available_models_for_agent,
        build_harness_rail, display_agent_name, efforts_for_agent, filter_picker_models,
        format_model_pill_label, keep_effort_for_agent, supports_fast_mode,
    };
    use beep_app::state::{MachineSummary, ModelChoice};
    use gpui_kit::{Keystroke, Modifiers};

    #[cfg(debug_assertions)]
    #[gpui_kit::test]
    fn select_model_from_existing_session_menu_and_stop(cx: &mut gpui_kit::TestAppContext) {
        use super::Composer;
        use beep_app::{AppController, AppPaths, NullSink, RowStatus};
        use gpui_kit::{
            AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
            Window, div, px,
        };
        use std::sync::Arc;

        struct TestView(Entity<Composer>);
        impl Render for TestView {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .justify_end()
                    .child(self.0.clone())
            }
        }

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let dir = tempfile::tempdir().expect("preview directory");
        let controller = AppController::start_offline_preview(
            AppPaths::new(dir.path().to_path_buf()).expect("paths"),
            Arc::new(NullSink),
            runtime.handle().clone(),
        )
        .expect("preview controller");
        let sessions = controller.sessions_arc();
        let row = sessions
            .iter()
            .find(|row| {
                row.status == RowStatus::Working
                    && row.model.as_deref() == Some("claude-sonnet-4-6")
            })
            .expect("working session");
        controller.select_session(row.machine_id.clone(), row.id.clone());
        let target = ComposerTarget::Existing {
            machine_id: row.machine_id.clone(),
            session_id: row.id.clone(),
        };
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply_beep_theme(true, cx);
        });
        let handle = controller.clone();
        let (root, cx) = cx.add_window_view(move |window, cx| {
            TestView(cx.new(|cx| Composer::new(handle, target, window, cx)))
        });
        let composer = root.update(cx, |view, _| view.0.clone());
        let trigger = cx.debug_bounds("model-picker").expect("model chip");
        cx.simulate_click(trigger.center(), Modifiers::default());
        let menu = cx
            .debug_bounds("composer-model-menu")
            .expect("two-column model picker");
        let rail = cx
            .debug_bounds("composer-harness-rail")
            .expect("harness rail");
        assert_eq!(menu.size.width, px(476.0));
        assert_eq!(rail.size.width, px(146.0));
        let current = cx.debug_bounds("claude-sonnet-4-6").expect("current model");
        let choice = cx.debug_bounds("claude-opus-4-6").expect("other model");
        let label = cx
            .debug_bounds("picker-label-Claude Opus 4.6")
            .expect("model text");
        assert!(label.size.width > px(0.0) && label.size.height > px(0.0));
        assert!(choice.contains(&label.center()));
        assert_eq!(choice.size.height, px(30.0));
        assert!(current.bottom() <= choice.top() && choice.bottom() < trigger.top());
        assert!(cx.debug_bounds("gpt-5.4").is_none());

        // Clicking Thinking effort pill updates session effort while keeping picker open.
        let high_pill = cx
            .debug_bounds("composer-effort-high")
            .expect("high effort pill");
        cx.simulate_click(high_pill.center(), Modifiers::default());
        assert_eq!(
            controller
                .session_effort(&row.machine_id, &row.id)
                .as_deref(),
            Some("high")
        );

        cx.simulate_click(choice.center(), Modifiers::default());
        assert_eq!(
            controller
                .open_session_arc()
                .expect("selected")
                .row
                .model
                .as_deref(),
            Some("claude-opus-4-6")
        );
        assert_eq!(
            composer.update(cx, |composer, _| composer.open_menu()),
            None
        );
        let trigger = cx.debug_bounds("model-picker").expect("model chip");
        cx.simulate_click(trigger.center(), Modifiers::default());
        cx.simulate_keystrokes("up enter");
        assert_eq!(
            controller.open_session_arc().expect("selected").row.model,
            row.model
        );
        let stop = cx.debug_bounds("composer-action").expect("stop button");
        cx.simulate_click(stop.center(), Modifiers::default());
        assert_eq!(
            controller.open_session_arc().expect("selected").row.status,
            RowStatus::Idle
        );

        composer.update(cx, |composer, cx| {
            composer.set_target(
                ComposerTarget::NewDraft {
                    project_id: None,
                    cwd: None,
                },
                cx,
            )
        });
        cx.run_until_parked();
        let machine = cx.debug_bounds("machine-picker").expect("machine chip");
        cx.simulate_click(machine.center(), Modifiers::default());
        let remote = cx.debug_bounds("gpu-box-preview").expect("remote machine");
        assert_eq!(remote.size.height, px(30.0));
        cx.simulate_click(remote.center(), Modifiers::default());
        assert_eq!(
            composer.update(cx, |composer, _| composer.resolved_machine_id()),
            "gpu-box-preview"
        );
    }

    #[cfg(debug_assertions)]
    #[gpui_kit::test]
    fn textarea_multiline_soft_wrap_shift_enter_draft_empty_and_rail_switch(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use super::Composer;
        use beep_app::{AppController, AppPaths, NullSink};
        use gpui_kit::{
            AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
            Window, div, px,
        };
        use std::sync::Arc;

        struct NarrowHost(Entity<Composer>);
        impl Render for NarrowHost {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .w(px(500.0))
                    .h(px(520.0))
                    .flex()
                    .flex_col()
                    .justify_end()
                    .child(self.0.clone())
            }
        }

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let dir = tempfile::tempdir().expect("tempdir");
        let controller = AppController::start_offline_preview(
            AppPaths::new(dir.path().join("app")).expect("paths"),
            Arc::new(NullSink),
            runtime.handle().clone(),
        )
        .expect("preview controller");

        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply_beep_theme(true, cx);
        });

        let handle = controller.clone();
        let (root, cx) = cx.add_window_view(move |window, cx| {
            NarrowHost(cx.new(|cx| {
                Composer::new(
                    handle,
                    ComposerTarget::NewDraft {
                        project_id: None,
                        cwd: None,
                    },
                    window,
                    cx,
                )
            }))
        });
        let composer = root.update(cx, |view, _| view.0.clone());

        // Initially draft is empty.
        composer.read_with(cx, |composer, cx| {
            assert!(composer.is_draft_empty(cx));
        });

        // Focus textarea and verify Shift+Enter inserts a real newline without submitting,
        // and long text auto-grows the composer card height cleanly.
        cx.update(|window, cx| {
            composer.update(cx, |composer, cx| {
                composer.focus_input(window, cx);
            });
        });
        cx.run_until_parked();
        let initial_card_h =
            cx.update(|_, cx| composer.read(cx).input.read(cx).input_bounds().size.height);

        cx.simulate_keystrokes("first shift-enter second");
        cx.run_until_parked();
        composer.read_with(cx, |composer, cx| {
            assert!(!composer.is_draft_empty(cx));
            assert_eq!(composer.input.read(cx).value().as_ref(), "first\nsecond");
        });

        cx.update(|window, cx| {
            composer.update(cx, |composer, cx| {
                composer.input.update(cx, |state, cx| {
                    state.set_value(
                        "Long soft-wrapping prompt line one that overflows the composer textarea width onto multiple wrapped visual rows without horizontal scrolling",
                        window,
                        cx,
                    );
                });
            });
        });
        cx.run_until_parked();
        let wrapped_h =
            cx.update(|_, cx| composer.read(cx).input.read(cx).input_bounds().size.height);
        assert!(
            wrapped_h > initial_card_h,
            "expected wrapped textarea height {wrapped_h:?} > single-line height {initial_card_h:?}"
        );

        // Open two-column model picker on NewDraft, switch harness rail to Codex, toggle Fast & High,
        // and submit with plain Enter!
        let trigger = cx.debug_bounds("model-picker").expect("model chip");
        cx.simulate_click(trigger.center(), Modifiers::default());
        let codex_rail = cx
            .debug_bounds("composer-rail-codex")
            .expect("codex harness rail button");
        cx.simulate_click(codex_rail.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("gpt-5.4").is_some());
        let fast_toggle = cx
            .debug_bounds("composer-fast-toggle")
            .expect("codex fast mode toggle");
        cx.simulate_click(fast_toggle.center(), Modifiers::default());
        let high_pill = cx
            .debug_bounds("composer-effort-high")
            .expect("codex high effort");
        cx.simulate_click(high_pill.center(), Modifiers::default());
        let gpt_row = cx.debug_bounds("gpt-5.4").expect("gpt-5.4 row");
        cx.simulate_click(gpt_row.center(), Modifiers::default());
        cx.run_until_parked();

        // Verify composer pill reflects selected Codex harness, High effort prefix, and Fast state.
        composer.read_with(cx, |composer, _| {
            let (agent, model_name, _) = composer.active_session_meta();
            let eff = composer.active_effort_for(&agent);
            assert_eq!(
                format_model_pill_label(&model_name, &agent, eff.as_deref()),
                "High GPT-5.4"
            );
            assert_eq!(composer.active_fast_for(&agent), Some(true));
        });

        let before_count = controller.sessions_arc().len();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        composer.read_with(cx, |composer, cx| {
            assert!(composer.is_draft_empty(cx));
        });
        assert_eq!(controller.sessions_arc().len(), before_count + 1);
    }

    #[test]
    fn efforts_for_agent_pill_prefix_formatting_and_model_search_filtering() {
        let claude_efforts: Vec<&str> = efforts_for_agent("claude")
            .iter()
            .map(|e| e.value)
            .collect();
        assert_eq!(
            claude_efforts,
            vec!["low", "medium", "high", "xhigh", "max"]
        );

        let agy_efforts: Vec<&str> = efforts_for_agent("antigravity")
            .iter()
            .map(|e| e.value)
            .collect();
        assert_eq!(agy_efforts, claude_efforts);

        let codex_efforts: Vec<&str> = efforts_for_agent("codex").iter().map(|e| e.value).collect();
        assert_eq!(
            codex_efforts,
            vec![
                "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"
            ]
        );

        let flsh_efforts: Vec<&str> = efforts_for_agent("flsh").iter().map(|e| e.value).collect();
        assert_eq!(flsh_efforts, vec!["off", "low", "medium", "high"]);
        assert!(efforts_for_agent("opencode").is_empty());

        assert!(supports_fast_mode("codex"));
        assert!(!supports_fast_mode("claude"));
        assert_eq!(
            keep_effort_for_agent("flsh", Some("high")).as_deref(),
            Some("high")
        );
        assert_eq!(keep_effort_for_agent("flsh", Some("max")), None);
        assert_eq!(keep_effort_for_agent("opencode", Some("high")), None);

        assert_eq!(
            format_model_pill_label("Gemini 4 Neon", "agy", Some("high")),
            "High Gemini 4 Neon"
        );
        assert_eq!(
            format_model_pill_label("Claude Opus 5.5", "claude", Some("medium")),
            "Medium Claude Opus 5.5"
        );
        assert_eq!(
            format_model_pill_label("GPT-5.4", "codex", Some("xhigh")),
            "Extra high GPT-5.4"
        );
        assert_eq!(
            format_model_pill_label("Claude Sonnet 4.6", "claude", None),
            "Claude Sonnet 4.6"
        );

        let catalog = vec![
            ModelChoice {
                agent: "claude".to_owned(),
                model_id: "claude-sonnet-4-6".to_owned(),
                label: "Claude Sonnet 4.6".to_owned(),
            },
            ModelChoice {
                agent: "claude".to_owned(),
                model_id: "claude-opus-5-5".to_owned(),
                label: "Claude Opus 5.5".to_owned(),
            },
            ModelChoice {
                agent: "codex".to_owned(),
                model_id: "gpt-5.4".to_owned(),
                label: "GPT-5.4".to_owned(),
            },
            ModelChoice {
                agent: "agy".to_owned(),
                model_id: "gemini-4-neon".to_owned(),
                label: "Gemini 4 Neon".to_owned(),
            },
        ];

        let default_claude = filter_picker_models(&catalog, "claude", "", true);
        assert_eq!(default_claude.len(), 2);

        // Hyphen/dot normalization matches "opus 5.5" against "claude-opus-5-5".
        let opus_query = filter_picker_models(&catalog, "claude", "opus 5.5", false);
        assert_eq!(opus_query.len(), 1);
        assert_eq!(opus_query[0].1.model_id, "claude-opus-5-5");

        // Existing-session search (`allow_cross_harness = false`) stays scoped to active harness.
        assert!(filter_picker_models(&catalog, "claude", "neon", false).is_empty());

        // NewDraft search (`allow_cross_harness = true`) finds models across harnesses.
        let cross_query = filter_picker_models(&catalog, "claude", "neon", true);
        assert_eq!(cross_query.len(), 1);
        assert_eq!(cross_query[0].1.agent, "agy");

        // Rail prioritizes installed harnesses and disables non-active ones on existing sessions.
        let rail_draft = build_harness_rail(&catalog, "claude", false);
        assert_eq!(rail_draft[0].agent, "claude");
        assert!(rail_draft[0].active);
        assert!(rail_draft.iter().all(|r| r.enabled));

        let rail_existing = build_harness_rail(&catalog, "claude", true);
        assert!(
            rail_existing
                .iter()
                .find(|r| r.agent == "claude")
                .expect("claude")
                .enabled
        );
        assert!(
            !rail_existing
                .iter()
                .find(|r| r.agent == "codex")
                .expect("codex")
                .enabled
        );
    }

    #[test]
    fn formats_agent_names_and_filters_models_with_fallback() {
        assert_eq!(display_agent_name("claude"), "Claude");
        assert_eq!(display_agent_name("codex"), "Codex");
        assert_eq!(display_agent_name("agy"), "Antigravity");
        assert_eq!(display_agent_name("flsh"), "flsh");

        let catalog = vec![
            ModelChoice {
                agent: "claude".to_owned(),
                model_id: "claude-sonnet-4-6".to_owned(),
                label: "Claude Sonnet 4.6".to_owned(),
            },
            ModelChoice {
                agent: "claude".to_owned(),
                model_id: "claude-opus-4-6".to_owned(),
                label: "Claude Opus 4.6".to_owned(),
            },
            ModelChoice {
                agent: "agy".to_owned(),
                model_id: "gemini-3.1-pro".to_owned(),
                label: "Gemini 3.1 Pro".to_owned(),
            },
        ];

        let claude_only = available_models_for_agent(&catalog, Some("claude"));
        assert_eq!(claude_only.len(), 2);
        assert_eq!(claude_only[0].0, 0);
        assert_eq!(claude_only[1].0, 1);

        let agy_alias = available_models_for_agent(&catalog, Some("antigravity"));
        assert_eq!(agy_alias.len(), 1);
        assert_eq!(agy_alias[0].0, 2);
        assert_eq!(agy_alias[0].1.model_id, "gemini-3.1-pro");

        let fallback_all = available_models_for_agent(&catalog, Some("pi"));
        assert_eq!(fallback_all.len(), 3);

        let unfiltered = available_models_for_agent(&catalog, None);
        assert_eq!(unfiltered.len(), 3);
    }

    #[test]
    fn composer_menu_opens_selects_model_and_machine_and_closes_on_escape() {
        let models = vec![
            ModelChoice {
                agent: "claude".to_owned(),
                model_id: "claude-sonnet-4-6".to_owned(),
                label: "Claude Sonnet 4.6".to_owned(),
            },
            ModelChoice {
                agent: "codex".to_owned(),
                model_id: "gpt-5.4".to_owned(),
                label: "GPT-5.4".to_owned(),
            },
            ModelChoice {
                agent: "agy".to_owned(),
                model_id: "gemini-3.1-pro".to_owned(),
                label: "Gemini 3.1 Pro".to_owned(),
            },
        ];
        let machines = vec![
            MachineSummary {
                id: "local-box".to_owned(),
                name: "local-box".to_owned(),
                online: true,
                is_local: true,
                running_sessions: 1,
                free_disk_bytes: None,
                total_disk_bytes: None,
                platform: None,
                color_index: 0,
            },
            MachineSummary {
                id: "gpu-box".to_owned(),
                name: "gpu-box".to_owned(),
                online: true,
                is_local: false,
                running_sessions: 0,
                free_disk_bytes: None,
                total_disk_bytes: None,
                platform: None,
                color_index: 1,
            },
        ];

        let mut picker = ComposerPickerState::new(
            ComposerTarget::NewDraft {
                project_id: None,
                cwd: None,
            },
            &machines,
        );
        assert_eq!(picker.open_menu, None);
        assert_eq!(picker.resolved_machine_id(&machines), "local-box");

        // Toggle Model menu open; modified Escape or non-Escape keys do not dismiss it,
        // while plain Escape closes it.
        assert_eq!(
            picker.toggle_menu(ComposerMenu::Model),
            Some(ComposerMenu::Model)
        );
        let cmd_esc = Keystroke {
            modifiers: Modifiers {
                platform: true,
                ..Modifiers::default()
            },
            key: "escape".to_owned(),
            key_char: None,
        };
        assert!(!picker.handle_keystroke(&cmd_esc));
        assert_eq!(picker.open_menu, Some(ComposerMenu::Model));

        let plain_enter = Keystroke {
            modifiers: Modifiers::default(),
            key: "enter".to_owned(),
            key_char: None,
        };
        assert!(!picker.handle_keystroke(&plain_enter));
        assert_eq!(picker.open_menu, Some(ComposerMenu::Model));

        let plain_esc = Keystroke {
            modifiers: Modifiers::default(),
            key: "escape".to_owned(),
            key_char: None,
        };
        assert!(picker.handle_keystroke(&plain_esc));
        assert_eq!(picker.open_menu, None);
        assert!(!picker.handle_keystroke(&plain_esc));

        // Re-open Model menu, select model index 2, and verify menu closes and selection updates.
        assert_eq!(
            picker.toggle_menu(ComposerMenu::Model),
            Some(ComposerMenu::Model)
        );
        assert!(picker.select_model(2, &models));
        assert_eq!(picker.open_menu, None);
        assert_eq!(picker.selected_model.as_ref(), Some(&models[2]));
        let (agent, model_id) = picker.resolved_agent_and_model(&models);
        assert_eq!(agent, "agy");
        assert_eq!(model_id.as_deref(), Some("gemini-3.1-pro"));

        // Switch to Machine menu, select gpu-box, and verify menu closes and machine updates.
        assert_eq!(
            picker.toggle_menu(ComposerMenu::Machine),
            Some(ComposerMenu::Machine)
        );
        assert!(picker.select_machine("gpu-box".to_owned(), &machines));
        assert_eq!(picker.open_menu, None);
        assert_eq!(picker.resolved_machine_id(&machines), "gpu-box");
        assert_eq!(
            picker.resolved_machine_label(&machines),
            ("gpu-box".to_owned(), true)
        );

        // Changing target closes the menu and clears the keyboard highlight.
        picker.toggle_menu(ComposerMenu::Model);
        assert!(picker.set_target(ComposerTarget::Existing {
            machine_id: "local-box".to_owned(),
            session_id: "sess-1".to_owned(),
        }));
        assert_eq!(picker.open_menu, None);
        assert_eq!(picker.highlighted_model, None);
    }

    fn make_test_image_bytes(format: image::ImageFormat) -> Vec<u8> {
        let img = image::RgbaImage::from_fn(2, 2, |x, y| {
            image::Rgba([(x * 100) as u8, (y * 100) as u8, 180, 255])
        });
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut out), format)
            .expect("encode test image");
        out
    }

    #[test]
    fn supported_image_extensions_path_mentions_and_tiff_to_png_conversion() {
        use super::{convert_image_bytes_to_png, format_path_mention, is_supported_image_ext};
        use std::path::Path;

        for ext in [
            "png", ".PNG", "jpg", "JPEG", "webp", "GIF", "bmp", "tiff", ".TIF",
        ] {
            assert!(
                is_supported_image_ext(ext),
                "expected {ext} to be supported"
            );
        }
        for ext in ["rs", "txt", "toml", "svg", "pdf", ""] {
            assert!(
                !is_supported_image_ext(ext),
                "expected {ext} to be unsupported"
            );
        }

        assert_eq!(
            format_path_mention(Path::new("src/main.rs"), None),
            "@src/main.rs"
        );
        assert_eq!(
            format_path_mention(Path::new("/srv/project/with spaces/file.rs"), None),
            "@\"/srv/project/with spaces/file.rs\""
        );
        assert_eq!(
            format_path_mention(
                Path::new("/srv/project/src/lib.rs"),
                Some(Path::new("/srv/project"))
            ),
            "@src/lib.rs"
        );
        assert_eq!(
            format_path_mention(
                Path::new("/srv/project/my folder/lib.rs"),
                Some(Path::new("/srv/project"))
            ),
            "@\"my folder/lib.rs\""
        );

        let tiff_bytes = make_test_image_bytes(image::ImageFormat::Tiff);
        let png_from_tiff = convert_image_bytes_to_png(&tiff_bytes, Some(image::ImageFormat::Tiff))
            .expect("tiff converts to png");
        assert!(png_from_tiff.starts_with(b"\x89PNG\r\n\x1a\n"));
        let decoded = image::load_from_memory_with_format(&png_from_tiff, image::ImageFormat::Png)
            .expect("valid png output");
        assert_eq!((decoded.width(), decoded.height()), (2, 2));

        let bmp_bytes = make_test_image_bytes(image::ImageFormat::Bmp);
        let png_from_bmp = convert_image_bytes_to_png(&bmp_bytes, Some(image::ImageFormat::Bmp))
            .expect("bmp converts to png");
        assert!(png_from_bmp.starts_with(b"\x89PNG\r\n\x1a\n"));
    }

    #[cfg(debug_assertions)]
    #[gpui_kit::test]
    fn attach_external_paths_clipboard_paste_image_only_submit_and_steer_queue(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use super::Composer;
        use beep_app::state::SendPromptRequest;
        use beep_app::{AppController, AppPaths, NullSink, RowStatus};
        use gpui_kit::{
            AppContext as _, ClipboardItem, Context, Entity, Image, ImageFormat, IntoElement,
            ParentElement as _, Render, Styled as _, Window, div,
        };
        use std::sync::Arc;

        struct TestView(Entity<Composer>);
        impl Render for TestView {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .justify_end()
                    .child(self.0.clone())
            }
        }

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let dir = tempfile::tempdir().expect("tempdir");
        let controller = AppController::start_offline_preview(
            AppPaths::new(dir.path().join("app")).expect("paths"),
            Arc::new(NullSink),
            runtime.handle().clone(),
        )
        .expect("preview controller");

        let files_dir = dir.path().join("with space");
        std::fs::create_dir_all(&files_dir).expect("create files dir");
        let png_path = files_dir.join("diagram.png");
        std::fs::write(&png_path, make_test_image_bytes(image::ImageFormat::Png))
            .expect("write png");
        let source_path = files_dir.join("helper.rs");
        std::fs::write(&source_path, "fn helper() {}\n").expect("write source");

        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply_beep_theme(true, cx);
        });

        let handle = controller.clone();
        let (root, cx) = cx.add_window_view(move |window, cx| {
            TestView(cx.new(|cx| {
                Composer::new(
                    handle,
                    ComposerTarget::NewDraft {
                        project_id: None,
                        cwd: None,
                    },
                    window,
                    cx,
                )
            }))
        });
        let composer = root.update(cx, |view, _| view.0.clone());

        // 1. attach_external_paths attaches PNG to pending_images and inserts @path for non-image.
        let attached = composer.update(cx, |composer, cx| {
            composer.attach_external_paths(&[png_path.clone(), source_path.clone()], cx)
        });
        cx.run_until_parked();
        assert_eq!(attached, 2);
        composer.read_with(cx, |composer, cx| {
            assert_eq!(composer.pending_image_count(), 1);
            assert_eq!(composer.pending_images()[0].attachment.name, "diagram.png");
            assert_eq!(composer.pending_images()[0].attachment.mime, "image/png");
            assert!(composer.pending_images()[0].preview.is_some());
            let input_val = composer.input.read(cx).value().to_string();
            let expected_mention = format!("@\"{}\"", source_path.to_string_lossy());
            assert!(
                input_val.contains(&expected_mention),
                "expected {input_val:?} to contain {expected_mention:?}"
            );
        });
        assert!(cx.debug_bounds("composer-attachments").is_some());

        // 2. Clipboard TIFF image paste converts to PNG and leaves plain-text paste untouched.
        let tiff_clip = Image::from_bytes(
            ImageFormat::Tiff,
            make_test_image_bytes(image::ImageFormat::Tiff),
        );
        cx.write_to_clipboard(ClipboardItem::new_image(&tiff_clip));
        let pasted_media = cx.update(|window, cx| {
            composer.update(cx, |composer, cx| {
                composer.try_paste_clipboard_media(window, cx)
            })
        });
        assert!(pasted_media);
        composer.read_with(cx, |composer, _| {
            assert_eq!(composer.pending_image_count(), 2);
            assert_eq!(composer.pending_images()[1].attachment.mime, "image/png");
            assert_eq!(
                composer.pending_images()[1].attachment.name,
                "pasted-image-2.png"
            );
        });

        cx.write_to_clipboard(ClipboardItem::new_string("plain text".to_owned()));
        let pasted_plain = cx.update(|window, cx| {
            composer.update(cx, |composer, cx| {
                composer.try_paste_clipboard_media(window, cx)
            })
        });
        assert!(!pasted_plain);

        // 3. Image-only submission works when text is empty and pending_images is non-empty.
        cx.update(|window, cx| {
            composer.update(cx, |composer, cx| {
                composer.clear_attachments(cx);
                composer
                    .input
                    .update(cx, |state, cx| state.clean(window, cx));
                composer.attach_external_paths(std::slice::from_ref(&png_path), cx);
            });
        });
        cx.run_until_parked();
        composer.read_with(cx, |composer, cx| {
            assert!(composer.input.read(cx).value().trim().is_empty());
            assert_eq!(composer.pending_image_count(), 1);
        });
        let send_btn = cx.debug_bounds("composer-action").expect("send button");
        cx.simulate_click(send_btn.center(), Modifiers::default());
        cx.run_until_parked();
        composer.read_with(cx, |composer, _| {
            assert_eq!(composer.pending_image_count(), 0);
        });
        let opened = controller.open_session_arc().expect("image-only session");
        assert!(
            opened
                .entries
                .iter()
                .any(|entry| entry.markdown.contains("diagram.png")),
            "expected image-only session transcript to reference diagram.png"
        );

        // 4. Steer queue bar renders queued steers above composer, supports Edit and x remove.
        let running = controller
            .sessions_arc()
            .iter()
            .find(|row| row.status == RowStatus::Working)
            .expect("working session")
            .clone();
        controller.select_session(running.machine_id.clone(), running.id.clone());
        controller.send_prompt(SendPromptRequest {
            machine_id: running.machine_id.clone(),
            session_id: running.id.clone(),
            text: "First steer step".to_owned(),
            images: Vec::new(),
        });
        controller.send_prompt(SendPromptRequest {
            machine_id: running.machine_id.clone(),
            session_id: running.id.clone(),
            text: "Second steer step".to_owned(),
            images: Vec::new(),
        });

        composer.update(cx, |composer, cx| {
            composer.set_target(
                ComposerTarget::Existing {
                    machine_id: running.machine_id.clone(),
                    session_id: running.id.clone(),
                },
                cx,
            );
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("composer-steer-queue").is_some());

        let edit_first = cx
            .debug_bounds("composer-steer-edit-0")
            .expect("edit first steer");
        cx.simulate_click(edit_first.center(), Modifiers::default());
        cx.run_until_parked();
        assert_eq!(
            controller.open_session_arc().expect("open").queued_messages,
            vec!["Second steer step".to_owned()]
        );
        cx.update(|window, cx| {
            let composer_ref = composer.read(cx);
            assert_eq!(
                composer_ref.input.read(cx).value().as_ref(),
                "First steer step"
            );
            assert!(composer_ref.is_input_focused(window, cx));
        });

        let remove_remaining = cx
            .debug_bounds("composer-steer-remove-0")
            .expect("remove remaining steer");
        cx.simulate_click(remove_remaining.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(
            controller
                .open_session_arc()
                .expect("open")
                .queued_messages
                .is_empty()
        );
        assert!(cx.debug_bounds("composer-steer-queue").is_none());
    }
}
