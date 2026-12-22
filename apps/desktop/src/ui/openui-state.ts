// Pure OpenUI Lang parser, evaluator, and action formatter.
// Supports line-oriented statements (`id = Component(args...)`), forward references,
// progressive streaming recovery, `@ToAssistant(...)` actions, and typed validation
// with strict depth and node caps.

export type OpenUiTone = "neutral" | "muted" | "mono" | "ok" | "warn" | "err" | "accent" | "info";
export type OpenUiButtonVariant = "primary" | "secondary" | "quiet" | "danger";

export interface OpenUiActionExpr {
  readonly kind: "action";
  readonly name: string;
  readonly args: readonly OpenUiValue[];
}

export interface OpenUiCallExpr {
  readonly kind: "call";
  readonly name: string;
  readonly args: readonly OpenUiValue[];
}

export interface OpenUiRefExpr {
  readonly kind: "ref";
  readonly name: string;
}

export type OpenUiValue =
  | string
  | number
  | boolean
  | null
  | readonly OpenUiValue[]
  | { readonly [key: string]: OpenUiValue }
  | OpenUiCallExpr
  | OpenUiActionExpr
  | OpenUiRefExpr;

export type OpenUiNode =
  | { readonly kind: "stack"; readonly children: readonly OpenUiNode[]; readonly direction: "column" | "row"; readonly gap: "s" | "m" | "l" }
  | { readonly kind: "grid"; readonly children: readonly OpenUiNode[]; readonly columns: number | null }
  | { readonly kind: "card"; readonly children: readonly OpenUiNode[] }
  | { readonly kind: "divider" }
  | { readonly kind: "heading"; readonly title: string; readonly subtitle: string | null }
  | { readonly kind: "text"; readonly text: string; readonly tone: OpenUiTone }
  | { readonly kind: "badge"; readonly text: string; readonly tone: OpenUiTone }
  | { readonly kind: "callout"; readonly tone: OpenUiTone; readonly text: string; readonly title: string | null }
  | { readonly kind: "stat"; readonly label: string; readonly value: string; readonly detail: string | null; readonly tone: OpenUiTone }
  | { readonly kind: "list"; readonly items: readonly OpenUiNode[] }
  | { readonly kind: "row"; readonly title: string; readonly subtitle: string | null; readonly badge: string | null; readonly tone: OpenUiTone }
  | { readonly kind: "kv"; readonly label: string; readonly value: string; readonly tone: OpenUiTone }
  | { readonly kind: "table"; readonly columns: readonly string[]; readonly rows: readonly (readonly string[])[] }
  | { readonly kind: "barchart"; readonly title: string; readonly bars: readonly OpenUiBar[] }
  | { readonly kind: "actions"; readonly buttons: readonly OpenUiButtonNode[] }
  | OpenUiButtonNode
  | { readonly kind: "form"; readonly name: string; readonly fields: readonly OpenUiFieldNode[]; readonly submitLabel: string }
  | OpenUiFieldNode;

export interface OpenUiBar {
  readonly label: string;
  readonly value: number;
  readonly previous: number | null;
  readonly tone: OpenUiTone;
}

export interface OpenUiButtonNode {
  readonly kind: "button";
  readonly label: string;
  readonly prompt: string;
  readonly variant: OpenUiButtonVariant;
}

export type OpenUiFieldNode =
  | { readonly kind: "input"; readonly name: string; readonly label: string; readonly defaultValue: string; readonly placeholder: string; readonly required: boolean }
  | { readonly kind: "textarea"; readonly name: string; readonly label: string; readonly defaultValue: string; readonly placeholder: string; readonly rows: number; readonly required: boolean }
  | { readonly kind: "select"; readonly name: string; readonly label: string; readonly options: readonly string[]; readonly defaultValue: string }
  | { readonly kind: "toggle"; readonly name: string; readonly label: string; readonly description: string | null; readonly defaultValue: boolean };

export interface OpenUiParseResult {
  readonly root: OpenUiNode | null;
  readonly statements: number;
  readonly errors: readonly string[];
}

const MAX_STATEMENTS = 512;
const MAX_DEPTH = 16;
const MAX_NODES = 256;
const MAX_VALUES = 20_000;

type Token =
  | { readonly type: "punct"; readonly value: "(" | ")" | "[" | "]" | "{" | "}" | "," | ":" }
  | { readonly type: "string"; readonly value: string }
  | { readonly type: "number"; readonly value: number }
  | { readonly type: "boolean"; readonly value: boolean }
  | { readonly type: "null" }
  | { readonly type: "action"; readonly value: string }
  | { readonly type: "ident"; readonly value: string };

const PUNCT = new Set(["(", ")", "[", "]", "{", "}", ",", ":"]);

function isPunct(ch: string): ch is "(" | ")" | "[" | "]" | "{" | "}" | "," | ":" {
  return PUNCT.has(ch);
}

/// Joins logical statements when an assignment spans multiple lines with open
/// brackets, parentheses, or braces.
function splitStatements(source: string): string[] {
  const statements: string[] = [];
  let current = "";
  let depth = 0;

  for (const rawLine of source.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith("//") || line.startsWith("#")) continue;

    if (depth === 0 && current) {
      statements.push(current);
      current = "";
    }

    current = current ? `${current}\n${line}` : line;
    depth = updateNesting(line, depth);

    if (depth <= 0) {
      depth = 0;
      statements.push(current);
      current = "";
    }

    if (statements.length >= MAX_STATEMENTS) break;
  }

  if (current && statements.length < MAX_STATEMENTS) statements.push(current);
  return statements;
}

function updateNesting(line: string, startDepth: number): number {
  let depth = startDepth;
  let quote: string | null = null;

  for (let i = 0; i < line.length; i++) {
    const ch = line[i];
    if (quote) {
      if (ch === "\\" && i + 1 < line.length) {
        i++;
      } else if (ch === quote) {
        quote = null;
      }
      continue;
    }

    if (ch === "/" && line[i + 1] === "/") break;
    if (ch === '"' || ch === "'") {
      quote = ch;
    } else if (ch === "(" || ch === "[" || ch === "{") {
      depth++;
    } else if (ch === ")" || ch === "]" || ch === "}") {
      depth--;
    }
  }

  return depth;
}

function tokenize(input: string): Token[] {
  const tokens: Token[] = [];
  let i = 0;

  while (i < input.length) {
    const ch = input[i];
    if (/\s/.test(ch)) {
      i++;
      continue;
    }
    if (ch === "/" && input[i + 1] === "/") {
      while (i < input.length && input[i] !== "\n") i++;
      continue;
    }
    if (isPunct(ch)) {
      tokens.push({ type: "punct", value: ch });
      i++;
      continue;
    }
    if (ch === '"' || ch === "'") {
      const quote = ch;
      let value = "";
      i++;
      while (i < input.length && input[i] !== quote) {
        if (input[i] === "\\" && i + 1 < input.length) {
          const next = input[i + 1];
          value += next === "n" ? "\n" : next === "t" ? "\t" : next === "r" ? "\r" : next;
          i += 2;
        } else {
          value += input[i++];
        }
      }
      if (i < input.length && input[i] === quote) i++;
      tokens.push({ type: "string", value });
      continue;
    }
    if (ch === "@") {
      i++;
      let name = "";
      while (i < input.length && /[A-Za-z0-9_]/.test(input[i])) name += input[i++];
      if (name) tokens.push({ type: "action", value: name });
      continue;
    }
    if (/[-\d]/.test(ch) && (ch !== "-" || /\d/.test(input[i + 1] ?? ""))) {
      let raw = ch;
      i++;
      while (i < input.length && /[\d.]/.test(input[i])) raw += input[i++];
      const num = Number(raw);
      if (Number.isFinite(num)) tokens.push({ type: "number", value: num });
      continue;
    }
    if (/[A-Za-z_$]/.test(ch)) {
      let name = "";
      while (i < input.length && /[A-Za-z0-9_$-]/.test(input[i])) name += input[i++];
      if (name === "true" || name === "false") {
        tokens.push({ type: "boolean", value: name === "true" });
      } else if (name === "null") {
        tokens.push({ type: "null" });
      } else {
        tokens.push({ type: "ident", value: name });
      }
      continue;
    }
    i++;
  }

  return tokens;
}

function consumePunct(tokens: readonly Token[], cursor: { i: number }, expected: "(" | ")" | "[" | "]" | "{" | "}" | "," | ":"): boolean {
  const tok = tokens[cursor.i];
  if (tok?.type === "punct" && tok.value === expected) {
    cursor.i++;
    return true;
  }
  return false;
}

function parseExpression(tokens: readonly Token[], cursor: { i: number }, depth = 0): OpenUiValue | undefined {
  if (depth > MAX_DEPTH) return undefined;
  const tok = tokens[cursor.i];
  if (!tok) return undefined;

  if (tok.type === "string" || tok.type === "number" || tok.type === "boolean") {
    cursor.i++;
    return tok.value;
  }
  if (tok.type === "null") {
    cursor.i++;
    return null;
  }
  if (tok.type === "punct" && tok.value === "[") {
    cursor.i++;
    const items: OpenUiValue[] = [];
    while (cursor.i < tokens.length) {
      if (consumePunct(tokens, cursor, "]")) break;
      const item = parseExpression(tokens, cursor, depth + 1);
      if (item !== undefined) items.push(item);
      else cursor.i++;
      consumePunct(tokens, cursor, ",");
    }
    return items;
  }
  if (tok.type === "punct" && tok.value === "{") {
    cursor.i++;
    const record: Record<string, OpenUiValue> = {};
    while (cursor.i < tokens.length) {
      if (consumePunct(tokens, cursor, "}")) break;
      const next = tokens[cursor.i];
      if (!next || (next.type !== "ident" && next.type !== "string")) {
        cursor.i++;
        continue;
      }
      const key = next.value;
      cursor.i++;
      consumePunct(tokens, cursor, ":");
      const val = parseExpression(tokens, cursor, depth + 1);
      if (val !== undefined) record[key] = val;
      consumePunct(tokens, cursor, ",");
    }
    return record;
  }
  if (tok.type === "action") {
    cursor.i++;
    const args: OpenUiValue[] = [];
    if (consumePunct(tokens, cursor, "(")) {
      while (cursor.i < tokens.length) {
        if (consumePunct(tokens, cursor, ")")) break;
        const arg = parseExpression(tokens, cursor, depth + 1);
        if (arg !== undefined) args.push(arg);
        else cursor.i++;
        consumePunct(tokens, cursor, ",");
      }
    }
    return { kind: "action", name: tok.value, args };
  }
  if (tok.type === "ident") {
    cursor.i++;
    if (consumePunct(tokens, cursor, "(")) {
      const args: OpenUiValue[] = [];
      while (cursor.i < tokens.length) {
        if (consumePunct(tokens, cursor, ")")) break;
        const arg = parseExpression(tokens, cursor, depth + 1);
        if (arg !== undefined) args.push(arg);
        else cursor.i++;
        consumePunct(tokens, cursor, ",");
      }
      return { kind: "call", name: tok.value, args };
    }
    return { kind: "ref", name: tok.value };
  }

  return undefined;
}

function isCall(value: OpenUiValue | undefined): value is OpenUiCallExpr {
  return typeof value === "object" && value !== null && !Array.isArray(value) && "kind" in value && value.kind === "call";
}

function isAction(value: OpenUiValue | undefined): value is OpenUiActionExpr {
  return typeof value === "object" && value !== null && !Array.isArray(value) && "kind" in value && value.kind === "action";
}

function isRef(value: OpenUiValue | undefined): value is OpenUiRefExpr {
  return typeof value === "object" && value !== null && !Array.isArray(value) && "kind" in value && value.kind === "ref";
}

function isRecord(value: OpenUiValue | undefined): value is { readonly [key: string]: OpenUiValue } {
  return typeof value === "object" && value !== null && !Array.isArray(value) && !("kind" in value);
}

// Each reference is expanded where it is used, so a few statements that name
// each other many times grow exponentially. `budget` bounds the whole document.
function resolveValue(
  value: OpenUiValue | undefined,
  env: ReadonlyMap<string, OpenUiValue>,
  seen: ReadonlySet<string>,
  depth: number,
  budget: { left: number },
): OpenUiValue | undefined {
  if (value === undefined || depth > MAX_DEPTH || budget.left <= 0) return undefined;
  budget.left--;
  if (Array.isArray(value)) {
    const out: OpenUiValue[] = [];
    for (const item of value) {
      const resolved = resolveValue(item, env, seen, depth + 1, budget);
      if (resolved !== undefined) out.push(resolved);
    }
    return out;
  }
  if (isRef(value)) {
    if (seen.has(value.name)) return undefined;
    const target = env.get(value.name);
    if (target === undefined) return undefined;
    const nextSeen = new Set(seen);
    nextSeen.add(value.name);
    return resolveValue(target, env, nextSeen, depth + 1, budget);
  }
  if (isCall(value)) {
    return {
      kind: "call",
      name: value.name,
      args: value.args.map(arg => resolveValue(arg, env, seen, depth + 1, budget) ?? null),
    };
  }
  if (isAction(value)) {
    return {
      kind: "action",
      name: value.name,
      args: value.args.map(arg => resolveValue(arg, env, seen, depth + 1, budget) ?? null),
    };
  }
  if (isRecord(value)) {
    const out: Record<string, OpenUiValue> = {};
    for (const [key, entry] of Object.entries(value)) {
      const resolved = resolveValue(entry, env, seen, depth + 1, budget);
      if (resolved !== undefined) out[key] = resolved;
    }
    return out;
  }
  return value;
}

function asString(value: OpenUiValue | undefined): string | null {
  if (typeof value === "string") return value;
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  return null;
}

function asNumber(value: OpenUiValue | undefined): number | null {
  if (typeof value === "number" && Number.isFinite(value)) return value;
  if (typeof value === "string" && value.trim()) {
    const parsed = Number(value);
    if (Number.isFinite(parsed)) return parsed;
  }
  return null;
}

function asBool(value: OpenUiValue | undefined, fallback = false): boolean {
  return typeof value === "boolean" ? value : fallback;
}

const TONES: ReadonlySet<OpenUiTone> = new Set(["neutral", "muted", "mono", "ok", "warn", "err", "accent", "info"]);

function asTone(value: OpenUiValue | undefined, fallback: OpenUiTone = "neutral"): OpenUiTone {
  const raw = asString(value)?.toLowerCase();
  if (!raw) return fallback;
  if (raw === "success" || raw === "green") return "ok";
  if (raw === "warning" || raw === "yellow") return "warn";
  if (raw === "error" || raw === "danger" || raw === "red") return "err";
  if (raw === "dim" || raw === "secondary") return "muted";
  return TONES.has(raw as OpenUiTone) ? (raw as OpenUiTone) : fallback;
}

function asVariant(value: OpenUiValue | undefined): OpenUiButtonVariant | null {
  const raw = asString(value)?.toLowerCase();
  if (raw === "primary" || raw === "secondary" || raw === "quiet" || raw === "danger") return raw;
  return null;
}

function asStringList(value: OpenUiValue | undefined): string[] {
  if (!Array.isArray(value)) return [];
  const out: string[] = [];
  for (const item of value) {
    if (isCall(item) && item.name === "SelectItem") {
      const label = asString(item.args[1]) ?? asString(item.args[0]);
      if (label !== null) out.push(label);
      continue;
    }
    const text = asString(item);
    if (text !== null) out.push(text);
  }
  return out;
}

function actionPrompt(value: OpenUiValue | undefined): string | null {
  if (isAction(value)) {
    const text = asString(value.args[0]);
    if (text) return text;
    return value.name;
  }
  return asString(value);
}

function toNodeList(value: OpenUiValue | undefined, budget: { left: number }, errors: string[]): OpenUiNode[] {
  const items = Array.isArray(value) ? value : value ? [value] : [];
  const nodes: OpenUiNode[] = [];
  for (const item of items) {
    const node = buildNode(item, budget, errors);
    if (node) nodes.push(node);
  }
  return nodes;
}

function isFieldNode(node: OpenUiNode): node is OpenUiFieldNode {
  return node.kind === "input" || node.kind === "textarea" || node.kind === "select" || node.kind === "toggle";
}

function buildNode(value: OpenUiValue | undefined, budget: { left: number }, errors: string[]): OpenUiNode | null {
  if (!isCall(value) || budget.left <= 0) return null;
  budget.left--;

  const [a0, a1, a2, a3, a4] = value.args;

  switch (value.name) {
    case "Stack": {
      const dir = asString(a1)?.toLowerCase() === "row" ? "row" : "column";
      const rawGap = asString(a2)?.toLowerCase();
      const gap = rawGap === "s" || rawGap === "l" ? rawGap : "m";
      return { kind: "stack", children: toNodeList(a0, budget, errors), direction: dir, gap };
    }
    case "Grid": {
      const cols = asNumber(a1);
      const columns = cols !== null && cols >= 1 && cols <= 4 ? Math.round(cols) : null;
      return { kind: "grid", children: toNodeList(a0, budget, errors), columns };
    }
    case "Card":
      return { kind: "card", children: toNodeList(a0, budget, errors) };
    case "Divider":
      return { kind: "divider" };
    case "Heading":
    case "CardHeader": {
      const title = asString(a0);
      if (!title) return null;
      return { kind: "heading", title, subtitle: asString(a1) };
    }
    case "Text":
    case "TextContent": {
      const text = asString(a0);
      if (text === null) return null;
      return { kind: "text", text, tone: asTone(a1, "neutral") };
    }
    case "Badge": {
      const text = asString(a0);
      if (!text) return null;
      return { kind: "badge", text, tone: asTone(a1, "neutral") };
    }
    case "Callout": {
      const first = asString(a0);
      const second = asString(a1);
      if (first && second !== null) {
        return { kind: "callout", tone: asTone(a0, "info"), text: second, title: asString(a2) };
      }
      if (first) return { kind: "callout", tone: "info", text: first, title: null };
      return null;
    }
    case "Stat":
    case "StatCard": {
      const label = asString(a0);
      const val = asString(a1);
      if (!label || val === null) return null;
      return { kind: "stat", label, value: val, detail: asString(a2), tone: asTone(a3, "muted") };
    }
    case "List":
      return { kind: "list", items: toNodeList(a0, budget, errors) };
    case "Row": {
      const title = asString(a0);
      if (!title) return null;
      // Support both Row(title, subtitle, badge, tone) and Row(title, subtitle, tone, badge)
      const third = asString(a2);
      const fourth = asString(a3);
      if (third && fourth && TONES.has(third.toLowerCase() as OpenUiTone) && !TONES.has(fourth.toLowerCase() as OpenUiTone)) {
        return { kind: "row", title, subtitle: asString(a1), badge: fourth, tone: asTone(a2, "neutral") };
      }
      return { kind: "row", title, subtitle: asString(a1), badge: third, tone: asTone(a3, "neutral") };
    }
    case "KV":
    case "KeyValue": {
      const label = asString(a0);
      const val = asString(a1);
      if (!label || val === null) return null;
      return { kind: "kv", label, value: val, tone: asTone(a2, "neutral") };
    }
    case "Table": {
      const columns = asStringList(a0);
      const rawRows = Array.isArray(a1) ? a1 : [];
      const rows: string[][] = [];
      for (const row of rawRows) {
        if (Array.isArray(row)) rows.push(row.map(cell => asString(cell) ?? ""));
      }
      if (!columns.length && !rows.length) return null;
      return { kind: "table", columns, rows };
    }
    case "BarChart": {
      const title = asString(a0) ?? "Chart";
      const rawBars = Array.isArray(a1) ? a1 : [];
      const bars: OpenUiBar[] = [];
      for (const item of rawBars) {
        if (!isCall(item) || item.name !== "Bar") continue;
        const label = asString(item.args[0]);
        const firstNum = asNumber(item.args[1]);
        if (!label || firstNum === null) continue;
        const secondNum = asNumber(item.args[2]);
        if (secondNum !== null) {
          bars.push({ label, previous: firstNum, value: secondNum, tone: asTone(item.args[3], "accent") });
        } else {
          bars.push({ label, previous: null, value: firstNum, tone: asTone(item.args[2], "accent") });
        }
      }
      if (!bars.length) return null;
      return { kind: "barchart", title, bars };
    }
    case "Actions":
    case "Buttons": {
      const buttons = toNodeList(a0, budget, errors).filter((node): node is OpenUiButtonNode => node.kind === "button");
      if (!buttons.length) return null;
      return { kind: "actions", buttons };
    }
    case "Button": {
      const label = asString(a0);
      if (!label) return null;
      const v1 = asVariant(a1);
      const v2 = asVariant(a2);
      if (v1 && !isAction(a1)) {
        const prompt = actionPrompt(a2) ?? label;
        return { kind: "button", label, prompt, variant: v1 };
      }
      const prompt = actionPrompt(a1) ?? label;
      return { kind: "button", label, prompt, variant: v2 ?? "secondary" };
    }
    case "FormControl": {
      const label = asString(a0);
      const inner = buildNode(a1, budget, errors);
      if (!inner || !isFieldNode(inner)) return null;
      return label ? { ...inner, label } : inner;
    }
    case "Form": {
      const name = asString(a0) ?? "form";
      // Accept both Form(name, fields, submitLabel) and OpenUI 1.0 Form(name, actions, fields).
      const secondNodes = toNodeList(a1, budget, errors);
      const secondFields = secondNodes.filter(isFieldNode);
      if (secondFields.length > 0) {
        return { kind: "form", name, fields: secondFields, submitLabel: asString(a2) ?? "Submit" };
      }
      const thirdFields = toNodeList(a2, budget, errors).filter(isFieldNode);
      if (thirdFields.length > 0) {
        const actionBtn = secondNodes.find((n): n is OpenUiButtonNode => n.kind === "button")
          ?? secondNodes.flatMap(n => n.kind === "actions" ? n.buttons : [])[0];
        return { kind: "form", name, fields: thirdFields, submitLabel: actionBtn?.label ?? asString(a3) ?? "Submit" };
      }
      return null;
    }
    case "Input": {
      const name = asString(a0);
      if (!name) return null;
      const label = asString(a1) ?? name;
      const defaultValue = asString(a2) ?? "";
      const placeholder = asString(a3) ?? "";
      const required = isRecord(a3) ? asBool(a3.required) : isRecord(a4) ? asBool(a4.required) : false;
      return { kind: "input", name, label, defaultValue, placeholder, required };
    }
    case "TextArea": {
      const name = asString(a0);
      if (!name) return null;
      const label = asString(a1) ?? name;
      const defaultValue = asString(a2) ?? "";
      const placeholder = asString(a3) ?? "";
      const rawRows = asNumber(a4);
      const rows = rawRows !== null && rawRows >= 2 && rawRows <= 10 ? Math.round(rawRows) : 3;
      return { kind: "textarea", name, label, defaultValue, placeholder, rows, required: false };
    }
    case "Select": {
      const name = asString(a0);
      if (!name) return null;
      const label = asString(a1) ?? name;
      const options = asStringList(a2);
      if (!options.length) return null;
      const picked = asString(a3);
      const defaultValue = picked && options.includes(picked) ? picked : options[0];
      return { kind: "select", name, label, options, defaultValue };
    }
    case "Toggle": {
      const name = asString(a0);
      if (!name) return null;
      const label = asString(a1) ?? name;
      const description = typeof a2 === "boolean" ? null : asString(a2);
      const defaultValue = typeof a2 === "boolean" ? a2 : asBool(a3, false);
      return { kind: "toggle", name, label, description, defaultValue };
    }
    default:
      errors.push(`Unknown component: ${value.name}`);
      return null;
  }
}

/// Parses an OpenUI Lang document into a typed node tree.
/// Partial trailing lines during streaming are ignored cleanly rather than failing the whole block.
export function parseOpenUi(source: string): OpenUiParseResult {
  const statements = splitStatements(source);
  const env = new Map<string, OpenUiValue>();
  const order: string[] = [];
  const errors: string[] = [];

  for (const statement of statements) {
    const eq = statement.indexOf("=");
    if (eq < 1) continue;
    const lhs = statement.slice(0, eq).trim();
    const rhs = statement.slice(eq + 1).trim();
    if (!/^[A-Za-z_][A-Za-z0-9_-]*$/.test(lhs) || !rhs) continue;

    const tokens = tokenize(rhs);
    if (!tokens.length) continue;
    const parsed = parseExpression(tokens, { i: 0 });
    if (parsed === undefined) continue;

    if (!env.has(lhs)) order.push(lhs);
    env.set(lhs, parsed);
  }

  const entryKey = env.has("root")
    ? "root"
    : order.find(key => {
        const val = env.get(key);
        return isCall(val);
      }) ?? null;

  if (!entryKey) return { root: null, statements: env.size, errors };

  const resolved = resolveValue(env.get(entryKey), env, new Set([entryKey]), 0, { left: MAX_VALUES });
  const root = buildNode(resolved, { left: MAX_NODES }, errors);
  return { root, statements: env.size, errors };
}

/// Formats a form submission as a clean plain-text prompt sent back to the active session.
export function formatOpenUiForm(name: string, values: Readonly<Record<string, string | boolean>>): string {
  const lines = Object.entries(values).map(([key, value]) => `- ${key}: ${typeof value === "boolean" ? (value ? "yes" : "no") : value}`);
  return lines.length ? `Form ${name}:\n${lines.join("\n")}` : `Submitted form ${name}.`;
}
