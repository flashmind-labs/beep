//! Pure-Rust OpenUI Lang parser emitting normalized JSON for mobile native renderers.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

const MAX_STATEMENTS: usize = 512;
const MAX_DEPTH: usize = 16;
const MAX_NODES: usize = 256;

#[derive(Debug, Clone)]
enum Token {
    Punct(char),
    Str(String),
    Num(f64),
    Bool(bool),
    Null,
    Action(String),
    Ident(String),
}

#[derive(Debug, Clone)]
enum Expr {
    Str(String),
    Num(f64),
    Bool(bool),
    Null,
    Array(Vec<Expr>),
    Record(Vec<(String, Expr)>),
    Call { name: String, args: Vec<Expr> },
    Action { name: String, args: Vec<Expr> },
    Ref(String),
}

#[derive(Debug, Clone)]
struct NodeJson {
    kind: &'static str,
    label: Option<String>,
    json: String,
}

/// Parses an OpenUI Lang block (with or without surrounding markdown fences) into normalized
/// `OpenUiNode` JSON. Returns `None` when the block has no valid root component.
pub(crate) fn parse_openui_to_json(raw: &str) -> Option<String> {
    let source = strip_fences(raw);
    if source.is_empty() {
        return None;
    }

    let statements = split_statements(source);
    let mut env: HashMap<String, Expr> = HashMap::new();
    let mut order: Vec<String> = Vec::new();

    for stmt in statements {
        let Some(eq_idx) = stmt.find('=') else {
            continue;
        };
        if eq_idx == 0 {
            continue;
        }
        let lhs = stmt[..eq_idx].trim();
        let rhs = stmt[eq_idx + 1..].trim();
        if !is_valid_lhs(lhs) || rhs.is_empty() {
            continue;
        }

        let tokens = tokenize(rhs);
        if tokens.is_empty() {
            continue;
        }
        let mut cursor = 0;
        let Some(parsed) = parse_expr(&tokens, &mut cursor, 0) else {
            continue;
        };

        if !env.contains_key(lhs) {
            order.push(lhs.to_owned());
        }
        env.insert(lhs.to_owned(), parsed);
    }

    let entry_key = if env.contains_key("root") {
        Some("root")
    } else {
        order
            .iter()
            .find(|key| matches!(env.get(key.as_str()), Some(Expr::Call { .. })))
            .map(String::as_str)
    }?;

    let mut seen = HashSet::new();
    seen.insert(entry_key.to_owned());
    let resolved = resolve_expr(env.get(entry_key)?, &env, &seen, 0)?;

    let mut budget = MAX_NODES;
    build_node(&resolved, &mut budget).map(|node| node.json)
}

fn strip_fences(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let after_lang = rest.find('\n').map(|idx| &rest[idx + 1..]).unwrap_or("");
        return after_lang.strip_suffix("```").unwrap_or(after_lang).trim();
    }
    trimmed
}

fn is_valid_lhs(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn is_punct(ch: char) -> bool {
    matches!(ch, '(' | ')' | '[' | ']' | '{' | '}' | ',' | ':')
}

fn split_statements(source: &str) -> Vec<String> {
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
        depth = update_nesting(line, depth);

        if depth <= 0 {
            depth = 0;
            statements.push(std::mem::take(&mut current));
        }

        if statements.len() >= MAX_STATEMENTS {
            break;
        }
    }

    if !current.is_empty() && statements.len() < MAX_STATEMENTS {
        statements.push(current);
    }

    statements
}

fn update_nesting(line: &str, start_depth: i32) -> i32 {
    let mut depth = start_depth;
    let mut quote: Option<char> = None;
    let mut chars = line.chars().peekable();

    while let Some(ch) = chars.next() {
        if let Some(q) = quote {
            if ch == '\\' {
                let _ = chars.next();
            } else if ch == q {
                quote = None;
            }
            continue;
        }

        if ch == '/' && chars.peek() == Some(&'/') {
            break;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
    }

    depth
}

fn tokenize(input: &str) -> Vec<Token> {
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
        if is_punct(ch) {
            tokens.push(Token::Punct(ch));
            i += 1;
            continue;
        }
        if ch == '"' || ch == '\'' {
            let quote = ch;
            let mut value = String::new();
            i += 1;
            while i < chars.len() && chars[i] != quote {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    let escaped = match chars[i + 1] {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        other => other,
                    };
                    value.push(escaped);
                    i += 2;
                } else {
                    value.push(chars[i]);
                    i += 1;
                }
            }
            if i < chars.len() && chars[i] == quote {
                i += 1;
            }
            tokens.push(Token::Str(value));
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
                tokens.push(Token::Action(name));
            }
            continue;
        }
        if ch.is_ascii_digit() || (ch == '-' && chars.get(i + 1).is_some_and(char::is_ascii_digit))
        {
            let mut raw = String::from(ch);
            i += 1;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                raw.push(chars[i]);
                i += 1;
            }
            if let Ok(num) = raw.parse::<f64>()
                && num.is_finite()
            {
                tokens.push(Token::Num(num));
            }
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '_' || ch == '$' {
            let mut name = String::new();
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || matches!(chars[i], '_' | '$' | '-'))
            {
                name.push(chars[i]);
                i += 1;
            }
            match name.as_str() {
                "true" => tokens.push(Token::Bool(true)),
                "false" => tokens.push(Token::Bool(false)),
                "null" => tokens.push(Token::Null),
                _ => tokens.push(Token::Ident(name)),
            }
            continue;
        }
        i += 1;
    }

    tokens
}

fn consume_punct(tokens: &[Token], cursor: &mut usize, expected: char) -> bool {
    if matches!(tokens.get(*cursor), Some(Token::Punct(ch)) if *ch == expected) {
        *cursor += 1;
        true
    } else {
        false
    }
}

fn parse_expr(tokens: &[Token], cursor: &mut usize, depth: usize) -> Option<Expr> {
    if depth > MAX_DEPTH {
        return None;
    }
    let tok = tokens.get(*cursor)?.clone();
    match tok {
        Token::Str(v) => {
            *cursor += 1;
            Some(Expr::Str(v))
        }
        Token::Num(v) => {
            *cursor += 1;
            Some(Expr::Num(v))
        }
        Token::Bool(v) => {
            *cursor += 1;
            Some(Expr::Bool(v))
        }
        Token::Null => {
            *cursor += 1;
            Some(Expr::Null)
        }
        Token::Punct('[') => {
            *cursor += 1;
            let mut items = Vec::new();
            while *cursor < tokens.len() {
                if consume_punct(tokens, cursor, ']') {
                    break;
                }
                if let Some(item) = parse_expr(tokens, cursor, depth + 1) {
                    items.push(item);
                } else {
                    *cursor += 1;
                }
                let _ = consume_punct(tokens, cursor, ',');
            }
            Some(Expr::Array(items))
        }
        Token::Punct('{') => {
            *cursor += 1;
            let mut entries = Vec::new();
            while *cursor < tokens.len() {
                if consume_punct(tokens, cursor, '}') {
                    break;
                }
                let key = match tokens.get(*cursor) {
                    Some(Token::Ident(k) | Token::Str(k)) => k.clone(),
                    _ => {
                        *cursor += 1;
                        continue;
                    }
                };
                *cursor += 1;
                let _ = consume_punct(tokens, cursor, ':');
                if let Some(val) = parse_expr(tokens, cursor, depth + 1) {
                    entries.push((key, val));
                }
                let _ = consume_punct(tokens, cursor, ',');
            }
            Some(Expr::Record(entries))
        }
        Token::Action(name) => {
            *cursor += 1;
            let mut args = Vec::new();
            if consume_punct(tokens, cursor, '(') {
                while *cursor < tokens.len() {
                    if consume_punct(tokens, cursor, ')') {
                        break;
                    }
                    if let Some(arg) = parse_expr(tokens, cursor, depth + 1) {
                        args.push(arg);
                    } else {
                        *cursor += 1;
                    }
                    let _ = consume_punct(tokens, cursor, ',');
                }
            }
            Some(Expr::Action { name, args })
        }
        Token::Ident(name) => {
            *cursor += 1;
            if consume_punct(tokens, cursor, '(') {
                let mut args = Vec::new();
                while *cursor < tokens.len() {
                    if consume_punct(tokens, cursor, ')') {
                        break;
                    }
                    if let Some(arg) = parse_expr(tokens, cursor, depth + 1) {
                        args.push(arg);
                    } else {
                        *cursor += 1;
                    }
                    let _ = consume_punct(tokens, cursor, ',');
                }
                Some(Expr::Call { name, args })
            } else {
                Some(Expr::Ref(name))
            }
        }
        Token::Punct(_) => None,
    }
}

fn resolve_expr(
    expr: &Expr,
    env: &HashMap<String, Expr>,
    seen: &HashSet<String>,
    depth: usize,
) -> Option<Expr> {
    if depth > MAX_DEPTH {
        return None;
    }
    match expr {
        Expr::Array(items) => {
            let resolved = items
                .iter()
                .filter_map(|item| resolve_expr(item, env, seen, depth + 1))
                .collect();
            Some(Expr::Array(resolved))
        }
        Expr::Ref(name) => {
            if seen.contains(name) {
                return None;
            }
            let target = env.get(name)?;
            let mut next_seen = seen.clone();
            next_seen.insert(name.clone());
            resolve_expr(target, env, &next_seen, depth + 1)
        }
        Expr::Call { name, args } => {
            let resolved_args = args
                .iter()
                .map(|arg| resolve_expr(arg, env, seen, depth + 1).unwrap_or(Expr::Null))
                .collect();
            Some(Expr::Call {
                name: name.clone(),
                args: resolved_args,
            })
        }
        Expr::Action { name, args } => {
            let resolved_args = args
                .iter()
                .map(|arg| resolve_expr(arg, env, seen, depth + 1).unwrap_or(Expr::Null))
                .collect();
            Some(Expr::Action {
                name: name.clone(),
                args: resolved_args,
            })
        }
        Expr::Record(entries) => {
            let resolved = entries
                .iter()
                .filter_map(|(k, v)| {
                    resolve_expr(v, env, seen, depth + 1).map(|rv| (k.clone(), rv))
                })
                .collect();
            Some(Expr::Record(resolved))
        }
        other => Some(other.clone()),
    }
}

fn as_string(expr: Option<&Expr>) -> Option<String> {
    match expr? {
        Expr::Str(s) => Some(s.clone()),
        Expr::Num(n) => Some(format_number(*n)),
        Expr::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn as_number(expr: Option<&Expr>) -> Option<f64> {
    match expr? {
        Expr::Num(n) if n.is_finite() => Some(*n),
        Expr::Str(s) => s.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
        _ => None,
    }
}

fn as_bool(expr: Option<&Expr>, fallback: bool) -> bool {
    match expr {
        Some(Expr::Bool(b)) => *b,
        _ => fallback,
    }
}

fn record_bool(expr: Option<&Expr>, field: &str) -> Option<bool> {
    let Some(Expr::Record(entries)) = expr else {
        return None;
    };
    entries.iter().find_map(|(k, v)| {
        if k == field {
            match v {
                Expr::Bool(b) => Some(*b),
                _ => None,
            }
        } else {
            None
        }
    })
}

fn is_known_tone(raw: &str) -> bool {
    matches!(
        raw,
        "neutral" | "muted" | "mono" | "ok" | "warn" | "err" | "accent" | "info"
    )
}

fn as_tone(expr: Option<&Expr>, fallback: &'static str) -> &'static str {
    let Some(raw) = as_string(expr) else {
        return fallback;
    };
    match raw.to_ascii_lowercase().as_str() {
        "neutral" => "neutral",
        "muted" | "dim" | "secondary" => "muted",
        "mono" => "mono",
        "ok" | "success" | "green" => "ok",
        "warn" | "warning" | "yellow" => "warn",
        "err" | "error" | "danger" | "red" => "err",
        "accent" => "accent",
        "info" => "info",
        _ => fallback,
    }
}

fn as_variant(expr: Option<&Expr>) -> Option<&'static str> {
    let raw = as_string(expr)?;
    match raw.to_ascii_lowercase().as_str() {
        "primary" => Some("primary"),
        "secondary" => Some("secondary"),
        "quiet" => Some("quiet"),
        "danger" => Some("danger"),
        _ => None,
    }
}

fn as_string_list(expr: Option<&Expr>) -> Vec<String> {
    let Some(Expr::Array(items)) = expr else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        if let Expr::Call { name, args } = item
            && name == "SelectItem"
        {
            if let Some(label) = as_string(args.get(1)).or_else(|| as_string(args.first())) {
                out.push(label);
            }
            continue;
        }
        if let Some(text) = as_string(Some(item)) {
            out.push(text);
        }
    }
    out
}

fn action_prompt(expr: Option<&Expr>) -> Option<String> {
    match expr? {
        Expr::Action { name, args } => as_string(args.first())
            .filter(|s| !s.is_empty())
            .or_else(|| Some(name.clone())),
        other => as_string(Some(other)),
    }
}

fn to_node_list(expr: Option<&Expr>, budget: &mut usize) -> Vec<NodeJson> {
    match expr {
        Some(Expr::Array(items)) => items
            .iter()
            .filter_map(|item| build_node(item, budget))
            .collect(),
        Some(single) => build_node(single, budget).into_iter().collect(),
        None => Vec::new(),
    }
}

fn is_field_kind(kind: &str) -> bool {
    matches!(kind, "input" | "textarea" | "select" | "toggle")
}

fn build_node(expr: &Expr, budget: &mut usize) -> Option<NodeJson> {
    let Expr::Call { name, args } = expr else {
        return None;
    };
    if *budget == 0 {
        return None;
    }
    *budget -= 1;

    let a0 = args.first();
    let a1 = args.get(1);
    let a2 = args.get(2);
    let a3 = args.get(3);
    let a4 = args.get(4);

    match name.as_str() {
        "Stack" => {
            let direction = if as_string(a1).is_some_and(|s| s.eq_ignore_ascii_case("row")) {
                "row"
            } else {
                "column"
            };
            let gap = match as_string(a2).map(|s| s.to_ascii_lowercase()).as_deref() {
                Some("s") => "s",
                Some("l") => "l",
                _ => "m",
            };
            let children = to_node_list(a0, budget);
            let json = format!(
                "{{\"kind\":\"stack\",\"direction\":{},\"gap\":{},\"children\":[{}]}}",
                json_str(direction),
                json_str(gap),
                join_nodes(&children),
            );
            Some(NodeJson {
                kind: "stack",
                label: None,
                json,
            })
        }
        "Grid" => {
            let cols = as_number(a1)
                .map(|n| n.round() as i64)
                .filter(|c| (1..=4).contains(c));
            let children = to_node_list(a0, budget);
            let cols_json = cols.map_or_else(|| "null".to_owned(), |c| c.to_string());
            let json = format!(
                "{{\"kind\":\"grid\",\"columns\":{cols_json},\"children\":[{}]}}",
                join_nodes(&children),
            );
            Some(NodeJson {
                kind: "grid",
                label: None,
                json,
            })
        }
        "Card" => {
            let children = to_node_list(a0, budget);
            let json = format!(
                "{{\"kind\":\"card\",\"children\":[{}]}}",
                join_nodes(&children),
            );
            Some(NodeJson {
                kind: "card",
                label: None,
                json,
            })
        }
        "Divider" => Some(NodeJson {
            kind: "divider",
            label: None,
            json: "{\"kind\":\"divider\"}".to_owned(),
        }),
        "Heading" | "CardHeader" => {
            let title = as_string(a0).filter(|s| !s.is_empty())?;
            let subtitle = as_string(a1);
            let json = format!(
                "{{\"kind\":\"heading\",\"title\":{},\"subtitle\":{}}}",
                json_str(&title),
                json_opt_str(subtitle.as_deref()),
            );
            Some(NodeJson {
                kind: "heading",
                label: None,
                json,
            })
        }
        "Text" | "TextContent" => {
            let text = as_string(a0)?;
            let tone = as_tone(a1, "neutral");
            let json = format!(
                "{{\"kind\":\"text\",\"text\":{},\"tone\":{}}}",
                json_str(&text),
                json_str(tone),
            );
            Some(NodeJson {
                kind: "text",
                label: None,
                json,
            })
        }
        "Badge" => {
            let text = as_string(a0).filter(|s| !s.is_empty())?;
            let tone = as_tone(a1, "neutral");
            let json = format!(
                "{{\"kind\":\"badge\",\"text\":{},\"tone\":{}}}",
                json_str(&text),
                json_str(tone),
            );
            Some(NodeJson {
                kind: "badge",
                label: None,
                json,
            })
        }
        "Callout" => {
            let first = as_string(a0).filter(|s| !s.is_empty())?;
            let (tone, text, title) = if let Some(second) = as_string(a1) {
                (as_tone(a0, "info"), second, as_string(a2))
            } else {
                ("info", first, None)
            };
            let json = format!(
                "{{\"kind\":\"callout\",\"tone\":{},\"text\":{},\"title\":{}}}",
                json_str(tone),
                json_str(&text),
                json_opt_str(title.as_deref()),
            );
            Some(NodeJson {
                kind: "callout",
                label: None,
                json,
            })
        }
        "Stat" | "StatCard" => {
            let label = as_string(a0).filter(|s| !s.is_empty())?;
            let value = as_string(a1)?;
            let detail = as_string(a2);
            let tone = as_tone(a3, "muted");
            let json = format!(
                "{{\"kind\":\"stat\",\"label\":{},\"value\":{},\"detail\":{},\"tone\":{}}}",
                json_str(&label),
                json_str(&value),
                json_opt_str(detail.as_deref()),
                json_str(tone),
            );
            Some(NodeJson {
                kind: "stat",
                label: None,
                json,
            })
        }
        "List" => {
            let items = to_node_list(a0, budget);
            let json = format!("{{\"kind\":\"list\",\"items\":[{}]}}", join_nodes(&items),);
            Some(NodeJson {
                kind: "list",
                label: None,
                json,
            })
        }
        "Row" => {
            let title = as_string(a0).filter(|s| !s.is_empty())?;
            let subtitle = as_string(a1);
            let third = as_string(a2);
            let fourth = as_string(a3);
            let (badge, tone) = match (&third, &fourth) {
                (Some(t3), Some(t4))
                    if is_known_tone(&t3.to_ascii_lowercase())
                        && !is_known_tone(&t4.to_ascii_lowercase()) =>
                {
                    (Some(t4.as_str()), as_tone(a2, "neutral"))
                }
                _ => (third.as_deref(), as_tone(a3, "neutral")),
            };
            let json = format!(
                "{{\"kind\":\"row\",\"title\":{},\"subtitle\":{},\"badge\":{},\"tone\":{}}}",
                json_str(&title),
                json_opt_str(subtitle.as_deref()),
                json_opt_str(badge),
                json_str(tone),
            );
            Some(NodeJson {
                kind: "row",
                label: None,
                json,
            })
        }
        "KV" | "KeyValue" => {
            let label = as_string(a0).filter(|s| !s.is_empty())?;
            let value = as_string(a1)?;
            let tone = as_tone(a2, "neutral");
            let json = format!(
                "{{\"kind\":\"kv\",\"label\":{},\"value\":{},\"tone\":{}}}",
                json_str(&label),
                json_str(&value),
                json_str(tone),
            );
            Some(NodeJson {
                kind: "kv",
                label: None,
                json,
            })
        }
        "Table" => {
            let columns = as_string_list(a0);
            let mut rows_json = Vec::new();
            if let Some(Expr::Array(raw_rows)) = a1 {
                for row in raw_rows {
                    if let Expr::Array(cells) = row {
                        let rendered_cells: Vec<String> = cells
                            .iter()
                            .map(|cell| json_str(&as_string(Some(cell)).unwrap_or_default()))
                            .collect();
                        rows_json.push(format!("[{}]", rendered_cells.join(",")));
                    }
                }
            }
            if columns.is_empty() && rows_json.is_empty() {
                return None;
            }
            let cols_json: Vec<String> = columns.iter().map(|c| json_str(c)).collect();
            let json = format!(
                "{{\"kind\":\"table\",\"columns\":[{}],\"rows\":[{}]}}",
                cols_json.join(","),
                rows_json.join(","),
            );
            Some(NodeJson {
                kind: "table",
                label: None,
                json,
            })
        }
        "BarChart" => {
            let title = as_string(a0).unwrap_or_else(|| "Chart".to_owned());
            let Some(Expr::Array(raw_bars)) = a1 else {
                return None;
            };
            let mut bars_json = Vec::new();
            for item in raw_bars {
                let Expr::Call {
                    name: bar_name,
                    args: bar_args,
                } = item
                else {
                    continue;
                };
                if bar_name != "Bar" {
                    continue;
                }
                let Some(label) = as_string(bar_args.first()).filter(|s| !s.is_empty()) else {
                    continue;
                };
                let Some(first_num) = as_number(bar_args.get(1)) else {
                    continue;
                };
                let (previous, value, tone) = if let Some(second_num) = as_number(bar_args.get(2)) {
                    (
                        Some(first_num),
                        second_num,
                        as_tone(bar_args.get(3), "accent"),
                    )
                } else {
                    (None, first_num, as_tone(bar_args.get(2), "accent"))
                };
                let prev_json = previous.map_or_else(|| "null".to_owned(), format_number);
                bars_json.push(format!(
                    "{{\"label\":{},\"value\":{},\"previous\":{prev_json},\"tone\":{}}}",
                    json_str(&label),
                    format_number(value),
                    json_str(tone),
                ));
            }
            if bars_json.is_empty() {
                return None;
            }
            let json = format!(
                "{{\"kind\":\"barchart\",\"title\":{},\"bars\":[{}]}}",
                json_str(&title),
                bars_json.join(","),
            );
            Some(NodeJson {
                kind: "barchart",
                label: None,
                json,
            })
        }
        "Actions" | "Buttons" => {
            let buttons: Vec<NodeJson> = to_node_list(a0, budget)
                .into_iter()
                .filter(|n| n.kind == "button")
                .collect();
            if buttons.is_empty() {
                return None;
            }
            let json = format!(
                "{{\"kind\":\"actions\",\"buttons\":[{}]}}",
                join_nodes(&buttons),
            );
            Some(NodeJson {
                kind: "actions",
                label: None,
                json,
            })
        }
        "Button" => {
            let label = as_string(a0).filter(|s| !s.is_empty())?;
            let v1 = as_variant(a1);
            let v2 = as_variant(a2);
            let (prompt, variant) = if let Some(variant) = v1
                && !matches!(a1, Some(Expr::Action { .. }))
            {
                (action_prompt(a2).unwrap_or_else(|| label.clone()), variant)
            } else {
                (
                    action_prompt(a1).unwrap_or_else(|| label.clone()),
                    v2.unwrap_or("secondary"),
                )
            };
            let json = format!(
                "{{\"kind\":\"button\",\"label\":{},\"prompt\":{},\"variant\":{}}}",
                json_str(&label),
                json_str(&prompt),
                json_str(variant),
            );
            Some(NodeJson {
                kind: "button",
                label: Some(label),
                json,
            })
        }
        "Form" => {
            let form_name = as_string(a0).unwrap_or_else(|| "form".to_owned());
            let second_nodes = to_node_list(a1, budget);
            let second_fields: Vec<NodeJson> = second_nodes
                .iter()
                .filter(|n| is_field_kind(n.kind))
                .cloned()
                .collect();
            if !second_fields.is_empty() {
                let submit = as_string(a2).unwrap_or_else(|| "Submit".to_owned());
                let json = format!(
                    "{{\"kind\":\"form\",\"name\":{},\"fields\":[{}],\"submitLabel\":{}}}",
                    json_str(&form_name),
                    join_nodes(&second_fields),
                    json_str(&submit),
                );
                return Some(NodeJson {
                    kind: "form",
                    label: None,
                    json,
                });
            }
            let third_fields: Vec<NodeJson> = to_node_list(a2, budget)
                .into_iter()
                .filter(|n| is_field_kind(n.kind))
                .collect();
            if !third_fields.is_empty() {
                let btn_label = second_nodes
                    .iter()
                    .find(|n| n.kind == "button")
                    .and_then(|n| n.label.clone());
                let submit = btn_label
                    .or_else(|| as_string(a3))
                    .unwrap_or_else(|| "Submit".to_owned());
                let json = format!(
                    "{{\"kind\":\"form\",\"name\":{},\"fields\":[{}],\"submitLabel\":{}}}",
                    json_str(&form_name),
                    join_nodes(&third_fields),
                    json_str(&submit),
                );
                return Some(NodeJson {
                    kind: "form",
                    label: None,
                    json,
                });
            }
            None
        }
        "Input" => {
            let field_name = as_string(a0).filter(|s| !s.is_empty())?;
            let label = as_string(a1).unwrap_or_else(|| field_name.clone());
            let default_value = as_string(a2).unwrap_or_default();
            let placeholder = as_string(a3).unwrap_or_default();
            let required = record_bool(a3, "required")
                .or_else(|| record_bool(a4, "required"))
                .unwrap_or(false);
            let json = format!(
                "{{\"kind\":\"input\",\"name\":{},\"label\":{},\"defaultValue\":{},\"placeholder\":{},\"required\":{required}}}",
                json_str(&field_name),
                json_str(&label),
                json_str(&default_value),
                json_str(&placeholder),
            );
            Some(NodeJson {
                kind: "input",
                label: None,
                json,
            })
        }
        "TextArea" => {
            let field_name = as_string(a0).filter(|s| !s.is_empty())?;
            let label = as_string(a1).unwrap_or_else(|| field_name.clone());
            let default_value = as_string(a2).unwrap_or_default();
            let placeholder = as_string(a3).unwrap_or_default();
            let rows = as_number(a4)
                .map(|n| n.round() as i64)
                .filter(|r| (2..=10).contains(r))
                .unwrap_or(3);
            let json = format!(
                "{{\"kind\":\"textarea\",\"name\":{},\"label\":{},\"defaultValue\":{},\"placeholder\":{},\"rows\":{rows},\"required\":false}}",
                json_str(&field_name),
                json_str(&label),
                json_str(&default_value),
                json_str(&placeholder),
            );
            Some(NodeJson {
                kind: "textarea",
                label: None,
                json,
            })
        }
        "Select" => {
            let field_name = as_string(a0).filter(|s| !s.is_empty())?;
            let label = as_string(a1).unwrap_or_else(|| field_name.clone());
            let options = as_string_list(a2);
            let first_opt = options.first()?.clone();
            let picked = as_string(a3);
            let default_value = picked.filter(|p| options.contains(p)).unwrap_or(first_opt);
            let opts_json: Vec<String> = options.iter().map(|o| json_str(o)).collect();
            let json = format!(
                "{{\"kind\":\"select\",\"name\":{},\"label\":{},\"options\":[{}],\"defaultValue\":{}}}",
                json_str(&field_name),
                json_str(&label),
                opts_json.join(","),
                json_str(&default_value),
            );
            Some(NodeJson {
                kind: "select",
                label: None,
                json,
            })
        }
        "Toggle" => {
            let field_name = as_string(a0).filter(|s| !s.is_empty())?;
            let label = as_string(a1).unwrap_or_else(|| field_name.clone());
            let (description, default_value) = match a2 {
                Some(Expr::Bool(b)) => (None, *b),
                _ => (as_string(a2), as_bool(a3, false)),
            };
            let json = format!(
                "{{\"kind\":\"toggle\",\"name\":{},\"label\":{},\"description\":{},\"defaultValue\":{default_value}}}",
                json_str(&field_name),
                json_str(&label),
                json_opt_str(description.as_deref()),
            );
            Some(NodeJson {
                kind: "toggle",
                label: None,
                json,
            })
        }
        _ => None,
    }
}

fn join_nodes(nodes: &[NodeJson]) -> String {
    nodes
        .iter()
        .map(|n| n.json.as_str())
        .collect::<Vec<_>>()
        .join(",")
}

fn format_number(num: f64) -> String {
    if num.fract() == 0.0 && num >= (i64::MIN as f64) && num <= (i64::MAX as f64) {
        (num as i64).to_string()
    } else {
        num.to_string()
    }
}

fn json_opt_str(value: Option<&str>) -> String {
    match value {
        Some(v) => json_str(v),
        None => "null".to_owned(),
    }
}

fn json_str(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
