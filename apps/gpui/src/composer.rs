//! Prompt composer with multi-line soft-wrapping textarea and three-column model/thinking picker.

use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use beep_controller::state::{
    ImageAttachment, MachineSummary, ModelChoice, ModelNaming, ModelRules, SendPromptRequest,
    StartSessionRequest,
};
use beep_controller::{ControllerHandle, RowStatus, VoiceState, VoiceStatus};
use gpui_kit::base::animation::cubic_bezier;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{
    Input, InputEvent, InputState, MoveUp, Paste, Textarea, TextareaState,
};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, AnyWindowHandle, App, AppContext as _, BoxShadow,
    ClipboardEntry, ClipboardItem, Context, Div, Entity, EventEmitter, ExternalPaths, FocusHandle,
    Focusable as _, FontWeight, Hsla, Image, ImageFormat, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, Keystroke, ObjectFit, ParentElement as _, PathPromptOptions, Render,
    RenderImage, Rgba, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, Subscription, Window, deferred, div, img, point, px, rgb,
};
use image::{DynamicImage, Frame, RgbaImage, imageops};

use crate::icons::{self, HarnessKind, classify_harness};
use crate::status::still_animations_enabled;
use crate::theme::{
    BeepPalette, CTL_HEIGHT_PX, RADIUS_MD, RADIUS_SM, RADIUS_XS, Skin, chrome_font, sans_font,
};
use crate::voice_view::{VoiceControls, VoiceControlsEvent};
use beep_controller::UploadDestination;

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
    /// The + menu asked for the drawing page.
    Draw,
    /// The project of this id lets no harness run, so its Harnesses sheet comes first.
    Harnesses(String),
}

/// Maximum number of image attachments queued on a single composer prompt.
pub const MAX_ATTACHMENTS: usize = 8;

/// Maximum encoded byte size per attached image (`10 MiB`).
pub const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;

/// Upper bound on raw uncompressed clipboard/disk image bytes decoded for PNG conversion (`64 MiB`).
const MAX_RAW_DECODE_BYTES: u64 = 64 * 1024 * 1024;

/// Pop-in / fade-in animation duration matching Beep's `--dur-pop` (`140ms`).
const POP_ANIM_MS: u64 = 140;

/// Core harnesses shown in the left rail of `.agc-pick`, in exact `RAIL` order from `agentpick.ts`.
pub const RAIL_HARNESSES: &[&str] = &["claude", "codex", "agy", "pi", "flsh"];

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

/// Fallback message shown in the Thinking column when a harness has no thinking levels Beep can set
/// (1:1 with `effortNote` in `agentpick.ts`).
pub fn effort_note(name: &str) -> String {
    format!("{name} has no thinking setting Beep can pass.")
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
    RAIL_HARNESSES
        .iter()
        .position(|item| *item == canon)
        .unwrap_or(RAIL_HARNESSES.len())
}

const ALL_EFFORT_LEVELS: &[EffortLevel] = &[
    EffortLevel {
        value: "none",
        label: "None",
    },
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
    EffortLevel {
        value: "ultra",
        label: "Ultra",
    },
];

fn starts_effort_level(word: &str, level: &EffortLevel) -> bool {
    let lower = word.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    level.value.starts_with(&lower) || level.label.to_ascii_lowercase().starts_with(&lower)
}

fn is_any_effort_prefix(word: &str) -> bool {
    ALL_EFFORT_LEVELS
        .iter()
        .any(|level| starts_effort_level(word, level))
}

/// Parsed model-picker search query split into an optional offered harness filter and remaining
/// model/effort words (1:1 with `ModelSearch` in `agentpick.ts`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSearch {
    pub agent: Option<String>,
    pub words: String,
}

/// Splits `query` into the first word matching an `offered` harness name (if any) and the remaining
/// model/effort search words (1:1 with `modelSearch` in `agentpick.ts`).
pub fn model_search<S: AsRef<str>>(query: &str, offered: &[S]) -> ModelSearch {
    let mut agent: Option<String> = None;
    let mut words: Vec<&str> = Vec::new();

    for word in query.split_whitespace() {
        if agent.is_none()
            && let Some(found) = offered.iter().find(|item| {
                let slug = item.as_ref().trim();
                slug.eq_ignore_ascii_case(word)
                    || (word.eq_ignore_ascii_case("antigravity")
                        && slug.eq_ignore_ascii_case("agy"))
            })
        {
            agent = Some(canonical_agent_id(found.as_ref()));
        } else {
            words.push(word);
        }
    }

    ModelSearch {
        agent,
        words: words.join(" "),
    }
}

/// Returns the harnesses a picker query searches across: `[search.agent]` when explicitly named,
/// all `offered` harnesses in `RAIL` order when `search.words` names a model word (not only an
/// effort prefix) and `offered.len() > 1`, else `[picked]` (1:1 with `searchedHarnesses` in
/// `agentpick.ts`).
pub fn searched_harnesses<S: AsRef<str>>(
    search: &ModelSearch,
    picked: &str,
    offered: &[S],
) -> Vec<String> {
    if let Some(agent) = &search.agent {
        return vec![canonical_agent_id(agent)];
    }
    let names_model = search
        .words
        .split_whitespace()
        .any(|word| !is_any_effort_prefix(word));
    if names_model && offered.len() > 1 {
        let mut ordered: Vec<(usize, usize, String)> = offered
            .iter()
            .enumerate()
            .map(|(idx, item)| {
                let canon = canonical_agent_id(item.as_ref());
                (rail_rank(&canon), idx, canon)
            })
            .collect();
        ordered.sort_by_key(|(rank, idx, _)| (*rank, *idx));
        let mut out = Vec::with_capacity(ordered.len());
        for (_, _, canon) in ordered {
            if !out.contains(&canon) {
                out.push(canon);
            }
        }
        out
    } else {
        vec![canonical_agent_id(picked)]
    }
}

/// One row rendered in the middle model column of `.agc-pick` (1:1 with `PickRow` in `agentpick.ts`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickRow {
    /// Model ID sent to session start/configure; empty (`""`) for the `Default` row.
    pub value: String,
    /// Display label (`"Default"`, `"Claude Opus 5.5"`, or `"Claude Opus 5.5 · High"`).
    pub label: String,
    /// Base display label without any `" · {Effort}"` suffix.
    pub base_label: String,
    /// Right-aligned muted note: resolved default model name on `Default`, or `provider` / `id`
    /// ONLY when disambiguating provider or `twins` sharing the same display name and provider.
    pub note: String,
    /// Canonical harness slug this row belongs to.
    pub agent: String,
    /// Thinking effort parsed from the search query, if any.
    pub effort: Option<String>,
}

impl PickRow {
    pub fn row_key(&self) -> String {
        format!(
            "{}/{}/{}",
            self.agent,
            self.value,
            self.effort.as_deref().unwrap_or("")
        )
    }
}

/// Extracts a provider prefix from `model_id` when structured as `provider:model` (flsh) or
/// `provider/model` (pi, OpenCode). Returns `None` for bare model slugs such as `claude-opus-5-5`.
pub fn inferred_model_provider<'a>(agent: &str, model_id: &'a str) -> Option<&'a str> {
    let id = model_id.trim();
    let colon = id.find(':');
    let slash = id.find('/');
    match (colon, slash) {
        (Some(c), Some(s)) if c < s => {
            let (prov, rest) = id.split_at(c);
            (!prov.is_empty() && rest.len() > 1).then_some(prov)
        }
        (_, Some(s)) => {
            let (prov, rest) = id.split_at(s);
            (!prov.is_empty() && rest.len() > 1).then_some(prov)
        }
        (Some(c), None) if classify_harness(agent) == HarnessKind::Flsh => {
            let (prov, rest) = id.split_at(c);
            (!prov.is_empty() && rest.len() > 1).then_some(prov)
        }
        _ => None,
    }
}

fn is_default_model_choice(choice: &ModelChoice) -> bool {
    if choice.model_id.trim().eq_ignore_ascii_case("default") {
        return true;
    }
    let lbl = choice.label.trim();
    if lbl.len() >= 7 && lbl[..7].eq_ignore_ascii_case("default") {
        return lbl.len() == 7
            || !lbl[7..]
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    }
    false
}

fn choice_display_name(choice: &ModelChoice) -> &str {
    let lbl = choice.label.trim();
    if lbl.is_empty() {
        choice.model_id.trim()
    } else {
        lbl
    }
}

/// What the `Default` row of `agent` says it runs, such as `"Gemini 4 Neon"`, or `"its own"` when
/// the agent does not say.
pub fn default_row_note_for_agent(agent: &str, rules: &HashMap<String, ModelRules>) -> String {
    default_model_of(agent, rules)
        .unwrap_or("its own")
        .to_owned()
}

fn default_model_of<'a>(agent: &str, rules: &'a HashMap<String, ModelRules>) -> Option<&'a str> {
    rules_of(rules, agent)?.default.as_deref()
}

/// Builds the filtered model rows (`Default` + non-default models with `twins` disambiguation) and
/// empty/loading status note for a single `agent` (1:1 with `modelRows` in `agentpick.ts`).
pub fn model_rows_for_agent(
    agent: &str,
    models: &[ModelChoice],
    rules: &HashMap<String, ModelRules>,
    query: &str,
) -> (Vec<PickRow>, String) {
    let canon = canonical_agent_id(agent);
    let normalized = normalize_model_search_text(query.trim());
    let words: Vec<&str> = normalized.split_whitespace().collect();
    let fits = |row: &PickRow| -> bool {
        if words.is_empty() {
            return true;
        }
        let haystack =
            normalize_model_search_text(&format!("{} {} {}", row.label, row.value, row.note));
        words.iter().all(|w| haystack.contains(w))
    };

    let agent_choices: Vec<&ModelChoice> =
        models.iter().filter(|m| matches_agent(m, &canon)).collect();
    let resolves = default_row_note_for_agent(&canon, rules);
    let first = PickRow {
        value: String::new(),
        label: "Default".to_owned(),
        base_label: "Default".to_owned(),
        note: resolves,
        agent: canon.clone(),
        effort: None,
    };

    if agent_choices.is_empty() {
        let rows = if fits(&first) {
            vec![first]
        } else {
            Vec::new()
        };
        let note = if rows.is_empty() {
            "No model matches.".to_owned()
        } else {
            "Asking the machine which models it has\u{2026}".to_owned()
        };
        return (rows, note);
    }

    let non_defaults: Vec<&ModelChoice> = agent_choices
        .into_iter()
        .filter(|m| !is_default_model_choice(m))
        .collect();

    let mut all_rows = Vec::with_capacity(1 + non_defaults.len());
    if fits(&first) {
        all_rows.push(first);
    }

    for choice in &non_defaults {
        let display = choice_display_name(choice);
        let provider = inferred_model_provider(&canon, &choice.model_id);
        let has_twin = non_defaults.iter().any(|other| {
            !std::ptr::eq(*other, *choice)
                && choice_display_name(other) == display
                && inferred_model_provider(&canon, &other.model_id) == provider
        });
        let id_trimmed = choice.model_id.trim();
        let disambig_id =
            (!display.is_empty() && display != id_trimmed && has_twin).then_some(id_trimmed);
        let note = match (provider, disambig_id) {
            (Some(prov), Some(id)) => format!("{prov} \u{00b7} {id}"),
            (Some(prov), None) => prov.to_owned(),
            (None, Some(id)) => id.to_owned(),
            (None, None) => String::new(),
        };
        let row = PickRow {
            value: choice.model_id.clone(),
            label: display.to_owned(),
            base_label: display.to_owned(),
            note,
            agent: canon.clone(),
            effort: None,
        };
        if fits(&row) {
            all_rows.push(row);
        }
    }

    let note = if all_rows.is_empty() {
        "No model matches.".to_owned()
    } else {
        String::new()
    };
    (all_rows, note)
}

fn search_readings(words_text: &str, levels: &[EffortLevel]) -> Vec<(Option<EffortLevel>, String)> {
    let all_words: Vec<&str> = words_text.split_whitespace().collect();
    let mut out = Vec::with_capacity(1 + levels.len());
    out.push((None, words_text.trim().to_owned()));
    if all_words.is_empty() {
        return out;
    }
    for level in levels {
        let rest: Vec<&str> = all_words
            .iter()
            .copied()
            .filter(|w| !starts_effort_level(w, level))
            .collect();
        if rest.len() < all_words.len() {
            out.push((Some(*level), rest.join(" ")));
        }
    }
    out
}

const NOT_LISTED: &str = "not listed";

fn rules_of<'a>(rules: &'a HashMap<String, ModelRules>, agent: &str) -> Option<&'a ModelRules> {
    let canon = canonical_agent_id(agent);
    rules
        .iter()
        .find(|(of, _)| canonical_agent_id(of) == canon)
        .map(|(_, rules)| rules)
}

fn naming_of(rules: &HashMap<String, ModelRules>, agent: &str) -> Option<ModelNaming> {
    rules_of(rules, agent).map(|rules| rules.naming)
}

/// Whether a start can take `name` as a model: one word, short, no control characters.
fn startable(name: &str) -> bool {
    name.len() <= 200 && !name.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// [`model_rows_for_agent`], with what the agent takes besides its list: with `typed`, the
/// query is offered as a row when nothing else fits.
fn named_rows(
    agent: &str,
    models: &[ModelChoice],
    rules: &HashMap<String, ModelRules>,
    query: &str,
    typed: bool,
) -> (Vec<PickRow>, String) {
    let q = query.trim();
    let typed_row = |label: String, note: &str| PickRow {
        value: q.to_owned(),
        base_label: label.clone(),
        label,
        note: note.to_owned(),
        agent: canonical_agent_id(agent),
        effort: None,
    };
    let default_only = || {
        let mut rows = model_rows_for_agent(agent, models, rules, "").0;
        rows.truncate(1);
        rows
    };
    let naming = naming_of(rules, agent);

    match naming {
        Some(ModelNaming::Fixed) => (default_only(), "It runs its own model here.".to_owned()),
        Some(ModelNaming::Named) => {
            let mut rows = default_only();
            if q.is_empty() {
                return (rows, "Type a model name to use it.".to_owned());
            }
            rows.push(typed_row(q.to_owned(), "use this name"));
            (rows, String::new())
        }
        _ => {
            let (mut rows, note) = model_rows_for_agent(agent, models, rules, q);
            let others = naming == Some(ModelNaming::Listed { others: true });
            if typed && others && rows.is_empty() && !q.is_empty() && startable(q) {
                rows.push(typed_row(format!("Use {q}"), NOT_LISTED));
                return (rows, String::new());
            }
            (rows, note)
        }
    }
}

/// Evaluates a picker query across `offered` harnesses (or `active_agent` when
/// `allow_cross_harness == false`), parsing inline harness and effort words and sorting explicit
/// model matches ahead of query-matched `Default` rows (1:1 with `searchRows` in `agentpick.ts`).
pub fn search_picker_rows<S: AsRef<str>>(
    models: &[ModelChoice],
    rules: &HashMap<String, ModelRules>,
    active_agent: &str,
    query: &str,
    offered: &[S],
    allow_cross_harness: bool,
) -> (Vec<PickRow>, String) {
    let active_canon = canonical_agent_id(active_agent);
    let effective_offered: Vec<String> = if allow_cross_harness && !offered.is_empty() {
        offered
            .iter()
            .map(|a| canonical_agent_id(a.as_ref()))
            .collect()
    } else {
        vec![active_canon.clone()]
    };
    let parsed = model_search(query, &effective_offered);
    let harnesses = if allow_cross_harness {
        searched_harnesses(&parsed, &active_canon, &effective_offered)
    } else {
        vec![active_canon.clone()]
    };
    let named = harnesses.len() == 1 || parsed.agent.is_some();

    let mut primary = Vec::new();
    let mut trailing_defaults = Vec::new();
    let mut unlisted = Vec::new();

    for agent in &harnesses {
        let has_listed = models.iter().any(|m| matches_agent(m, agent))
            && naming_of(rules, agent) != Some(ModelNaming::Named);
        if !named && !has_listed {
            continue;
        }
        let readings = search_readings(&parsed.words, efforts_for_agent(agent));
        for (effort_opt, rest) in readings {
            // A level word typed alone is a level, not a model name.
            let takes_typed = named
                && !efforts_for_agent(agent)
                    .iter()
                    .any(|level| starts_effort_level(&rest, level));
            let (rows, _) = named_rows(agent, models, rules, &rest, takes_typed);
            let typed = !rest.trim().is_empty();
            for mut row in rows {
                if let Some(level) = effort_opt {
                    row.label = format!("{} \u{00b7} {}", row.base_label, level.label);
                    row.effort = Some(level.value.to_owned());
                }
                let key = row.row_key();
                let duplicate = primary
                    .iter()
                    .any(|existing: &PickRow| existing.row_key() == key)
                    || trailing_defaults
                        .iter()
                        .any(|existing: &PickRow| existing.row_key() == key);
                if duplicate {
                    continue;
                }
                if row.note == NOT_LISTED {
                    unlisted.push(row);
                } else if !row.value.is_empty() || !typed {
                    primary.push(row);
                } else {
                    trailing_defaults.push(row);
                }
            }
        }
    }

    primary.extend(trailing_defaults);
    primary.extend(unlisted);

    let note = if named {
        let first_agent = harnesses
            .first()
            .map(String::as_str)
            .unwrap_or(&active_canon);
        let check_query = if primary.iter().any(|r| !r.value.is_empty()) {
            ""
        } else {
            parsed.words.as_str()
        };
        named_rows(first_agent, models, rules, check_query, true).1
    } else if primary.is_empty() {
        "No model matches.".to_owned()
    } else {
        String::new()
    };

    (primary, note)
}

/// One row in the left column harness rail of `.agc-pick`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessRailItem {
    pub agent: String,
    pub label: String,
    pub installed: bool,
    pub active: bool,
    pub enabled: bool,
}

/// Whether a project that allows `allowed` lets `agent` run; `None` allows every harness.
fn lets_run(allowed: Option<&[String]>, agent: &str) -> bool {
    allowed.is_none_or(|allowed| {
        let agent = canonical_agent_id(agent);
        allowed.iter().any(|one| canonical_agent_id(one) == agent)
    })
}

/// Builds the left-column harness rail items matching `railOf` in `agentpick.ts`:
/// `RAIL = ["claude", "codex", "agy", "pi", "flsh"]` in exact order, followed by extra harnesses
/// present in `models` or `active_agent` (`opencode`, `hermes`, etc.).
pub fn build_harness_rail(
    models: &[ModelChoice],
    active_agent: &str,
    is_existing_session: bool,
    allowed: Option<&[String]>,
) -> Vec<HarnessRailItem> {
    let active_canon = canonical_agent_id(active_agent);
    let mut candidate_agents: Vec<String> = RAIL_HARNESSES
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

    candidate_agents
        .into_iter()
        .filter(|agent| (is_existing_session && *agent == active_canon) || lets_run(allowed, agent))
        .map(|agent| {
            let active = agent == active_canon;
            let installed =
                models.iter().any(|m| matches_agent(m, &agent)) || (is_existing_session && active);
            let enabled = if is_existing_session { active } else { true };
            HarnessRailItem {
                label: display_agent_name(&agent),
                agent,
                installed,
                active,
                enabled,
            }
        })
        .collect()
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
    attached_at: Instant,
    reveal_frames: Vec<Arc<RenderImage>>,
}

const REVEAL_W: u32 = 158;
const REVEAL_H: u32 = 100;
const LAND_DURATION: Duration = Duration::from_millis(1400);
const REVEAL_STEPS: usize = 18;
const BAYER: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];

impl PendingImage {
    fn new(id: u64, attachment: ImageAttachment, format: ImageFormat, cx: &App) -> Self {
        let palette = BeepPalette::current(cx);
        let reveal_frames = image::load_from_memory(&attachment.data)
            .ok()
            .filter(|decoded| decoded.width() != 0 && decoded.height() != 0)
            .map(|decoded| {
                let source = cover_crop_reveal(&decoded);
                let paper = reveal_rgb(palette.bg_elevated);
                let ink = reveal_rgb(palette.fg);
                let start = if still_animations_enabled() || cx.reduce_motion() {
                    REVEAL_STEPS
                } else {
                    0
                };
                (start..=REVEAL_STEPS)
                    .map(|step| {
                        render_bayer_reveal_frame(
                            &source,
                            step as f64 / REVEAL_STEPS as f64,
                            paper,
                            ink,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let preview = Some(Arc::new(Image::from_bytes(format, attachment.data.clone())));

        Self {
            id,
            attachment,
            preview,
            attached_at: Instant::now(),
            reveal_frames,
        }
    }
}

fn reveal_rgb(color: Hsla) -> [u8; 3] {
    let Rgba { r, g, b, .. } = Rgba::from(color);
    [r, g, b].map(|channel| (channel * 255.0).round() as u8)
}

fn cover_crop_reveal(source: &DynamicImage) -> RgbaImage {
    let width = source.width();
    let height = source.height();
    let scale =
        (f64::from(REVEAL_W) / f64::from(width)).max(f64::from(REVEAL_H) / f64::from(height));
    let crop_w = ((f64::from(REVEAL_W) / scale).round() as u32).max(1);
    let crop_h = ((f64::from(REVEAL_H) / scale).round() as u32).max(1);
    source
        .crop_imm((width - crop_w) / 2, (height - crop_h) / 2, crop_w, crop_h)
        .resize_exact(REVEAL_W, REVEAL_H, imageops::FilterType::Triangle)
        .into_rgba8()
}

/// Renders one Bayer reveal frame from the cover-cropped RGBA source.
pub fn render_bayer_reveal_frame(
    source: &RgbaImage,
    progress: f64,
    paper: [u8; 3],
    ink: [u8; 3],
) -> Arc<RenderImage> {
    let p = progress.clamp(0.0, 1.0);
    let (width, height) = source.dimensions();
    let mut frame = if p >= 1.0 || source.is_empty() {
        source.clone()
    } else {
        let cell = (16.0 * (1.0 - p).powf(1.5)).round().max(2.0) as u32;
        let w = width.div_ceil(cell);
        let h = height.div_ceil(cell);
        let mut small = imageops::resize(source, w, h, imageops::FilterType::Triangle);
        let color = ((p - 0.45) / 0.4).clamp(0.0, 1.0);
        let levels = if p < 0.3 {
            1.0
        } else if p < 0.6 {
            4.0
        } else {
            32.0
        };
        let front = f64::from(h) * (p * 1.2).min(1.0);

        for (x, y, pixel) in small.enumerate_pixels_mut() {
            let edge = f64::from(BAYER[(x & 15) as usize]) / 4.0;
            if f64::from(y) > front + edge {
                *pixel = image::Rgba([paper[0], paper[1], paper[2], 255]);
                continue;
            }

            let threshold = (f64::from(BAYER[((y & 3) * 4 + (x & 3)) as usize]) + 0.5) / 16.0;
            let [r, g, b, alpha] = pixel.0.map(f64::from);
            let luma = (0.299 * r + 0.587 * g + 0.114 * b) / 255.0;
            let quantized = ((luma * levels + threshold).floor() / levels).min(1.0);
            for (channel, (&paper, &ink)) in pixel.0[..3].iter_mut().zip(paper.iter().zip(&ink)) {
                let (paper, ink) = (f64::from(paper), f64::from(ink));
                let dot = paper + (ink - paper) * quantized;
                let mixed = (dot + (f64::from(*channel) - dot) * color).round_ties_even();
                *channel = (paper + (mixed - paper) * (alpha / 255.0)).round() as u8;
            }
            pixel.0[3] = 255;
        }

        RgbaImage::from_fn(width, height, |x, y| *small.get_pixel(x / cell, y / cell))
    };

    for pixel in frame.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Arc::new(RenderImage::new([Frame::new(frame)]))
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

struct MentionCandidate {
    category: &'static str,
    label: String,
    detail: String,
    insert_text: String,
}

/// Detects a trailing `@query` token at the end of the draft (preceded by start-of-text or
/// whitespace, with no whitespace inside `query`). Returns `(at_byte_index, query)`.
fn detect_at_mention(text: &str) -> Option<(usize, &str)> {
    let at = text.rfind('@')?;
    if at > 0 {
        let prev = text[..at].chars().next_back()?;
        if !prev.is_whitespace() {
            return None;
        }
    }
    let query = &text[at + 1..];
    if query.chars().any(char::is_whitespace) {
        return None;
    }
    Some((at, query))
}

pub(crate) fn convert_image_bytes_to_png(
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

pub(crate) fn png_file_name(original_name: &str) -> String {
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
    /// The harnesses the draft's project lets run; `None` is every one.
    allowed: Option<Vec<String>>,
    highlighted_row_key: Option<String>,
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
            allowed: None,
            highlighted_row_key: None,
            selected_machine_id: default_machine,
            open_menu: None,
        }
    }

    fn toggle_menu(&mut self, menu: ComposerMenu) -> Option<ComposerMenu> {
        self.highlighted_row_key = None;
        if self.open_menu == Some(menu) {
            self.open_menu = None;
        } else {
            self.open_menu = Some(menu);
        }
        self.open_menu
    }

    fn close_menu(&mut self) -> bool {
        self.highlighted_row_key = None;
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

    fn select_default_for_agent(&mut self, agent: &str) {
        self.close_menu();
        if matches!(self.target, ComposerTarget::NewDraft { .. }) {
            self.draft_agent = Some(canonical_agent_id(agent));
            self.selected_model = None;
        }
    }

    fn select_draft_agent(&mut self, agent: &str, _models: &[ModelChoice]) -> bool {
        if !matches!(self.target, ComposerTarget::NewDraft { .. }) {
            return false;
        }
        let canon = canonical_agent_id(agent);
        self.highlighted_row_key = None;
        self.draft_agent = Some(canon);
        self.selected_model = None;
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
        let runs = |agent: &str| lets_run(self.allowed.as_deref(), agent);
        if let Some(agent) = self
            .draft_agent
            .as_deref()
            .filter(|agent| !agent.is_empty() && runs(agent))
        {
            return agent.to_owned();
        }

        self.selected_model
            .iter()
            .chain(models)
            .map(|model| &model.agent)
            .chain(self.allowed.iter().flatten())
            .find(|agent| runs(agent))
            .map_or_else(|| "claude".to_owned(), |agent| canonical_agent_id(agent))
    }

    /// The agent and model a new conversation starts with. Without a pick the agent runs its default.
    fn resolved_agent_and_model(&self, models: &[ModelChoice]) -> (String, Option<String>) {
        match &self.selected_model {
            Some(choice) if lets_run(self.allowed.as_deref(), &choice.agent) => {
                (choice.agent.clone(), Some(choice.model_id.clone()))
            }
            _ => (self.active_draft_agent(models), None),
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

    /// The machine a new conversation starts on, unless it is this computer.
    fn machine_elsewhere(&self, machines: &[MachineSummary]) -> Option<String> {
        let selected = self.resolved_machine_id(machines);
        machines
            .iter()
            .find(|machine| machine.id == selected && !machine.is_local)
            .map(|machine| machine.name.clone())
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

use anyhow::{Context as _, bail};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use uuid::Uuid;

#[derive(Clone, Deserialize, Serialize)]
struct Attachment {
    name: String,
    mime: String,
    size: u64,
    data: String,
}

#[derive(Clone, Default, Deserialize, Serialize)]
struct Message {
    text: String,
    images: Vec<Attachment>,
    files: Vec<Attachment>,
    paths: Vec<String>,
}

#[derive(Deserialize, Serialize)]
struct Entry {
    id: String,
    text: String,
    images: Vec<String>,
    files: Vec<String>,
}

fn open_stash(path: &Path) -> anyhow::Result<Connection> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?;
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::ZERO)?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS stash (id TEXT PRIMARY KEY, project TEXT NOT NULL, body TEXT NOT NULL, summary TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS stash_project ON stash(project);")?;
    Ok(db)
}

fn put_stash(db: &Connection, project: &str, message: &Message) -> anyhow::Result<String> {
    if project.is_empty() {
        bail!("Choose a project before stashing a message");
    }

    if message.text.trim().is_empty()
        && message.images.is_empty()
        && message.files.is_empty()
        && message.paths.is_empty()
    {
        bail!("There is no message to stash");
    }

    let id = Uuid::new_v4().to_string();
    let summary = Entry {
        id: id.clone(),
        text: message.text.chars().take(1024).collect(),
        images: message
            .images
            .iter()
            .map(|file| file.name.clone())
            .collect(),
        files: message
            .files
            .iter()
            .map(|file| file.name.clone())
            .chain(message.paths.iter().cloned())
            .collect(),
    };
    db.execute(
        "INSERT INTO stash (id, project, body, summary) VALUES (?1, ?2, ?3, ?4)",
        params![
            id,
            project,
            serde_json::to_string(message)?,
            serde_json::to_string(&summary)?
        ],
    )?;
    Ok(id)
}

fn swap_stash(
    path: &Path,
    project: &str,
    pop: bool,
    selected: Option<&str>,
    current: Option<&Message>,
) -> anyhow::Result<(String, Vec<ImageAttachment>)> {
    let mut db = open_stash(path)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut text = String::new();
    let mut images = Vec::new();
    if pop {
        let (id, body): (String, String) = tx
            .query_row(
                "SELECT id,body FROM stash WHERE project=?1 AND (?2 IS NULL OR id=?2) ORDER BY rowid DESC LIMIT 1",
                params![project,selected],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .context("Project stash is empty.")?;
        let stored: Message = serde_json::from_str(&body)?;
        if !stored.files.is_empty() || stored.images.len() > MAX_ATTACHMENTS {
            bail!("This draft has unsupported attachments. It remains in the stash.")
        }
        text = stored.text;
        for path in stored.paths {
            text.push_str(&format!(" @{path}"));
        }
        for image in stored.images {
            let data = STANDARD.decode(&image.data)?;
            if data.len() as u64 != image.size {
                bail!("Incomplete stashed image")
            }
            images.push(ImageAttachment {
                name: image.name,
                mime: image.mime,
                data,
            });
        }
        tx.execute(
            "DELETE FROM stash WHERE id=?1 AND project=?2",
            params![id, project],
        )?;
    }
    if let Some(message) = current {
        put_stash(&tx, project, message)?;
    }
    tx.commit()?;
    Ok((text, images))
}

fn expand_pastes(text: &str, pastes: &[(String, String)]) -> String {
    let mut rest = text;
    let mut out = String::new();
    while let Some((pos, marker, value)) = pastes
        .iter()
        .filter_map(|(marker, value)| rest.find(marker).map(|pos| (pos, marker, value)))
        .min_by_key(|item| item.0)
    {
        out.push_str(&rest[..pos]);
        out.push_str(value);
        rest = &rest[pos + marker.len()..];
    }
    out.push_str(rest);
    out
}

struct PendingFile {
    name: String,
    percent: u64,
    _task: gpui_kit::Task<()>,
}

/// Compact bottom prompt composer entity.
pub struct Composer {
    controller: ControllerHandle,
    window_handle: AnyWindowHandle,
    input: Entity<TextareaState>,
    search_input: Entity<InputState>,
    search_placeholder: SharedString,
    placeholder: SharedString,
    voice_controls: Entity<VoiceControls>,
    picker: ComposerPickerState,
    selected_effort: Option<String>,
    selected_fast: Option<bool>,
    menu_focus: FocusHandle,
    menu_scroll: ScrollHandle,
    model_scroll: ScrollHandle,

    pastes: Vec<(String, String)>,
    pending_images: Vec<PendingImage>,
    upload_choices: Vec<PathBuf>,
    queued_send: Option<(String, Vec<u64>)>,
    uploads: HashMap<u64, PendingFile>,
    next_attachment_id: u64,
    pending_mentions: Vec<String>,
    mention_dismissed_at: Option<usize>,
    mention_selected: usize,
    stash_panel: Option<Vec<Entry>>,
    just_stashed: bool,
    attachment_notice: Option<String>,
    prewarmed: bool,
    /// A new conversation's field starts one line high.
    compact: bool,
    /// Arrow Up took a queued message and has not been let go.
    up_held: bool,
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
                        if this.apply_active_mention(window, cx) {
                            return;
                        }
                        this.submit(window, cx);
                    }
                }
                InputEvent::Focus | InputEvent::Blur => cx.notify(),
            },
        );

        let initial_search_placeholder = SharedString::from("Search models\u{2026}");
        let search_placeholder_for_input = initial_search_placeholder.clone();
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(search_placeholder_for_input));
        let search_sub = cx.subscribe_in(
            &search_input,
            window,
            |this, _state, event: &InputEvent, _window, cx| match event {
                InputEvent::Change => {
                    this.picker.highlighted_row_key = None;
                    this.model_scroll.set_offset(point(px(0.0), px(0.0)));
                    cx.notify();
                }
                InputEvent::Focus | InputEvent::Blur => cx.notify(),
                InputEvent::PressEnter { .. } => {}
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
                VoiceControlsEvent::StopListening => {
                    if this.controller.voice_state().status == VoiceStatus::Listening {
                        this.controller.toggle_dictation();
                    }
                }
                VoiceControlsEvent::Cancel => {
                    if matches!(
                        this.controller.voice_state().status,
                        VoiceStatus::Listening
                            | VoiceStatus::Transcribing
                            | VoiceStatus::Unavailable(_)
                    ) {
                        this.controller.cancel_voice_dictation();
                    }
                }
                VoiceControlsEvent::InsertTranscript(text) => {
                    this.insert_dictated_text(text, window, cx);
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
            search_placeholder: initial_search_placeholder,
            placeholder: initial_placeholder,
            voice_controls,
            picker,
            selected_effort: None,
            selected_fast: None,
            menu_focus: cx.focus_handle(),
            menu_scroll: ScrollHandle::new(),
            model_scroll: ScrollHandle::new(),

            pastes: Vec::new(),
            pending_images: Vec::new(),
            uploads: HashMap::new(),
            upload_choices: Vec::new(),
            queued_send: None,
            next_attachment_id: 1,
            pending_mentions: Vec::new(),
            mention_dismissed_at: None,
            mention_selected: 0,
            stash_panel: None,
            just_stashed: false,
            attachment_notice: None,
            prewarmed: false,
            compact: false,
            up_held: false,
            _subscriptions: vec![sub, search_sub, voice_sub],
        }
    }

    /// Returns whichever composer dropdown popover is currently open.
    pub fn open_menu(&self) -> Option<ComposerMenu> {
        self.picker.open_menu
    }

    /// Returns `true` when the 3-column model & thinking picker popover is open.
    pub fn is_model_menu_open(&self) -> bool {
        self.picker.open_menu == Some(ComposerMenu::Model)
    }

    /// Opens or closes `menu`, auto-focusing model search when the model picker opens.
    pub fn toggle_menu(&mut self, menu: ComposerMenu, window: &mut Window, cx: &mut Context<Self>) {
        if menu == ComposerMenu::Model && self.asks_for_harnesses(cx) {
            return;
        }
        if self.picker.toggle_menu(menu).is_some() {
            self.menu_scroll = ScrollHandle::new();
            self.model_scroll = ScrollHandle::new();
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

    /// Toggles the elevated three-column model picker above the composer (`⇧⌘M`).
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
    #[cfg(test)]
    pub(crate) fn text(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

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
        let before = self.file_target();
        self.picker.select_machine(machine_id, &machines);
        if !self.uploads.is_empty() && before != self.file_target() {
            self.uploads.clear();
            self.upload_choices.clear();
            self.queued_send = None;
            self.attachment_notice = Some("Uploads cancelled after switching machines.".into());
        }
        cx.notify();
    }

    /// Whether a new conversation's field starts one line high, as under a project's board.
    pub fn set_compact(&mut self, compact: bool, cx: &mut Context<Self>) {
        if self.compact != compact {
            self.compact = compact;
            cx.notify();
        }
    }

    /// Takes the harnesses the draft's project lets run, as the mesh last said.
    fn read_allowed(&mut self) {
        self.picker.allowed = self.draft_project().and_then(|id| {
            let projects = self.controller.projects_arc();
            let project = projects.iter().find(|project| project.id == id)?;
            project.harnesses.clone()
        });
    }

    fn draft_project(&self) -> Option<&str> {
        match &self.picker.target {
            ComposerTarget::NewDraft { project_id, .. } => project_id.as_deref(),
            ComposerTarget::Existing { .. } => None,
        }
    }

    /// Asks for the project's Harnesses sheet when it lets none run; whether it did.
    fn asks_for_harnesses(&self, cx: &mut Context<Self>) -> bool {
        let none = self.picker.allowed.as_ref().is_some_and(Vec::is_empty);
        let project = self.draft_project().filter(|_| none).map(str::to_owned);
        let asks = project.is_some();
        if let Some(project) = project {
            cx.emit(ComposerEvent::Harnesses(project));
        }

        asks
    }

    /// Updates where submitted prompts are sent (an open session or a new draft).
    pub fn set_target(&mut self, target: ComposerTarget, cx: &mut Context<Self>) {
        let is_new_draft = matches!(target, ComposerTarget::NewDraft { .. });
        let changed = self.picker.set_target(target);
        self.read_allowed();
        if !changed {
            return;
        }
        self.stash_panel = None;
        self.just_stashed = false;
        self.uploads.clear();
        self.upload_choices.clear();
        self.queued_send = None;
        self.clear_search_deferred(cx);
        self.attachment_notice = None;
        if let ComposerTarget::Existing {
            machine_id,
            session_id,
        } = &self.picker.target
        {
            self.selected_effort = None;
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
        if let Some(idx) = self.next_catalog_model_index(&self.controller.models_arc(), 1) {
            self.select_model(idx, cx);
        }
    }

    /// Cycles to the next known machine in the mesh.
    pub fn cycle_machine(&mut self, cx: &mut Context<Self>) {
        let machines = self.controller.machines_arc();
        if machines.is_empty() {
            return;
        }
        let before = self.file_target();
        self.picker.cycle_machine(&machines);
        if !self.uploads.is_empty() && before != self.file_target() {
            self.uploads.clear();
            self.upload_choices.clear();
            self.queued_send = None;
            self.attachment_notice = Some("Uploads cancelled after switching machines.".into());
        }
        cx.notify();
    }

    /// Synchronizes voice dictation controls with [`AppEvent::VoiceChanged`] updates.
    pub fn sync_voice_state(&mut self, voice: &VoiceState, cx: &mut Context<Self>) {
        self.voice_controls
            .update(cx, |vc, cx| vc.apply_voice_state(voice, cx));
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

    /// Cancels pending file uploads and clears image attachments and notices.
    pub fn clear_attachments(&mut self, cx: &mut Context<Self>) {
        let had_any = !self.upload_choices.is_empty()
            || !self.uploads.is_empty()
            || !self.pending_images.is_empty()
            || self.attachment_notice.is_some();
        self.stash_panel = None;
        self.just_stashed = false;
        self.uploads.clear();
        self.upload_choices.clear();
        self.queued_send = None;
        self.pending_images.clear();
        self.attachment_notice = None;
        if had_any {
            let text = self.input.read(cx).value().to_string();
            self.handle_draft_change(&text, cx);
        }
    }

    fn file_target(&self) -> (String, Option<String>) {
        match &self.picker.target {
            ComposerTarget::Existing {
                machine_id,
                session_id,
            } => (machine_id.clone(), Some(session_id.clone())),
            ComposerTarget::NewDraft { .. } => (self.resolved_machine_id(), None),
        }
    }

    fn send_snapshot(&self, cx: &Context<Self>) -> (String, Vec<u64>) {
        (
            self.input.read(cx).value().to_string(),
            self.pending_images.iter().map(|image| image.id).collect(),
        )
    }

    fn upload_file(&mut self, path: &Path, destination: UploadDestination, cx: &mut Context<Self>) {
        let target = self.file_target();
        let id = self.alloc_attachment_id();
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let mut rx = self.controller.upload_attachment(
            target.0.clone(),
            target.1.clone(),
            path.to_path_buf(),
            destination,
        );
        let task = cx.spawn(async move |weak, cx| {
            use beep_controller::AttachmentUpload;
            while let Some(event) = rx.recv().await {
                let done = !matches!(event, AttachmentUpload::Progress { .. });
                let _ = weak.update(cx, |this, cx| {
                    if this.file_target() != target {
                        this.uploads.remove(&id);
                        this.queued_send = None;
                        this.attachment_notice =
                            Some("The upload destination changed. Attach the file again.".into());
                        cx.notify();
                        return;
                    }
                    match event {
                        AttachmentUpload::Progress { done, total } => {
                            if let Some(file) = this.uploads.get_mut(&id) {
                                file.percent = done
                                    .saturating_mul(100)
                                    .checked_div(total)
                                    .unwrap_or_default();
                            }
                        }
                        AttachmentUpload::Complete(path) => {
                            if this.uploads.remove(&id).is_some() {
                                let queued = this
                                    .queued_send
                                    .take()
                                    .is_some_and(|snapshot| snapshot == this.send_snapshot(cx));
                                this.enqueue_or_insert_mentions(
                                    vec![format_path_mention(Path::new(&path), None)],
                                    cx,
                                );
                                if queued {
                                    this.queued_send = Some(this.send_snapshot(cx));
                                    if this.uploads.is_empty() {
                                        let handle = this.window_handle;
                                        let weak = cx.weak_entity();
                                        cx.defer(move |cx| {
                                            let _ = handle.update(cx, |_, window, cx| {
                                                let _ = weak.update(cx, |this, cx| {
                                                    if this.queued_send.take().is_some_and(
                                                        |snapshot| {
                                                            snapshot == this.send_snapshot(cx)
                                                        },
                                                    ) {
                                                        this.submit(window, cx);
                                                    }
                                                });
                                            });
                                        });
                                    }
                                }
                            }
                        }
                        AttachmentUpload::Failed(error) => {
                            this.uploads.remove(&id);
                            this.queued_send = None;
                            this.attachment_notice = Some(error);
                        }
                    }
                    cx.notify();
                });
                if done {
                    return;
                }
            }
            let _ = weak.update(cx, |this, cx| {
                if this.uploads.remove(&id).is_some() {
                    this.queued_send = None;
                    this.attachment_notice = Some("File upload interrupted.".into());
                    cx.notify();
                }
            });
        });
        self.uploads.insert(
            id,
            PendingFile {
                name,
                percent: 0,
                _task: task,
            },
        );
        cx.notify();
    }

    /// Attaches dropped or selected external `paths`: supported image files become pending
    /// thumbnails. Remote files become mentions after the node confirms the upload.
    pub fn attach_external_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) -> usize {
        if paths.is_empty() {
            return 0;
        }

        let target = self.file_target().0;
        let remote = self
            .controller
            .machines_arc()
            .iter()
            .any(|m| m.id == target && !m.is_local);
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
                        self.pending_images
                            .push(PendingImage::new(id, attachment, format, cx));
                        attached_count += 1;
                    }
                    Err(err) => {
                        latest_error = Some(err);
                    }
                }
            } else if remote {
                if is_dir {
                    latest_error =
                        Some("Choose individual files to upload to a remote session.".into());
                } else if self.uploads.len() + self.upload_choices.len() >= MAX_ATTACHMENTS {
                    latest_error =
                        Some("Wait for pending uploads before adding more files.".into());
                } else {
                    self.queued_send = None;
                    if matches!(self.picker.target, ComposerTarget::Existing { .. }) {
                        self.upload_choices.push(path.clone());
                    } else {
                        self.upload_file(path, UploadDestination::Temporary, cx);
                    }
                    attached_count += 1;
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
                        self.pending_images
                            .push(PendingImage::new(id, attachment, format, cx));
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

        if let Some(text) = item.text() {
            let lines = text.lines().count();
            if lines > 10 {
                let id = self.alloc_attachment_id();
                let marker = format!("[Paste #{id} · {lines} lines]");
                self.pastes.push((marker.clone(), text));
                self.input
                    .update(cx, |state, cx| state.insert(marker, window, cx));
                cx.notify();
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
        self.search_input
            .update(cx, |state, cx| state.clean(window, cx));
    }

    fn clear_search_deferred(&mut self, cx: &mut Context<Self>) {
        if self.search_input.read(cx).value().is_empty() {
            return;
        }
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
        self.selected_effort = self.controller.draft_effort(&canonical_agent_id(agent));
        if !supports_fast_mode(agent) {
            self.selected_fast = None;
        }
        self.reset_search_input(window, cx);
        self.model_scroll = ScrollHandle::new();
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

    fn apply_pick_row(&mut self, row: &PickRow, window: &mut Window, cx: &mut Context<Self>) {
        let models = self.controller.models_arc();
        let parsed_effort = keep_effort_for_agent(&row.agent, row.effort.as_deref());

        match &self.picker.target {
            ComposerTarget::Existing {
                machine_id,
                session_id,
            } => {
                let machine_id = machine_id.clone();
                let session_id = session_id.clone();
                if let Some((session_agent, current_model, _)) =
                    self.existing_session_agent_and_model()
                    && canonical_agent_id(&session_agent) == canonical_agent_id(&row.agent)
                {
                    let next_model = (!row.value.is_empty()).then(|| row.value.clone());
                    let has_model =
                        current_model.is_some_and(|model| !model.eq_ignore_ascii_case("default"));
                    if next_model.is_none() && has_model {
                        self.attachment_notice = Some(
                            "A running session cannot go back to Default; pick a model by name."
                                .to_owned(),
                        );
                    }
                    let effort = parsed_effort.or_else(|| self.active_effort_for(&session_agent));
                    let fast = self.active_fast_for(&session_agent);
                    self.controller
                        .configure_session(machine_id, session_id, next_model, effort, fast);
                }
                self.picker.close_menu();
            }
            ComposerTarget::NewDraft { .. } => {
                let prev_agent = self.picker.active_draft_agent(&models);
                let next_agent = canonical_agent_id(&row.agent);
                if parsed_effort.is_some() {
                    self.controller
                        .remember_draft_effort(&next_agent, parsed_effort.clone());
                }
                if next_agent != canonical_agent_id(&prev_agent) {
                    self.selected_effort =
                        parsed_effort.or_else(|| self.controller.draft_effort(&next_agent));
                    if !supports_fast_mode(&next_agent) {
                        self.selected_fast = None;
                    }
                } else if let Some(eff) = parsed_effort {
                    self.selected_effort = Some(eff);
                }

                if row.value.is_empty() {
                    self.picker.select_default_for_agent(&next_agent);
                } else if let Some(idx) = models.iter().position(|m| {
                    matches_agent(m, &next_agent) && m.model_id.eq_ignore_ascii_case(&row.value)
                }) {
                    self.picker.select_model(idx, &models);
                } else {
                    self.picker.close_menu();
                    self.picker.draft_agent = Some(next_agent.clone());
                    self.picker.selected_model = Some(ModelChoice {
                        agent: next_agent,
                        model_id: row.value.clone(),
                        label: row.base_label.clone(),
                    });
                }

                if self.prewarmed {
                    self.controller.cancel_prewarm();
                    self.prewarmed = false;
                }
            }
        }

        self.reset_search_input(window, cx);
        self.focus_input(window, cx);
        cx.notify();
    }

    fn select_effort(&mut self, effort: Option<String>, cx: &mut Context<Self>) {
        let (agent, _, _) = self.active_session_meta();
        let normalized = effort.and_then(|e| keep_effort_for_agent(&agent, Some(&e)));
        if matches!(self.picker.target, ComposerTarget::NewDraft { .. }) {
            self.controller
                .remember_draft_effort(&canonical_agent_id(&agent), normalized.clone());
            self.selected_effort = normalized.clone();
        }

        if let ComposerTarget::Existing {
            machine_id,
            session_id,
        } = &self.picker.target
        {
            if normalized.is_none() {
                self.controller.clear_session_effort(machine_id, session_id);
            }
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
            } => self.controller.session_effort(machine_id, session_id),
            ComposerTarget::NewDraft { .. } => self
                .selected_effort
                .clone()
                .or_else(|| self.controller.draft_effort(&canonical_agent_id(agent))),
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

    /// Puts a message back that its machine did not take, before what was typed since.
    pub fn give_back(
        &mut self,
        text: &str,
        images: Vec<ImageAttachment>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.attach(images, cx);
        let typed = self.input.read(cx).value().to_string();
        let text = match typed.trim() {
            "" => text.to_owned(),
            _ => format!("{text}\n\n{typed}"),
        };
        self.input
            .update(cx, |state, cx| state.set_value(text.clone(), window, cx));
        self.handle_draft_change(&text, cx);
        cx.notify();
    }

    /// Which conversation the field writes to.
    pub fn target(&self) -> &ComposerTarget {
        &self.picker.target
    }

    /// Adds a drawing to the message, and with `send` sends it at once. False when the
    /// message takes no more pictures.
    pub fn add_picture(
        &mut self,
        picture: ImageAttachment,
        send: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.pending_images.len() >= MAX_ATTACHMENTS {
            self.attachment_notice = Some(format!("At most {MAX_ATTACHMENTS} images at once."));
            cx.notify();
            return false;
        }
        self.attach(vec![picture], cx);
        if send {
            self.submit(window, cx);
        }
        self.focus_input(window, cx);
        cx.notify();
        true
    }

    /// A queued message taken back to edit: before what was typed since.
    pub fn take_back(
        &mut self,
        text: &str,
        images: Vec<ImageAttachment>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = images.len();
        self.attach(images, cx);
        self.pending_images.rotate_right(before);
        let typed = self.input.read(cx).value().to_string();
        let text = match (text.is_empty(), typed.is_empty()) {
            (true, _) => typed,
            (false, true) => text.to_owned(),
            (false, false) => format!("{text}\n{typed}"),
        };
        self.input
            .update(cx, |state, cx| state.set_value(text.clone(), window, cx));
        self.handle_draft_change(&text, cx);
        self.focus_input(window, cx);
        cx.notify();
    }

    /// Arrow Up in an empty field takes the newest queued message back, as its Edit does.
    fn take_newest_queued(&mut self, cx: &mut Context<Self>) -> bool {
        let empty = self.input.read(cx).value().is_empty()
            && self.pending_images.is_empty()
            && self.pending_mentions.is_empty()
            && self.uploads.is_empty();
        let ComposerTarget::Existing {
            machine_id,
            session_id,
        } = &self.picker.target
        else {
            return false;
        };

        empty && self.controller.take_newest_steer(machine_id, session_id)
    }

    fn attach(&mut self, images: Vec<ImageAttachment>, cx: &mut Context<Self>) {
        for image in images {
            let format = match image.mime.as_str() {
                "image/jpeg" => ImageFormat::Jpeg,
                "image/webp" => ImageFormat::Webp,
                "image/gif" => ImageFormat::Gif,
                _ => ImageFormat::Png,
            };
            let id = self.alloc_attachment_id();
            self.pending_images
                .push(PendingImage::new(id, image, format, cx));
        }
    }

    /// Appends dictated text at the end of the draft, with a space when needed.
    pub fn insert_dictated_text(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        self.input.update(cx, |state, cx| {
            let existing = state.value();
            let piece = if !existing.is_empty() && !existing.ends_with(char::is_whitespace) {
                format!(" {trimmed}")
            } else {
                trimmed.to_owned()
            };
            let end = existing.len();
            state.set_selected_range(end..end, cx);
            state.insert(piece, window, cx);
            let end = state.cursor_position();
            state.set_cursor_position(end, window, cx);
        });
        let updated = self.input.read(cx).value().to_string();
        self.handle_draft_change(&updated, cx);
    }

    /// Sends the current prompt text and/or pending images to the active session or a new session.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.upload_choices.is_empty() {
            self.attachment_notice = Some("Choose where to upload the files first.".into());
            cx.notify();
            return;
        }
        if !self.uploads.is_empty() {
            self.flush_pending_mentions(window, cx);
            self.queued_send = Some(self.send_snapshot(cx));
            cx.notify();
            return;
        }
        self.flush_pending_mentions(window, cx);
        let raw = self.input.read(cx).value().to_string();
        let trimmed = expand_pastes(&raw, &self.pastes).trim().to_owned();
        if trimmed.is_empty() && self.pending_images.is_empty() {
            return;
        }
        if self.asks_for_harnesses(cx) {
            return;
        }

        let images = self.take_attachments_and_clear(window, cx);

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
                        title: None,
                    },
                    effort,
                    fast,
                );
            }
        }

        cx.emit(ComposerEvent::Submitted);
        cx.notify();
    }

    fn take_attachments_and_clear(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<ImageAttachment> {
        self.pastes.clear();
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

        images
    }

    pub(crate) fn continuation_prompt(
        &mut self,
        row: &beep_controller::SessionRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(String, Vec<ImageAttachment>)> {
        if matches!(&self.picker.target, ComposerTarget::Existing{machine_id,session_id} if machine_id==&row.machine_id && session_id==&row.id)
        {
            if !self.upload_choices.is_empty() || !self.uploads.is_empty() {
                return None;
            }
            self.flush_pending_mentions(window, cx);
            let prompt = expand_pastes(&self.input.read(cx).value(), &self.pastes)
                .trim()
                .to_owned();
            if !prompt.is_empty() || !self.pending_images.is_empty() {
                return Some((prompt, self.take_attachments_and_clear(window, cx)));
            }
        }
        Some(("Continue.".into(), Vec::new()))
    }

    fn handle_draft_change(&mut self, text: &str, cx: &mut Context<Self>) {
        if !text.is_empty() {
            self.just_stashed = false;
        }
        if let Some((at, _)) = detect_at_mention(text) {
            if self.mention_dismissed_at != Some(at) {
                self.mention_dismissed_at = None;
            }
            self.mention_selected = 0;
        } else {
            self.mention_dismissed_at = None;
            self.mention_selected = 0;
        }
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

    /// The field takes Arrow Up as an action, before any key listener.
    fn handle_move_up(&mut self, _: &MoveUp, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.open_menu.is_some() || !self.is_input_focused(window, cx) {
            return;
        }
        let items = self.active_mention_items(cx);
        if !items.is_empty() {
            self.mention_selected = if self.mention_selected == 0 {
                items.len() - 1
            } else {
                self.mention_selected - 1
            };
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // A key held down takes one message, not the whole queue.
        if !self.up_held && self.take_newest_queued(cx) {
            self.up_held = true;
            cx.stop_propagation();
        }
    }

    fn active_mention_items(&self, cx: &Context<Self>) -> Vec<MentionCandidate> {
        let text = self.input.read(cx).value();
        let Some((at, query)) = detect_at_mention(&text) else {
            return Vec::new();
        };
        if self.mention_dismissed_at == Some(at) {
            return Vec::new();
        }
        let q = query.to_ascii_lowercase();
        let mut out = Vec::new();

        // 1. Models across connected harnesses.
        let mut model_count = 0usize;
        let mut seen_models = std::collections::HashSet::new();
        for choice in self.controller.models_arc().iter() {
            if model_count >= 4 {
                break;
            }
            let harness = choice.agent.as_str();
            let key = (choice.agent.clone(), choice.model_id.clone());
            if !seen_models.insert(key) {
                continue;
            }
            let label = if choice.label.trim().is_empty() {
                choice.model_id.as_str()
            } else {
                choice.label.as_str()
            };
            if !q.is_empty()
                && !label.to_ascii_lowercase().contains(&q)
                && !choice.model_id.to_ascii_lowercase().contains(&q)
                && !harness.to_ascii_lowercase().contains(&q)
            {
                continue;
            }
            let safe_label = label.replace(['[', ']'], "");
            let insert = format!(
                "[@{safe_label}](beep://model/{harness}/{} \"harness={harness} model={}\") ",
                choice.model_id, choice.model_id
            );
            out.push(MentionCandidate {
                category: "Model",
                label: label.to_owned(),
                detail: display_agent_name(harness).to_owned(),
                insert_text: insert,
            });
            model_count += 1;
        }

        // 2. Loaded project files.
        let mut file_count = 0usize;
        for file in self.controller.open_files() {
            if file_count >= 4 {
                break;
            }
            if !q.is_empty() && !file.path.to_ascii_lowercase().contains(&q) {
                continue;
            }
            let mention = format!("{} ", format_path_mention(Path::new(&file.path), None));
            out.push(MentionCandidate {
                category: "File",
                label: file.path.clone(),
                detail: "File".to_owned(),
                insert_text: mention,
            });
            file_count += 1;
        }

        // 3. Recent chats.
        let mut chat_count = 0usize;
        for session in self.controller.sessions_arc().iter() {
            if chat_count >= 4 {
                break;
            }
            if !q.is_empty()
                && !session.title.to_ascii_lowercase().contains(&q)
                && !session.id.to_ascii_lowercase().contains(&q)
            {
                continue;
            }
            let safe_title = session.title.replace(['[', ']'], "");
            let insert = format!("[{safe_title}](beep://session/{}) ", session.id);
            out.push(MentionCandidate {
                category: "Chat",
                label: session.title.clone(),
                detail: session.machine_name.clone(),
                insert_text: insert,
            });
            chat_count += 1;
        }

        out
    }

    fn apply_mention_at(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let items = self.active_mention_items(cx);
        let Some(item) = items.get(index) else {
            return false;
        };
        let text = self.input.read(cx).value().to_string();
        let Some((at, _)) = detect_at_mention(&text) else {
            return false;
        };
        let mut updated = String::with_capacity(at + item.insert_text.len());
        updated.push_str(&text[..at]);
        updated.push_str(&item.insert_text);
        self.mention_dismissed_at = None;
        self.mention_selected = 0;
        self.input.update(cx, |state, cx| {
            state.set_value(updated, window, cx);
            state.focus(window, cx);
        });
        cx.notify();
        true
    }

    fn apply_active_mention(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let items = self.active_mention_items(cx);
        if items.is_empty() {
            return false;
        }
        let idx = self.mention_selected.min(items.len() - 1);
        self.apply_mention_at(idx, window, cx)
    }

    fn handle_paste_action(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_input_focused(window, cx) && self.try_paste_clipboard_media(window, cx) {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    fn stash_project(&self) -> Option<String> {
        let project = match &self.picker.target {
            ComposerTarget::NewDraft { project_id, .. } => project_id.clone(),
            ComposerTarget::Existing {
                session_id,
                machine_id,
            } => self
                .controller
                .open_session_arc()
                .filter(|open| open.row.id == *session_id && open.row.machine_id == *machine_id)
                .and_then(|open| open.row.project_id.clone()),
        }?;
        let project = self
            .controller
            .projects_arc()
            .iter()
            .find(|p| p.id == project)
            .map(|p| p.name.clone())
            .unwrap_or(project);
        Some(project)
    }

    fn show_stash(&mut self, remove: Option<&str>, cx: &mut Context<Self>) {
        let result = (|| -> anyhow::Result<Vec<Entry>> {
            let project = self
                .stash_project()
                .context("Choose a project to use the stash.")?;
            let db = open_stash(&self.controller.paths().root().join("prompt-stash.sqlite"))?;
            if let Some(id) = remove {
                db.execute(
                    "DELETE FROM stash WHERE project=?1 AND id=?2",
                    params![project, id],
                )?;
            }
            let mut query =
                db.prepare("SELECT summary FROM stash WHERE project=?1 ORDER BY rowid DESC")?;
            query
                .query_map([project], |row| row.get::<_, String>(0))?
                .map(|row| Ok(serde_json::from_str(&row?)?))
                .collect()
        })();
        match result {
            Ok(entries) => self.stash_panel = Some(entries),
            Err(error) => self.attachment_notice = Some(error.to_string()),
        }
        cx.notify();
    }

    /// Whether nothing is typed or attached.
    pub(crate) fn is_blank(&self, cx: &App) -> bool {
        self.input.read(cx).value().trim().is_empty() && self.pending_images.is_empty()
    }

    /// Shows the project's stashed messages above the field, or hides them.
    pub(crate) fn toggle_stash(&mut self, cx: &mut Context<Self>) {
        self.just_stashed = false;
        if self.stash_panel.take().is_none() {
            self.show_stash(None, cx);
        } else {
            cx.notify();
        }
    }

    /// Puts the draft aside for this project, as Ctrl+S does.
    pub(crate) fn stash_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stash_draft(false, None, window, cx);
    }

    fn stash_draft(
        &mut self,
        pop: bool,
        selected: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.uploads.is_empty() || !self.upload_choices.is_empty() {
            self.attachment_notice = Some("Finish uploading before switching drafts.".into());
            cx.notify();
            return;
        }
        let project = self.stash_project();
        let Some(project) = project else {
            self.attachment_notice = Some("Choose a project to use the stash.".into());
            cx.notify();
            return;
        };
        self.flush_pending_mentions(window, cx);
        let text = self.input.read(cx).value().to_string();
        let has_draft = !text.is_empty() || !self.pending_images.is_empty();
        if !has_draft && !pop {
            return;
        }
        let current = has_draft.then(|| Message {
            text: expand_pastes(&text, &self.pastes),
            images: self
                .pending_images
                .iter()
                .map(|img| {
                    let a = &img.attachment;
                    Attachment {
                        name: a.name.clone(),
                        mime: a.mime.clone(),
                        size: a.data.len() as u64,
                        data: STANDARD.encode(&a.data),
                    }
                })
                .collect(),
            ..Default::default()
        });
        let path = self.controller.paths().root().join("prompt-stash.sqlite");
        match swap_stash(&path, &project, pop, selected, current.as_ref()) {
            Ok((text, images)) => {
                self.stash_panel = None;
                self.pending_images.clear();
                self.pastes.clear();
                self.attach(images, cx);
                self.input
                    .update(cx, |state, cx| state.set_value(text, window, cx));
                self.attachment_notice = None;
                self.just_stashed = !pop;
            }
            Err(error) => self.attachment_notice = Some(error.to_string()),
        }
        cx.notify();
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        if self.is_input_focused(window, cx) && self.picker.open_menu.is_none() {
            let mention_items = self.active_mention_items(cx);
            if !mention_items.is_empty() {
                if ks.key == "escape" {
                    let text = self.input.read(cx).value();
                    self.mention_dismissed_at = detect_at_mention(&text).map(|(at, _)| at);
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if ks.key == "down" {
                    self.mention_selected = (self.mention_selected + 1) % mention_items.len();
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if ks.key == "tab" && self.apply_active_mention(window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
            }
        }
        if ks.key == "escape" && self.stash_panel.take().is_some() {
            cx.stop_propagation();
            self.focus_input(window, cx);
            cx.notify();
            return;
        }
        if ks.modifiers.control
            && !ks.modifiers.platform
            && !ks.modifiers.alt
            && !ks.modifiers.shift
            && matches!(ks.key.as_str(), "s" | "p")
            && self.is_input_focused(window, cx)
        {
            window.prevent_default();
            cx.stop_propagation();
            self.stash_draft(ks.key == "p", None, window, cx);
            return;
        }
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
                let (_, _, rows, _) = self.current_picker_rows(&models, cx);
                let highlight = self
                    .picker
                    .highlighted_row_key
                    .as_deref()
                    .and_then(|k| rows.iter().position(|r| r.row_key() == k));
                let picked = highlight
                    .and_then(|idx| rows.get(idx))
                    .or_else(|| rows.first())
                    .cloned();
                if let Some(row) = picked {
                    self.apply_pick_row(&row, window, cx);
                } else {
                    self.picker.close_menu();
                    self.reset_search_input(window, cx);
                    self.focus_input(window, cx);
                    cx.notify();
                }
                window.prevent_default();
                cx.stop_propagation();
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

    fn current_picker_rows(
        &self,
        models: &[ModelChoice],
        cx: &gpui_kit::App,
    ) -> (String, Vec<HarnessRailItem>, Vec<PickRow>, String) {
        let is_existing = matches!(self.picker.target, ComposerTarget::Existing { .. });
        let active_agent = if is_existing {
            self.existing_session_agent_and_model()
                .map(|(agent, _, _)| canonical_agent_id(&agent))
                .unwrap_or_else(|| "claude".to_owned())
        } else {
            canonical_agent_id(&self.picker.active_draft_agent(models))
        };
        let rail_items = build_harness_rail(
            models,
            &active_agent,
            is_existing,
            self.picker.allowed.as_deref(),
        );
        let offered: Vec<String> = rail_items
            .iter()
            .filter(|item| item.enabled)
            .map(|item| item.agent.clone())
            .collect();
        let live_query = if self.picker.open_menu == Some(ComposerMenu::Model) {
            self.search_input.read(cx).value().to_string()
        } else {
            String::new()
        };
        let (rows, note) = search_picker_rows(
            models,
            &self.controller.model_rules(),
            &active_agent,
            &live_query,
            &offered,
            !is_existing,
        );
        (active_agent, rail_items, rows, note)
    }

    fn step_open_model_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let models = self.controller.models_arc();
        let (_, _, rows, _) = self.current_picker_rows(&models, cx);
        if rows.is_empty() {
            return;
        }
        let current = self
            .picker
            .highlighted_row_key
            .as_deref()
            .and_then(|key| rows.iter().position(|r| r.row_key() == key));
        let next = if delta > 0 {
            match current {
                Some(idx) => (idx + 1).min(rows.len() - 1),
                None => 0,
            }
        } else {
            match current {
                Some(idx) => idx.saturating_sub(1),
                None => 0,
            }
        };
        self.picker.highlighted_row_key = Some(rows[next].row_key());
        self.model_scroll.scroll_to_item(next);
        cx.notify();
    }

    fn next_catalog_model_index(&self, models: &[ModelChoice], delta: isize) -> Option<usize> {
        let visible: Vec<(usize, &ModelChoice)> = match &self.picker.target {
            ComposerTarget::Existing { .. } => {
                let active_agent = self
                    .existing_session_agent_and_model()
                    .map(|(agent, _, _)| agent)
                    .unwrap_or_else(|| "claude".to_owned());
                filter_picker_models(models, &active_agent, "", false)
            }
            ComposerTarget::NewDraft { .. } => models
                .iter()
                .enumerate()
                .filter(|(_, model)| lets_run(self.picker.allowed.as_deref(), &model.agent))
                .collect(),
        };
        if visible.is_empty() {
            return None;
        }
        let selected = self.selected_catalog_index(models, &visible);
        let position = visible.iter().position(|(idx, _)| Some(*idx) == selected);
        let next = match position {
            Some(pos) => (pos as isize + delta).rem_euclid(visible.len() as isize) as usize,
            None if delta < 0 => visible.len() - 1,
            None => 0,
        };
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
        let matches = |row: &beep_controller::SessionRow| {
            &row.machine_id == machine_id && &row.id == session_id
        };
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
            Some((_, None, _)) => None,
            None => self
                .picker
                .selected_model
                .as_ref()
                .and_then(|choice| model_index(models, choice)),
        }
    }

    fn resolved_agent_and_model(&self) -> (String, Option<String>) {
        self.picker
            .resolved_agent_and_model(&self.controller.models_arc())
    }

    fn active_session_meta(&self) -> (String, String, bool) {
        let models = self.controller.models_arc();
        let rules = self.controller.model_rules();
        let default = |agent: &str| {
            default_model_of(agent, &rules)
                .unwrap_or("Default")
                .to_owned()
        };

        if let Some((agent, model, running)) = self.existing_session_agent_and_model() {
            let label = match model {
                Some(id) if !id.eq_ignore_ascii_case("default") => models
                    .iter()
                    .find(|m| matches_agent(m, &agent) && m.model_id.eq_ignore_ascii_case(&id))
                    .map(|m| choice_display_name(m).to_owned())
                    .unwrap_or(id),
                _ => default(&agent),
            };
            return (agent, label, running);
        }
        if let Some(choice) = &self.picker.selected_model {
            return (
                choice.agent.clone(),
                choice_display_name(choice).to_owned(),
                false,
            );
        }

        let agent = self.picker.active_draft_agent(&models);
        let label = default(&agent);
        (agent, label, false)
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
                palette.muted,
                Hsla::from(rgb(0xcfd4dc)),
                palette.dim,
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
                        .font_family(chrome_font())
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
                                .font_family(chrome_font())
                                .text_size(px(11.0))
                                .text_color(when_fg)
                                .child("after the current step"),
                        )
                        .child(
                            div()
                                .id(("composer-steer-edit", idx))
                                .debug_selector(move || format!("composer-steer-edit-{idx}"))
                                .cursor_pointer()
                                .font_family(chrome_font())
                                .text_size(px(11.5))
                                .text_color(action_fg)
                                .hover(move |s| s.text_color(action_hover_fg))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.controller
                                        .take_queued_steer(&mid_edit, &sid_edit, idx, true);
                                    this.focus_input(window, cx);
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
                                    this.controller.take_queued_steer(
                                        &mid_remove,
                                        &sid_remove,
                                        idx,
                                        false,
                                    );
                                    cx.notify();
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
        let mut strip = div()
            .id("composer-attachments")
            .debug_selector(|| "composer-attachments".into())
            .w_full()
            .flex()
            .flex_wrap()
            .gap(px(6.0))
            .py(px(4.0));

        for item in &self.pending_images {
            let att_id = item.id;
            let name = item.attachment.name.clone();
            let elev = palette.bg_elevated;
            let fg = palette.fg;
            let frame = div()
                .w(px(REVEAL_W as f32))
                .h(px(REVEAL_H as f32))
                .rounded(px(RADIUS_SM))
                .overflow_hidden()
                .bg(palette.bg_base);

            let image = match item.reveal_frames.as_slice() {
                [] => {
                    let fallback =
                        move || icons::render_glyph(icons::UiGlyph::Artifacts, 18.0, muted);
                    let thumb = item.preview.as_ref().map_or_else(fallback, |preview| {
                        img(preview.clone())
                            .size_full()
                            .object_fit(ObjectFit::Cover)
                            .with_fallback(fallback)
                            .into_any_element()
                    });
                    frame
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(thumb)
                        .into_any_element()
                }
                frames => {
                    let elapsed = item.attached_at.elapsed();
                    if frames.len() == 1
                        || elapsed >= LAND_DURATION
                        || still_animations_enabled()
                        || cx.reduce_motion()
                    {
                        frame
                            .child(img(frames[frames.len() - 1].clone()).size_full())
                            .into_any_element()
                    } else {
                        let frames = frames.to_vec();
                        let attached_progress = elapsed.as_secs_f32() / LAND_DURATION.as_secs_f32();
                        frame
                            .with_animation(
                                ("composer-att-reveal", att_id),
                                Animation::new(LAND_DURATION),
                                move |frame, progress| {
                                    let step = (progress.max(attached_progress)
                                        * REVEAL_STEPS as f32)
                                        as usize;
                                    frame.child(img(frames[step].clone()).size_full())
                                },
                            )
                            .into_any_element()
                    }
                }
            };

            strip = strip.child(
                div()
                    .id(("composer-att-chip", att_id))
                    .debug_selector(move || format!("composer-att-chip-{att_id}"))
                    .relative()
                    .w(px(168.0))
                    .p(px(4.0))
                    .rounded(px(RADIUS_SM))
                    .border_1()
                    .border_color(palette.border)
                    .bg(elev)
                    .flex_shrink_0()
                    .child(image)
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .gap(px(6.0))
                            .px(px(2.0))
                            .pt(px(5.0))
                            .pb(px(1.0))
                            .font_family(chrome_font())
                            .text_size(px(11.0))
                            .child(div().min_w_0().truncate().text_color(fg).child(name))
                            .child(div().flex_shrink_0().text_color(muted).child("attached")),
                    )
                    .child(
                        div()
                            .id(("composer-att-remove", att_id))
                            .debug_selector(move || format!("composer-att-remove-{att_id}"))
                            .absolute()
                            .top(px(5.0))
                            .right(px(5.0))
                            .size(px(16.0))
                            .rounded(px(RADIUS_XS))
                            .bg(elev)
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(move |s| s.bg(elev.blend(fg.opacity(0.15))))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remove_attachment(att_id, cx);
                            }))
                            .child(icons::render_glyph(icons::UiGlyph::Close, 11.0, muted)),
                    ),
            );
        }

        strip
    }

    fn render_model_menu_popover(
        &self,
        search_focused: bool,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let models = self.controller.models_arc();
        let is_existing = matches!(self.picker.target, ComposerTarget::Existing { .. });
        let (active_agent, rail_items, rows, note) = self.current_picker_rows(&models, cx);

        let picked_model_id: String = if is_existing {
            self.existing_session_agent_and_model()
                .and_then(|(_, model, _)| model)
                .filter(|id| !id.eq_ignore_ascii_case("default"))
                .unwrap_or_default()
        } else {
            self.picker
                .selected_model
                .as_ref()
                .map(|m| m.model_id.clone())
                .unwrap_or_default()
        };

        let deep_bg = if palette.dark {
            palette.bg_base
        } else {
            palette.bg_surface
        };
        let border_col = palette.border;
        let rail_active_bg = palette.fg.opacity(0.09);
        let rail_hover_bg = palette.fg.opacity(0.05);
        let row_active_bg = palette.selection();
        let row_hi_bg = palette.fg.opacity(0.08);
        let row_hi_border = palette.accent.opacity(0.45);
        let think_hover_bg = palette.fg.opacity(0.04);

        // Column 1: Harness Rail (`146px`, `.agc-rail`).
        let mut rail_inner = div()
            .w_full()
            .px(px(6.0))
            .py(px(10.0))
            .flex()
            .flex_col()
            .gap(px(3.0));

        for (idx, item) in rail_items.into_iter().enumerate() {
            let agent_slug = item.agent.clone();
            let debug_agent = item.agent.clone();
            let fg_color = if item.active {
                palette.fg
            } else {
                palette.muted
            };

            let mut rail_btn = div()
                .id(("composer-rail-item", idx))
                .debug_selector(move || format!("composer-rail-{debug_agent}"))
                .w_full()
                .h(px(32.0))
                .flex_shrink_0()
                .px(px(8.0))
                .rounded(px(RADIUS_SM))
                .flex()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .font_family(sans_font())
                .text_size(px(12.5))
                .text_color(fg_color)
                .when(item.active, |el| {
                    el.bg(rail_active_bg)
                        .border_l_2()
                        .border_color(palette.accent)
                })
                .when(!item.enabled, |el| el.opacity(0.35))
                .child(icons::render_harness_icon_sized(&item.agent, 20.0, palette))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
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
            }

            rail_inner = rail_inner.child(rail_btn);
        }

        let rail_col = div()
            .id("composer-harness-rail")
            .debug_selector(|| "composer-harness-rail".into())
            .w(px(146.0))
            .h_full()
            .flex_shrink_0()
            .border_r_1()
            .border_color(border_col)
            .overflow_y_scrollbar()
            .child(rail_inner);

        // Column 2: Search & Model List (`flex_1().min_w_0()`, `.agc-list`).
        let search_border = if search_focused {
            palette.accent.opacity(0.7)
        } else {
            border_col
        };
        let find_box = div()
            .id("composer-model-find")
            .w_full()
            .flex_shrink_0()
            .pt(px(12.0))
            .px(px(12.0))
            .pb(px(8.0))
            .child(
                div()
                    .id("composer-model-search-bar")
                    .debug_selector(|| "composer-model-search-bar".into())
                    .w_full()
                    .rounded(px(RADIUS_SM))
                    .border_1()
                    .border_color(search_border)
                    .bg(palette.fg.opacity(0.04))
                    .px(px(10.0))
                    .py(px(6.0))
                    .flex()
                    .items_center()
                    .child(
                        Input::new(&self.search_input)
                            .appearance(false)
                            .bordered(false)
                            .xsmall()
                            .w_full()
                            .font_family(sans_font())
                            .text_size(px(13.0))
                            .text_color(palette.fg),
                    ),
            );

        let highlight_idx = self
            .picker
            .highlighted_row_key
            .as_deref()
            .and_then(|key| rows.iter().position(|r| r.row_key() == key));
        let badged = rows.iter().any(|row| row.agent != active_agent);
        let search_matched_effort: Option<String> = highlight_idx
            .and_then(|idx| rows.get(idx))
            .or_else(|| rows.first())
            .and_then(|row| row.effort.clone());

        let mut models_scroll_inner = div()
            .id("composer-model-menu-list")
            .size_full()
            .pb(px(8.0))
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.model_scroll);

        for (row_idx, row) in rows.iter().enumerate() {
            let is_active = row.agent == active_agent
                && ((row.value.is_empty() && picked_model_id.is_empty())
                    || (!row.value.is_empty() && row.value.eq_ignore_ascii_case(&picked_model_id)));
            let is_highlighted = highlight_idx == Some(row_idx);
            let badge = badged.then(|| icons::render_harness_icon_sized(&row.agent, 18.0, palette));
            let debug_id = if row.value.is_empty() {
                match &row.effort {
                    Some(eff) => format!("composer-model-default:{eff}"),
                    None => "composer-model-default".to_owned(),
                }
            } else if let Some(eff) = &row.effort
                && rows
                    .iter()
                    .any(|other| other.value == row.value && other.effort.is_none())
            {
                format!("{}:{eff}", row.value)
            } else {
                row.value.clone()
            };
            let row_for_hover = row.row_key();
            let row_for_click = row.clone();

            models_scroll_inner = models_scroll_inner.child(
                picker_model_row(
                    badge,
                    &row.label,
                    (!row.note.is_empty()).then_some(row.note.as_str()),
                    is_active,
                    is_highlighted,
                    palette,
                )
                .id(("composer-model-option", row_idx))
                .debug_selector(move || debug_id.clone())
                .cursor_pointer()
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if this.picker.highlighted_row_key.as_deref() != Some(row_for_hover.as_str()) {
                        this.picker.highlighted_row_key = Some(row_for_hover.clone());
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.apply_pick_row(&row_for_click, window, cx);
                })),
            );
        }

        if !note.is_empty() {
            models_scroll_inner = models_scroll_inner.child(
                div()
                    .id("composer-model-empty")
                    .debug_selector(|| "composer-model-status-note".into())
                    .mx(px(16.0))
                    .my(px(8.0))
                    .font_family(sans_font())
                    .text_size(px(12.0))
                    .line_height(px(17.0))
                    .text_color(palette.dim)
                    .child(SharedString::from(note)),
            );
        }

        let models_scroll_wrap = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(models_scroll_inner)
            .vertical_scrollbar(&self.model_scroll);

        let list_col = div()
            .id("composer-model-list-col")
            .flex_1()
            .min_w(px(140.0))
            .h_full()
            .flex()
            .flex_col()
            .child(find_box)
            .child(models_scroll_wrap);

        // Column 3: Thinking & Fast Mode (`184px`, `.agc-think`).
        let active_agent_name = display_agent_name(&active_agent);
        let effort_levels = efforts_for_agent(&active_agent);
        let active_effort = self.active_effort_for(&active_agent);

        let mut think_inner = div().w_full().pt(px(14.0)).pb(px(10.0)).flex().flex_col();

        if supports_fast_mode(&active_agent) {
            let active_fast = self.active_fast_for(&active_agent).unwrap_or(false);
            let switch_bg = if active_fast {
                palette.accent
            } else {
                palette.fg.opacity(0.14)
            };
            let thumb_bg = Hsla::from(rgb(0xffffff));

            think_inner = think_inner
                .child(
                    div()
                        .mx(px(16.0))
                        .mb(px(4.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .font_family(sans_font())
                                .font_weight(FontWeight::MEDIUM)
                                .text_size(px(12.0))
                                .text_color(palette.muted)
                                .child("Fast mode"),
                        )
                        .child(
                            div()
                                .id("composer-fast-toggle")
                                .debug_selector(|| "composer-fast-toggle".into())
                                .w(px(28.0))
                                .h(px(16.0))
                                .p(px(2.0))
                                .rounded_full()
                                .cursor_pointer()
                                .bg(switch_bg)
                                .flex()
                                .items_center()
                                .when(active_fast, |sw| sw.justify_end())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_fast_mode(cx);
                                }))
                                .child(div().size(px(12.0)).rounded_full().bg(thumb_bg)),
                        ),
                )
                .child(
                    div()
                        .mx(px(16.0))
                        .mb(px(12.0))
                        .font_family(sans_font())
                        .text_size(px(12.0))
                        .line_height(px(17.0))
                        .text_color(palette.dim)
                        .child("Higher usage."),
                );
        }

        think_inner = think_inner.child(
            div()
                .mx(px(16.0))
                .mb(px(8.0))
                .font_family(sans_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(12.0))
                .text_color(palette.muted)
                .child("Thinking"),
        );

        if effort_levels.is_empty() {
            think_inner = think_inner.child(
                div()
                    .id("composer-thinking-empty-note")
                    .debug_selector(|| "composer-thinking-empty-note".into())
                    .mx(px(16.0))
                    .font_family(sans_font())
                    .text_size(px(12.0))
                    .line_height(px(17.0))
                    .text_color(palette.dim)
                    .child(SharedString::from(effort_note(&active_agent_name))),
            );
        } else {
            let default_on = active_effort.is_none();
            let transparent_border = Hsla::default().opacity(0.0);

            think_inner = think_inner.child(
                div()
                    .id("composer-effort-default")
                    .debug_selector(|| "composer-effort-default".into())
                    .min_h(px(30.0))
                    .mx(px(6.0))
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded(px(RADIUS_SM))
                    .border_1()
                    .border_color(transparent_border)
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_between()
                    .font_family(sans_font())
                    .text_size(px(13.0))
                    .text_color(palette.fg)
                    .when(default_on, |el| el.bg(row_active_bg))
                    .when(!default_on, |el| el.hover(move |s| s.bg(think_hover_bg)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.select_effort(None, cx);
                    }))
                    .child("Default")
                    .when(default_on, |el| {
                        el.child(icons::render_glyph(
                            icons::UiGlyph::Check,
                            12.0,
                            palette.accent,
                        ))
                    }),
            );

            for (idx, level) in effort_levels.iter().enumerate() {
                let level_val = level.value;
                let level_lbl = level.label;
                let is_on = active_effort
                    .as_deref()
                    .is_some_and(|cur| cur.eq_ignore_ascii_case(level_val));
                let is_search_hi = !is_on
                    && search_matched_effort
                        .as_deref()
                        .is_some_and(|matched| matched.eq_ignore_ascii_case(level_val));

                think_inner = think_inner.child(
                    div()
                        .id(("composer-effort-pill", idx))
                        .debug_selector(move || format!("composer-effort-{level_val}"))
                        .min_h(px(30.0))
                        .mx(px(6.0))
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(RADIUS_SM))
                        .border_1()
                        .border_color(if is_search_hi {
                            row_hi_border
                        } else {
                            transparent_border
                        })
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_between()
                        .font_family(sans_font())
                        .text_size(px(13.0))
                        .text_color(palette.fg)
                        .when(is_on, |el| el.bg(row_active_bg))
                        .when(is_search_hi, |el| el.bg(row_hi_bg))
                        .when(!is_on && !is_search_hi, |el| {
                            el.hover(move |s| s.bg(think_hover_bg))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_effort(Some(level_val.to_owned()), cx);
                        }))
                        .child(level_lbl)
                        .when(is_on, |el| {
                            el.child(icons::render_glyph(
                                icons::UiGlyph::Check,
                                12.0,
                                palette.accent,
                            ))
                        }),
                );
            }
        }

        let think_col = div()
            .id("composer-thinking-col")
            .debug_selector(|| "composer-thinking-col".into())
            .w(px(184.0))
            .h_full()
            .flex_shrink_0()
            .border_l_1()
            .border_color(border_col)
            .overflow_y_scrollbar()
            .child(think_inner);

        let top_columns = div()
            .w_full()
            .h(px(308.0))
            .min_h_0()
            .flex()
            .flex_row()
            .child(rail_col)
            .child(list_col)
            .child(think_col);

        // Bottom Full-Width Footer (`30px`, `.agc-foot`).
        let footer = div()
            .id("composer-model-picker-footer")
            .debug_selector(|| "composer-model-picker-footer".into())
            .w_full()
            .h(px(30.0))
            .flex_shrink_0()
            .px(px(12.0))
            .border_t_1()
            .border_color(border_col)
            .flex()
            .items_center()
            .gap(px(14.0))
            .font_family(chrome_font())
            .text_size(px(11.0))
            .text_color(palette.dim)
            .child(picker_footer_hint("\u{2191}\u{2193}", "move", palette))
            .child(picker_footer_hint("\u{21b5}", "choose", palette))
            .child(picker_footer_hint("esc", "close", palette))
            .children(
                matches!(self.picker.target, ComposerTarget::NewDraft { .. })
                    .then(|| self.render_machine_button(palette, cx)),
            );

        let shade_color = if palette.dark {
            Hsla::from(rgb(0x000000)).opacity(0.50)
        } else {
            Hsla::from(rgb(0x000000)).opacity(0.16)
        };

        div()
            .id("composer-model-menu")
            .debug_selector(|| "composer-model-menu".into())
            .w_full()
            .max_w(px(700.0))
            .rounded(px(RADIUS_MD))
            .bg(deep_bg)
            .border_1()
            .border_color(border_col)
            .shadow(vec![BoxShadow {
                color: shade_color,
                offset: point(px(0.0), px(16.0)),
                blur_radius: px(44.0),
                spread_radius: px(0.0),
                inset: false,
            }])
            .overflow_hidden()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                if this.picker.close_menu() {
                    this.reset_search_input(window, cx);
                    cx.notify();
                }
            }))
            .flex()
            .flex_col()
            .child(top_columns)
            .child(footer)
            .with_animation(
                "composer-model-menu-pop",
                Animation::new(Duration::from_millis(POP_ANIM_MS))
                    .with_easing(cubic_bezier(0.23, 1.0, 0.32, 1.0)),
                |panel, delta| panel.opacity(delta),
            )
            .into_any_element()
    }

    /// Where a new conversation runs, at the end of the picker.
    fn render_machine_button(&self, palette: &BeepPalette, cx: &mut Context<Self>) -> AnyElement {
        let (name, online) = self.resolved_machine_label();
        let hover = palette.hover;

        div()
            .id("composer-machine-cycle")
            .debug_selector(|| "machine-picker".into())
            .ml_auto()
            .h(px(22.0))
            .px(px(6.0))
            .rounded(px(RADIUS_XS))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .flex()
            .items_center()
            .gap(px(5.0))
            .text_size(px(12.0))
            .font_family(sans_font())
            .text_color(palette.fg)
            .child(
                div()
                    .size(px(6.0))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(if online { palette.ok } else { palette.dim }),
            )
            .child(div().max_w(px(180.0)).truncate().child(name))
            .child(icons::chevron_down(palette.dim))
            .on_click(cx.listener(|this, _, window, cx| {
                this.toggle_menu(ComposerMenu::Machine, window, cx);
            }))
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
        self.menu_panel("composer-machine-menu", "Machine", 224.0, list, palette, cx)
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
                palette.bg_elevated.opacity(0.98),
                Hsla::from(rgb(0xffffff)).opacity(0.11),
                palette.dim,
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
                    .font_family(chrome_font())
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

fn picker_footer_hint(keycap: &'static str, action: &'static str, palette: &BeepPalette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .child(
            div()
                .px(px(4.0))
                .rounded(px(RADIUS_XS))
                .border_1()
                .border_color(palette.border)
                .bg(palette.bg_elevated)
                .font_family(chrome_font())
                .text_size(px(10.5))
                .text_color(palette.muted)
                .child(keycap),
        )
        .child(
            div()
                .font_family(chrome_font())
                .text_size(px(11.0))
                .text_color(palette.dim)
                .child(action),
        )
}

fn picker_model_row(
    badge: Option<AnyElement>,
    label: &str,
    note: Option<&str>,
    selected: bool,
    highlighted: bool,
    palette: &BeepPalette,
) -> Div {
    let selected_fill = palette.selection();
    let hi_fill = palette.fg.opacity(0.08);
    let hi_border = palette.accent.opacity(0.45);
    let transparent_border = Hsla::default().opacity(0.0);
    let label_owned = label.to_owned();
    let label_debug = label.to_owned();

    div()
        .min_h(px(32.0))
        .flex_shrink_0()
        .mx(px(6.0))
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(RADIUS_SM))
        .border_1()
        .border_color(if highlighted {
            hi_border
        } else {
            transparent_border
        })
        .flex()
        .items_center()
        .gap(px(8.0))
        .min_w_0()
        .when(selected, |row| row.bg(selected_fill))
        .when(!selected && highlighted, |row| row.bg(hi_fill))
        .hover(move |row| {
            row.bg(if selected { selected_fill } else { hi_fill })
                .border_color(hi_border)
        })
        .when_some(badge, |row, icon| row.child(icon))
        .child(
            div()
                .debug_selector(move || format!("picker-label-{label_debug}"))
                .min_w_0()
                .truncate()
                .font_family(sans_font())
                .text_size(px(13.0))
                .text_color(palette.fg)
                .child(label_owned),
        )
        .child(div().flex_1())
        .when_some(note, |row, text| {
            row.child(
                div()
                    .min_w_0()
                    .max_w(px(150.0))
                    .truncate()
                    .font_family(sans_font())
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .child(text.to_owned()),
            )
        })
        .when(selected, |row| {
            row.child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icons::render_glyph(
                        icons::UiGlyph::Check,
                        12.0,
                        palette.accent,
                    )),
            )
        })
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
                    .font_family(chrome_font())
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
        self.read_allowed();
        let palette = BeepPalette::current(cx);
        let has_text = !self.input.read(cx).value().trim().is_empty();
        let has_images = !self.pending_images.is_empty();
        let has_content = has_text || has_images;
        let (agent_id, model_name, session_running) = self.active_session_meta();
        let active_effort = self.active_effort_for(&agent_id);
        let pill_model_label =
            format_model_pill_label(&model_name, &agent_id, active_effort.as_deref());

        let desired_placeholder = match self.picker.target {
            ComposerTarget::NewDraft { .. } => SharedString::from("Describe the task"),
            ComposerTarget::Existing { .. } => {
                SharedString::from(format!("Message {}", display_agent_name(&agent_id)))
            }
        };
        if self.placeholder != desired_placeholder {
            self.placeholder = desired_placeholder.clone();
            self.input.update(cx, |state, cx| {
                state.set_placeholder(desired_placeholder, window, cx);
            });
        }

        let is_existing = matches!(self.picker.target, ComposerTarget::Existing { .. });
        let desired_search_placeholder = if !is_existing {
            SharedString::from("Search models\u{2026}")
        } else {
            SharedString::from(format!(
                "Search {} models\u{2026}",
                display_agent_name(&agent_id)
            ))
        };
        if self.search_placeholder != desired_search_placeholder {
            self.search_placeholder = desired_search_placeholder.clone();
            self.search_input.update(cx, |state, cx| {
                state.set_placeholder(desired_search_placeholder, window, cx);
            });
        }
        let search_focused = self
            .search_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);

        let bar_bg = if palette.dark {
            palette.bg_surface.opacity(0.96)
        } else {
            palette.elevated
        };
        // Calm shows the caret alone; Linear lights the border too.
        let bar_border = if Skin::current() == Skin::Linear && self.is_input_focused(window, cx) {
            palette.accent.opacity(0.70)
        } else {
            palette.fg.opacity(0.16)
        };

        let muted = palette.muted;
        let hint_color = palette.dim;
        let composer = cx.weak_entity();
        let attach_btn = div()
            .debug_selector(|| "composer-attach-btn".into())
            .h(px(26.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .child(
                Button::new("composer-attach-btn")
                    .ghost()
                    .xsmall()
                    .size(px(24.0))
                    .rounded(px(RADIUS_XS))
                    .tooltip("Attach files")
                    .child(icons::render_glyph(icons::UiGlyph::Plus, 15.0, muted))
                    .dropdown_menu_with_anchor(gpui_kit::Anchor::BottomLeft, move |menu, _, _| {
                        let files = composer.clone();
                        let draw = composer.clone();
                        menu.item(PopupMenuItem::new("Files").on_click(move |_, window, cx| {
                            let _ = files.update(cx, |this, cx| {
                                this.prompt_attach_files(window, cx);
                            });
                        }))
                        .item(PopupMenuItem::new("Draw").on_click(move |_, _, cx| {
                            let _ = draw.update(cx, |_, cx| cx.emit(ComposerEvent::Draw));
                        }))
                    }),
            );

        let weak_for_paste = cx.weak_entity();
        let starting = matches!(self.picker.target, ComposerTarget::NewDraft { .. });
        let input_el = div()
            .flex_1()
            .min_w_0()
            .min_h(px(match (starting, self.compact) {
                (true, true) => 22.0,
                (true, false) => 58.0,
                (false, _) => 26.0,
            }))
            .flex()
            .map(|field| match starting {
                true => field.w_full().flex_none().items_start(),
                false => field.items_center(),
            })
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

        // A new conversation picks its machine in the same menu, which the button names when it
        // is not this computer.
        let elsewhere = matches!(self.picker.target, ComposerTarget::NewDraft { .. })
            .then(|| {
                self.picker
                    .machine_elsewhere(&self.controller.machines_arc())
            })
            .flatten();
        if self.picker.open_menu == Some(ComposerMenu::Machine) {
            let popover = self.render_machine_menu_popover(&palette, cx);
            right_controls = right_controls.child(deferred(popover).with_priority(20));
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
            .children(elsewhere.map(|machine| {
                div()
                    .max_w(px(140.0))
                    .truncate()
                    .font_family(sans_font())
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .child(format!("on {machine}"))
            }))
            .child(icons::chevron_down(palette.dim));

        if !model_menu_open {
            model_btn = model_btn.on_click(cx.listener(|this, _, window, cx| {
                this.toggle_menu(ComposerMenu::Model, window, cx);
            }));
        }

        // A new conversation has its field over the controls, a running one between them.
        let (attach_before, attach_after) = match starting {
            true => (None, Some(attach_btn)),
            false => (Some(attach_btn), None),
        };
        right_controls = right_controls
            .child(model_btn)
            .children(attach_after)
            .child(self.voice_controls.clone());

        let show_stop = !has_content && session_running;
        let enabled = has_content || show_stop;
        let (action_bg, action_fg) = if show_stop {
            (palette.fg.opacity(0.07), palette.fg)
        } else if enabled {
            (palette.accent, palette.on_accent)
        } else if palette.dark {
            (Hsla::from(rgb(0xffffff)).opacity(0.06), palette.dim)
        } else {
            (palette.active_pill, palette.dim)
        };
        let send_or_stop_btn = div()
            .id("composer-send-btn")
            .debug_selector(|| "composer-action".into())
            .size(px(CTL_HEIGHT_PX))
            .flex_shrink_0()
            .rounded(px(RADIUS_SM))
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

        // Return starts a new conversation, so its field has no button for it.
        if !starting {
            right_controls = right_controls.child(send_or_stop_btn);
        }

        let mut main_row = div()
            .relative()
            .w_full()
            .flex()
            .items_end()
            .map(|row| match starting {
                true => row.flex_col().gap(px(4.0)),
                false => row.flex_row().gap(px(8.0)),
            })
            .children(attach_before)
            .child(input_el)
            .child(right_controls);

        if model_menu_open {
            let popover = self.render_model_menu_popover(search_focused, &palette, cx);
            let anchor_overlay = div()
                .absolute()
                .bottom(px(34.0))
                .left(px(-12.0))
                .right(px(0.0))
                .flex()
                .justify_end()
                .child(popover);
            main_row = main_row.child(deferred(anchor_overlay).with_priority(20));
        }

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

        if !self.upload_choices.is_empty() {
            let mut choices = div()
                .flex()
                .gap(px(10.))
                .text_size(px(12.))
                .child(format!("Upload {} file(s)", self.upload_choices.len()));
            for (label, destination) in [
                ("Session folder", Some(UploadDestination::SessionFolder)),
                ("Temporary attachments", Some(UploadDestination::Temporary)),
                ("Cancel", None),
            ] {
                choices = choices.child(
                    div()
                        .id(label)
                        .cursor_pointer()
                        .text_color(palette.accent)
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let files = std::mem::take(&mut this.upload_choices);
                            this.attachment_notice = None;
                            if let Some(destination) = destination {
                                for path in files {
                                    this.upload_file(&path, destination, cx);
                                }
                            }
                            cx.notify();
                        })),
                );
            }
            container = container.child(choices);
        }
        if self
            .queued_send
            .as_ref()
            .is_some_and(|snapshot| *snapshot != self.send_snapshot(cx))
        {
            self.queued_send = None;
        }
        if self.queued_send.is_some() {
            container = container.child(
                div()
                    .id("cancel-queued-upload")
                    .text_size(px(12.))
                    .cursor_pointer()
                    .text_color(palette.accent)
                    .child("Sending after upload · Cancel send")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.queued_send = None;
                        cx.notify();
                    })),
            );
        } else if !self.uploads.is_empty() {
            container = container.child(
                div()
                    .text_size(px(11.))
                    .text_color(palette.muted)
                    .child("Uploading files. Press Send to queue this message."),
            );
        }
        for (&id, file) in &self.uploads {
            container = container.child(
                div()
                    .flex()
                    .gap(px(8.))
                    .items_center()
                    .text_size(px(12.))
                    .text_color(palette.fg)
                    .child(div().min_w_0().flex_1().truncate().child(file.name.clone()))
                    .child(format!("{}%", file.percent))
                    .child(
                        div()
                            .id(("cancel-upload", id))
                            .cursor_pointer()
                            .text_color(palette.accent)
                            .child("Cancel")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.uploads.remove(&id);
                                this.queued_send = None;
                                cx.notify();
                            })),
                    ),
            );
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

        // Under the field, only what needs the user. The other keys are in the shortcuts sheet.
        let stashed = (self.just_stashed || self.stash_panel.is_some()).then(|| {
            div().w_full().h(px(22.0)).px(px(4.0)).pt(px(5.0)).child(
                div()
                    .id("stash-toggle")
                    .text_size(px(11.))
                    .text_color(hint_color)
                    .cursor_pointer()
                    .child(if self.just_stashed {
                        "Stashed · Ctrl+P brings it back"
                    } else {
                        "Hide stashed messages"
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_stash(cx))),
            )
        });

        let stash = self.stash_panel.as_ref().map(|entries| {
            let mut panel = div()
                .id("stash-list")
                .max_h(px(180.))
                .overflow_y_scroll()
                .bg(palette.sheet)
                .text_color(palette.fg)
                .text_size(px(12.))
                .p(px(8.));
            panel =
                panel.child(
                    div()
                        .id("stash-save")
                        .cursor_pointer()
                        .text_color(palette.accent)
                        .child("Stash current draft   Ctrl+S")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.stash_draft(false, None, window, cx)
                        })),
                );
            if entries.is_empty() {
                panel = panel.child("No stashed drafts");
            }
            for (index, entry) in entries.iter().enumerate() {
                let id = entry.id.clone();
                let remove = id.clone();
                let label = if entry.text.trim().is_empty() {
                    entry
                        .images
                        .iter()
                        .chain(&entry.files)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                } else {
                    entry.text.clone()
                };
                panel = panel.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .py(px(4.))
                        .child(
                            div()
                                .id(("stash-pop", index))
                                .cursor_pointer()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(label)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.stash_draft(true, Some(&id), window, cx)
                                })),
                        )
                        .child(
                            div()
                                .id(("stash-delete", index))
                                .cursor_pointer()
                                .text_color(palette.muted)
                                .child("Remove")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.show_stash(Some(&remove), cx)
                                })),
                        ),
                );
            }
            panel
        });

        let steer_queue = self
            .active_queued_messages()
            .map(|(mid, sid, msgs)| self.render_steer_queue_bar(mid, sid, &msgs, &palette, cx));

        let mention_items = self.active_mention_items(cx);
        let mention_panel = (!mention_items.is_empty()).then(|| {
            let selected = self.mention_selected.min(mention_items.len() - 1);
            let mut panel = div()
                .id("composer-mention-menu")
                .mb(px(6.0))
                .max_h(px(220.0))
                .overflow_y_scroll()
                .rounded(px(RADIUS_SM))
                .border_1()
                .border_color(palette.border)
                .bg(palette.sheet)
                .p(px(4.0))
                .flex()
                .flex_col()
                .gap(px(2.0));
            for (idx, item) in mention_items.into_iter().enumerate() {
                let is_sel = idx == selected;
                let row_hover = palette.hover;
                panel = panel.child(
                    div()
                        .id(("composer-mention-item", idx))
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(RADIUS_XS))
                        .cursor_pointer()
                        .bg(if is_sel {
                            palette.hover
                        } else {
                            gpui_kit::transparent_black()
                        })
                        .hover(move |s| s.bg(row_hover))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.apply_mention_at(idx, window, cx);
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .font_family(chrome_font())
                                        .text_size(px(10.0))
                                        .text_color(palette.accent)
                                        .child(item.category),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(12.5))
                                        .text_color(palette.fg)
                                        .child(item.label),
                                ),
                        )
                        .child(
                            div()
                                .font_family(chrome_font())
                                .text_size(px(11.0))
                                .text_color(palette.dim)
                                .child(item.detail),
                        ),
                );
            }
            panel
        });

        let root_drop_accent = palette.accent;
        let root_drop_tint = palette.accent.opacity(0.04);
        div()
            .id("composer-root")
            .relative()
            .w_full()
            .rounded(px(10.0))
            .track_focus(&self.menu_focus)
            .capture_action(cx.listener(Self::handle_paste_action))
            .capture_action(cx.listener(Self::handle_move_up))
            .capture_key_up(cx.listener(|this, event: &KeyUpEvent, _, _| {
                if event.keystroke.key == "up" {
                    this.up_held = false;
                }
            }))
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
            .when_some(mention_panel, |root, panel| root.child(panel))
            .when_some(stash, |root, panel| root.child(panel))
            .when_some(steer_queue, |root, queue| root.child(queue))
            .child(container)
            .children(stashed)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ComposerMenu, ComposerPickerState, ComposerTarget, ModelSearch, RAIL_HARNESSES,
        available_models_for_agent, build_harness_rail, default_row_note_for_agent,
        display_agent_name, effort_note, efforts_for_agent, filter_picker_models,
        format_model_pill_label, keep_effort_for_agent, model_rows_for_agent, model_search,
        search_picker_rows, searched_harnesses, supports_fast_mode,
    };
    use beep_controller::state::{MachineSummary, ModelChoice, ModelNaming, ModelRules};
    use gpui_kit::{Keystroke, Modifiers};
    use std::collections::HashMap;

    #[cfg(debug_assertions)]
    #[gpui_kit::test]
    fn select_model_from_existing_session_menu_and_stop(cx: &mut gpui_kit::TestAppContext) {
        use super::Composer;
        use beep_controller::{AppController, AppPaths, NullSink, RowStatus};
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
            .expect("three-column model picker");
        let rail = cx
            .debug_bounds("composer-harness-rail")
            .expect("harness rail");
        let think_col = cx
            .debug_bounds("composer-thinking-col")
            .expect("thinking column");
        let foot = cx
            .debug_bounds("composer-model-picker-footer")
            .expect("picker footer");
        assert_eq!(menu.size.width, px(700.0));
        assert_eq!(menu.size.height, px(340.0));
        assert_eq!(rail.size.width, px(146.0));
        assert_eq!(think_col.size.width, px(184.0));
        assert_eq!(foot.size.height, px(30.0));
        assert!(composer.read_with(cx, |c, _| c.is_model_menu_open()));
        let default_row = cx
            .debug_bounds("composer-model-default")
            .expect("default row");
        let current = cx.debug_bounds("claude-sonnet-4-6").expect("current model");
        let choice = cx.debug_bounds("claude-opus-4-6").expect("other model");
        let label = cx
            .debug_bounds("picker-label-Claude Opus 4.6")
            .expect("model text");
        assert!(label.size.width > px(0.0) && label.size.height > px(0.0));
        assert!(choice.contains(&label.center()));
        assert!(choice.size.height >= px(32.0));
        assert!(
            default_row.bottom() <= current.top()
                && current.bottom() <= choice.top()
                && choice.bottom() < trigger.top()
        );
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
        assert!(!composer.read_with(cx, |c, _| c.is_model_menu_open()));
        let trigger = cx.debug_bounds("model-picker").expect("model chip");
        cx.simulate_click(trigger.center(), Modifiers::default());
        // Row 0 is `Default`, Row 1 is `claude-sonnet-4-6`: two `down` strokes + `enter` selects it.
        cx.simulate_keystrokes("down down enter");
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
        // One button holds the agent, the model and the machine.
        assert!(cx.debug_bounds("machine-picker").is_none());
        let agent = cx.debug_bounds("model-picker").expect("agent button");
        cx.simulate_click(agent.center(), Modifiers::default());
        let machine = cx.debug_bounds("machine-picker").expect("machine button");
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
        use beep_controller::{AppController, AppPaths, NullSink};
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
                composer
                    .input
                    .update(cx, |state, cx| state.set_selected_range(0..5, cx));
                composer.insert_dictated_text("  spoken text  ", window, cx);
                assert_eq!(
                    composer.input.read(cx).value().as_ref(),
                    "first\nsecond spoken text"
                );
            });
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
    fn stash_is_project_scoped_and_swaps_atomically() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("prompt-stash.sqlite");
        let draft = |text: &str| super::Message {
            text: text.into(),
            images: vec![],
            files: vec![],
            paths: vec![],
        };
        super::swap_stash(&path, "a", false, None, Some(&draft("first")))?;
        assert!(super::swap_stash(&path, "b", true, None, None).is_err());
        assert!(super::swap_stash(&path, "a", true, None, Some(&draft(""))).is_err());
        assert_eq!(
            super::swap_stash(&path, "a", true, None, Some(&draft("second")))?.0,
            "first"
        );
        let id = super::put_stash(&super::open_stash(&path)?, "a", &draft("third"))?;
        assert!(super::swap_stash(&path, "b", true, Some(&id), None).is_err());
        assert_eq!(
            super::swap_stash(&path, "a", true, Some(&id), None)?.0,
            "third"
        );
        assert_eq!(super::swap_stash(&path, "a", true, None, None)?.0, "second");
        assert!(super::swap_stash(&path, "a", true, None, None).is_err());
        Ok(())
    }

    #[test]
    fn a_draft_starts_only_what_its_project_allows() {
        let catalog = ["claude", "codex", "pi"].map(|agent| ModelChoice {
            agent: agent.to_owned(),
            model_id: format!("{agent}-one"),
            label: agent.to_owned(),
        });
        let draft = ComposerTarget::NewDraft {
            project_id: Some("widget".to_owned()),
            cwd: None,
        };
        let mut picker = ComposerPickerState::new(draft, &[]);
        picker.select_model(0, &catalog);
        assert_eq!(
            picker.resolved_agent_and_model(&catalog),
            ("claude".to_owned(), Some("claude-one".to_owned()))
        );

        picker.allowed = Some(vec!["codex".to_owned(), "mine".to_owned()]);

        let (agent, model) = picker.resolved_agent_and_model(&catalog);
        assert_eq!((agent.as_str(), model), ("codex", None));
        let rail = build_harness_rail(&catalog, &agent, false, picker.allowed.as_deref());
        let offered: Vec<&str> = rail.iter().map(|item| item.agent.as_str()).collect();
        assert_eq!(offered, ["codex"]);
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
        let rail_draft = build_harness_rail(&catalog, "claude", false, None);
        assert_eq!(rail_draft[0].agent, "claude");
        assert!(rail_draft[0].active);
        assert!(rail_draft.iter().all(|r| r.enabled));

        let rail_existing = build_harness_rail(&catalog, "claude", true, None);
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
                agents: None,
                node: None,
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
                agents: None,
                node: None,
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
        // Without a pick the agent runs its default, not the first model of the list.
        assert_eq!(
            picker.resolved_agent_and_model(&models),
            ("claude".to_owned(), None)
        );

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
        picker.highlighted_row_key = Some("claude/claude-sonnet-4-6/".to_owned());
        assert!(picker.set_target(ComposerTarget::Existing {
            machine_id: "local-box".to_owned(),
            session_id: "sess-1".to_owned(),
        }));
        assert_eq!(picker.open_menu, None);
        assert_eq!(picker.highlighted_row_key, None);
    }

    #[test]
    fn model_search_cross_harness_effort_parsing_default_row_and_twins_notes() {
        let offered = vec![
            "claude".to_owned(),
            "codex".to_owned(),
            "agy".to_owned(),
            "pi".to_owned(),
            "flsh".to_owned(),
            "opencode".to_owned(),
            "hermes".to_owned(),
        ];

        // 1. Per-harness effort lists and `effort_note`.
        let to_vals = |agent: &str| -> Vec<&'static str> {
            efforts_for_agent(agent).iter().map(|e| e.value).collect()
        };
        assert_eq!(
            to_vals("claude"),
            vec!["low", "medium", "high", "xhigh", "max"]
        );
        assert_eq!(
            to_vals("codex"),
            vec![
                "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"
            ]
        );
        assert_eq!(
            to_vals("agy"),
            vec!["low", "medium", "high", "xhigh", "max"]
        );
        assert_eq!(
            to_vals("pi"),
            vec!["off", "minimal", "low", "medium", "high", "xhigh", "max"]
        );
        assert_eq!(to_vals("flsh"), vec!["off", "low", "medium", "high"]);
        assert!(efforts_for_agent("opencode").is_empty());
        assert!(efforts_for_agent("hermes").is_empty());
        assert_eq!(
            effort_note("OpenCode"),
            "OpenCode has no thinking setting Beep can pass."
        );
        assert_eq!(
            effort_note("Hermes"),
            "Hermes has no thinking setting Beep can pass."
        );

        // 2. Exact `RAIL` ordering: `["claude", "codex", "agy", "pi", "flsh"]` followed by extras.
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
            ModelChoice {
                agent: "hermes".to_owned(),
                model_id: "hermes-3-70b".to_owned(),
                label: "Hermes 3 70B".to_owned(),
            },
            ModelChoice {
                agent: "opencode".to_owned(),
                model_id: "anthropic/claude-sonnet-4-6".to_owned(),
                label: "Claude Sonnet 4.6".to_owned(),
            },
        ];
        let rail = build_harness_rail(&catalog, "claude", false, None);
        let rail_slugs: Vec<&str> = rail.iter().map(|r| r.agent.as_str()).collect();
        assert_eq!(&rail_slugs[..5], RAIL_HARNESSES);
        assert_eq!(&rail_slugs[5..], &["hermes", "opencode"]);

        // 3. `model_search` harness extraction + `searched_harnesses` cross-harness vs effort-only scoping.
        assert_eq!(
            model_search("codex gpt", &offered),
            ModelSearch {
                agent: Some("codex".to_owned()),
                words: "gpt".to_owned(),
            }
        );
        assert_eq!(
            model_search("opus 5.5 high", &offered),
            ModelSearch {
                agent: None,
                words: "opus 5.5 high".to_owned(),
            }
        );
        let effort_only = model_search("high", &offered);
        assert_eq!(
            searched_harnesses(&effort_only, "claude", &offered),
            vec!["claude".to_owned()]
        );
        let cross_model = model_search("opus 5.5 high", &offered);
        assert_eq!(searched_harnesses(&cross_model, "agy", &offered), offered);

        // 4. Cross-harness search + `-`/`_` -> `.` normalization + inline effort parsing:
        //    - `"opus 5.5 high"` while active on `agy` finds Claude Opus 5.5 with `effort = Some("high")`.
        let (opus_high_rows, opus_high_note) = search_picker_rows(
            &catalog,
            &HashMap::new(),
            "agy",
            "opus 5.5 high",
            &offered,
            true,
        );
        assert_eq!(opus_high_note, "");
        assert_eq!(opus_high_rows.len(), 1);
        assert_eq!(opus_high_rows[0].agent, "claude");
        assert_eq!(opus_high_rows[0].value, "claude-opus-5-5");
        assert_eq!(opus_high_rows[0].label, "Claude Opus 5.5 \u{00b7} High");
        assert_eq!(opus_high_rows[0].effort.as_deref(), Some("high"));
        assert_eq!(opus_high_rows[0].note, "");

        //    - Prefix `"opus 5.5 h"` also resolves `effort = Some("high")`.
        let (opus_prefix_rows, _) = search_picker_rows(
            &catalog,
            &HashMap::new(),
            "codex",
            "opus 5.5 h",
            &offered,
            true,
        );
        assert_eq!(opus_prefix_rows.len(), 1);
        assert_eq!(opus_prefix_rows[0].value, "claude-opus-5-5");
        assert_eq!(opus_prefix_rows[0].effort.as_deref(), Some("high"));

        //    - `"5.5"` matches `"claude-opus-5-5"` even when label has no `"5.5"`.
        let slug_only_catalog = vec![ModelChoice {
            agent: "claude".to_owned(),
            model_id: "claude-opus-5-5".to_owned(),
            label: "Claude Opus".to_owned(),
        }];
        let (dot_rows, _) = search_picker_rows(
            &slug_only_catalog,
            &HashMap::new(),
            "claude",
            "5.5",
            &offered,
            true,
        );
        assert_eq!(dot_rows.len(), 1);
        assert_eq!(dot_rows[0].value, "claude-opus-5-5");

        let rules: HashMap<String, ModelRules> = [("agy", "Gemini 4 Neon"), ("codex", "GPT-5.4")]
            .into_iter()
            .map(|(agent, default)| {
                let rules = ModelRules {
                    naming: ModelNaming::Listed { others: false },
                    default: Some(default.to_owned()),
                };
                (agent.to_owned(), rules)
            })
            .collect();

        //    - `"codex gpt"` filters strictly to `codex` and sorts explicit `gpt-5.4` ahead of
        //      query-matched `Default` (whose resolved note is `"GPT-5.4"`).
        let (codex_rows, _) =
            search_picker_rows(&catalog, &rules, "claude", "codex gpt", &offered, true);
        assert_eq!(codex_rows.len(), 2);
        assert_eq!(codex_rows[0].agent, "codex");
        assert_eq!(codex_rows[0].value, "gpt-5.4");
        assert_eq!(codex_rows[0].note, "");
        assert_eq!(codex_rows[1].agent, "codex");
        assert_eq!(codex_rows[1].value, "");
        assert_eq!(codex_rows[1].label, "Default");
        assert_eq!(codex_rows[1].note, "GPT-5.4");

        //    - A name outside the list is offered only where the agent takes one, and any
        //      name where it lists none.
        let typed = |naming: ModelNaming, query: &str| {
            let rules = ModelRules {
                naming,
                default: None,
            };
            search_picker_rows(
                &slug_only_catalog,
                &HashMap::from([("claude".to_owned(), rules)]),
                "claude",
                query,
                &offered,
                false,
            )
        };
        let (rows, _) = typed(ModelNaming::Listed { others: true }, "my-model");
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].label.as_str(), rows[0].note.as_str()),
            ("Use my-model", "not listed")
        );
        let (rows, note) = typed(ModelNaming::Listed { others: false }, "my-model");
        assert!(rows.is_empty());
        assert_eq!(note, "No model matches.");
        let (rows, _) = typed(ModelNaming::Listed { others: true }, "two words");
        assert!(rows.is_empty());
        let (rows, _) = typed(ModelNaming::Named, "my-model");
        assert_eq!(rows[0].value, "my-model");
        assert_eq!(rows[0].note, "use this name");
        assert_eq!(
            typed(ModelNaming::Named, "").1,
            "Type a model name to use it."
        );

        // 5. `Default` row resolution & `twins` note disambiguation (no raw slugs on unique models!).
        assert_eq!(default_row_note_for_agent("agy", &rules), "Gemini 4 Neon");
        assert_eq!(default_row_note_for_agent("pi", &rules), "its own");

        let (agy_rows, agy_note) = model_rows_for_agent("agy", &catalog, &rules, "");
        assert_eq!(agy_note, "");
        assert_eq!(agy_rows.len(), 2);
        assert_eq!(agy_rows[0].value, "");
        assert_eq!(agy_rows[0].label, "Default");
        assert_eq!(agy_rows[0].note, "Gemini 4 Neon");
        assert_eq!(agy_rows[1].value, "gemini-4-neon");
        assert_eq!(agy_rows[1].label, "Gemini 4 Neon");
        assert_eq!(agy_rows[1].note, "", "unique model must not show raw slug");

        let (pi_rows, pi_note) = model_rows_for_agent("pi", &catalog, &rules, "");
        assert_eq!(pi_rows.len(), 1);
        assert_eq!(pi_rows[0].label, "Default");
        assert_eq!(pi_rows[0].note, "its own");
        assert_eq!(pi_note, "Asking the machine which models it has\u{2026}");

        let twins_catalog = vec![
            // Unique bare model: empty note (no raw slug).
            ModelChoice {
                agent: "flsh".to_owned(),
                model_id: "kimi-k2".to_owned(),
                label: "Kimi K2".to_owned(),
            },
            // Unique model under a provider: note is ONLY the provider.
            ModelChoice {
                agent: "flsh".to_owned(),
                model_id: "anthropic:claude-sonnet-4-6".to_owned(),
                label: "Claude Sonnet 4.6".to_owned(),
            },
            // Twins sharing the exact same display name AND provider: disambiguated with `provider · id`.
            ModelChoice {
                agent: "flsh".to_owned(),
                model_id: "openrouter:deepseek/deepseek-r1".to_owned(),
                label: "DeepSeek R1".to_owned(),
            },
            ModelChoice {
                agent: "flsh".to_owned(),
                model_id: "openrouter:tngtech/deepseek-r1".to_owned(),
                label: "DeepSeek R1".to_owned(),
            },
            // Same display name under a DIFFERENT provider: not twins, so note is ONLY `"together"`.
            ModelChoice {
                agent: "flsh".to_owned(),
                model_id: "together:deepseek-ai/deepseek-r1".to_owned(),
                label: "DeepSeek R1".to_owned(),
            },
        ];
        let (flsh_rows, _) = model_rows_for_agent("flsh", &twins_catalog, &rules, "");
        assert_eq!(flsh_rows.len(), 6);
        assert_eq!(flsh_rows[1].label, "Kimi K2");
        assert_eq!(flsh_rows[1].note, "");
        assert_eq!(flsh_rows[2].label, "Claude Sonnet 4.6");
        assert_eq!(flsh_rows[2].note, "anthropic");
        assert_eq!(flsh_rows[3].label, "DeepSeek R1");
        assert_eq!(
            flsh_rows[3].note,
            "openrouter \u{00b7} openrouter:deepseek/deepseek-r1"
        );
        assert_eq!(flsh_rows[4].label, "DeepSeek R1");
        assert_eq!(
            flsh_rows[4].note,
            "openrouter \u{00b7} openrouter:tngtech/deepseek-r1"
        );
        assert_eq!(flsh_rows[5].label, "DeepSeek R1");
        assert_eq!(flsh_rows[5].note, "together");
    }

    #[cfg(debug_assertions)]
    #[gpui_kit::test]
    fn search_query_with_inline_effort_applies_both_cross_harness_model_and_effort_on_enter(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use super::Composer;
        use beep_controller::{AppController, AppPaths, NullSink};
        use gpui_kit::{
            AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
            Window, div,
        };
        use std::sync::Arc;

        struct Host(Entity<Composer>);
        impl Render for Host {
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

        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply_beep_theme(true, cx);
        });

        let handle = controller.clone();
        let (root, cx) = cx.add_window_view(move |window, cx| {
            Host(cx.new(|cx| {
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

        // Open picker (starts on Claude), switch rail to Hermes to verify empty thinking note,
        // then type cross-harness + inline effort query `"opus 4.6 max"` and press Enter.
        let trigger = cx.debug_bounds("model-picker").expect("model chip");
        cx.simulate_click(trigger.center(), Modifiers::default());
        let hermes_rail = cx
            .debug_bounds("composer-rail-hermes")
            .expect("hermes rail");
        cx.simulate_click(hermes_rail.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("composer-thinking-empty-note").is_some());

        cx.update(|window, cx| {
            composer.update(cx, |composer, cx| {
                composer.search_input.update(cx, |state, cx| {
                    state.set_value("opus 4.6 max".to_owned(), window, cx);
                });
            });
        });
        cx.run_until_parked();
        assert!(
            cx.debug_bounds("picker-label-Claude Opus 4.6 \u{00b7} Max")
                .is_some()
        );

        cx.simulate_keystrokes("enter");
        cx.run_until_parked();

        composer.read_with(cx, |composer, _| {
            assert!(!composer.is_model_menu_open());
            let (agent, model_name, _) = composer.active_session_meta();
            let eff = composer.active_effort_for(&agent);
            assert_eq!(agent, "claude");
            assert_eq!(
                format_model_pill_label(&model_name, &agent, eff.as_deref()),
                "Max Claude Opus 4.6"
            );
        });
    }

    #[test]
    fn expanding_pastes_preserves_literal_marker_text_in_the_clipboard() {
        let pastes = vec![
            ("[one]".into(), "literal [two]".into()),
            ("[two]".into(), "second".into()),
        ];
        assert_eq!(
            super::expand_pastes("[two] [one]", &pastes),
            "second literal [two]"
        );
        assert_eq!(super::expand_pastes("removed", &pastes), "removed");
    }

    #[test]
    fn bayer_reveal_scan_resolves_centered_image_in_skin_colors() {
        use super::{REVEAL_H, REVEAL_W, cover_crop_reveal, render_bayer_reveal_frame};

        let wide = image::DynamicImage::ImageRgba8(image::RgbaImage::from_fn(
            REVEAL_W + 80,
            REVEAL_H,
            |x, _| {
                image::Rgba(if (40..40 + REVEAL_W).contains(&x) {
                    [128, 128, 128, 255]
                } else {
                    [255, 0, 0, 255]
                })
            },
        ));
        let source = cover_crop_reveal(&wide);
        assert_eq!(source.dimensions(), (REVEAL_W, REVEAL_H));
        assert!(source.pixels().all(|pixel| pixel.0 == [128, 128, 128, 255]));

        let paper = [24, 28, 32];
        let ink = [228, 230, 235];
        let paper_bgra = [32, 28, 24, 255];
        let ink_bgra = [235, 230, 228, 255];
        let start = render_bayer_reveal_frame(&source, 0.0, paper, ink);
        let middle = render_bayer_reveal_frame(&source, 0.5, paper, ink);
        let end = render_bayer_reveal_frame(&source, 1.0, paper, ink);
        let start = start.as_bytes(0).expect("start frame");
        let middle = middle.as_bytes(0).expect("middle frame");
        let end = end.as_bytes(0).expect("final frame");

        assert_eq!(&start[..4], &paper_bgra);
        assert_eq!(&start[16 * 4..17 * 4], &ink_bgra);
        let scan_pixel = |y: u32| {
            let offset = ((y * REVEAL_W + 16) * 4) as usize;
            &start[offset..offset + 4]
        };
        assert_eq!(scan_pixel(32), &ink_bgra);
        assert_eq!(scan_pixel(48), &paper_bgra);
        assert!(
            start
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == paper_bgra || *p == ink_bgra)
        );
        assert_eq!(&start[start.len() - 4..], &paper_bgra);
        assert_ne!(middle, start);
        assert_ne!(middle, end);
        assert_eq!(&middle[..4], &[133, 129, 126, 255]);
        assert_eq!(&middle[middle.len() - 4..], &paper_bgra);
        assert_eq!(end, source.as_raw());
    }

    #[test]
    fn bayer_reveal_preserves_bgra_order_and_final_alpha() {
        use super::render_bayer_reveal_frame;

        let source = image::RgbaImage::from_fn(2, 1, |x, _| {
            image::Rgba(if x == 0 {
                [255, 0, 0, 192]
            } else {
                [0, 0, 255, 255]
            })
        });
        let rendered = render_bayer_reveal_frame(&source, 1.0, [0; 3], [255; 3]);
        assert_eq!(
            rendered.as_bytes(0),
            Some([0, 0, 255, 192, 255, 0, 0, 255].as_slice())
        );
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
        use beep_controller::state::SendPromptRequest;
        use beep_controller::{AppController, AppPaths, NullSink, RowStatus};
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
        cx.update(|window, cx| {
            composer.update(cx, |composer, cx| composer.submit(window, cx));
        });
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
            assert!(composer.read(cx).is_input_focused(window, cx));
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
