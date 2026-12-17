//! Native GPUI parser and renderer for Beep's declarative OpenUI blocks.
//!
//! Aligns Cards, Stats, Tables, BarCharts, StatusLists, Callouts, Tabs, Forms, Badges,
//! and Buttons with original Beep's Linear-dark styling (`#151617` surfaces,
//! `1px solid #212226` hairlines, `4px` corners, `10px` uppercase mono dim labels,
//! `FontWeight::NORMAL` body and table rows, tabular mono metrics, subtle hairline tabs,
//! `26px` `#1b1c1f` secondary and `#5e6ad2` primary buttons, and `2px` left-accent Callouts).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use beep_app::RowStatus;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::{
    AnyElement, App, ElementId, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, px, relative, rgb,
};
use serde_json::Value;

use crate::icons;
use crate::status::render_status_indicator;
use crate::theme::{BeepPalette, CTL_HEIGHT_PX, mono_font, sans_font};

const MAX_DSL_STATEMENTS: usize = 512;
const MAX_DSL_DEPTH: usize = 16;
const MAX_OPENUI_NODES: usize = 256;

/// Corner radius for OpenUI cards, stat tiles, tables, charts, callouts, forms, and buttons (`4px`).
pub const OPENUI_CORNER_RADIUS_PX: f32 = 4.0;

/// Compact badge chip corner radius (`3px`).
const OPENUI_BADGE_RADIUS_PX: f32 = 3.0;

/// Bar chart track corner radius (`2px`).
const OPENUI_BAR_TRACK_RADIUS_PX: f32 = 2.0;

/// Uppercase monospace dim label font size (`10px`).
pub const OPENUI_LABEL_FONT_PX: f32 = 10.0;

/// Standard OpenUI button and single-line control height (`26px`).
pub const OPENUI_BUTTON_HEIGHT_PX: f32 = CTL_HEIGHT_PX;

/// White foreground rendered on `#5e6ad2` primary action buttons.
const ON_PRIMARY_HEX: u32 = 0xFFFFFF;

/// Semantic tone used across OpenUI stats, status rows, text, badges, charts, and callouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OpenUiTone {
    #[default]
    Neutral,
    Muted,
    Mono,
    Ok,
    Warn,
    Err,
    Accent,
}

impl OpenUiTone {
    /// Parses a tone identifier leniently from JSON or OpenUI DSL strings.
    pub fn from_label(raw: Option<&str>, fallback: Self) -> Self {
        let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            return fallback;
        };
        match s.to_ascii_lowercase().as_str() {
            "ok" | "success" | "green" | "pass" => Self::Ok,
            "warn" | "warning" | "yellow" | "needs_you" => Self::Warn,
            "err" | "error" | "danger" | "red" | "fail" | "failed" => Self::Err,
            "muted" | "dim" | "secondary" => Self::Muted,
            "mono" | "code" => Self::Mono,
            "info" | "accent" => Self::Accent,
            "neutral" => Self::Neutral,
            _ => fallback,
        }
    }

    /// Maps a tone to the single-slot `RowStatus` indicator.
    pub const fn to_row_status(self) -> RowStatus {
        match self {
            Self::Ok => RowStatus::Unread,
            Self::Warn => RowStatus::NeedsYou,
            Self::Err => RowStatus::Failed,
            Self::Neutral | Self::Muted | Self::Mono | Self::Accent => RowStatus::Idle,
        }
    }
}

fn is_known_tone_label(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "ok" | "success"
            | "green"
            | "pass"
            | "warn"
            | "warning"
            | "yellow"
            | "needs_you"
            | "err"
            | "error"
            | "danger"
            | "red"
            | "fail"
            | "failed"
            | "muted"
            | "dim"
            | "secondary"
            | "mono"
            | "code"
            | "info"
            | "accent"
            | "neutral"
    )
}

/// Visual prominence of an OpenUI action button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OpenUiButtonVariant {
    Primary,
    #[default]
    Secondary,
    Quiet,
    Danger,
}

impl OpenUiButtonVariant {
    pub fn from_label(raw: Option<&str>) -> Option<Self> {
        match raw?.trim().to_ascii_lowercase().as_str() {
            "primary" => Some(Self::Primary),
            "secondary" => Some(Self::Secondary),
            "quiet" | "ghost" => Some(Self::Quiet),
            "danger" | "destructive" => Some(Self::Danger),
            _ => None,
        }
    }
}

/// Layout direction for an `OpenUiNode::Stack`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StackDirection {
    #[default]
    Column,
    Row,
}

/// One metric cell inside an [`OpenUiNode::StatGrid`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenUiStat {
    pub label: String,
    pub value: String,
    pub detail: Option<String>,
    pub tone: OpenUiTone,
}

/// One status item inside an [`OpenUiNode::StatusList`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenUiStatusItem {
    pub title: String,
    pub subtitle: Option<String>,
    pub badge: Option<String>,
    pub tone: OpenUiTone,
}

/// One horizontal metric or before/after comparison bar inside an [`OpenUiNode::BarChart`].
#[derive(Debug, Clone)]
pub struct OpenUiBar {
    pub label: String,
    pub value: f64,
    pub previous: Option<f64>,
    pub tone: OpenUiTone,
}

impl PartialEq for OpenUiBar {
    fn eq(&self, other: &Self) -> bool {
        let norm = |n: f64| {
            if n == 0.0 {
                0.0f64.to_bits()
            } else {
                n.to_bits()
            }
        };
        self.label == other.label
            && norm(self.value) == norm(other.value)
            && self.previous.map(norm) == other.previous.map(norm)
            && self.tone == other.tone
    }
}

impl Eq for OpenUiBar {}

/// One tab pane inside an [`OpenUiNode::Tabs`] container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenUiTab {
    pub id: String,
    pub label: String,
    pub count: Option<String>,
    pub children: Vec<OpenUiNode>,
}

/// Interactive form field inside an [`OpenUiNode::Form`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenUiFormField {
    Input {
        name: String,
        label: String,
        default_value: String,
        placeholder: String,
        required: bool,
    },
    TextArea {
        name: String,
        label: String,
        default_value: String,
        placeholder: String,
        rows: usize,
        required: bool,
    },
    Select {
        name: String,
        label: String,
        options: Vec<String>,
        default_value: String,
    },
    Toggle {
        name: String,
        label: String,
        description: Option<String>,
        default_value: bool,
    },
}

impl OpenUiFormField {
    pub fn name(&self) -> &str {
        match self {
            Self::Input { name, .. }
            | Self::TextArea { name, .. }
            | Self::Select { name, .. }
            | Self::Toggle { name, .. } => name,
        }
    }

    fn with_label(mut self, next_label: String) -> Self {
        match &mut self {
            Self::Input { label, .. }
            | Self::TextArea { label, .. }
            | Self::Select { label, .. }
            | Self::Toggle { label, .. } => *label = next_label,
        }
        self
    }
}

/// Typed field value submitted from an [`OpenUiNode::Form`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenUiFormValue {
    Text(String),
    Bool(bool),
}

/// Interactive button inside an [`OpenUiNode::ActionRow`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenUiAction {
    pub id: String,
    pub label: String,
    pub prompt: String,
    pub variant: OpenUiButtonVariant,
}

/// Declarative OpenUI AST node rendered natively in GPUI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenUiNode {
    Card {
        title: Option<String>,
        subtitle: Option<String>,
        children: Vec<OpenUiNode>,
    },
    StatGrid {
        columns: usize,
        stats: Vec<OpenUiStat>,
    },
    StatusList {
        items: Vec<OpenUiStatusItem>,
    },
    Table {
        columns: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    BarChart {
        title: String,
        bars: Vec<OpenUiBar>,
    },
    Callout {
        title: Option<String>,
        text: String,
        tone: OpenUiTone,
    },
    Tabs {
        tabs: Vec<OpenUiTab>,
        active: usize,
    },
    Form {
        name: String,
        fields: Vec<OpenUiFormField>,
        submit_label: String,
    },
    ActionRow {
        actions: Vec<OpenUiAction>,
    },
    Stack {
        direction: StackDirection,
        children: Vec<OpenUiNode>,
    },
    Heading {
        title: String,
        subtitle: Option<String>,
    },
    Text {
        text: String,
        tone: OpenUiTone,
    },
    Badge {
        text: String,
        tone: OpenUiTone,
    },
    KeyValue {
        label: String,
        value: String,
        tone: OpenUiTone,
    },
    Divider,
}

/// Parsed top-level declarative OpenUI document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenUiDoc {
    pub title: Option<String>,
    pub blocks: Vec<OpenUiNode>,
}

/// Callback invoked when the user clicks an [`OpenUiAction`] button or submits a form.
pub type OpenUiActionCallback = Rc<dyn Fn(OpenUiAction, &mut Window, &mut App)>;

/// Formats a form submission into the session prompt format (`Form <name>:\n- <field>: <value>`).
pub fn format_openui_form(name: &str, values: &[(String, OpenUiFormValue)]) -> String {
    if values.is_empty() {
        return format!("Submitted form {name}.");
    }
    let mut out = format!("Form {name}:");
    for (key, value) in values {
        let formatted = match value {
            OpenUiFormValue::Text(s) => s.as_str(),
            OpenUiFormValue::Bool(true) => "yes",
            OpenUiFormValue::Bool(false) => "no",
        };
        out.push_str("\n- ");
        out.push_str(key);
        out.push_str(": ");
        out.push_str(formatted);
    }
    out
}

/// Parses a JSON or OpenUI DSL block (optionally wrapped in markdown ```` ```openui ```` fences)
/// into a validated [`OpenUiDoc`].
pub fn parse_openui_block(src: &str) -> Result<OpenUiDoc, String> {
    let body = strip_code_fence(src).trim();
    if body.is_empty() {
        return Err("OpenUI block is empty".to_owned());
    }

    if body.starts_with('{') || body.starts_with('[') {
        return parse_json_openui(body);
    }

    parse_dsl_openui(body)
}

/// Extracts and parses every fenced ```` ```openui ```` block inside a Markdown message.
pub fn extract_fenced_openui_blocks(markdown: &str) -> Vec<Result<OpenUiDoc, String>> {
    let mut results = Vec::new();
    let mut in_block = false;
    let mut current = String::new();

    for line in markdown.lines() {
        let trimmed = line.trim();
        if !in_block {
            if let Some(rest) = trimmed.strip_prefix("```") {
                let tag = rest.trim();
                if tag.eq_ignore_ascii_case("openui") || tag.eq_ignore_ascii_case("openui-lang") {
                    in_block = true;
                    current.clear();
                }
            }
        } else if trimmed.starts_with("```") {
            results.push(parse_openui_block(&current));
            in_block = false;
            current.clear();
        } else {
            if !current.is_empty() {
                current.push('\n');
            }
            current.push_str(line);
        }
    }

    results
}

fn strip_code_fence(src: &str) -> &str {
    let trimmed = src.trim();
    let Some(after_open) = trimmed.strip_prefix("```") else {
        return trimmed;
    };
    let Some(newline_pos) = after_open.find('\n') else {
        return trimmed;
    };
    let inner = &after_open[newline_pos + 1..];
    inner
        .strip_suffix("```")
        .map_or(inner, |without_close| without_close)
}

// ---------------------------------------------------------------------------
// JSON parser
// ---------------------------------------------------------------------------

fn parse_json_openui(src: &str) -> Result<OpenUiDoc, String> {
    let root: Value =
        serde_json::from_str(src).map_err(|err| format!("Invalid OpenUI JSON: {err}"))?;
    let mut budget = MAX_OPENUI_NODES;

    match &root {
        Value::Array(items) => {
            let mut blocks = Vec::new();
            for item in items {
                blocks.push(parse_json_node(item, &mut budget)?);
            }
            if blocks.is_empty() {
                return Err("OpenUI JSON array contains no blocks".to_owned());
            }
            Ok(OpenUiDoc {
                title: None,
                blocks,
            })
        }
        Value::Object(map) => {
            let has_type = map.contains_key("type") || map.contains_key("kind");
            if !has_type
                && let Some(arr) = map
                    .get("blocks")
                    .or_else(|| map.get("nodes"))
                    .or_else(|| map.get("children"))
                    .and_then(Value::as_array)
            {
                let mut blocks = Vec::new();
                for item in arr {
                    blocks.push(parse_json_node(item, &mut budget)?);
                }
                if blocks.is_empty() {
                    return Err("OpenUI document contains no blocks".to_owned());
                }
                return Ok(OpenUiDoc {
                    title: json_opt_string(map.get("title")),
                    blocks,
                });
            }

            let node = parse_json_node(&root, &mut budget)?;
            Ok(doc_from_root_node(node))
        }
        _ => Err("OpenUI JSON root must be an object or array".to_owned()),
    }
}

fn normalize_kind_key(raw: &str) -> String {
    raw.chars()
        .filter(|c| *c != '_' && *c != '-')
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn parse_json_node(val: &Value, budget: &mut usize) -> Result<OpenUiNode, String> {
    if *budget == 0 {
        return Err("OpenUI node budget exceeded".to_owned());
    }
    *budget -= 1;

    let obj = val
        .as_object()
        .ok_or_else(|| "OpenUI block must be a JSON object".to_owned())?;

    let raw_kind = obj
        .get("type")
        .or_else(|| obj.get("kind"))
        .and_then(Value::as_str)
        .ok_or_else(|| "OpenUI JSON object is missing `type` or `kind`".to_owned())?;

    let normalized = normalize_kind_key(raw_kind);

    match normalized.as_str() {
        "card" => {
            let title = json_opt_string(obj.get("title"));
            let subtitle = json_opt_string(obj.get("subtitle"));
            let mut children = Vec::new();
            if let Some(arr) = obj
                .get("children")
                .or_else(|| obj.get("blocks"))
                .and_then(Value::as_array)
            {
                for item in arr {
                    children.push(parse_json_node(item, budget)?);
                }
            } else if let Some(body) = json_opt_string(obj.get("text").or_else(|| obj.get("body")))
            {
                children.push(OpenUiNode::Text {
                    text: body,
                    tone: OpenUiTone::from_label(
                        json_opt_string(obj.get("tone")).as_deref(),
                        OpenUiTone::Neutral,
                    ),
                });
            }
            Ok(OpenUiNode::Card {
                title,
                subtitle,
                children,
            })
        }
        "statgrid" | "stats" | "grid" => {
            let raw_cols = obj.get("columns").and_then(Value::as_u64).unwrap_or(0) as usize;
            if let Some(list) = obj
                .get("stats")
                .or_else(|| obj.get("items"))
                .and_then(Value::as_array)
            {
                let mut stats = Vec::with_capacity(list.len());
                for item in list {
                    stats.push(parse_json_stat(item)?);
                }
                if stats.is_empty() {
                    return Err("StatGrid requires at least one stat".to_owned());
                }
                let columns = normalize_grid_columns(raw_cols, stats.len());
                return Ok(OpenUiNode::StatGrid { columns, stats });
            }

            if let Some(arr) = obj.get("children").and_then(Value::as_array) {
                let all_stats = !arr.is_empty()
                    && arr.iter().all(|entry| {
                        entry
                            .as_object()
                            .and_then(|m| m.get("type").or_else(|| m.get("kind")))
                            .and_then(Value::as_str)
                            .is_some_and(|k| {
                                matches!(normalize_kind_key(k).as_str(), "stat" | "statcard")
                            })
                    });
                if all_stats {
                    let mut stats = Vec::with_capacity(arr.len());
                    for item in arr {
                        stats.push(parse_json_stat(item)?);
                    }
                    let columns = normalize_grid_columns(raw_cols, stats.len());
                    return Ok(OpenUiNode::StatGrid { columns, stats });
                }

                let mut children = Vec::with_capacity(arr.len());
                for item in arr {
                    children.push(parse_json_node(item, budget)?);
                }
                return Ok(OpenUiNode::Stack {
                    direction: StackDirection::Row,
                    children,
                });
            }

            Err("StatGrid requires a `stats` or `items` array".to_owned())
        }
        "stat" | "statcard" => {
            let stat = parse_json_stat(val)?;
            Ok(OpenUiNode::StatGrid {
                columns: 1,
                stats: vec![stat],
            })
        }
        "statuslist" | "list" => {
            let list = obj
                .get("items")
                .or_else(|| obj.get("rows"))
                .and_then(Value::as_array)
                .ok_or_else(|| "StatusList requires an `items` array".to_owned())?;
            let mut items = Vec::with_capacity(list.len());
            for entry in list {
                items.push(parse_json_status_item(entry)?);
            }
            Ok(OpenUiNode::StatusList { items })
        }
        "row" => {
            let item = parse_json_status_item(val)?;
            Ok(OpenUiNode::StatusList { items: vec![item] })
        }
        "table" => {
            let columns = obj
                .get("columns")
                .or_else(|| obj.get("headers"))
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(json_scalar_string)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let rows = obj
                .get("rows")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_array)
                        .map(|r| {
                            r.iter()
                                .map(|cell| json_scalar_string(cell).unwrap_or_default())
                                .collect::<Vec<_>>()
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if columns.is_empty() && rows.is_empty() {
                return Err("Table requires `columns` or `rows`".to_owned());
            }
            Ok(OpenUiNode::Table { columns, rows })
        }
        "barchart" | "chart" => {
            let title = json_opt_string(obj.get("title")).unwrap_or_else(|| "Chart".to_owned());
            let raw_bars = obj
                .get("bars")
                .or_else(|| obj.get("items"))
                .or_else(|| obj.get("data"))
                .and_then(Value::as_array)
                .ok_or_else(|| "BarChart requires a `bars` array".to_owned())?;
            let mut bars = Vec::with_capacity(raw_bars.len());
            for entry in raw_bars {
                let bar_obj = entry
                    .as_object()
                    .ok_or_else(|| "BarChart entry must be an object".to_owned())?;
                let label = json_opt_string(bar_obj.get("label"))
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| "BarChart bar requires `label`".to_owned())?;
                let value = json_opt_f64(bar_obj.get("value"))
                    .ok_or_else(|| "BarChart bar requires numeric `value`".to_owned())?;
                let previous =
                    json_opt_f64(bar_obj.get("previous").or_else(|| bar_obj.get("before")));
                let tone = OpenUiTone::from_label(
                    json_opt_string(bar_obj.get("tone")).as_deref(),
                    OpenUiTone::Accent,
                );
                bars.push(OpenUiBar {
                    label,
                    value,
                    previous,
                    tone,
                });
            }
            if bars.is_empty() {
                return Err("BarChart requires at least one bar".to_owned());
            }
            Ok(OpenUiNode::BarChart { title, bars })
        }
        "callout" => {
            let text = json_opt_string(obj.get("text").or_else(|| obj.get("message")))
                .ok_or_else(|| "Callout requires `text`".to_owned())?;
            let title = json_opt_string(obj.get("title"));
            let tone = OpenUiTone::from_label(
                json_opt_string(obj.get("tone")).as_deref(),
                OpenUiTone::Neutral,
            );
            Ok(OpenUiNode::Callout { title, text, tone })
        }
        "tabs" => {
            let raw_tabs = obj
                .get("tabs")
                .or_else(|| obj.get("items"))
                .and_then(Value::as_array)
                .ok_or_else(|| "Tabs requires a `tabs` or `items` array".to_owned())?;
            let mut tabs = Vec::with_capacity(raw_tabs.len());
            for (idx, item) in raw_tabs.iter().enumerate() {
                let tab_obj = item
                    .as_object()
                    .ok_or_else(|| "Tab entry must be an object".to_owned())?;
                let label = json_opt_string(tab_obj.get("label").or_else(|| tab_obj.get("title")))
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| "Tab entry requires `label` or `title`".to_owned())?;
                let id = json_opt_string(tab_obj.get("id"))
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| format!("tab-{idx}"));
                let count = json_opt_string(tab_obj.get("count").or_else(|| tab_obj.get("badge")));
                let mut children = Vec::new();
                if let Some(arr) = tab_obj
                    .get("children")
                    .or_else(|| tab_obj.get("blocks"))
                    .or_else(|| tab_obj.get("content"))
                    .and_then(Value::as_array)
                {
                    for child in arr {
                        children.push(parse_json_node(child, budget)?);
                    }
                } else if let Some(single) = tab_obj.get("content").filter(|v| v.is_object()) {
                    children.push(parse_json_node(single, budget)?);
                } else if let Some(body) =
                    json_opt_string(tab_obj.get("text").or_else(|| tab_obj.get("content")))
                {
                    children.push(OpenUiNode::Text {
                        text: body,
                        tone: OpenUiTone::Neutral,
                    });
                }
                tabs.push(OpenUiTab {
                    id,
                    label,
                    count,
                    children,
                });
            }
            if tabs.is_empty() {
                return Err("Tabs requires at least one tab".to_owned());
            }
            let active_val = obj
                .get("active")
                .or_else(|| obj.get("selected"))
                .or_else(|| obj.get("defaultTab"));
            let active = resolve_active_tab_from_json(active_val, &tabs);
            Ok(OpenUiNode::Tabs { tabs, active })
        }
        "form" => {
            let name = json_opt_string(obj.get("name"))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "form".to_owned());
            let submit_label = json_opt_string(
                obj.get("submitLabel")
                    .or_else(|| obj.get("submit_label"))
                    .or_else(|| obj.get("submit")),
            )
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Submit".to_owned());
            let raw_fields = obj
                .get("fields")
                .or_else(|| obj.get("items"))
                .or_else(|| obj.get("children"))
                .and_then(Value::as_array)
                .ok_or_else(|| "Form requires a `fields` array".to_owned())?;
            let mut fields = Vec::with_capacity(raw_fields.len());
            for item in raw_fields {
                fields.push(parse_json_form_field(item)?);
            }
            if fields.is_empty() {
                return Err("Form requires at least one field".to_owned());
            }
            Ok(OpenUiNode::Form {
                name,
                fields,
                submit_label,
            })
        }
        "input" | "textarea" | "select" | "toggle" => {
            let field = parse_json_form_field(val)?;
            let name = field.name().to_owned();
            Ok(OpenUiNode::Form {
                name,
                fields: vec![field],
                submit_label: "Send".to_owned(),
            })
        }
        "actionrow" | "actions" | "buttons" => {
            let list = obj
                .get("actions")
                .or_else(|| obj.get("buttons"))
                .and_then(Value::as_array)
                .ok_or_else(|| "ActionRow requires an `actions` or `buttons` array".to_owned())?;
            let mut actions = Vec::with_capacity(list.len());
            for (idx, item) in list.iter().enumerate() {
                actions.push(parse_json_action(item, idx)?);
            }
            if actions.is_empty() {
                return Err("ActionRow requires at least one action".to_owned());
            }
            Ok(OpenUiNode::ActionRow { actions })
        }
        "button" => {
            let action = parse_json_action(val, 0)?;
            Ok(OpenUiNode::ActionRow {
                actions: vec![action],
            })
        }
        "stack" => {
            let direction = match json_opt_string(obj.get("direction")).as_deref() {
                Some(d) if d.eq_ignore_ascii_case("row") => StackDirection::Row,
                _ => StackDirection::Column,
            };
            let mut children = Vec::new();
            if let Some(arr) = obj
                .get("children")
                .or_else(|| obj.get("blocks"))
                .and_then(Value::as_array)
            {
                for item in arr {
                    children.push(parse_json_node(item, budget)?);
                }
            }
            Ok(OpenUiNode::Stack {
                direction,
                children,
            })
        }
        "heading" | "cardheader" => {
            let title = json_opt_string(obj.get("title"))
                .ok_or_else(|| "Heading requires `title`".to_owned())?;
            Ok(OpenUiNode::Heading {
                title,
                subtitle: json_opt_string(obj.get("subtitle")),
            })
        }
        "text" | "textcontent" => {
            let text = json_opt_string(obj.get("text"))
                .ok_or_else(|| "Text node requires `text`".to_owned())?;
            let tone = OpenUiTone::from_label(
                json_opt_string(obj.get("tone")).as_deref(),
                OpenUiTone::Neutral,
            );
            Ok(OpenUiNode::Text { text, tone })
        }
        "badge" => {
            let text = json_opt_string(obj.get("text").or_else(|| obj.get("label")))
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "Badge requires `text`".to_owned())?;
            let tone = OpenUiTone::from_label(
                json_opt_string(obj.get("tone")).as_deref(),
                OpenUiTone::Neutral,
            );
            Ok(OpenUiNode::Badge { text, tone })
        }
        "kv" | "keyvalue" => {
            let label = json_opt_string(obj.get("label").or_else(|| obj.get("key")))
                .ok_or_else(|| "KeyValue requires `label`".to_owned())?;
            let value = json_opt_string(obj.get("value")).unwrap_or_default();
            let tone = OpenUiTone::from_label(
                json_opt_string(obj.get("tone")).as_deref(),
                OpenUiTone::Neutral,
            );
            Ok(OpenUiNode::KeyValue { label, value, tone })
        }
        "divider" => Ok(OpenUiNode::Divider),
        other => Err(format!("Unsupported OpenUI JSON component: {other}")),
    }
}

fn parse_json_status_item(entry: &Value) -> Result<OpenUiStatusItem, String> {
    let item_obj = entry
        .as_object()
        .ok_or_else(|| "StatusList entry must be an object".to_owned())?;
    let title = json_opt_string(item_obj.get("title").or_else(|| item_obj.get("label")))
        .ok_or_else(|| "StatusList item is missing `title`".to_owned())?;
    Ok(OpenUiStatusItem {
        title,
        subtitle: json_opt_string(item_obj.get("subtitle").or_else(|| item_obj.get("detail"))),
        badge: json_opt_string(item_obj.get("badge").or_else(|| item_obj.get("status"))),
        tone: OpenUiTone::from_label(
            json_opt_string(item_obj.get("tone")).as_deref(),
            OpenUiTone::Neutral,
        ),
    })
}

fn parse_json_stat(val: &Value) -> Result<OpenUiStat, String> {
    let obj = val
        .as_object()
        .ok_or_else(|| "Stat entry must be an object".to_owned())?;
    let label =
        json_opt_string(obj.get("label")).ok_or_else(|| "Stat requires `label`".to_owned())?;
    let value =
        json_opt_string(obj.get("value")).ok_or_else(|| "Stat requires `value`".to_owned())?;
    Ok(OpenUiStat {
        label,
        value,
        detail: json_opt_string(obj.get("detail")),
        tone: OpenUiTone::from_label(
            json_opt_string(obj.get("tone")).as_deref(),
            OpenUiTone::Neutral,
        ),
    })
}

fn parse_json_form_field(val: &Value) -> Result<OpenUiFormField, String> {
    let obj = val
        .as_object()
        .ok_or_else(|| "Form field must be an object".to_owned())?;
    let raw_kind = obj
        .get("type")
        .or_else(|| obj.get("kind"))
        .and_then(Value::as_str)
        .unwrap_or("input");
    let kind = normalize_kind_key(raw_kind);
    let name = json_opt_string(obj.get("name"))
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "Form field requires `name`".to_owned())?;
    let label = json_opt_string(obj.get("label"))
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| name.clone());

    match kind.as_str() {
        "input" | "textfield" => Ok(OpenUiFormField::Input {
            name,
            label,
            default_value: json_opt_string(
                obj.get("defaultValue")
                    .or_else(|| obj.get("default_value"))
                    .or_else(|| obj.get("value")),
            )
            .unwrap_or_default(),
            placeholder: json_opt_string(obj.get("placeholder")).unwrap_or_default(),
            required: obj
                .get("required")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }),
        "textarea" => {
            let raw_rows = obj.get("rows").and_then(Value::as_u64).unwrap_or(3) as usize;
            let rows = if (2..=10).contains(&raw_rows) {
                raw_rows
            } else {
                3
            };
            Ok(OpenUiFormField::TextArea {
                name,
                label,
                default_value: json_opt_string(
                    obj.get("defaultValue")
                        .or_else(|| obj.get("default_value"))
                        .or_else(|| obj.get("value")),
                )
                .unwrap_or_default(),
                placeholder: json_opt_string(obj.get("placeholder")).unwrap_or_default(),
                rows,
                required: obj
                    .get("required")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            })
        }
        "select" => {
            let options: Vec<String> = obj
                .get("options")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| {
                            if let Some(s) = json_scalar_string(item) {
                                Some(s)
                            } else {
                                item.as_object().and_then(|o| {
                                    json_opt_string(o.get("label").or_else(|| o.get("value")))
                                })
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            if options.is_empty() {
                return Err(format!(
                    "Select field `{name}` requires non-empty `options`"
                ));
            }
            let picked = json_opt_string(
                obj.get("defaultValue")
                    .or_else(|| obj.get("default_value"))
                    .or_else(|| obj.get("value")),
            );
            let default_value = picked
                .filter(|p| options.iter().any(|opt| opt == p))
                .unwrap_or_else(|| options[0].clone());
            Ok(OpenUiFormField::Select {
                name,
                label,
                options,
                default_value,
            })
        }
        "toggle" | "switch" => Ok(OpenUiFormField::Toggle {
            name,
            label,
            description: json_opt_string(obj.get("description").or_else(|| obj.get("detail"))),
            default_value: obj
                .get("defaultValue")
                .or_else(|| obj.get("default_value"))
                .or_else(|| obj.get("value"))
                .or_else(|| obj.get("checked"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }),
        other => Err(format!("Unsupported OpenUI Form field kind: {other}")),
    }
}

fn parse_json_action(val: &Value, idx: usize) -> Result<OpenUiAction, String> {
    let obj = val
        .as_object()
        .ok_or_else(|| "Action button must be an object".to_owned())?;
    let label =
        json_opt_string(obj.get("label")).ok_or_else(|| "Action requires `label`".to_owned())?;
    let id = json_opt_string(obj.get("id")).unwrap_or_else(|| format!("action-{idx}"));
    let prompt = json_opt_string(
        obj.get("prompt")
            .or_else(|| obj.get("action"))
            .or_else(|| obj.get("id")),
    )
    .unwrap_or_else(|| label.clone());
    let variant = OpenUiButtonVariant::from_label(json_opt_string(obj.get("variant")).as_deref())
        .unwrap_or(OpenUiButtonVariant::Secondary);
    Ok(OpenUiAction {
        id,
        label,
        prompt,
        variant,
    })
}

fn resolve_active_tab_from_json(active_val: Option<&Value>, tabs: &[OpenUiTab]) -> usize {
    if tabs.is_empty() {
        return 0;
    }
    if let Some(idx) = active_val.and_then(Value::as_u64) {
        return (idx as usize).min(tabs.len() - 1);
    }
    if let Some(key) = active_val.and_then(Value::as_str) {
        if let Ok(parsed_idx) = key.trim().parse::<usize>() {
            return parsed_idx.min(tabs.len() - 1);
        }
        if let Some(pos) = tabs
            .iter()
            .position(|t| t.id.eq_ignore_ascii_case(key) || t.label.eq_ignore_ascii_case(key))
        {
            return pos;
        }
    }
    0
}

fn json_opt_string(val: Option<&Value>) -> Option<String> {
    val.and_then(json_scalar_string)
}

fn json_scalar_string(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn json_opt_f64(val: Option<&Value>) -> Option<f64> {
    match val? {
        Value::Number(n) => n.as_f64().filter(|v| v.is_finite()),
        Value::String(s) => s.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// OpenUI Lang DSL parser (`root = Stack([head, metrics, ...])` or `Card(...)`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum DslToken {
    Punct(char),
    Str(String),
    Num(f64),
    Bool(bool),
    Null,
    Action(String),
    Ident(String),
}

#[derive(Debug, Clone)]
enum DslExpr {
    Str(String),
    Num(f64),
    Bool(bool),
    Null,
    List(Vec<DslExpr>),
    Record(Vec<(String, DslExpr)>),
    Ref(String),
    Call { name: String, args: Vec<DslExpr> },
    Action { name: String, args: Vec<DslExpr> },
}

fn parse_dsl_openui(src: &str) -> Result<OpenUiDoc, String> {
    let statements = split_dsl_statements(src);
    if statements.is_empty() {
        return Err("OpenUI block contains no statements".to_owned());
    }

    // Allow a single standalone top-level call like `Card([...])` without `root =`.
    if statements.len() == 1 && !has_top_level_assignment(&statements[0]) {
        let tokens = tokenize_dsl(&statements[0]);
        let mut cursor = 0;
        let expr = parse_dsl_expr(&tokens, &mut cursor, 0)
            .ok_or_else(|| "Failed to parse OpenUI expression".to_owned())?;
        let mut budget = MAX_OPENUI_NODES;
        let node = build_dsl_node(&expr, &mut budget)?;
        return Ok(doc_from_root_node(node));
    }

    let mut env: HashMap<String, DslExpr> = HashMap::new();
    let mut order: Vec<String> = Vec::new();

    for stmt in statements {
        let Some((lhs, rhs)) = split_assignment(&stmt) else {
            continue;
        };
        if !is_valid_ident(lhs) || rhs.is_empty() {
            continue;
        }
        let tokens = tokenize_dsl(rhs);
        if tokens.is_empty() {
            continue;
        }
        let mut cursor = 0;
        if let Some(expr) = parse_dsl_expr(&tokens, &mut cursor, 0) {
            if !env.contains_key(lhs) {
                order.push(lhs.to_owned());
            }
            env.insert(lhs.to_owned(), expr);
        }
    }

    let entry_key = if env.contains_key("root") {
        Some("root")
    } else {
        order
            .iter()
            .find(|k| matches!(env.get(k.as_str()), Some(DslExpr::Call { .. })))
            .map(String::as_str)
    }
    .ok_or_else(|| "OpenUI block has no `root` or component assignment".to_owned())?;

    let mut seen = HashSet::new();
    seen.insert(entry_key.to_owned());
    let resolved = env
        .get(entry_key)
        .and_then(|expr| resolve_dsl_expr(expr, &env, &seen, 0))
        .ok_or_else(|| "Failed to resolve OpenUI root expression".to_owned())?;

    let mut budget = MAX_OPENUI_NODES;
    let node = build_dsl_node(&resolved, &mut budget)?;
    Ok(doc_from_root_node(node))
}

fn doc_from_root_node(node: OpenUiNode) -> OpenUiDoc {
    match node {
        OpenUiNode::Stack {
            direction: StackDirection::Column,
            children,
        } => OpenUiDoc {
            title: None,
            blocks: children,
        },
        other => OpenUiDoc {
            title: None,
            blocks: vec![other],
        },
    }
}

fn has_top_level_assignment(stmt: &str) -> bool {
    split_assignment(stmt).is_some_and(|(lhs, rhs)| is_valid_ident(lhs) && !rhs.is_empty())
}

fn split_assignment(stmt: &str) -> Option<(&str, &str)> {
    let mut quote: Option<char> = None;
    let mut depth: i32 = 0;
    let chars: Vec<(usize, char)> = stmt.char_indices().collect();
    let mut idx = 0;

    while idx < chars.len() {
        let (byte_pos, ch) = chars[idx];
        if let Some(q) = quote {
            if ch == '\\' {
                idx += 2;
                continue;
            }
            if ch == q {
                quote = None;
            }
            idx += 1;
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '=' if depth == 0 => {
                let lhs = stmt[..byte_pos].trim();
                let rhs = stmt[byte_pos + 1..].trim();
                return Some((lhs, rhs));
            }
            _ => {}
        }
        idx += 1;
    }

    None
}

fn is_valid_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn split_dsl_statements(source: &str) -> Vec<String> {
    let mut statements = Vec::new();
    let mut current = String::new();
    let mut depth: i32 = 0;

    for raw_line in source.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("//") || line.starts_with('#') {
            continue;
        }
        if depth == 0 && !current.is_empty() {
            statements.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push('\n');
        }
        current.push_str(line);
        depth = update_dsl_nesting(line, depth);
        if depth <= 0 {
            depth = 0;
            statements.push(std::mem::take(&mut current));
        }
        if statements.len() >= MAX_DSL_STATEMENTS {
            break;
        }
    }

    if !current.is_empty() && statements.len() < MAX_DSL_STATEMENTS {
        statements.push(current);
    }

    statements
}

fn update_dsl_nesting(line: &str, start_depth: i32) -> i32 {
    let mut depth = start_depth;
    let mut quote: Option<char> = None;
    let bytes = line.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        let ch = bytes[i] as char;
        if let Some(q) = quote {
            if ch == '\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if ch == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if ch == '/' && bytes.get(i + 1) == Some(&b'/') {
            break;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
        i += 1;
    }

    depth
}

fn tokenize_dsl(input: &str) -> Vec<DslToken> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if matches!(ch, '(' | ')' | '[' | ']' | '{' | '}' | ',' | ':') {
            tokens.push(DslToken::Punct(ch));
            i += 1;
            continue;
        }
        if ch == '"' || ch == '\'' {
            let quote = ch;
            let mut val = String::new();
            i += 1;
            while i < chars.len() && chars[i] != quote {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    let next = chars[i + 1];
                    val.push(match next {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        other => other,
                    });
                    i += 2;
                } else {
                    val.push(chars[i]);
                    i += 1;
                }
            }
            if i < chars.len() && chars[i] == quote {
                i += 1;
            }
            tokens.push(DslToken::Str(val));
            continue;
        }
        if ch == '@' {
            i += 1;
            let mut name = String::new();
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                name.push(chars[i]);
                i += 1;
            }
            if !name.is_empty() {
                tokens.push(DslToken::Action(name));
            }
            continue;
        }
        if ch.is_ascii_digit() || (ch == '-' && chars.get(i + 1).is_some_and(char::is_ascii_digit))
        {
            let mut raw = String::new();
            raw.push(ch);
            i += 1;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                raw.push(chars[i]);
                i += 1;
            }
            if let Ok(num) = raw.parse::<f64>()
                && num.is_finite()
            {
                tokens.push(DslToken::Num(num));
            }
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '_' || ch == '$' {
            let mut ident = String::new();
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || matches!(chars[i], '_' | '$' | '-'))
            {
                ident.push(chars[i]);
                i += 1;
            }
            match ident.as_str() {
                "true" => tokens.push(DslToken::Bool(true)),
                "false" => tokens.push(DslToken::Bool(false)),
                "null" => tokens.push(DslToken::Null),
                _ => tokens.push(DslToken::Ident(ident)),
            }
            continue;
        }
        i += 1;
    }

    tokens
}

fn consume_punct(tokens: &[DslToken], cursor: &mut usize, expected: char) -> bool {
    if tokens.get(*cursor) == Some(&DslToken::Punct(expected)) {
        *cursor += 1;
        true
    } else {
        false
    }
}

fn parse_dsl_expr(tokens: &[DslToken], cursor: &mut usize, depth: usize) -> Option<DslExpr> {
    if depth > MAX_DSL_DEPTH {
        return None;
    }
    let tok = tokens.get(*cursor)?.clone();
    match tok {
        DslToken::Str(s) => {
            *cursor += 1;
            Some(DslExpr::Str(s))
        }
        DslToken::Num(n) => {
            *cursor += 1;
            Some(DslExpr::Num(n))
        }
        DslToken::Bool(b) => {
            *cursor += 1;
            Some(DslExpr::Bool(b))
        }
        DslToken::Null => {
            *cursor += 1;
            Some(DslExpr::Null)
        }
        DslToken::Punct('[') => {
            *cursor += 1;
            let mut items = Vec::new();
            while *cursor < tokens.len() {
                if consume_punct(tokens, cursor, ']') {
                    break;
                }
                if let Some(item) = parse_dsl_expr(tokens, cursor, depth + 1) {
                    items.push(item);
                } else {
                    *cursor += 1;
                }
                let _ = consume_punct(tokens, cursor, ',');
            }
            Some(DslExpr::List(items))
        }
        DslToken::Punct('{') => {
            *cursor += 1;
            let mut pairs = Vec::new();
            while *cursor < tokens.len() {
                if consume_punct(tokens, cursor, '}') {
                    break;
                }
                let key = match tokens.get(*cursor) {
                    Some(DslToken::Ident(k) | DslToken::Str(k)) => k.clone(),
                    _ => {
                        *cursor += 1;
                        continue;
                    }
                };
                *cursor += 1;
                let _ = consume_punct(tokens, cursor, ':');
                if let Some(val) = parse_dsl_expr(tokens, cursor, depth + 1) {
                    pairs.push((key, val));
                }
                let _ = consume_punct(tokens, cursor, ',');
            }
            Some(DslExpr::Record(pairs))
        }
        DslToken::Action(name) => {
            *cursor += 1;
            let mut args = Vec::new();
            if consume_punct(tokens, cursor, '(') {
                while *cursor < tokens.len() {
                    if consume_punct(tokens, cursor, ')') {
                        break;
                    }
                    if let Some(arg) = parse_dsl_expr(tokens, cursor, depth + 1) {
                        args.push(arg);
                    } else {
                        *cursor += 1;
                    }
                    let _ = consume_punct(tokens, cursor, ',');
                }
            }
            Some(DslExpr::Action { name, args })
        }
        DslToken::Ident(name) => {
            *cursor += 1;
            if consume_punct(tokens, cursor, '(') {
                let mut args = Vec::new();
                while *cursor < tokens.len() {
                    if consume_punct(tokens, cursor, ')') {
                        break;
                    }
                    if let Some(arg) = parse_dsl_expr(tokens, cursor, depth + 1) {
                        args.push(arg);
                    } else {
                        *cursor += 1;
                    }
                    let _ = consume_punct(tokens, cursor, ',');
                }
                Some(DslExpr::Call { name, args })
            } else {
                Some(DslExpr::Ref(name))
            }
        }
        DslToken::Punct(_) => None,
    }
}

fn resolve_dsl_expr(
    expr: &DslExpr,
    env: &HashMap<String, DslExpr>,
    seen: &HashSet<String>,
    depth: usize,
) -> Option<DslExpr> {
    if depth > MAX_DSL_DEPTH {
        return None;
    }
    match expr {
        DslExpr::List(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                if let Some(resolved) = resolve_dsl_expr(item, env, seen, depth + 1) {
                    out.push(resolved);
                }
            }
            Some(DslExpr::List(out))
        }
        DslExpr::Record(pairs) => {
            let mut out = Vec::with_capacity(pairs.len());
            for (k, v) in pairs {
                if let Some(resolved) = resolve_dsl_expr(v, env, seen, depth + 1) {
                    out.push((k.clone(), resolved));
                }
            }
            Some(DslExpr::Record(out))
        }
        DslExpr::Ref(name) => {
            if seen.contains(name) {
                return None;
            }
            let target = env.get(name)?;
            let mut next_seen = seen.clone();
            next_seen.insert(name.clone());
            resolve_dsl_expr(target, env, &next_seen, depth + 1)
        }
        DslExpr::Call { name, args } => {
            let resolved_args = args
                .iter()
                .map(|a| resolve_dsl_expr(a, env, seen, depth + 1).unwrap_or(DslExpr::Null))
                .collect();
            Some(DslExpr::Call {
                name: name.clone(),
                args: resolved_args,
            })
        }
        DslExpr::Action { name, args } => {
            let resolved_args = args
                .iter()
                .map(|a| resolve_dsl_expr(a, env, seen, depth + 1).unwrap_or(DslExpr::Null))
                .collect();
            Some(DslExpr::Action {
                name: name.clone(),
                args: resolved_args,
            })
        }
        scalar => Some(scalar.clone()),
    }
}

fn dsl_as_string(expr: Option<&DslExpr>) -> Option<String> {
    match expr? {
        DslExpr::Str(s) => Some(s.clone()),
        DslExpr::Num(n) => Some(format_clean_number(*n)),
        DslExpr::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn dsl_as_number(expr: Option<&DslExpr>) -> Option<f64> {
    match expr? {
        DslExpr::Num(n) if n.is_finite() => Some(*n),
        DslExpr::Str(s) => s.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
        _ => None,
    }
}

fn dsl_as_usize(expr: Option<&DslExpr>) -> Option<usize> {
    match expr? {
        DslExpr::Num(n) if *n >= 0.0 => Some(n.round() as usize),
        DslExpr::Str(s) => s.trim().parse::<usize>().ok(),
        _ => None,
    }
}

fn dsl_as_bool(expr: Option<&DslExpr>, fallback: bool) -> bool {
    match expr {
        Some(DslExpr::Bool(b)) => *b,
        _ => fallback,
    }
}

fn dsl_record_bool(expr: Option<&DslExpr>, key: &str) -> Option<bool> {
    let Some(DslExpr::Record(pairs)) = expr else {
        return None;
    };
    pairs.iter().find_map(|(k, v)| {
        if k == key {
            match v {
                DslExpr::Bool(b) => Some(*b),
                _ => None,
            }
        } else {
            None
        }
    })
}

fn dsl_as_string_list(expr: Option<&DslExpr>) -> Vec<String> {
    let Some(DslExpr::List(items)) = expr else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        if let DslExpr::Call { name, args } = item
            && name == "SelectItem"
        {
            if let Some(label) = dsl_as_string(args.get(1)).or_else(|| dsl_as_string(args.first()))
            {
                out.push(label);
            }
            continue;
        }
        if let Some(s) = dsl_as_string(Some(item)) {
            out.push(s);
        }
    }
    out
}

fn dsl_as_slice(expr: Option<&DslExpr>) -> Vec<&DslExpr> {
    match expr {
        Some(DslExpr::List(items)) => items.iter().collect(),
        Some(DslExpr::Null) | None => Vec::new(),
        Some(single) => vec![single],
    }
}

fn dsl_action_prompt(expr: Option<&DslExpr>, fallback: &str) -> String {
    match expr {
        Some(DslExpr::Action { name, args }) => dsl_as_string(args.first())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| name.clone()),
        other => dsl_as_string(other).unwrap_or_else(|| fallback.to_owned()),
    }
}

fn format_clean_number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < (i64::MAX as f64) {
        format!("{}", n as i64)
    } else {
        let mut s = format!("{n:.4}");
        while s.contains('.') && s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
        s
    }
}

fn build_dsl_node(expr: &DslExpr, budget: &mut usize) -> Result<OpenUiNode, String> {
    if *budget == 0 {
        return Err("OpenUI node budget exceeded".to_owned());
    }
    *budget -= 1;

    let DslExpr::Call { name, args } = expr else {
        return Err("Expected an OpenUI component call".to_owned());
    };

    match name.as_str() {
        "Stack" => {
            let direction = match dsl_as_string(args.get(1)).as_deref() {
                Some(d) if d.eq_ignore_ascii_case("row") => StackDirection::Row,
                _ => StackDirection::Column,
            };
            let mut children = Vec::new();
            for item in dsl_as_slice(args.first()) {
                children.push(build_dsl_node(item, budget)?);
            }
            Ok(OpenUiNode::Stack {
                direction,
                children,
            })
        }
        "Card" => {
            // Support `Card([children...])`, `Card("Title", [children...])`,
            // and `Card("Title", "Subtitle", [children...])`.
            let (title, subtitle, raw_children) = if args.len() >= 3
                && dsl_as_string(args.first()).is_some()
                && dsl_as_string(args.get(1)).is_some()
            {
                (
                    dsl_as_string(args.first()),
                    dsl_as_string(args.get(1)),
                    dsl_as_slice(args.get(2)),
                )
            } else if args.len() >= 2 && dsl_as_string(args.first()).is_some() {
                (dsl_as_string(args.first()), None, dsl_as_slice(args.get(1)))
            } else {
                (None, None, dsl_as_slice(args.first()))
            };
            let mut children = Vec::new();
            for item in raw_children {
                children.push(build_dsl_node(item, budget)?);
            }
            Ok(OpenUiNode::Card {
                title,
                subtitle,
                children,
            })
        }
        "Grid" | "StatGrid" => {
            let items = dsl_as_slice(args.first());
            let requested_cols = dsl_as_usize(args.get(1)).unwrap_or(0);
            let all_stats = !items.is_empty()
                && items.iter().all(|e| {
                    matches!(
                        e,
                        DslExpr::Call { name, .. } if matches!(name.as_str(), "Stat" | "StatCard")
                    )
                });

            if all_stats {
                let mut stats = Vec::with_capacity(items.len());
                for item in items {
                    stats.push(build_dsl_stat(item)?);
                }
                let columns = normalize_grid_columns(requested_cols, stats.len());
                Ok(OpenUiNode::StatGrid { columns, stats })
            } else {
                let mut children = Vec::new();
                for item in items {
                    children.push(build_dsl_node(item, budget)?);
                }
                Ok(OpenUiNode::Stack {
                    direction: StackDirection::Row,
                    children,
                })
            }
        }
        "Stat" | "StatCard" => {
            let stat = build_dsl_stat(expr)?;
            Ok(OpenUiNode::StatGrid {
                columns: 1,
                stats: vec![stat],
            })
        }
        "List" | "StatusList" => {
            let items = dsl_as_slice(args.first());
            let all_rows = !items.is_empty()
                && items
                    .iter()
                    .all(|e| matches!(e, DslExpr::Call { name, .. } if name == "Row"));

            if all_rows {
                let mut rows = Vec::with_capacity(items.len());
                for item in items {
                    rows.push(build_dsl_status_row(item)?);
                }
                Ok(OpenUiNode::StatusList { items: rows })
            } else {
                let mut children = Vec::new();
                for item in items {
                    children.push(build_dsl_node(item, budget)?);
                }
                Ok(OpenUiNode::Stack {
                    direction: StackDirection::Column,
                    children,
                })
            }
        }
        "Row" => {
            let row = build_dsl_status_row(expr)?;
            Ok(OpenUiNode::StatusList { items: vec![row] })
        }
        "Table" => {
            let columns = dsl_as_string_list(args.first());
            let mut rows = Vec::new();
            if let Some(DslExpr::List(raw_rows)) = args.get(1) {
                for raw_row in raw_rows {
                    if let DslExpr::List(cells) = raw_row {
                        rows.push(
                            cells
                                .iter()
                                .map(|cell| dsl_as_string(Some(cell)).unwrap_or_default())
                                .collect(),
                        );
                    }
                }
            }
            if columns.is_empty() && rows.is_empty() {
                return Err("Table requires non-empty columns or rows".to_owned());
            }
            Ok(OpenUiNode::Table { columns, rows })
        }
        "BarChart" => {
            let title = dsl_as_string(args.first()).unwrap_or_else(|| "Chart".to_owned());
            let mut bars = Vec::new();
            for item in dsl_as_slice(args.get(1)) {
                if let Some(bar) = build_dsl_bar(item) {
                    bars.push(bar);
                }
            }
            if bars.is_empty() {
                return Err("BarChart requires at least one Bar(...)".to_owned());
            }
            Ok(OpenUiNode::BarChart { title, bars })
        }
        "Callout" => {
            let first = dsl_as_string(args.first())
                .ok_or_else(|| "Callout requires tone or message text".to_owned())?;
            if let Some(second) = dsl_as_string(args.get(1)) {
                if !is_known_tone_label(&first) && is_known_tone_label(&second) && args.len() == 2 {
                    Ok(OpenUiNode::Callout {
                        tone: OpenUiTone::from_label(Some(&second), OpenUiTone::Neutral),
                        text: first,
                        title: None,
                    })
                } else {
                    Ok(OpenUiNode::Callout {
                        tone: OpenUiTone::from_label(Some(&first), OpenUiTone::Neutral),
                        text: second,
                        title: dsl_as_string(args.get(2)),
                    })
                }
            } else {
                Ok(OpenUiNode::Callout {
                    tone: OpenUiTone::Neutral,
                    text: first,
                    title: None,
                })
            }
        }
        "Tabs" => {
            let raw_tabs = dsl_as_slice(args.first());
            let mut tabs = Vec::with_capacity(raw_tabs.len());
            for (idx, item) in raw_tabs.into_iter().enumerate() {
                tabs.push(build_dsl_tab(item, idx, budget)?);
            }
            if tabs.is_empty() {
                return Err("Tabs requires at least one Tab(...)".to_owned());
            }
            let active = resolve_active_tab_from_dsl(args.get(1), &tabs);
            Ok(OpenUiNode::Tabs { tabs, active })
        }
        "Form" => build_dsl_form(args),
        "FormControl" | "Input" | "TextArea" | "Select" | "Toggle" => {
            let field =
                build_dsl_form_field(expr)?.ok_or_else(|| format!("Invalid {name} definition"))?;
            let form_name = field.name().to_owned();
            Ok(OpenUiNode::Form {
                name: form_name,
                fields: vec![field],
                submit_label: "Send".to_owned(),
            })
        }
        "Actions" | "ActionRow" | "Buttons" => {
            let items = dsl_as_slice(args.first());
            let mut actions = Vec::new();
            for (idx, item) in items.into_iter().enumerate() {
                actions.push(build_dsl_button(item, idx)?);
            }
            if actions.is_empty() {
                return Err("ActionRow requires at least one Button".to_owned());
            }
            Ok(OpenUiNode::ActionRow { actions })
        }
        "Button" => {
            let btn = build_dsl_button(expr, 0)?;
            Ok(OpenUiNode::ActionRow { actions: vec![btn] })
        }
        "Heading" | "CardHeader" => {
            let title =
                dsl_as_string(args.first()).ok_or_else(|| "Heading requires a title".to_owned())?;
            Ok(OpenUiNode::Heading {
                title,
                subtitle: dsl_as_string(args.get(1)),
            })
        }
        "Text" | "TextContent" => {
            let text = dsl_as_string(args.first())
                .ok_or_else(|| "Text requires a string argument".to_owned())?;
            let tone =
                OpenUiTone::from_label(dsl_as_string(args.get(1)).as_deref(), OpenUiTone::Neutral);
            Ok(OpenUiNode::Text { text, tone })
        }
        "Badge" => {
            let text = dsl_as_string(args.first())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "Badge requires a non-empty string argument".to_owned())?;
            let tone =
                OpenUiTone::from_label(dsl_as_string(args.get(1)).as_deref(), OpenUiTone::Neutral);
            Ok(OpenUiNode::Badge { text, tone })
        }
        "KV" | "KeyValue" => {
            let label =
                dsl_as_string(args.first()).ok_or_else(|| "KV requires a label".to_owned())?;
            let value = dsl_as_string(args.get(1)).unwrap_or_default();
            let tone =
                OpenUiTone::from_label(dsl_as_string(args.get(2)).as_deref(), OpenUiTone::Neutral);
            Ok(OpenUiNode::KeyValue { label, value, tone })
        }
        "Divider" => Ok(OpenUiNode::Divider),
        other => Err(format!("Unsupported OpenUI component: {other}")),
    }
}

fn build_dsl_stat(expr: &DslExpr) -> Result<OpenUiStat, String> {
    let DslExpr::Call { args, .. } = expr else {
        return Err("Expected Stat(...) call".to_owned());
    };
    let label = dsl_as_string(args.first()).ok_or_else(|| "Stat requires a label".to_owned())?;
    let value = dsl_as_string(args.get(1)).ok_or_else(|| "Stat requires a value".to_owned())?;
    Ok(OpenUiStat {
        label,
        value,
        detail: dsl_as_string(args.get(2)),
        tone: OpenUiTone::from_label(dsl_as_string(args.get(3)).as_deref(), OpenUiTone::Neutral),
    })
}

fn build_dsl_status_row(expr: &DslExpr) -> Result<OpenUiStatusItem, String> {
    let DslExpr::Call { args, .. } = expr else {
        return Err("Expected Row(...) call".to_owned());
    };
    let title = dsl_as_string(args.first()).ok_or_else(|| "Row requires a title".to_owned())?;
    let subtitle = dsl_as_string(args.get(1));
    let third = dsl_as_string(args.get(2));
    let fourth = dsl_as_string(args.get(3));

    // Support both `Row(title, subtitle, badge, tone)` and `Row(title, subtitle, tone, badge)`.
    let (badge, tone) = match (&third, &fourth) {
        (Some(t3), Some(t4)) if is_known_tone_label(t3) && !is_known_tone_label(t4) => (
            Some(t4.clone()),
            OpenUiTone::from_label(Some(t3), OpenUiTone::Neutral),
        ),
        _ => (
            third,
            OpenUiTone::from_label(fourth.as_deref(), OpenUiTone::Neutral),
        ),
    };

    Ok(OpenUiStatusItem {
        title,
        subtitle,
        badge,
        tone,
    })
}

fn build_dsl_bar(expr: &DslExpr) -> Option<OpenUiBar> {
    let DslExpr::Call { name, args } = expr else {
        return None;
    };
    if name != "Bar" {
        return None;
    }
    let label = dsl_as_string(args.first()).filter(|s| !s.trim().is_empty())?;
    let first_num = dsl_as_number(args.get(1))?;
    if let Some(second_num) = dsl_as_number(args.get(2)) {
        Some(OpenUiBar {
            label,
            previous: Some(first_num),
            value: second_num,
            tone: OpenUiTone::from_label(dsl_as_string(args.get(3)).as_deref(), OpenUiTone::Accent),
        })
    } else {
        Some(OpenUiBar {
            label,
            previous: None,
            value: first_num,
            tone: OpenUiTone::from_label(dsl_as_string(args.get(2)).as_deref(), OpenUiTone::Accent),
        })
    }
}

fn build_dsl_tab(expr: &DslExpr, idx: usize, budget: &mut usize) -> Result<OpenUiTab, String> {
    let DslExpr::Call { name, args } = expr else {
        return Err("Expected Tab(...) call".to_owned());
    };
    if !matches!(name.as_str(), "Tab" | "TabItem") {
        return Err(format!("Expected Tab(...) or TabItem(...), found {name}"));
    }

    let label = dsl_as_string(args.first())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "Tab requires a label".to_owned())?;

    // Accept `Tab(label, children)`, `Tab(label, count, children)`, or `Tab(label, children, count)`.
    let is_content_expr =
        |e: Option<&DslExpr>| matches!(e, Some(DslExpr::List(_) | DslExpr::Call { .. }));

    let (count, content_arg) =
        if args.len() >= 3 && !is_content_expr(args.get(1)) && is_content_expr(args.get(2)) {
            (dsl_as_string(args.get(1)), args.get(2))
        } else if args.len() >= 3 && is_content_expr(args.get(1)) && !is_content_expr(args.get(2)) {
            (dsl_as_string(args.get(2)), args.get(1))
        } else {
            (None, args.get(1))
        };

    let mut children = Vec::new();
    match content_arg {
        Some(DslExpr::List(items)) => {
            for item in items {
                children.push(build_dsl_node(item, budget)?);
            }
        }
        Some(call @ DslExpr::Call { .. }) => {
            children.push(build_dsl_node(call, budget)?);
        }
        Some(other) => {
            if let Some(body) = dsl_as_string(Some(other)) {
                children.push(OpenUiNode::Text {
                    text: body,
                    tone: OpenUiTone::Neutral,
                });
            }
        }
        None => {}
    }

    Ok(OpenUiTab {
        id: format!("tab-{idx}"),
        label,
        count,
        children,
    })
}

fn resolve_active_tab_from_dsl(expr: Option<&DslExpr>, tabs: &[OpenUiTab]) -> usize {
    if tabs.is_empty() {
        return 0;
    }
    if let Some(DslExpr::Num(n)) = expr
        && *n >= 0.0
    {
        return (n.round() as usize).min(tabs.len() - 1);
    }
    if let Some(key) = dsl_as_string(expr) {
        if let Ok(parsed_idx) = key.trim().parse::<usize>() {
            return parsed_idx.min(tabs.len() - 1);
        }
        if let Some(pos) = tabs
            .iter()
            .position(|t| t.id.eq_ignore_ascii_case(&key) || t.label.eq_ignore_ascii_case(&key))
        {
            return pos;
        }
    }
    0
}

fn build_dsl_form(args: &[DslExpr]) -> Result<OpenUiNode, String> {
    let name = dsl_as_string(args.first())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "form".to_owned());

    // Support both `Form(name, fields, submitLabel?)` and OpenUI 1.0 `Form(name, actions, fields)`.
    let second_fields = collect_dsl_form_fields(args.get(1))?;
    if !second_fields.is_empty() {
        let submit_label = dsl_as_string(args.get(2))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Submit".to_owned());
        return Ok(OpenUiNode::Form {
            name,
            fields: second_fields,
            submit_label,
        });
    }

    let third_fields = collect_dsl_form_fields(args.get(2))?;
    if !third_fields.is_empty() {
        let action_label = extract_first_button_label(args.get(1));
        let submit_label = action_label
            .or_else(|| dsl_as_string(args.get(3)).filter(|s| !s.trim().is_empty()))
            .unwrap_or_else(|| "Submit".to_owned());
        return Ok(OpenUiNode::Form {
            name,
            fields: third_fields,
            submit_label,
        });
    }

    Err("Form requires at least one Input, TextArea, Select, or Toggle field".to_owned())
}

fn collect_dsl_form_fields(expr: Option<&DslExpr>) -> Result<Vec<OpenUiFormField>, String> {
    let mut fields = Vec::new();
    for item in dsl_as_slice(expr) {
        if let Some(field) = build_dsl_form_field(item)? {
            fields.push(field);
        }
    }
    Ok(fields)
}

fn extract_first_button_label(expr: Option<&DslExpr>) -> Option<String> {
    for item in dsl_as_slice(expr) {
        if let DslExpr::Call { name, args } = item {
            if name == "Button" {
                return dsl_as_string(args.first());
            }
            if matches!(name.as_str(), "Actions" | "ActionRow" | "Buttons")
                && let Some(found) = extract_first_button_label(args.first())
            {
                return Some(found);
            }
        }
    }
    None
}

fn build_dsl_form_field(expr: &DslExpr) -> Result<Option<OpenUiFormField>, String> {
    let DslExpr::Call { name, args } = expr else {
        return Ok(None);
    };
    match name.as_str() {
        "FormControl" => {
            let override_label = dsl_as_string(args.first()).filter(|s| !s.trim().is_empty());
            let Some(inner_expr) = args.get(1) else {
                return Ok(None);
            };
            let Some(inner) = build_dsl_form_field(inner_expr)? else {
                return Ok(None);
            };
            Ok(Some(match override_label {
                Some(lbl) => inner.with_label(lbl),
                None => inner,
            }))
        }
        "Input" => {
            let field_name = dsl_as_string(args.first())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "Input requires a field name".to_owned())?;
            let label = dsl_as_string(args.get(1))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| field_name.clone());
            let default_value = dsl_as_string(args.get(2)).unwrap_or_default();
            let placeholder = if matches!(args.get(3), Some(DslExpr::Record(_))) {
                String::new()
            } else {
                dsl_as_string(args.get(3)).unwrap_or_default()
            };
            let required = dsl_record_bool(args.get(3), "required")
                .or_else(|| dsl_record_bool(args.get(4), "required"))
                .unwrap_or(false);
            Ok(Some(OpenUiFormField::Input {
                name: field_name,
                label,
                default_value,
                placeholder,
                required,
            }))
        }
        "TextArea" => {
            let field_name = dsl_as_string(args.first())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "TextArea requires a field name".to_owned())?;
            let label = dsl_as_string(args.get(1))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| field_name.clone());
            let default_value = dsl_as_string(args.get(2)).unwrap_or_default();
            let placeholder = dsl_as_string(args.get(3)).unwrap_or_default();
            let rows = dsl_as_usize(args.get(4))
                .filter(|r| (2..=10).contains(r))
                .unwrap_or(3);
            let required = dsl_record_bool(args.get(4), "required")
                .or_else(|| dsl_record_bool(args.get(5), "required"))
                .unwrap_or(false);
            Ok(Some(OpenUiFormField::TextArea {
                name: field_name,
                label,
                default_value,
                placeholder,
                rows,
                required,
            }))
        }
        "Select" => {
            let field_name = dsl_as_string(args.first())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "Select requires a field name".to_owned())?;
            let label = dsl_as_string(args.get(1))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| field_name.clone());
            let options = dsl_as_string_list(args.get(2));
            if options.is_empty() {
                return Err(format!("Select `{field_name}` requires non-empty options"));
            }
            let picked = dsl_as_string(args.get(3));
            let default_value = picked
                .filter(|p| options.iter().any(|opt| opt == p))
                .unwrap_or_else(|| options[0].clone());
            Ok(Some(OpenUiFormField::Select {
                name: field_name,
                label,
                options,
                default_value,
            }))
        }
        "Toggle" => {
            let field_name = dsl_as_string(args.first())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "Toggle requires a field name".to_owned())?;
            let label = dsl_as_string(args.get(1))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| field_name.clone());
            let (description, default_value) = if matches!(args.get(2), Some(DslExpr::Bool(_))) {
                (None, dsl_as_bool(args.get(2), false))
            } else {
                (
                    dsl_as_string(args.get(2)).filter(|s| !s.trim().is_empty()),
                    dsl_as_bool(args.get(3), false),
                )
            };
            Ok(Some(OpenUiFormField::Toggle {
                name: field_name,
                label,
                description,
                default_value,
            }))
        }
        _ => Ok(None),
    }
}

fn build_dsl_button(expr: &DslExpr, idx: usize) -> Result<OpenUiAction, String> {
    let DslExpr::Call { name, args } = expr else {
        return Err("Expected Button(...) call".to_owned());
    };
    if name != "Button" {
        return Err(format!("Expected Button(...), found {name}"));
    }
    let label = dsl_as_string(args.first()).ok_or_else(|| "Button requires a label".to_owned())?;
    let v1 = OpenUiButtonVariant::from_label(dsl_as_string(args.get(1)).as_deref());
    let v2 = OpenUiButtonVariant::from_label(dsl_as_string(args.get(2)).as_deref());

    let (prompt, variant) = if let Some(variant) = v1
        && !matches!(args.get(1), Some(DslExpr::Action { .. }))
    {
        (dsl_action_prompt(args.get(2), &label), variant)
    } else {
        (
            dsl_action_prompt(args.get(1), &label),
            v2.unwrap_or(OpenUiButtonVariant::Secondary),
        )
    };

    Ok(OpenUiAction {
        id: format!("openui-btn-{idx}"),
        label,
        prompt,
        variant,
    })
}

fn normalize_grid_columns(requested: usize, item_count: usize) -> usize {
    if (1..=4).contains(&requested) {
        return requested;
    }
    item_count.clamp(1, 3)
}

// ---------------------------------------------------------------------------
// Deterministic FNV-1a document fingerprint for collision-free GPUI keyed state
// ---------------------------------------------------------------------------

struct FnvHasher(u64);

impl FnvHasher {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;

    fn new() -> Self {
        Self(Self::OFFSET)
    }

    fn write_bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }

    fn write_str(&mut self, s: &str) {
        self.write_bytes(s.as_bytes());
        self.write_bytes(&[0xff]);
    }

    fn write_usize(&mut self, n: usize) {
        self.write_bytes(&n.to_le_bytes());
    }

    fn finish(self) -> u64 {
        self.0
    }
}

fn doc_fingerprint(doc: &OpenUiDoc) -> u64 {
    let mut h = FnvHasher::new();
    if let Some(title) = &doc.title {
        h.write_str(title);
    }
    for node in &doc.blocks {
        hash_node(node, &mut h);
    }
    h.finish()
}

fn hash_node(node: &OpenUiNode, h: &mut FnvHasher) {
    match node {
        OpenUiNode::Card {
            title,
            subtitle,
            children,
        } => {
            h.write_str("card");
            if let Some(t) = title {
                h.write_str(t);
            }
            if let Some(s) = subtitle {
                h.write_str(s);
            }
            for child in children {
                hash_node(child, h);
            }
        }
        OpenUiNode::StatGrid { columns, stats } => {
            h.write_str("stats");
            h.write_usize(*columns);
            for stat in stats {
                h.write_str(&stat.label);
                h.write_str(&stat.value);
            }
        }
        OpenUiNode::StatusList { items } => {
            h.write_str("list");
            for item in items {
                h.write_str(&item.title);
            }
        }
        OpenUiNode::Table { columns, rows } => {
            h.write_str("table");
            for col in columns {
                h.write_str(col);
            }
            h.write_usize(rows.len());
        }
        OpenUiNode::BarChart { title, bars } => {
            h.write_str("barchart");
            h.write_str(title);
            for bar in bars {
                h.write_str(&bar.label);
                h.write_bytes(&bar.value.to_bits().to_le_bytes());
            }
        }
        OpenUiNode::Callout { title, text, .. } => {
            h.write_str("callout");
            if let Some(t) = title {
                h.write_str(t);
            }
            h.write_str(text);
        }
        OpenUiNode::Tabs { tabs, active } => {
            h.write_str("tabs");
            h.write_usize(*active);
            for tab in tabs {
                h.write_str(&tab.id);
                h.write_str(&tab.label);
                for child in &tab.children {
                    hash_node(child, h);
                }
            }
        }
        OpenUiNode::Form {
            name,
            fields,
            submit_label,
        } => {
            h.write_str("form");
            h.write_str(name);
            h.write_str(submit_label);
            for field in fields {
                h.write_str(field.name());
            }
        }
        OpenUiNode::ActionRow { actions } => {
            h.write_str("actions");
            for act in actions {
                h.write_str(&act.id);
                h.write_str(&act.label);
                h.write_str(&act.prompt);
            }
        }
        OpenUiNode::Stack { children, .. } => {
            h.write_str("stack");
            for child in children {
                hash_node(child, h);
            }
        }
        OpenUiNode::Heading { title, subtitle } => {
            h.write_str("heading");
            h.write_str(title);
            if let Some(s) = subtitle {
                h.write_str(s);
            }
        }
        OpenUiNode::Text { text, .. } | OpenUiNode::Badge { text, .. } => {
            h.write_str(text);
        }
        OpenUiNode::KeyValue { label, value, .. } => {
            h.write_str(label);
            h.write_str(value);
        }
        OpenUiNode::Divider => h.write_str("divider"),
    }
}

// ---------------------------------------------------------------------------
// Native GPUI Renderer (Original Beep Linear dark palette)
// ---------------------------------------------------------------------------

/// Renders a parsed [`OpenUiDoc`] natively in GPUI using the active [`BeepPalette`].
pub fn render_openui_doc(
    doc: &OpenUiDoc,
    palette: &BeepPalette,
    on_action: OpenUiActionCallback,
) -> AnyElement {
    let doc_hash = doc_fingerprint(doc);
    let mut root = div().w_full().flex().flex_col().gap(px(10.0));

    if let Some(title) = doc.title.as_deref().filter(|t| !t.trim().is_empty()) {
        root = root.child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(13.5))
                .line_height(px(19.0))
                .text_color(palette.fg)
                .child(SharedString::from(title.to_owned())),
        );
    }

    let mut action_seq = 0usize;
    let mut ctx = RenderCtx {
        doc_hash,
        action_seq: &mut action_seq,
        palette,
        on_action: &on_action,
    };
    for block in &doc.blocks {
        root = root.child(render_node(block, false, &mut ctx));
    }

    root.into_any_element()
}

struct RenderCtx<'a> {
    doc_hash: u64,
    action_seq: &'a mut usize,
    palette: &'a BeepPalette,
    on_action: &'a OpenUiActionCallback,
}

fn render_node(node: &OpenUiNode, inside_card: bool, ctx: &mut RenderCtx<'_>) -> AnyElement {
    let palette = ctx.palette;
    match node {
        OpenUiNode::Card {
            title,
            subtitle,
            children,
        } => render_card(
            title.as_deref(),
            subtitle.as_deref(),
            children,
            inside_card,
            ctx,
        ),
        OpenUiNode::StatGrid { columns, stats } => {
            render_stat_grid(*columns, stats, inside_card, palette)
        }
        OpenUiNode::StatusList { items } => render_status_list(items, inside_card, palette),
        OpenUiNode::Table { columns, rows } => render_table(columns, rows, inside_card, palette),
        OpenUiNode::BarChart { title, bars } => render_bar_chart(title, bars, inside_card, palette),
        OpenUiNode::Callout { title, text, tone } => {
            render_callout(title.as_deref(), text, *tone, palette)
        }
        OpenUiNode::Tabs { tabs, active } => {
            let base_seq = *ctx.action_seq;
            *ctx.action_seq = ctx
                .action_seq
                .saturating_add(1 + tabs.len().saturating_mul(1024));
            OpenUiTabsElement {
                id_prefix: format!("openui-tabs-{:016x}-{base_seq}", ctx.doc_hash),
                doc_hash: ctx.doc_hash,
                base_seq: base_seq + 1,
                tabs: tabs.clone(),
                default_active: *active,
                inside_card,
                palette: *palette,
                on_action: Rc::clone(ctx.on_action),
            }
            .into_any_element()
        }
        OpenUiNode::Form {
            name,
            fields,
            submit_label,
        } => {
            let seq = *ctx.action_seq;
            *ctx.action_seq += 1 + fields.len();
            OpenUiFormElement {
                id_prefix: format!("openui-form-{:016x}-{seq}", ctx.doc_hash),
                name: name.clone(),
                fields: fields.clone(),
                submit_label: submit_label.clone(),
                inside_card,
                palette: *palette,
                on_action: Rc::clone(ctx.on_action),
            }
            .into_any_element()
        }
        OpenUiNode::ActionRow { actions } => render_action_row(actions, ctx),
        OpenUiNode::Stack {
            direction,
            children,
        } => {
            let mut container = match direction {
                StackDirection::Column => div().w_full().flex().flex_col().gap(px(10.0)),
                StackDirection::Row => div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_start()
                    .gap(px(8.0)),
            };
            for child in children {
                let inline_child = matches!(
                    child,
                    OpenUiNode::Badge { .. } | OpenUiNode::ActionRow { .. }
                );
                let el = render_node(child, inside_card, ctx);
                container = match direction {
                    StackDirection::Column => container.child(el),
                    StackDirection::Row if inline_child => container.child(el),
                    StackDirection::Row => container.child(div().flex_1().min_w_0().child(el)),
                };
            }
            container.into_any_element()
        }
        OpenUiNode::Heading { title, subtitle } => {
            render_heading(title, subtitle.as_deref(), palette)
        }
        OpenUiNode::Text { text, tone } => {
            let is_mono = *tone == OpenUiTone::Mono;
            div()
                .w_full()
                .font_family(if is_mono { mono_font() } else { sans_font() })
                .font_weight(FontWeight::NORMAL)
                .text_size(if is_mono { px(11.5) } else { px(13.0) })
                .line_height(if is_mono { px(17.5) } else { px(19.0) })
                .text_color(if is_mono {
                    palette.muted
                } else {
                    tone_text_color(*tone, palette)
                })
                .child(SharedString::from(text.clone()))
                .into_any_element()
        }
        OpenUiNode::Badge { text, tone } => render_badge_chip(text, *tone, palette),
        OpenUiNode::KeyValue { label, value, tone } => div()
            .w_full()
            .py(px(5.0))
            .px(px(2.0))
            .border_b_1()
            .border_color(palette.border)
            .flex()
            .items_baseline()
            .justify_between()
            .gap(px(12.0))
            .child(render_uppercase_mono_label(label, palette))
            .child(
                div()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.0))
                    .text_color(tone_text_color(*tone, palette))
                    .child(SharedString::from(value.clone())),
            )
            .into_any_element(),
        OpenUiNode::Divider => div()
            .w_full()
            .h(px(1.0))
            .bg(palette.border)
            .into_any_element(),
    }
}

/// Renders a crisp `10px` uppercase monospace dim label (`palette.dim`).
fn render_uppercase_mono_label(label: &str, palette: &BeepPalette) -> AnyElement {
    div()
        .truncate()
        .font_family(mono_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(OPENUI_LABEL_FONT_PX))
        .line_height(px(13.0))
        .text_color(palette.dim)
        .child(SharedString::from(label.to_uppercase()))
        .into_any_element()
}

/// Wraps top-level OpenUI blocks in Beep's `#151617` (`palette.bg_surface`) card frame
/// with `1px solid #212226` (`palette.border`) hairlines and `4px` corners.
fn style_surface_frame<E: gpui_kit::Styled>(el: E, palette: &BeepPalette) -> E {
    el.bg(palette.bg_surface)
        .rounded(px(OPENUI_CORNER_RADIUS_PX))
        .border_1()
        .border_color(palette.border)
}

fn render_card(
    title: Option<&str>,
    subtitle: Option<&str>,
    children: &[OpenUiNode],
    inside_card: bool,
    ctx: &mut RenderCtx<'_>,
) -> AnyElement {
    let palette = ctx.palette;
    let mut stack = div().w_full().flex().flex_col().gap(px(8.0));

    if let Some(heading_title) = title.filter(|t| !t.trim().is_empty()) {
        stack = stack.child(render_heading(heading_title, subtitle, palette));
    }

    for child in children {
        stack = stack.child(render_node(child, true, ctx));
    }

    // Flatten inner cards to a 1px hairline divider instead of nesting double borders.
    if inside_card {
        return stack
            .pt(px(8.0))
            .border_t_1()
            .border_color(palette.border)
            .into_any_element();
    }

    style_surface_frame(stack, palette)
        .px(px(12.0))
        .py(px(10.0))
        .into_any_element()
}

fn render_heading(title: &str, subtitle: Option<&str>, palette: &BeepPalette) -> AnyElement {
    let mut row = div()
        .w_full()
        .flex()
        .items_baseline()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(palette.fg)
                .child(SharedString::from(title.to_owned())),
        );

    if let Some(sub) = subtitle.filter(|s| !s.trim().is_empty()) {
        row = row.child(
            div()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.0))
                .line_height(px(15.0))
                .text_color(palette.muted)
                .child(SharedString::from(sub.to_owned())),
        );
    }

    row.into_any_element()
}

fn render_badge_chip(text: &str, tone: OpenUiTone, palette: &BeepPalette) -> AnyElement {
    let (bg, border, fg) = badge_colors(tone, palette);
    div()
        .flex_shrink_0()
        .px(px(6.0))
        .py(px(1.0))
        .rounded(px(OPENUI_BADGE_RADIUS_PX))
        .bg(bg)
        .border_1()
        .border_color(border)
        .font_family(mono_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(OPENUI_LABEL_FONT_PX))
        .line_height(px(15.0))
        .text_color(fg)
        .child(SharedString::from(text.to_owned()))
        .into_any_element()
}

fn render_stat_grid(
    columns: usize,
    stats: &[OpenUiStat],
    inside_card: bool,
    palette: &BeepPalette,
) -> AnyElement {
    let cols = columns.clamp(1, 4);

    if !inside_card {
        // Top-level stat grid: crisp `#151617` (`palette.bg_surface`) tiles with `1px solid #212226`
        // hairlines and `4px` corners separated by `8px` spacing (`.oui-grid` + `.oui-stat`).
        let mut grid_col = div().w_full().flex().flex_col().gap(px(8.0));
        for chunk in stats.chunks(cols) {
            let mut row = div().w_full().flex().flex_row().gap(px(8.0));
            for stat in chunk {
                row = row.child(
                    style_surface_frame(render_stat_cell_inner(stat, palette), palette)
                        .flex_1()
                        .min_w_0()
                        .px(px(11.0))
                        .py(px(9.0)),
                );
            }
            grid_col = grid_col.child(row);
        }
        return grid_col.into_any_element();
    }

    // Inside a card: 1px hairline-divided matrix without double outer card borders.
    let mut rows_col = div()
        .w_full()
        .border_t_1()
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .flex_col();

    for (row_idx, chunk) in stats.chunks(cols).enumerate() {
        let mut row = div().w_full().flex().flex_row();
        if row_idx > 0 {
            row = row.border_t_1().border_color(palette.border);
        }
        for (col_idx, stat) in chunk.iter().enumerate() {
            let mut cell = render_stat_cell_inner(stat, palette)
                .flex_1()
                .min_w_0()
                .px(px(11.0))
                .py(px(9.0));
            if col_idx > 0 {
                cell = cell.border_l_1().border_color(palette.border);
            }
            row = row.child(cell);
        }
        rows_col = rows_col.child(row);
    }

    rows_col.into_any_element()
}

fn render_stat_cell_inner(stat: &OpenUiStat, palette: &BeepPalette) -> gpui_kit::Div {
    let mut label_line = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(render_uppercase_mono_label(&stat.label, palette));

    let status = stat.tone.to_row_status();
    if status != RowStatus::Idle {
        label_line = label_line.child(render_status_indicator(status, palette));
    }

    let mut cell = div()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(label_line)
        .child(
            div()
                .truncate()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(16.5))
                .line_height(px(21.0))
                .text_color(palette.fg)
                .child(SharedString::from(stat.value.clone())),
        );

    if let Some(detail) = stat.detail.as_deref().filter(|d| !d.trim().is_empty()) {
        cell = cell.child(
            div()
                .truncate()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.0))
                .line_height(px(15.0))
                .text_color(tone_detail_color(stat.tone, palette))
                .child(SharedString::from(detail.to_owned())),
        );
    }

    cell
}

fn render_status_list(
    items: &[OpenUiStatusItem],
    inside_card: bool,
    palette: &BeepPalette,
) -> AnyElement {
    let mut list = div().w_full().flex().flex_col();

    for (idx, item) in items.iter().enumerate() {
        let mut text_col = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(1.5))
            .child(
                div()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.5))
                    .line_height(px(17.0))
                    .text_color(palette.fg)
                    .child(SharedString::from(item.title.clone())),
            );

        if let Some(sub) = item.subtitle.as_deref().filter(|s| !s.trim().is_empty()) {
            text_col = text_col.child(
                div()
                    .truncate()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .line_height(px(15.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(sub.to_owned())),
            );
        }

        let mut row = div()
            .w_full()
            .px(px(if inside_card { 4.0 } else { 11.0 }))
            .py(px(8.0))
            .flex()
            .items_center()
            .gap(px(9.0))
            .child(render_status_indicator(item.tone.to_row_status(), palette))
            .child(text_col);

        if idx > 0 {
            row = row.border_t_1().border_color(palette.border);
        }

        if let Some(badge) = item.badge.as_deref().filter(|b| !b.trim().is_empty()) {
            row = row.child(render_badge_chip(badge, item.tone, palette));
        }

        list = list.child(row);
    }

    if inside_card {
        list.border_t_1()
            .border_b_1()
            .border_color(palette.border)
            .into_any_element()
    } else {
        style_surface_frame(list, palette)
            .overflow_hidden()
            .into_any_element()
    }
}

fn render_table(
    columns: &[String],
    rows: &[Vec<String>],
    inside_card: bool,
    palette: &BeepPalette,
) -> AnyElement {
    let row_hover = palette.bg_hover;
    let col_count = columns
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0))
        .max(1);

    let mut table = div().w_full().flex().flex_col();

    if !columns.is_empty() {
        let mut head = div()
            .w_full()
            .px(px(11.0))
            .py(px(7.0))
            .bg(palette.bg_elevated.opacity(0.45))
            .border_b_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .gap(px(12.0));

        for idx in 0..col_count {
            let label = columns.get(idx).cloned().unwrap_or_default();
            head = head.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(render_uppercase_mono_label(&label, palette)),
            );
        }

        table = table.child(head);
    }

    for (r_idx, row_cells) in rows.iter().enumerate() {
        let mut tr = div()
            .w_full()
            .px(px(11.0))
            .py(px(7.0))
            .hover(move |s| s.bg(row_hover.opacity(0.55)))
            .flex()
            .items_center()
            .gap(px(12.0));

        if r_idx + 1 < rows.len() {
            tr = tr.border_b_1().border_color(palette.border);
        }

        for idx in 0..col_count {
            let cell_text = row_cells.get(idx).cloned().unwrap_or_default();
            let is_metric = looks_like_metric_or_code(&cell_text);
            tr = tr.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(if is_metric { mono_font() } else { sans_font() })
                    .font_weight(FontWeight::NORMAL)
                    .text_size(if is_metric { px(11.5) } else { px(12.5) })
                    .line_height(px(17.5))
                    .text_color(palette.fg)
                    .child(SharedString::from(cell_text)),
            );
        }

        table = table.child(tr);
    }

    if inside_card {
        table
            .rounded(px(OPENUI_CORNER_RADIUS_PX))
            .border_1()
            .border_color(palette.border)
            .overflow_hidden()
            .into_any_element()
    } else {
        style_surface_frame(table, palette)
            .overflow_hidden()
            .into_any_element()
    }
}

fn render_bar_chart(
    title: &str,
    bars: &[OpenUiBar],
    inside_card: bool,
    palette: &BeepPalette,
) -> AnyElement {
    let has_compare = bars.iter().any(|b| b.previous.is_some());
    let max_val = bars
        .iter()
        .flat_map(|b| {
            let mut vals = vec![b.value.abs()];
            if let Some(prev) = b.previous {
                vals.push(prev.abs());
            }
            vals
        })
        .fold(0.0f64, f64::max);
    let denom = if max_val > 0.0 { max_val } else { 1.0 };

    let mut head = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(render_uppercase_mono_label(title, palette));

    if has_compare {
        head = head.child(
            div()
                .flex_shrink_0()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(OPENUI_LABEL_FONT_PX))
                .text_color(palette.dim)
                .child(SharedString::from("DIM = BEFORE  BAR = AFTER")),
        );
    }

    let mut bars_col = div().w_full().flex().flex_col().gap(px(6.0));
    for bar in bars {
        let curr_ratio = ((bar.value.abs() / denom) as f32).clamp(0.0, 1.0);
        let prev_ratio = bar
            .previous
            .map(|p| ((p.abs() / denom) as f32).clamp(0.0, 1.0));
        let fill_color = bar_fill_color(bar.tone, palette);

        let mut track = div()
            .flex_1()
            .min_w_0()
            .h(px(8.0))
            .rounded(px(OPENUI_BAR_TRACK_RADIUS_PX))
            .bg(palette.bg_elevated)
            .relative()
            .overflow_hidden();

        if let Some(pr) = prev_ratio {
            track = track.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .w(relative(pr))
                    .bg(palette.muted.opacity(0.28)),
            );
        }

        let curr_bar = if prev_ratio.is_some() {
            div()
                .absolute()
                .top(px(1.5))
                .bottom(px(1.5))
                .left_0()
                .w(relative(curr_ratio))
                .rounded(px(1.0))
                .bg(fill_color)
        } else {
            div()
                .h_full()
                .w(relative(curr_ratio))
                .rounded(px(1.5))
                .bg(fill_color)
        };
        track = track.child(curr_bar);

        let readout = match bar.previous {
            Some(prev) => format!(
                "{} -> {}",
                format_clean_number(prev),
                format_clean_number(bar.value)
            ),
            None => format_clean_number(bar.value),
        };

        let row = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .w(px(104.0))
                    .flex_shrink_0()
                    .truncate()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .text_color(palette.fg)
                    .child(SharedString::from(bar.label.clone())),
            )
            .child(track)
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(readout)),
            );

        bars_col = bars_col.child(row);
    }

    let chart = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(head)
        .child(bars_col);

    if inside_card {
        chart.into_any_element()
    } else {
        style_surface_frame(chart, palette)
            .px(px(12.0))
            .py(px(10.0))
            .into_any_element()
    }
}

fn looks_like_metric_or_code(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || !trimmed.bytes().any(|b| b.is_ascii_digit()) {
        return false;
    }
    let stripped = trimmed.trim_start_matches(['+', '-', '~', '<', '>', '$', ' ']);
    let stripped = stripped
        .strip_prefix('v')
        .filter(|rest| rest.as_bytes().first().is_some_and(u8::is_ascii_digit))
        .unwrap_or(stripped);
    let unit_trimmed = stripped
        .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%')
        .trim_end();
    !unit_trimmed.is_empty()
        && unit_trimmed.bytes().any(|b| b.is_ascii_digit())
        && unit_trimmed.chars().all(|c| {
            c.is_ascii_digit() || matches!(c, '.' | ',' | '%' | '/' | ':' | '+' | '-' | ' ' | 'x')
        })
}

/// Returns the subtle `2px` left-accent color for a Callout:
/// info `#5e6ad2` (`palette.accent`), success `#4cb782` (`palette.ok`),
/// warn `#f2c94c` (`palette.warn`), error `#eb5757` (`palette.err`).
pub fn callout_accent_color(tone: OpenUiTone, palette: &BeepPalette) -> Hsla {
    match tone {
        OpenUiTone::Ok => palette.ok,
        OpenUiTone::Warn => palette.warn,
        OpenUiTone::Err => palette.err,
        OpenUiTone::Neutral | OpenUiTone::Accent | OpenUiTone::Muted | OpenUiTone::Mono => {
            palette.accent
        }
    }
}

fn render_callout(
    title: Option<&str>,
    text: &str,
    tone: OpenUiTone,
    palette: &BeepPalette,
) -> AnyElement {
    let accent = callout_accent_color(tone, palette);

    let mut content = div()
        .flex_1()
        .min_w_0()
        .px(px(11.0))
        .py(px(8.0))
        .flex()
        .flex_col()
        .gap(px(2.0));

    if let Some(head) = title.filter(|t| !t.trim().is_empty()) {
        content = content.child(render_uppercase_mono_label(head, palette));
    }

    content = content.child(
        div()
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(12.5))
            .line_height(px(18.0))
            .text_color(palette.fg)
            .child(SharedString::from(text.to_owned())),
    );

    style_surface_frame(div().w_full().overflow_hidden().flex().flex_row(), palette)
        .child(div().w(px(2.0)).flex_shrink_0().bg(accent))
        .child(content)
        .into_any_element()
}

/// Visual surface, border, and foreground tokens for an OpenUI button variant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ButtonVisualTokens {
    pub bg: Hsla,
    pub hover_bg: Hsla,
    pub active_bg: Hsla,
    pub border: Option<Hsla>,
    pub hover_border: Option<Hsla>,
    pub fg: Hsla,
}

/// Resolves [`ButtonVisualTokens`] for an OpenUI button variant against the active palette.
pub fn button_visual_tokens(
    variant: OpenUiButtonVariant,
    palette: &BeepPalette,
) -> ButtonVisualTokens {
    let on_primary = Hsla::from(rgb(ON_PRIMARY_HEX));
    match variant {
        OpenUiButtonVariant::Primary => ButtonVisualTokens {
            bg: palette.accent,
            hover_bg: palette.accent.opacity(0.90),
            active_bg: palette.accent.opacity(0.82),
            border: Some(palette.accent),
            hover_border: Some(palette.accent),
            fg: on_primary,
        },
        OpenUiButtonVariant::Secondary => ButtonVisualTokens {
            bg: palette.bg_elevated,
            hover_bg: palette.bg_hover,
            active_bg: palette.bg_selected,
            border: Some(palette.border),
            hover_border: Some(palette.border_strong),
            fg: palette.fg,
        },
        OpenUiButtonVariant::Quiet => ButtonVisualTokens {
            bg: palette.bg_base.opacity(0.0),
            hover_bg: palette.bg_hover,
            active_bg: palette.bg_selected,
            border: None,
            hover_border: None,
            fg: palette.muted,
        },
        OpenUiButtonVariant::Danger => ButtonVisualTokens {
            bg: palette.bg_elevated,
            hover_bg: palette.bg_hover,
            active_bg: palette.bg_selected,
            border: Some(palette.border),
            hover_border: Some(palette.err.opacity(0.45)),
            fg: palette.err,
        },
    }
}

fn render_action_row(actions: &[OpenUiAction], ctx: &mut RenderCtx<'_>) -> AnyElement {
    let palette = *ctx.palette;
    let doc_hash = ctx.doc_hash;
    let mut row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0));

    for action in actions {
        let seq = *ctx.action_seq;
        *ctx.action_seq += 1;

        let btn_id = ElementId::Name(SharedString::from(format!(
            "openui-action-{doc_hash:016x}-{seq}-{}",
            action.id
        )));
        let cb = Rc::clone(ctx.on_action);
        let payload = action.clone();

        row = row.child(render_single_button(
            btn_id,
            &action.label,
            action.variant,
            &palette,
            move |window, cx| cb(payload.clone(), window, cx),
        ));
    }

    row.into_any_element()
}

fn render_single_button(
    id: ElementId,
    label: &str,
    variant: OpenUiButtonVariant,
    palette: &BeepPalette,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let tokens = button_visual_tokens(variant, palette);
    let hover_fg = if variant == OpenUiButtonVariant::Quiet {
        palette.fg
    } else {
        tokens.fg
    };

    let mut btn = div()
        .id(id)
        .h(px(OPENUI_BUTTON_HEIGHT_PX))
        .px(px(10.0))
        .rounded(px(OPENUI_CORNER_RADIUS_PX))
        .bg(tokens.bg)
        .cursor_pointer()
        .hover(move |s| {
            let next = s.bg(tokens.hover_bg).text_color(hover_fg);
            if let Some(hb) = tokens.hover_border {
                next.border_color(hb)
            } else {
                next
            }
        })
        .active(move |s| s.bg(tokens.active_bg))
        .flex()
        .items_center()
        .font_family(sans_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(12.0))
        .text_color(tokens.fg)
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(SharedString::from(label.to_owned()));

    if let Some(bc) = tokens.border {
        btn = btn.border_1().border_color(bc);
    }

    btn.into_any_element()
}

// ---------------------------------------------------------------------------
// Stateful Tabs & Form RenderOnce elements
// ---------------------------------------------------------------------------

#[derive(IntoElement)]
struct OpenUiTabsElement {
    id_prefix: String,
    doc_hash: u64,
    base_seq: usize,
    tabs: Vec<OpenUiTab>,
    default_active: usize,
    inside_card: bool,
    palette: BeepPalette,
    on_action: OpenUiActionCallback,
}

impl RenderOnce for OpenUiTabsElement {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        let tab_count = self.tabs.len();
        if tab_count == 0 {
            return div().into_any_element();
        }

        let initial = self.default_active.min(tab_count - 1);
        let state_id = ElementId::Name(SharedString::from(self.id_prefix.clone()));
        let active_state = window.use_keyed_state(state_id, cx, |_, _| initial);
        let selected = (*active_state.read(cx)).min(tab_count - 1);

        let mut tab_bar = div()
            .w_full()
            .px(px(if self.inside_card { 0.0 } else { 11.0 }))
            .border_b_1()
            .border_color(palette.border)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(14.0));

        for (idx, tab) in self.tabs.iter().enumerate() {
            let is_active = idx == selected;
            let trigger_id =
                ElementId::Name(SharedString::from(format!("{}-tab-{idx}", self.id_prefix)));
            let state_handle = active_state.clone();

            let mut trigger = div()
                .id(trigger_id)
                .h(px(28.0))
                .relative()
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(5.0))
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(if is_active { palette.fg } else { palette.muted })
                .hover(move |s| s.text_color(palette.fg))
                .on_click(move |_, _, cx| {
                    state_handle.update(cx, |curr, cx| {
                        if *curr != idx {
                            *curr = idx;
                            cx.notify();
                        }
                    });
                })
                .child(SharedString::from(tab.label.clone()));

            if let Some(count) = tab.count.as_deref().filter(|c| !c.trim().is_empty()) {
                trigger = trigger.child(
                    div()
                        .font_family(mono_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(OPENUI_LABEL_FONT_PX))
                        .text_color(palette.dim)
                        .child(SharedString::from(count.to_owned())),
                );
            }

            if is_active {
                trigger = trigger.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(2.0))
                        .bg(palette.accent),
                );
            }

            tab_bar = tab_bar.child(trigger);
        }

        let mut sub_seq = self.base_seq.saturating_add(selected.saturating_mul(1024));
        let mut sub_ctx = RenderCtx {
            doc_hash: self.doc_hash,
            action_seq: &mut sub_seq,
            palette: &palette,
            on_action: &self.on_action,
        };
        let mut panel = div().w_full().flex().flex_col().gap(px(8.0));

        if self.inside_card {
            panel = panel.pt(px(10.0));
        } else {
            panel = panel.px(px(12.0)).py(px(10.0));
        }

        for child in &self.tabs[selected].children {
            panel = panel.child(render_node(child, true, &mut sub_ctx));
        }

        let container = div().w_full().flex().flex_col().child(tab_bar).child(panel);

        if self.inside_card {
            container.into_any_element()
        } else {
            style_surface_frame(container, &palette)
                .overflow_hidden()
                .into_any_element()
        }
    }
}

#[derive(Debug, Clone)]
struct SelectControlState {
    selected: usize,
    open: bool,
}

#[derive(Clone)]
enum FormFieldHandle {
    Input {
        state: Entity<InputState>,
        required: bool,
    },
    TextArea {
        state: Entity<TextareaState>,
        required: bool,
    },
    Select {
        state: Entity<SelectControlState>,
        options: Vec<String>,
    },
    Toggle {
        state: Entity<bool>,
    },
}

#[derive(IntoElement)]
struct OpenUiFormElement {
    id_prefix: String,
    name: String,
    fields: Vec<OpenUiFormField>,
    submit_label: String,
    inside_card: bool,
    palette: BeepPalette,
    on_action: OpenUiActionCallback,
}

impl RenderOnce for OpenUiFormElement {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        let mut form_col = div().w_full().flex().flex_col().gap(px(10.0));
        let mut readers: Vec<(String, FormFieldHandle)> = Vec::with_capacity(self.fields.len());

        for (idx, field) in self.fields.iter().enumerate() {
            match field {
                OpenUiFormField::Input {
                    name,
                    label,
                    default_value,
                    placeholder,
                    required,
                } => {
                    let state_id = ElementId::Name(SharedString::from(format!(
                        "{}-input-{idx}-{name}",
                        self.id_prefix
                    )));
                    let init_default = default_value.clone();
                    let init_placeholder = placeholder.clone();
                    let input_state = window.use_keyed_state(state_id, cx, |window, cx| {
                        InputState::new(window, cx)
                            .placeholder(init_placeholder)
                            .default_value(init_default)
                    });

                    readers.push((
                        name.clone(),
                        FormFieldHandle::Input {
                            state: input_state.clone(),
                            required: *required,
                        },
                    ));

                    let field_el = div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(render_uppercase_mono_label(label, &palette))
                        .child(
                            div()
                                .w_full()
                                .h(px(OPENUI_BUTTON_HEIGHT_PX))
                                .px(px(8.0))
                                .rounded(px(OPENUI_CORNER_RADIUS_PX))
                                .bg(palette.bg_elevated)
                                .border_1()
                                .border_color(palette.border)
                                .flex()
                                .items_center()
                                .child(
                                    Input::new(&input_state)
                                        .appearance(false)
                                        .xsmall()
                                        .w_full()
                                        .font_family(sans_font())
                                        .text_size(px(12.5))
                                        .text_color(palette.fg),
                                ),
                        );
                    form_col = form_col.child(field_el);
                }
                OpenUiFormField::TextArea {
                    name,
                    label,
                    default_value,
                    placeholder,
                    rows,
                    required,
                } => {
                    let state_id = ElementId::Name(SharedString::from(format!(
                        "{}-textarea-{idx}-{name}",
                        self.id_prefix
                    )));
                    let init_default = default_value.clone();
                    let init_placeholder = placeholder.clone();
                    let init_rows = *rows;
                    let area_state = window.use_keyed_state(state_id, cx, |window, cx| {
                        TextareaState::new(window, cx)
                            .rows(init_rows)
                            .placeholder(init_placeholder)
                            .default_value(init_default)
                    });

                    readers.push((
                        name.clone(),
                        FormFieldHandle::TextArea {
                            state: area_state.clone(),
                            required: *required,
                        },
                    ));

                    let field_el = div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(render_uppercase_mono_label(label, &palette))
                        .child(
                            div()
                                .w_full()
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(OPENUI_CORNER_RADIUS_PX))
                                .bg(palette.bg_elevated)
                                .border_1()
                                .border_color(palette.border)
                                .child(
                                    Textarea::new(&area_state)
                                        .appearance(false)
                                        .bordered(false)
                                        .xsmall()
                                        .w_full()
                                        .font_family(sans_font())
                                        .text_size(px(12.5))
                                        .text_color(palette.fg),
                                ),
                        );
                    form_col = form_col.child(field_el);
                }
                OpenUiFormField::Select {
                    name,
                    label,
                    options,
                    default_value,
                } => {
                    let initial_idx = options.iter().position(|o| o == default_value).unwrap_or(0);
                    let state_id = ElementId::Name(SharedString::from(format!(
                        "{}-select-{idx}-{name}",
                        self.id_prefix
                    )));
                    let sel_state =
                        window.use_keyed_state(state_id, cx, |_, _| SelectControlState {
                            selected: initial_idx,
                            open: false,
                        });
                    let snapshot = sel_state.read(cx).clone();
                    let current_idx = snapshot.selected.min(options.len().saturating_sub(1));
                    let current_label = options.get(current_idx).cloned().unwrap_or_default();

                    readers.push((
                        name.clone(),
                        FormFieldHandle::Select {
                            state: sel_state.clone(),
                            options: options.clone(),
                        },
                    ));

                    let trigger_id = ElementId::Name(SharedString::from(format!(
                        "{}-select-trigger-{idx}",
                        self.id_prefix
                    )));
                    let trigger_handle = sel_state.clone();
                    let trigger = div()
                        .id(trigger_id)
                        .w_full()
                        .h(px(OPENUI_BUTTON_HEIGHT_PX))
                        .px(px(9.0))
                        .rounded(px(OPENUI_CORNER_RADIUS_PX))
                        .bg(palette.bg_elevated)
                        .border_1()
                        .border_color(if snapshot.open {
                            palette.accent
                        } else {
                            palette.border
                        })
                        .cursor_pointer()
                        .hover(move |s| s.bg(palette.bg_hover))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .on_click(move |_, _, cx| {
                            trigger_handle.update(cx, |st, cx| {
                                st.open = !st.open;
                                cx.notify();
                            });
                        })
                        .child(
                            div()
                                .truncate()
                                .font_family(sans_font())
                                .font_weight(FontWeight::NORMAL)
                                .text_size(px(12.5))
                                .text_color(palette.fg)
                                .child(SharedString::from(current_label)),
                        )
                        .child(if snapshot.open {
                            icons::chevron_up(palette.dim)
                        } else {
                            icons::chevron_down(palette.dim)
                        });

                    let mut select_stack = div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(render_uppercase_mono_label(label, &palette))
                        .child(trigger);

                    if snapshot.open {
                        let mut menu = div()
                            .w_full()
                            .p(px(3.0))
                            .rounded(px(OPENUI_CORNER_RADIUS_PX))
                            .bg(palette.bg_elevated)
                            .border_1()
                            .border_color(palette.border)
                            .flex()
                            .flex_col()
                            .gap(px(1.0));

                        for (opt_idx, opt_label) in options.iter().enumerate() {
                            let is_picked = opt_idx == current_idx;
                            let opt_id = ElementId::Name(SharedString::from(format!(
                                "{}-select-{idx}-opt-{opt_idx}",
                                self.id_prefix
                            )));
                            let opt_handle = sel_state.clone();
                            let mut opt_row = div()
                                .id(opt_id)
                                .w_full()
                                .h(px(24.0))
                                .px(px(8.0))
                                .rounded(px(OPENUI_BADGE_RADIUS_PX))
                                .bg(if is_picked {
                                    palette.bg_selected
                                } else {
                                    palette.bg_elevated.opacity(0.0)
                                })
                                .cursor_pointer()
                                .hover(move |s| s.bg(palette.bg_hover))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .on_click(move |_, _, cx| {
                                    opt_handle.update(cx, |st, cx| {
                                        st.selected = opt_idx;
                                        st.open = false;
                                        cx.notify();
                                    });
                                })
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(sans_font())
                                        .font_weight(FontWeight::NORMAL)
                                        .text_size(px(12.0))
                                        .text_color(palette.fg)
                                        .child(SharedString::from(opt_label.clone())),
                                );
                            if is_picked {
                                opt_row = opt_row.child(icons::render_glyph(
                                    icons::UiGlyph::Check,
                                    11.5,
                                    palette.accent,
                                ));
                            }
                            menu = menu.child(opt_row);
                        }
                        select_stack = select_stack.child(menu);
                    }

                    form_col = form_col.child(select_stack);
                }
                OpenUiFormField::Toggle {
                    name,
                    label,
                    description,
                    default_value,
                } => {
                    let state_id = ElementId::Name(SharedString::from(format!(
                        "{}-toggle-{idx}-{name}",
                        self.id_prefix
                    )));
                    let init_checked = *default_value;
                    let toggle_state = window.use_keyed_state(state_id, cx, |_, _| init_checked);
                    let checked = *toggle_state.read(cx);

                    readers.push((
                        name.clone(),
                        FormFieldHandle::Toggle {
                            state: toggle_state.clone(),
                        },
                    ));

                    let mut text_col = div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.5))
                        .child(
                            div()
                                .truncate()
                                .font_family(sans_font())
                                .font_weight(FontWeight::NORMAL)
                                .text_size(px(12.5))
                                .line_height(px(17.0))
                                .text_color(palette.fg)
                                .child(SharedString::from(label.clone())),
                        );

                    if let Some(desc) = description.as_deref().filter(|d| !d.trim().is_empty()) {
                        text_col = text_col.child(
                            div()
                                .truncate()
                                .font_family(mono_font())
                                .font_weight(FontWeight::NORMAL)
                                .text_size(px(11.0))
                                .line_height(px(15.0))
                                .text_color(palette.muted)
                                .child(SharedString::from(desc.to_owned())),
                        );
                    }

                    let thumb_color = Hsla::from(rgb(ON_PRIMARY_HEX));
                    let switch_track = div()
                        .w(px(28.0))
                        .h(px(16.0))
                        .px(px(2.0))
                        .rounded_full()
                        .bg(if checked {
                            palette.accent
                        } else {
                            palette.bg_selected
                        })
                        .border_1()
                        .border_color(if checked {
                            palette.accent
                        } else {
                            palette.border_strong
                        })
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(if checked {
                            div().flex_1().into_any_element()
                        } else {
                            div()
                                .w(px(10.0))
                                .h(px(10.0))
                                .rounded_full()
                                .bg(palette.muted)
                                .into_any_element()
                        })
                        .child(if checked {
                            div()
                                .w(px(10.0))
                                .h(px(10.0))
                                .rounded_full()
                                .bg(thumb_color)
                                .into_any_element()
                        } else {
                            div().flex_1().into_any_element()
                        });

                    let toggle_id = ElementId::Name(SharedString::from(format!(
                        "{}-toggle-row-{idx}",
                        self.id_prefix
                    )));
                    let row_bg = if self.inside_card {
                        palette.bg_elevated
                    } else {
                        palette.bg_surface
                    };
                    let toggle_handle = toggle_state.clone();
                    let toggle_row = div()
                        .id(toggle_id)
                        .w_full()
                        .px(px(11.0))
                        .py(px(8.0))
                        .rounded(px(OPENUI_CORNER_RADIUS_PX))
                        .bg(row_bg)
                        .border_1()
                        .border_color(palette.border)
                        .cursor_pointer()
                        .hover(move |s| s.bg(palette.bg_hover))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .on_click(move |_, _, cx| {
                            toggle_handle.update(cx, |on, cx| {
                                *on = !*on;
                                cx.notify();
                            });
                        })
                        .child(text_col)
                        .child(switch_track);

                    form_col = form_col.child(toggle_row);
                }
            }
        }

        let submit_id = ElementId::Name(SharedString::from(format!("{}-submit", self.id_prefix)));
        let form_name = self.name.clone();
        let submit_label = self.submit_label.clone();
        let cb = Rc::clone(&self.on_action);

        let submit_btn = render_single_button(
            submit_id,
            &self.submit_label,
            OpenUiButtonVariant::Primary,
            &palette,
            move |window, cx| {
                let mut collected = Vec::with_capacity(readers.len());
                for (field_key, handle) in &readers {
                    match handle {
                        FormFieldHandle::Input { state, required } => {
                            let val = state.read(cx).value().to_string();
                            if *required && val.trim().is_empty() {
                                state.update(cx, |s, cx| s.focus(window, cx));
                                return;
                            }
                            collected.push((field_key.clone(), OpenUiFormValue::Text(val)));
                        }
                        FormFieldHandle::TextArea { state, required } => {
                            let val = state.read(cx).value().to_string();
                            if *required && val.trim().is_empty() {
                                state.update(cx, |s, cx| s.focus(window, cx));
                                return;
                            }
                            collected.push((field_key.clone(), OpenUiFormValue::Text(val)));
                        }
                        FormFieldHandle::Select { state, options } => {
                            let idx = state.read(cx).selected.min(options.len().saturating_sub(1));
                            let val = options.get(idx).cloned().unwrap_or_default();
                            collected.push((field_key.clone(), OpenUiFormValue::Text(val)));
                        }
                        FormFieldHandle::Toggle { state } => {
                            collected
                                .push((field_key.clone(), OpenUiFormValue::Bool(*state.read(cx))));
                        }
                    }
                }
                let prompt = format_openui_form(&form_name, &collected);
                cb(
                    OpenUiAction {
                        id: format!("openui-form-{form_name}"),
                        label: submit_label.clone(),
                        prompt,
                        variant: OpenUiButtonVariant::Primary,
                    },
                    window,
                    cx,
                );
            },
        );

        form_col = form_col.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(submit_btn),
        );

        if self.inside_card {
            form_col.into_any_element()
        } else {
            style_surface_frame(form_col, &palette)
                .px(px(12.0))
                .py(px(10.0))
                .into_any_element()
        }
    }
}

// ---------------------------------------------------------------------------
// Palette semantic tone helpers
// ---------------------------------------------------------------------------

fn tone_text_color(tone: OpenUiTone, palette: &BeepPalette) -> Hsla {
    match tone {
        OpenUiTone::Neutral | OpenUiTone::Mono => palette.fg,
        OpenUiTone::Muted => palette.muted,
        OpenUiTone::Ok => palette.ok,
        OpenUiTone::Warn => palette.warn,
        OpenUiTone::Err => palette.err,
        OpenUiTone::Accent => palette.link,
    }
}

fn tone_detail_color(tone: OpenUiTone, palette: &BeepPalette) -> Hsla {
    match tone {
        OpenUiTone::Ok => palette.ok,
        OpenUiTone::Warn => palette.warn,
        OpenUiTone::Err => palette.err,
        OpenUiTone::Accent => palette.link,
        OpenUiTone::Neutral | OpenUiTone::Muted | OpenUiTone::Mono => palette.muted,
    }
}

fn bar_fill_color(tone: OpenUiTone, palette: &BeepPalette) -> Hsla {
    match tone {
        OpenUiTone::Ok => palette.ok,
        OpenUiTone::Warn => palette.warn,
        OpenUiTone::Err => palette.err,
        OpenUiTone::Muted => palette.muted,
        OpenUiTone::Neutral | OpenUiTone::Mono | OpenUiTone::Accent => palette.accent,
    }
}

fn badge_colors(tone: OpenUiTone, palette: &BeepPalette) -> (Hsla, Hsla, Hsla) {
    match tone {
        OpenUiTone::Ok => (
            palette.ok.opacity(0.09),
            palette.ok.opacity(0.26),
            palette.ok,
        ),
        OpenUiTone::Warn => (
            palette.warn.opacity(0.09),
            palette.warn.opacity(0.26),
            palette.warn,
        ),
        OpenUiTone::Err => (
            palette.err.opacity(0.09),
            palette.err.opacity(0.26),
            palette.err,
        ),
        OpenUiTone::Accent => (
            palette.accent.opacity(0.11),
            palette.accent.opacity(0.30),
            palette.link,
        ),
        OpenUiTone::Neutral | OpenUiTone::Muted | OpenUiTone::Mono => {
            (palette.bg_elevated, palette.border, palette.muted)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        OPENUI_BUTTON_HEIGHT_PX, OPENUI_CORNER_RADIUS_PX, OPENUI_LABEL_FONT_PX,
        OpenUiButtonVariant, OpenUiFormField, OpenUiFormValue, OpenUiNode, OpenUiTone,
        button_visual_tokens, callout_accent_color, extract_fenced_openui_blocks,
        format_openui_form, looks_like_metric_or_code, parse_openui_block,
    };
    use crate::theme::BeepPalette;
    use beep_app::RowStatus;
    use gpui_kit::{Hsla, rgb};

    #[test]
    fn parses_fenced_openui_dsl_with_forward_refs_stats_list_and_actions() {
        let src = r#"```openui
root = Stack([head, metrics, checks, acts])
head = Heading("Release 0.14.2 readiness", "3 targets checked")
metrics = Grid([m1, m2])
m1 = Stat("Tests", "418 / 419", "1 flaky on android", "warn")
m2 = Stat("Mesh peers", "3 online", "0 protocol breaks", "ok")
checks = List([c1, c2])
c1 = Row("beep-desktop", "cargo test + playwright", "pass", "ok")
c2 = Row("beep-android", "sync_reconnect_test timed out", "flaky", "warn")
acts = Actions([a1, a2])
a1 = Button("Cut desktop release", @ToAssistant("Cut desktop 0.14.2 now."), "primary")
a2 = Button("Re-run android test", @ToAssistant("Re-run sync_reconnect_test."), "secondary")
```"#;

        let doc = parse_openui_block(src).expect("valid openui block");
        assert_eq!(doc.blocks.len(), 4);

        assert_eq!(
            doc.blocks[0],
            OpenUiNode::Heading {
                title: "Release 0.14.2 readiness".into(),
                subtitle: Some("3 targets checked".into()),
            }
        );

        match &doc.blocks[1] {
            OpenUiNode::StatGrid { columns, stats } => {
                assert_eq!(*columns, 2);
                assert_eq!(stats.len(), 2);
                assert_eq!(stats[0].label, "Tests");
                assert_eq!(stats[0].value, "418 / 419");
                assert_eq!(stats[0].tone, OpenUiTone::Warn);
                assert_eq!(stats[0].tone.to_row_status(), RowStatus::NeedsYou);
                assert_eq!(stats[1].tone, OpenUiTone::Ok);
                assert_eq!(stats[1].tone.to_row_status(), RowStatus::Unread);
            }
            other => panic!("expected StatGrid, got {other:?}"),
        }

        match &doc.blocks[2] {
            OpenUiNode::StatusList { items } => {
                assert_eq!(items.len(), 2);
                assert_eq!(items[0].title, "beep-desktop");
                assert_eq!(items[0].badge.as_deref(), Some("pass"));
                assert_eq!(items[0].tone, OpenUiTone::Ok);
            }
            other => panic!("expected StatusList, got {other:?}"),
        }

        match &doc.blocks[3] {
            OpenUiNode::ActionRow { actions } => {
                assert_eq!(actions.len(), 2);
                assert_eq!(actions[0].label, "Cut desktop release");
                assert_eq!(actions[0].prompt, "Cut desktop 0.14.2 now.");
                assert_eq!(actions[0].variant, OpenUiButtonVariant::Primary);
                assert_eq!(actions[1].variant, OpenUiButtonVariant::Secondary);
            }
            other => panic!("expected ActionRow, got {other:?}"),
        }
    }

    #[test]
    fn parses_json_card_table_callout_and_action_row() {
        let json = r#"{
            "title": "Build report",
            "blocks": [
                {
                    "type": "Card",
                    "title": "Crate timings",
                    "children": [
                        {
                            "type": "Table",
                            "columns": ["Crate", "Duration", "Status"],
                            "rows": [
                                ["beep-app", "1.4s", "ok"],
                                ["beep-gpui", "2.1s", "ok"]
                            ]
                        },
                        {
                            "type": "Callout",
                            "tone": "warn",
                            "title": "Cache notice",
                            "text": "Cold shader cache added 380ms on first launch."
                        },
                        {
                            "type": "ActionRow",
                            "actions": [
                                {
                                    "id": "bench",
                                    "label": "Run headless bench",
                                    "prompt": "Run beep-gpui --bench now.",
                                    "variant": "primary"
                                }
                            ]
                        }
                    ]
                }
            ]
        }"#;

        let doc = parse_openui_block(json).expect("valid json openui doc");
        assert_eq!(doc.title.as_deref(), Some("Build report"));
        assert_eq!(doc.blocks.len(), 1);

        let OpenUiNode::Card {
            title, children, ..
        } = &doc.blocks[0]
        else {
            panic!("expected outer Card");
        };
        assert_eq!(title.as_deref(), Some("Crate timings"));
        assert_eq!(children.len(), 3);

        match &children[0] {
            OpenUiNode::Table { columns, rows } => {
                assert_eq!(columns, &["Crate", "Duration", "Status"]);
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[0], vec!["beep-app", "1.4s", "ok"]);
            }
            other => panic!("expected Table, got {other:?}"),
        }

        match &children[1] {
            OpenUiNode::Callout { title, text, tone } => {
                assert_eq!(title.as_deref(), Some("Cache notice"));
                assert!(text.contains("380ms"));
                assert_eq!(*tone, OpenUiTone::Warn);
            }
            other => panic!("expected Callout, got {other:?}"),
        }

        match &children[2] {
            OpenUiNode::ActionRow { actions } => {
                assert_eq!(actions.len(), 1);
                assert_eq!(actions[0].id, "bench");
                assert_eq!(actions[0].prompt, "Run beep-gpui --bench now.");
                assert_eq!(actions[0].variant, OpenUiButtonVariant::Primary);
            }
            other => panic!("expected ActionRow, got {other:?}"),
        }
    }

    #[test]
    fn parses_dsl_card_and_table_and_rejects_empty_input() {
        let dsl = r#"
            root = Card([tbl])
            tbl = Table(["Host", "Latency"], [["local-box", "0.4ms"], ["gpu-box", "12.8ms"]])
        "#;

        let doc = parse_openui_block(dsl).expect("valid dsl card + table");
        assert_eq!(doc.blocks.len(), 1);
        match &doc.blocks[0] {
            OpenUiNode::Card { children, .. } => {
                assert_eq!(children.len(), 1);
                assert!(matches!(
                    &children[0],
                    OpenUiNode::Table { columns, rows }
                    if columns.len() == 2 && rows.len() == 2
                ));
            }
            other => panic!("expected Card, got {other:?}"),
        }

        assert!(parse_openui_block("   ").is_err());
        assert!(parse_openui_block("{ broken json").is_err());
    }

    #[test]
    fn extracts_fenced_openui_blocks_from_assistant_markdown() {
        let md = "Summary above.\n\n```openui\nroot = Callout(\"ok\", \"All checks green\")\n```\n\nTrailing note.";
        let extracted = extract_fenced_openui_blocks(md);
        assert_eq!(extracted.len(), 1);
        let doc = extracted[0].as_ref().expect("parsed fenced block");
        assert_eq!(
            doc.blocks,
            vec![OpenUiNode::Callout {
                title: None,
                text: "All checks green".into(),
                tone: OpenUiTone::Ok,
            }]
        );
    }

    #[test]
    fn parses_barchart_tabs_and_forms_across_dsl_and_json() {
        let dsl = r#"
            root = Stack([chart, tabs, rollout])
            chart = BarChart("Frame time (ms)", [b1, b2])
            b1 = Bar("p50", 4.8, 1.9, "ok")
            b2 = Bar("p99", 8.4, "warn")
            tabs = Tabs([t1, t2], "Checks")
            t1 = Tab("Summary", "2", [KV("Target", "linux-x64", "accent")])
            t2 = Tab("Checks", [Badge("ready", "ok")])
            rollout = Form("rollout", [Button("Deploy", "primary")], [
                FormControl("Channel", Select("target", "Target", [SelectItem("canary", "canary"), SelectItem("stable", "stable")], "canary")),
                Input("note", "Release note", "v0.14.2", "Optional note", { required: true }),
                TextArea("summary", "Changelog", "", "User-facing summary", 4),
                Toggle("rollback", "Auto rollback", "Revert on health check failure", true)
            ])
        "#;

        let doc = parse_openui_block(dsl).expect("valid barchart, tabs, and form dsl");
        assert_eq!(doc.blocks.len(), 3);

        match &doc.blocks[0] {
            OpenUiNode::BarChart { title, bars } => {
                assert_eq!(title, "Frame time (ms)");
                assert_eq!(bars.len(), 2);
                assert_eq!(bars[0].label, "p50");
                assert_eq!(bars[0].previous, Some(4.8));
                assert_eq!(bars[0].value, 1.9);
                assert_eq!(bars[0].tone, OpenUiTone::Ok);
                assert_eq!(bars[1].previous, None);
                assert_eq!(bars[1].value, 8.4);
                assert_eq!(bars[1].tone, OpenUiTone::Warn);
            }
            other => panic!("expected BarChart, got {other:?}"),
        }

        match &doc.blocks[1] {
            OpenUiNode::Tabs { tabs, active } => {
                assert_eq!(tabs.len(), 2);
                assert_eq!(*active, 1);
                assert_eq!(tabs[0].label, "Summary");
                assert_eq!(tabs[0].count.as_deref(), Some("2"));
                assert_eq!(tabs[1].label, "Checks");
                assert!(matches!(
                    tabs[1].children.as_slice(),
                    [OpenUiNode::Badge { text, tone: OpenUiTone::Ok }] if text == "ready"
                ));
            }
            other => panic!("expected Tabs, got {other:?}"),
        }

        match &doc.blocks[2] {
            OpenUiNode::Form {
                name,
                fields,
                submit_label,
            } => {
                assert_eq!(name, "rollout");
                assert_eq!(submit_label, "Deploy");
                assert_eq!(fields.len(), 4);
                assert_eq!(
                    fields[0],
                    OpenUiFormField::Select {
                        name: "target".into(),
                        label: "Channel".into(),
                        options: vec!["canary".into(), "stable".into()],
                        default_value: "canary".into(),
                    }
                );
                assert!(matches!(
                    &fields[1],
                    OpenUiFormField::Input { name, required: true, .. } if name == "note"
                ));
                assert!(matches!(
                    &fields[2],
                    OpenUiFormField::TextArea { name, rows: 4, .. } if name == "summary"
                ));
                assert!(matches!(
                    &fields[3],
                    OpenUiFormField::Toggle { name, default_value: true, .. } if name == "rollback"
                ));
            }
            other => panic!("expected Form, got {other:?}"),
        }

        let formatted = format_openui_form(
            "rollout",
            &[
                ("target".into(), OpenUiFormValue::Text("canary".into())),
                ("rollback".into(), OpenUiFormValue::Bool(true)),
            ],
        );
        assert_eq!(
            formatted,
            "Form rollout:\n- target: canary\n- rollback: yes"
        );
    }

    #[test]
    fn linear_dark_tokens_and_metric_detection_match_beep_spec() {
        let p = BeepPalette::dark();
        assert_eq!(p.bg_surface, Hsla::from(rgb(0x151617)));
        assert_eq!(p.border, Hsla::from(rgb(0xFFFFFF)).opacity(0.065));
        assert_eq!(OPENUI_CORNER_RADIUS_PX, 4.0);
        assert_eq!(OPENUI_LABEL_FONT_PX, 10.0);
        assert_eq!(OPENUI_BUTTON_HEIGHT_PX, 26.0);

        // Callout left-accent tokens: info #5e6ad2, success #4cb782, warn #f2c94c, error #eb5757.
        assert_eq!(
            callout_accent_color(OpenUiTone::Neutral, &p),
            Hsla::from(rgb(0x5E6AD2))
        );
        assert_eq!(
            callout_accent_color(OpenUiTone::Accent, &p),
            Hsla::from(rgb(0x5E6AD2))
        );
        assert_eq!(
            callout_accent_color(OpenUiTone::Ok, &p),
            Hsla::from(rgb(0x4CB782))
        );
        assert_eq!(
            callout_accent_color(OpenUiTone::Warn, &p),
            Hsla::from(rgb(0xF2C94C))
        );
        assert_eq!(
            callout_accent_color(OpenUiTone::Err, &p),
            Hsla::from(rgb(0xEB5757))
        );

        // Buttons: 26px tall, #5e6ad2 primary, #1b1c1f secondary with 1px #212226 hairline.
        let pri = button_visual_tokens(OpenUiButtonVariant::Primary, &p);
        assert_eq!(pri.bg, Hsla::from(rgb(0x5E6AD2)));
        assert_eq!(pri.fg, Hsla::from(rgb(0xFFFFFF)));

        let sec = button_visual_tokens(OpenUiButtonVariant::Secondary, &p);
        assert_eq!(sec.bg, Hsla::from(rgb(0x1B1C1F)));
        assert_eq!(sec.border, Some(Hsla::from(rgb(0x212226))));
        assert_eq!(sec.fg, Hsla::from(rgb(0xE3E4E6)));

        let danger = button_visual_tokens(OpenUiButtonVariant::Danger, &p);
        assert_eq!(danger.bg, Hsla::from(rgb(0x1B1C1F)));
        assert_eq!(danger.border, Some(Hsla::from(rgb(0x212226))));
        assert_eq!(danger.fg, Hsla::from(rgb(0xEB5757)));

        assert!(looks_like_metric_or_code("1.4s"));
        assert!(looks_like_metric_or_code("12.8ms"));
        assert!(looks_like_metric_or_code("418 / 419"));
        assert!(looks_like_metric_or_code("99.9%"));
        assert!(looks_like_metric_or_code("v0.14.2"));
        assert!(!looks_like_metric_or_code("beep-gpui"));
        assert!(!looks_like_metric_or_code("local-box"));
    }

    #[test]
    fn parses_json_barchart_tabs_form_and_badge() {
        let json = r#"{
            "blocks": [
                {
                    "type": "BarChart",
                    "title": "Throughput",
                    "bars": [
                        { "label": "local-box", "previous": 120, "value": 240, "tone": "ok" }
                    ]
                },
                {
                    "type": "Tabs",
                    "active": "details",
                    "tabs": [
                        { "id": "overview", "label": "Overview", "text": "Summary pane" },
                        {
                            "id": "details",
                            "label": "Details",
                            "count": 1,
                            "children": [{ "type": "Badge", "text": "verified", "tone": "info" }]
                        }
                    ]
                },
                {
                    "type": "Form",
                    "name": "config",
                    "submitLabel": "Apply",
                    "fields": [
                        { "type": "Select", "name": "env", "label": "Environment", "options": ["staging", "prod"], "defaultValue": "prod" },
                        { "type": "Toggle", "name": "dry_run", "label": "Dry run", "defaultValue": true }
                    ]
                }
            ]
        }"#;

        let doc = parse_openui_block(json).expect("valid json barchart, tabs, and form");
        assert_eq!(doc.blocks.len(), 3);
        assert!(matches!(
            &doc.blocks[0],
            OpenUiNode::BarChart { title, bars } if title == "Throughput" && bars.len() == 1 && bars[0].previous == Some(120.0)
        ));
        assert!(matches!(
            &doc.blocks[1],
            OpenUiNode::Tabs { tabs, active: 1 } if tabs.len() == 2 && tabs[1].count.as_deref() == Some("1")
        ));
        assert!(matches!(
            &doc.blocks[2],
            OpenUiNode::Form { name, submit_label, fields }
            if name == "config" && submit_label == "Apply" && fields.len() == 2
        ));
    }
}
