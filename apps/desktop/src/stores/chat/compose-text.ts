// What a composer does to its text, as flsh does in its prompt: a long
// paste stands in the field as one pill that goes out as the full text,
// text between two triple line breaks goes out in a code fence, and a
// pasted path to a picture attaches the picture. No DOM here.

import { plural } from "../../ui/format.ts";

/// A paste of more lines than this becomes a pill.
export const PASTE_PILL_LINES = 10;
/// How many pasted texts are kept for pills still in some field.
const KEPT_PASTES = 50;

/// `text` with every line break as `\n`.
export function normalizeNewlines(text: string) {
  return text.replace(/\r\n?/g, "\n");
}

/// How many lines `text` has, counted as Rust's `str::lines` does: a final
/// line break does not start another line.
export function lineCount(text: string) {
  if (!text) return 0;
  const n = text.split("\n").length;
  return text.endsWith("\n") ? n - 1 : n;
}

const TRIPLE = "\n\n\n";

/// Fences every other part between triple line breaks: "prompt", three line
/// breaks, code, three more, prose, three more, code, and so on. A part with
/// only blank lines is left out.
export function fenceAfterBlankLine(text: string) {
  const trimmed = text.trim();
  if (trimmed.startsWith("/") || trimmed.startsWith("!") || text.includes("```") || text.includes("~~~")) return trimmed;
  const parts = text.split(TRIPLE);
  if (parts.length < 2) return trimmed;
  const out: string[] = [];

  parts.forEach((part, i) => {
    if (i % 2 === 0) {
      if (part.trim()) out.push(part.trim());
      return;
    }

    const code = part.replace(/^\n+/, "").trimEnd();
    if (code) out.push(`\`\`\`\n${code}\n\`\`\``);
  });

  return out.join(TRIPLE);
}

/// Formats `selected` as a Markdown blockquote (`> ...`) to append to
/// `existing`, replacing trailing whitespace from `from` so one blank line
/// sits before and after the quote without triggering `fenceAfterBlankLine`.
export function quoteAppend(existing: string, selected: string): { from: number; text: string } | null {
  const trimmed = normalizeNewlines(selected).trim();
  if (!trimmed) return null;

  const block = trimmed
    .replace(/\n(?:[ \t]*\n)+/g, "\n\n")
    .split("\n")
    .map(line => line.trim() ? `> ${line.trimEnd()}` : ">")
    .join("\n");

  if (!existing.trim()) return { from: 0, text: `${block}\n\n` };

  const from = existing.replace(/\s+$/, "").length;
  return { from, text: `\n\n${block}\n\n` };
}

// ----- Pasted text pills -----

// A pill is its label in the field's text: "Pasted text · 42 lines" between
// word joiners, with its id written in zero-width characters, so the field
// shows only the label and a copy of it still finds its text.
const MARK = "⁠", ZERO = "​", ONE = "‌";
const PILL = /⁠Pasted text · (\d+) lines?⁠([​‌]+)⁠/g;

/// A range in a field's text, `start` to `end`, edited and selected as one unit.
export interface Span {
  start: number;
  end: number;
}

/// A pill in a field's text, `start` to `end`.
export interface Pill extends Span {
  id: number;
  lines: number;
}

/// The text a pill stands for, by id.
export class Pastes {
  private texts = new Map<number, string>();
  private next = 1;

  /// Keeps `text` and returns the pill's label for it.
  add(text: string) {
    const id = this.next++;
    this.texts.set(id, text);

    for (const old of this.texts.keys()) {
      if (this.texts.size <= KEPT_PASTES) break;
      this.texts.delete(old);
    }

    return pillLabel(id, lineCount(text));
  }

  get(id: number) {
    return this.texts.get(id);
  }
}

/// The label a pill shows in the field.
export function pillLabel(id: number, lines: number) {
  return `${MARK}Pasted text · ${plural(lines, "line", "lines")}${MARK}${id.toString(2).replace(/0/g, ZERO).replace(/1/g, ONE)}${MARK}`;
}

/// Whether `value` may contain paste pills or triple-newline code fences that need the overlay layer.
export function hasOverlay(value: string): boolean {
  return value.includes(MARK) || value.includes(TRIPLE);
}

/// The pills in `value`, in order.
export function pillsIn(value: string): Pill[] {
  if (!value.includes(MARK)) return [];
  return [...value.matchAll(PILL)].map(m => ({
    id: parseInt(m[2].replace(/​/g, "0").replace(/‌/g, "1"), 2),
    lines: Number(m[1]),
    start: m.index,
    end: m.index + m[0].length,
  }));
}

/// `value` with each pill as the text it stands for. A pill whose text is
/// gone keeps its visible label.
export function expandPills(value: string, pastes: Pick<Pastes, "get">) {
  if (!value.includes(MARK)) return value;
  let out = "", at = 0;

  for (const p of pillsIn(value)) {
    out += value.slice(at, p.start);
    out += pastes.get(p.id) ?? `[Pasted text · ${plural(p.lines, "line", "lines")}]`;
    at = p.end;
  }

  return out + value.slice(at);
}

/// What a composer sends for `value`: pills expanded, then fenced.
export function composeMessage(value: string, pastes: Pick<Pastes, "get">) {
  return fenceAfterBlankLine(expandPills(value, pastes));
}

/// Where the code fences go in `value`, each from the start of its content
/// to its trimmed end. Empty when sending adds none.
export function fenceSpans(value: string, pastes: Pick<Pastes, "get">) {
  if (!value.includes(TRIPLE) && !value.includes(MARK)) return [];
  const expanded = expandPills(value, pastes);
  if (fenceAfterBlankLine(expanded) === expanded.trim()) return [];
  const spans: { start: number; end: number }[] = [];
  let at = 0;

  for (let i = 0; ; i++) {
    const next = value.indexOf(TRIPLE, at);
    const end = next < 0 ? value.length : next;

    if (i % 2 === 1) {
      let start = at, stop = end;
      while (start < stop && value[start] === "\n") start++;
      while (stop > start && /\s/.test(value[stop - 1])) stop--;
      if (stop > start) spans.push({ start, end: stop });
    }

    if (next < 0) break;
    at = next + TRIPLE.length;
  }

  return spans;
}

/// A caret at `pos`, moved out of any atomic span it fell into: past it when it
/// came from before the span, else in front of it.
export function snapCaret(spans: readonly Span[], pos: number, prev: number) {
  const p = spans.find(p => pos > p.start && pos < p.end);
  if (!p) return pos;
  if (prev <= p.start) return p.end;
  if (prev >= p.end) return p.start;
  return pos - p.start < p.end - pos ? p.start : p.end;
}

/// A selection widened to hold every atomic span it touches whole.
export function snapSelection(spans: readonly Span[], start: number, end: number) {
  for (const p of spans) {
    if (start > p.start && start < p.end) start = p.start;
    if (end > p.start && end < p.end) end = p.end;
  }

  return { start, end };
}

/// The atomic span a Backspace (`back`) or Delete at caret `pos` removes whole.
export function pillAt<T extends Span>(spans: readonly T[], pos: number, back: boolean): T | null {
  return spans.find(p => (back ? p.end : p.start) === pos) ?? null;
}

// ----- Pasted picture paths -----

const IMAGE_TYPES: Record<string, string> = { png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", gif: "image/gif", webp: "image/webp" };

/// The picture a paste names when it is just a path to one: quoted, as a
/// `file://` URL or with backslash-escaped spaces, as terminals and Finder
/// give them. Only full paths (`/` or `~/`) count.
export function imagePath(text: string): { path: string; mime: string } | null {
  let t = text.trim();
  if (!t || t.includes("\n")) return null;
  const quoted = /^'(.*)'$/.exec(t) ?? /^"(.*)"$/.exec(t);
  if (quoted) t = quoted[1];

  if (t.startsWith("file://")) {
    t = t.slice("file://".length);
    try { t = decodeURIComponent(t); } catch { return null; }
  }

  t = t.replace(/\\ /g, " ");
  if (!t.startsWith("/") && !t.startsWith("~/")) return null;
  const ext = /\.([A-Za-z0-9]+)$/.exec(t)?.[1].toLowerCase();
  const mime = ext ? IMAGE_TYPES[ext] : undefined;
  return mime ? { path: t, mime } : null;
}
