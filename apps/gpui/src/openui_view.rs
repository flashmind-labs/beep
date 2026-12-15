//! Native GPUI parser and renderer for Beep's declarative OpenUI blocks.
//!
//! Supports both JSON OpenUI payloads (used by OpenUI-only plugins and structured
//! payloads) and Beep's fenced `openui` DSL (`root = Stack([...])`, `Card`, `StatGrid` /
//! `Grid([Stat(...)])`, `StatusList` / `List([Row(...)])`, `Table`, `Callout`, and
//! `ActionRow` / `Actions([Button(..., @ToAssistant(...))])`), rendering 100% natively
//! in GPUI without HTML or JavaScript.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use beep_app::RowStatus;
use gpui_kit::{
    AnyElement, App, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};
use serde_json::Value;

use crate::status::render_status_indicator;
use crate::theme::{BeepPalette, RADIUS_LG, RADIUS_MD, mono_font, sans_font};

const MAX_DSL_STATEMENTS: usize = 512;
const MAX_DSL_DEPTH: usize = 16;
const MAX_OPENUI_NODES: usize = 256;

/// Semantic tone used across OpenUI stats, status rows, text, and callouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OpenUiTone {
    #[default]
    Neutral,
    Muted,
    Mono,
    Ok,
    Warn,
    Err,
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
            "neutral" | "info" | "accent" => Self::Neutral,
            _ => fallback,
        }
    }

    /// Maps a tone to the single-slot `RowStatus` indicator.
    pub const fn to_row_status(self) -> RowStatus {
        match self {
            Self::Ok => RowStatus::Unread,
            Self::Warn => RowStatus::NeedsYou,
            Self::Err => RowStatus::Failed,
            Self::Neutral | Self::Muted | Self::Mono => RowStatus::Idle,
        }
    }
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
    Callout {
        title: Option<String>,
        text: String,
        tone: OpenUiTone,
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

/// Callback invoked when the user clicks an [`OpenUiAction`] button.
pub type OpenUiActionCallback = Rc<dyn Fn(OpenUiAction, &mut Window, &mut App)>;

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
            if let Some(rest) = trimmed.strip_prefix("```")
                && rest.trim().eq_ignore_ascii_case("openui")
            {
                in_block = true;
                current.clear();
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

    let normalized: String = raw_kind
        .chars()
        .filter(|c| *c != '_' && *c != '-')
        .map(|c| c.to_ascii_lowercase())
        .collect();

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
        "statgrid" | "stats" => {
            let raw_cols = obj.get("columns").and_then(Value::as_u64).unwrap_or(0) as usize;
            let list = obj
                .get("stats")
                .or_else(|| obj.get("items"))
                .and_then(Value::as_array)
                .ok_or_else(|| "StatGrid requires a `stats` or `items` array".to_owned())?;
            let mut stats = Vec::with_capacity(list.len());
            for item in list {
                stats.push(parse_json_stat(item)?);
            }
            if stats.is_empty() {
                return Err("StatGrid requires at least one stat".to_owned());
            }
            let columns = normalize_grid_columns(raw_cols, stats.len());
            Ok(OpenUiNode::StatGrid { columns, stats })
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
                let item_obj = entry
                    .as_object()
                    .ok_or_else(|| "StatusList entry must be an object".to_owned())?;
                let title =
                    json_opt_string(item_obj.get("title").or_else(|| item_obj.get("label")))
                        .ok_or_else(|| "StatusList item is missing `title`".to_owned())?;
                items.push(OpenUiStatusItem {
                    title,
                    subtitle: json_opt_string(
                        item_obj.get("subtitle").or_else(|| item_obj.get("detail")),
                    ),
                    badge: json_opt_string(
                        item_obj.get("badge").or_else(|| item_obj.get("status")),
                    ),
                    tone: OpenUiTone::from_label(
                        json_opt_string(item_obj.get("tone")).as_deref(),
                        OpenUiTone::Neutral,
                    ),
                });
            }
            Ok(OpenUiNode::StatusList { items })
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
        "text" => {
            let text = json_opt_string(obj.get("text"))
                .ok_or_else(|| "Text node requires `text`".to_owned())?;
            let tone = OpenUiTone::from_label(
                json_opt_string(obj.get("tone")).as_deref(),
                OpenUiTone::Neutral,
            );
            Ok(OpenUiNode::Text { text, tone })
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
        DslExpr::Num(n) => {
            if n.fract() == 0.0 {
                Some(format!("{}", *n as i64))
            } else {
                Some(n.to_string())
            }
        }
        DslExpr::Bool(b) => Some(b.to_string()),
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

fn dsl_as_slice(expr: Option<&DslExpr>) -> Vec<&DslExpr> {
    match expr {
        Some(DslExpr::List(items)) => items.iter().collect(),
        Some(DslExpr::Null) | None => Vec::new(),
        Some(single) => vec![single],
    }
}

fn dsl_action_prompt(expr: Option<&DslExpr>, fallback: &str) -> String {
    match expr {
        Some(DslExpr::Action { name, args }) => {
            dsl_as_string(args.first()).unwrap_or_else(|| name.clone())
        }
        other => dsl_as_string(other).unwrap_or_else(|| fallback.to_owned()),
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
            // Support both `Card([children...])` and `Card("Title", [children...])`.
            let (title, raw_children) = if args.len() >= 2 && dsl_as_string(args.first()).is_some()
            {
                (dsl_as_string(args.first()), dsl_as_slice(args.get(1)))
            } else {
                (None, dsl_as_slice(args.first()))
            };
            let mut children = Vec::new();
            for item in raw_children {
                children.push(build_dsl_node(item, budget)?);
            }
            Ok(OpenUiNode::Card {
                title,
                subtitle: None,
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
            let columns: Vec<String> = dsl_as_slice(args.first())
                .into_iter()
                .filter_map(|c| dsl_as_string(Some(c)))
                .collect();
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
        "Callout" => {
            let first = dsl_as_string(args.first())
                .ok_or_else(|| "Callout requires tone or message text".to_owned())?;
            if let Some(second) = dsl_as_string(args.get(1)) {
                Ok(OpenUiNode::Callout {
                    tone: OpenUiTone::from_label(Some(&first), OpenUiTone::Neutral),
                    text: second,
                    title: dsl_as_string(args.get(2)),
                })
            } else {
                Ok(OpenUiNode::Callout {
                    tone: OpenUiTone::Neutral,
                    text: first,
                    title: None,
                })
            }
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
                .ok_or_else(|| "Badge requires a string argument".to_owned())?;
            let tone =
                OpenUiTone::from_label(dsl_as_string(args.get(1)).as_deref(), OpenUiTone::Muted);
            Ok(OpenUiNode::Text { text, tone })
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

    Ok(OpenUiStatusItem {
        title,
        subtitle,
        badge: third,
        tone: OpenUiTone::from_label(fourth.as_deref(), OpenUiTone::Neutral),
    })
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
// Native GPUI Renderer (Calm + Diri strict rules: 1px hairlines, zero nested cards)
// ---------------------------------------------------------------------------

/// Renders a parsed [`OpenUiDoc`] natively in GPUI using the active [`BeepPalette`].
pub fn render_openui_doc(
    doc: &OpenUiDoc,
    palette: &BeepPalette,
    on_action: OpenUiActionCallback,
) -> AnyElement {
    let mut root = div().w_full().flex().flex_col().gap(px(14.0));

    if let Some(title) = doc.title.as_deref().filter(|t| !t.trim().is_empty()) {
        root = root.child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(14.5))
                .text_color(palette.fg)
                .child(SharedString::from(title.to_owned())),
        );
    }

    let mut action_seq = 0usize;
    for block in &doc.blocks {
        root = root.child(render_node(
            block,
            false,
            &mut action_seq,
            palette,
            &on_action,
        ));
    }

    root.into_any_element()
}

fn render_node(
    node: &OpenUiNode,
    inside_card: bool,
    action_seq: &mut usize,
    palette: &BeepPalette,
    on_action: &OpenUiActionCallback,
) -> AnyElement {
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
            action_seq,
            palette,
            on_action,
        ),
        OpenUiNode::StatGrid { columns, stats } => {
            render_stat_grid(*columns, stats, inside_card, palette)
        }
        OpenUiNode::StatusList { items } => render_status_list(items, palette),
        OpenUiNode::Table { columns, rows } => render_table(columns, rows, inside_card, palette),
        OpenUiNode::Callout { title, text, tone } => {
            render_callout(title.as_deref(), text, *tone, palette)
        }
        OpenUiNode::ActionRow { actions } => {
            render_action_row(actions, action_seq, palette, on_action)
        }
        OpenUiNode::Stack {
            direction,
            children,
        } => {
            let mut container = match direction {
                StackDirection::Column => div().w_full().flex().flex_col().gap(px(12.0)),
                StackDirection::Row => div().w_full().flex().flex_row().items_start().gap(px(12.0)),
            };
            for child in children {
                let el = render_node(child, inside_card, action_seq, palette, on_action);
                container = match direction {
                    StackDirection::Column => container.child(el),
                    StackDirection::Row => container.child(div().flex_1().min_w_0().child(el)),
                };
            }
            container.into_any_element()
        }
        OpenUiNode::Heading { title, subtitle } => {
            render_heading(title, subtitle.as_deref(), palette)
        }
        OpenUiNode::Text { text, tone } => div()
            .w_full()
            .font_family(if *tone == OpenUiTone::Mono {
                mono_font()
            } else {
                sans_font()
            })
            .text_size(if *tone == OpenUiTone::Mono {
                px(12.5)
            } else {
                px(14.5)
            })
            .line_height(px(21.0))
            .text_color(tone_text_color(*tone, palette))
            .child(SharedString::from(text.clone()))
            .into_any_element(),
        OpenUiNode::KeyValue { label, value, tone } => div()
            .w_full()
            .py(px(6.0))
            .border_b_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .font_family(sans_font())
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .child(SharedString::from(label.clone())),
            )
            .child(
                div()
                    .font_family(mono_font())
                    .text_size(px(12.5))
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

fn render_card(
    title: Option<&str>,
    subtitle: Option<&str>,
    children: &[OpenUiNode],
    inside_card: bool,
    action_seq: &mut usize,
    palette: &BeepPalette,
    on_action: &OpenUiActionCallback,
) -> AnyElement {
    let mut stack = div().w_full().flex().flex_col().gap(px(12.0));

    if let Some(heading_title) = title.filter(|t| !t.trim().is_empty()) {
        stack = stack.child(render_heading(heading_title, subtitle, palette));
    }

    for child in children {
        stack = stack.child(render_node(child, true, action_seq, palette, on_action));
    }

    // Never nest a bordered card inside another card: flatten inner cards to a hairline section.
    if inside_card {
        return stack
            .pt(px(10.0))
            .border_t_1()
            .border_color(palette.border)
            .into_any_element();
    }

    stack
        .p(px(16.0))
        .rounded(px(RADIUS_LG))
        .border_1()
        .border_color(palette.border)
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
                .text_size(px(13.5))
                .text_color(palette.fg)
                .child(SharedString::from(title.to_owned())),
        );

    if let Some(sub) = subtitle.filter(|s| !s.trim().is_empty()) {
        row = row.child(
            div()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(SharedString::from(sub.to_owned())),
        );
    }

    row.into_any_element()
}

fn render_stat_grid(
    columns: usize,
    stats: &[OpenUiStat],
    inside_card: bool,
    palette: &BeepPalette,
) -> AnyElement {
    let cols = columns.clamp(1, 4);
    let mut rows_col = div().w_full().flex().flex_col();

    for (row_idx, chunk) in stats.chunks(cols).enumerate() {
        let mut row = div().w_full().flex().flex_row();
        if row_idx > 0 {
            row = row.border_t_1().border_color(palette.border);
        }

        for (col_idx, stat) in chunk.iter().enumerate() {
            let mut cell = div()
                .flex_1()
                .min_w_0()
                .px(px(14.0))
                .py(px(12.0))
                .flex()
                .flex_col()
                .gap(px(4.0));

            if col_idx > 0 {
                cell = cell.border_l_1().border_color(palette.border);
            }

            let mut label_line = div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .truncate()
                        .font_family(sans_font())
                        .text_size(px(12.5))
                        .text_color(palette.muted)
                        .child(SharedString::from(stat.label.clone())),
                );

            let status = stat.tone.to_row_status();
            if status != RowStatus::Idle {
                label_line = label_line.child(render_status_indicator(status, palette));
            }

            cell = cell.child(label_line).child(
                div()
                    .truncate()
                    .font_family(mono_font())
                    .text_size(px(17.0))
                    .text_color(palette.fg)
                    .child(SharedString::from(stat.value.clone())),
            );

            if let Some(detail) = stat.detail.as_deref().filter(|d| !d.trim().is_empty()) {
                cell = cell.child(
                    div()
                        .truncate()
                        .font_family(sans_font())
                        .text_size(px(12.0))
                        .text_color(tone_detail_color(stat.tone, palette))
                        .child(SharedString::from(detail.to_owned())),
                );
            }

            row = row.child(cell);
        }

        rows_col = rows_col.child(row);
    }

    if inside_card {
        rows_col
            .border_t_1()
            .border_b_1()
            .border_color(palette.border)
            .into_any_element()
    } else {
        rows_col
            .rounded(px(RADIUS_LG))
            .border_1()
            .border_color(palette.border)
            .overflow_hidden()
            .into_any_element()
    }
}

fn render_status_list(items: &[OpenUiStatusItem], palette: &BeepPalette) -> AnyElement {
    let mut list = div()
        .w_full()
        .border_t_1()
        .border_color(palette.border)
        .flex()
        .flex_col();

    for item in items {
        let mut text_col = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(14.5))
                    .text_color(palette.fg)
                    .child(SharedString::from(item.title.clone())),
            );

        if let Some(sub) = item.subtitle.as_deref().filter(|s| !s.trim().is_empty()) {
            text_col = text_col.child(
                div()
                    .truncate()
                    .font_family(mono_font())
                    .text_size(px(12.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(sub.to_owned())),
            );
        }

        let mut row = div()
            .w_full()
            .px(px(6.0))
            .py(px(10.0))
            .border_b_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(render_status_indicator(item.tone.to_row_status(), palette))
            .child(text_col);

        if let Some(badge) = item.badge.as_deref().filter(|b| !b.trim().is_empty()) {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .text_size(px(11.5))
                    .text_color(tone_detail_color(item.tone, palette))
                    .child(SharedString::from(badge.to_owned())),
            );
        }

        list = list.child(row);
    }

    list.into_any_element()
}

fn render_table(
    columns: &[String],
    rows: &[Vec<String>],
    inside_card: bool,
    palette: &BeepPalette,
) -> AnyElement {
    let col_count = columns
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0))
        .max(1);

    let mut table = div().w_full().flex().flex_col();

    if !columns.is_empty() {
        let mut head = div()
            .w_full()
            .px(px(10.0))
            .py(px(8.0))
            .border_b_1()
            .border_color(palette.border_strong)
            .flex()
            .items_center()
            .gap(px(12.0));

        for idx in 0..col_count {
            let label = columns.get(idx).cloned().unwrap_or_default();
            head = head.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .child(SharedString::from(label)),
            );
        }

        table = table.child(head);
    }

    for (r_idx, row_cells) in rows.iter().enumerate() {
        let mut tr = div()
            .w_full()
            .px(px(10.0))
            .py(px(9.0))
            .flex()
            .items_center()
            .gap(px(12.0));

        if r_idx + 1 < rows.len() || inside_card {
            tr = tr.border_b_1().border_color(palette.border);
        }

        for idx in 0..col_count {
            let cell_text = row_cells.get(idx).cloned().unwrap_or_default();
            let is_numeric_or_code = looks_like_metric_or_code(&cell_text);
            tr = tr.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(if is_numeric_or_code {
                        mono_font()
                    } else {
                        sans_font()
                    })
                    .text_size(if is_numeric_or_code {
                        px(12.5)
                    } else {
                        px(13.5)
                    })
                    .text_color(palette.fg)
                    .child(SharedString::from(cell_text)),
            );
        }

        table = table.child(tr);
    }

    if inside_card {
        table.into_any_element()
    } else {
        table
            .rounded(px(RADIUS_MD))
            .border_1()
            .border_color(palette.border)
            .overflow_hidden()
            .into_any_element()
    }
}

fn looks_like_metric_or_code(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    trimmed
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '%' | '/' | '+' | '-' | ' ' | 'x'))
}

fn render_callout(
    title: Option<&str>,
    text: &str,
    tone: OpenUiTone,
    palette: &BeepPalette,
) -> AnyElement {
    let accent = match tone {
        OpenUiTone::Ok => palette.ok,
        OpenUiTone::Warn => palette.needs_you,
        OpenUiTone::Err => palette.err,
        OpenUiTone::Neutral | OpenUiTone::Muted | OpenUiTone::Mono => palette.border_strong,
    };

    let mut content = div().flex_1().min_w_0().flex().flex_col().gap(px(3.0));

    if let Some(head) = title.filter(|t| !t.trim().is_empty()) {
        content = content.child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(13.5))
                .text_color(palette.fg)
                .child(SharedString::from(head.to_owned())),
        );
    }

    content = content.child(
        div()
            .font_family(sans_font())
            .text_size(px(13.5))
            .line_height(px(20.0))
            .text_color(if tone == OpenUiTone::Err {
                palette.err
            } else {
                palette.fg
            })
            .child(SharedString::from(text.to_owned())),
    );

    div()
        .w_full()
        .pl(px(12.0))
        .pr(px(10.0))
        .py(px(8.0))
        .border_l_2()
        .border_color(accent)
        .flex()
        .items_start()
        .gap(px(8.0))
        .child(render_status_indicator(tone.to_row_status(), palette))
        .child(content)
        .into_any_element()
}

fn render_action_row(
    actions: &[OpenUiAction],
    action_seq: &mut usize,
    palette: &BeepPalette,
    on_action: &OpenUiActionCallback,
) -> AnyElement {
    let palette = *palette;
    let mut row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.0));

    for action in actions {
        let seq = *action_seq;
        *action_seq += 1;

        let btn_id = ElementId::Name(SharedString::from(format!(
            "openui-action-{seq}-{}",
            action.id
        )));
        let cb = Rc::clone(on_action);
        let payload = action.clone();

        let (bg, hover_bg, border_color, fg) = match action.variant {
            OpenUiButtonVariant::Primary => (
                palette.fg,
                palette.fg.opacity(0.9),
                Some(palette.fg),
                palette.frame,
            ),
            OpenUiButtonVariant::Secondary => (
                palette.elevated,
                palette.active_pill,
                Some(palette.border),
                palette.fg,
            ),
            OpenUiButtonVariant::Quiet => (
                palette.sheet.opacity(0.0),
                palette.hover,
                None,
                palette.muted,
            ),
            OpenUiButtonVariant::Danger => (
                palette.diff_del_bg,
                palette.err.opacity(0.22),
                Some(palette.err.opacity(0.45)),
                palette.err,
            ),
        };

        let mut btn = div()
            .id(btn_id)
            .h(px(32.0))
            .px(px(12.0))
            .rounded(px(RADIUS_MD))
            .bg(bg)
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .flex()
            .items_center()
            .font_family(sans_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(12.5))
            .text_color(fg)
            .on_click(move |_, window, cx| cb(payload.clone(), window, cx))
            .child(SharedString::from(action.label.clone()));

        if let Some(bc) = border_color {
            btn = btn.border_1().border_color(bc);
        }

        row = row.child(btn);
    }

    row.pt(px(2.0)).into_any_element()
}

fn tone_text_color(tone: OpenUiTone, palette: &BeepPalette) -> Hsla {
    match tone {
        OpenUiTone::Neutral | OpenUiTone::Mono => palette.fg,
        OpenUiTone::Muted => palette.muted,
        OpenUiTone::Ok => palette.ok,
        OpenUiTone::Warn => palette.needs_you,
        OpenUiTone::Err => palette.err,
    }
}

fn tone_detail_color(tone: OpenUiTone, palette: &BeepPalette) -> Hsla {
    match tone {
        OpenUiTone::Ok => palette.ok,
        OpenUiTone::Warn => palette.needs_you,
        OpenUiTone::Err => palette.err,
        OpenUiTone::Neutral | OpenUiTone::Muted | OpenUiTone::Mono => palette.muted,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        OpenUiButtonVariant, OpenUiNode, OpenUiTone, extract_fenced_openui_blocks,
        parse_openui_block,
    };
    use beep_app::RowStatus;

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
}
