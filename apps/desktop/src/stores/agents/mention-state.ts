// The menus of a session's composer: `/` at the start of the message lists
// the agent's commands and skills, and `@` after whitespace or opening
// punctuation lists models (across harnesses), files and other chats in one
// sectioned menu. No DOM here, so the tests load it.
import { joinPath, mentionText } from "../agentpane/files-state.ts";
import { formatAgo } from "../../ui/format.ts";
import { getItem, setItem } from "../../ui/storage.ts";
import { agentKind } from "./agent-kind.ts";
import type { AgentModels, ModelInfo } from "./agentmodels.ts";
import { byPreference } from "./agentpick.ts";
import type { AgentSession } from "./agents-state.ts";
import { repoOf } from "./running-state.ts";
import { linkedModel, linkedSession, modelHref, sessionHref } from "./nesting-state.ts";

/// A slash command or skill the agent offers (AgentCommand).
export interface AgentCommand {
  name: string;
  description: string;
  hint: string;
}

/// The last commands each harness reported, by harness, as stored: what
/// does not read as a list of commands is dropped.
export function parseRemembered(text: string | null): Map<string, AgentCommand[]> {
  const kept = new Map<string, AgentCommand[]>();
  let value: unknown;
  try { value = JSON.parse(text || "{}"); } catch { return kept; }
  if (typeof value !== "object" || value === null || Array.isArray(value)) return kept;

  for (const [agent, list] of Object.entries(value)) {
    if (!Array.isArray(list)) continue;
    const commands = list.filter((c): c is AgentCommand => typeof c === "object" && c !== null
      && typeof c.name === "string" && typeof c.description === "string" && typeof c.hint === "string");
    if (commands.length) kept.set(agent, commands);
  }

  return kept;
}

const MAX_COMMAND_ROWS = 40;
const MAX_SINGLE_SECTION_ROWS = 10;
const MAX_GROUP_ROWS = 4;
const EMPTY_GROUP_ROWS = 3;
const MAX_STORED_PICKS = 200;
const PICKS_KEY = "beep.mentionPicks.v1";

export type MentionSection = "model" | "file" | "chat";

/// What a picked `@` mention stands for when the prompt is sent.
export type MentionTarget =
  | { kind: "model"; agent: string; model: string; name: string }
  | { kind: "file"; path: string; name: string }
  | { kind: "chat"; href: string; name: string };

/// A picked `@Name` inside a composer's text, `start` to `end`.
export interface MentionSpan {
  start: number;
  end: number;
  label: string;
  target: MentionTarget;
}

/// What the text before the caret asks a menu for.
export interface Trigger {
  kind: "command" | "mention";
  /// Where the `/` or `@` is.
  start: number;
  /// What was typed after it.
  query: string;
}

const AT_BEFORE = /[\s([{"'“‘]/;

function atWordBoundary(after: string, isFile: boolean): boolean {
  return isFile
    ? !/^(?:[\p{L}\p{N}_/-]|\.(?=[\p{L}\p{N}_]))/u.test(after)
    : !/^[\p{L}\p{N}]/u.test(after);
}

function sameTarget(a: MentionTarget, b: MentionTarget): boolean {
  if (a.kind !== b.kind) return false;
  if (a.kind === "model" && b.kind === "model") return a.agent === b.agent && a.model === b.model;
  if (a.kind === "file" && b.kind === "file") return a.path === b.path;
  if (a.kind === "chat" && b.kind === "chat") return a.href === b.href;
  return false;
}

function isStoredTarget(value: unknown): value is MentionTarget {
  if (typeof value !== "object" || value === null || !("kind" in value) || !("name" in value) || typeof value.name !== "string") return false;
  if (value.kind === "model") return "agent" in value && typeof value.agent === "string" && "model" in value && typeof value.model === "string";
  if (value.kind === "file") return "path" in value && typeof value.path === "string";
  if (value.kind === "chat") return "href" in value && typeof value.href === "string";
  return false;
}

/// Keeps the `@` picks made in composer fields by the label written after `@`,
/// so drafts, edits and retries preserve exact model and session targets.
export class MentionPicks {
  private readonly byLabel = new Map<string, MentionTarget>();
  private readonly persist: boolean;

  constructor(persist = false) {
    this.persist = persist;
    if (!persist) return;
    try {
      const saved: unknown = JSON.parse(getItem(PICKS_KEY) || "[]");
      if (!Array.isArray(saved)) return;
      for (const entry of saved) {
        if (Array.isArray(entry) && entry.length === 2 && typeof entry[0] === "string" && entry[0] && isStoredTarget(entry[1])) {
          this.byLabel.set(entry[0], entry[1]);
        }
      }
    } catch { /* Storage can be unavailable. */ }
  }

  private save() {
    if (!this.persist) return;
    try {
      setItem(PICKS_KEY, JSON.stringify([...this.byLabel].slice(-MAX_STORED_PICKS)));
    } catch { /* Storage can be unavailable. */ }
  }

  /// Records `target` and returns the label written after `@` in the composer.
  add(target: MentionTarget): string {
    if (target.kind === "file") {
      const label = mentionText([target.path]).slice(1);
      this.byLabel.delete(label);
      this.byLabel.set(label, { ...target, name: label });
      this.save();
      return label;
    }

    const base = target.name.replace(/\s+/g, " ").trim() || (target.kind === "model" ? target.model : "Untitled chat");
    const candidates = target.kind === "model"
      ? [base, `${base} (${target.agent})`]
      : [base];

    for (const candidate of candidates) {
      const taken = this.byLabel.get(candidate);
      if (!taken || sameTarget(taken, target)) {
        this.byLabel.delete(candidate);
        this.byLabel.set(candidate, { ...target, name: candidate });
        this.save();
        return candidate;
      }
    }

    for (let count = 2; ; count++) {
      const label = `${base} (${count})`;
      const taken = this.byLabel.get(label);
      if (taken && !sameTarget(taken, target)) continue;
      this.byLabel.delete(label);
      this.byLabel.set(label, { ...target, name: label });
      this.save();
      return label;
    }
  }

  /// Every picked `@Label` in `text`, in order, longest label first.
  spans(text: string): MentionSpan[] {
    if (!text.includes("@") || !this.byLabel.size) return [];
    const labels = [...this.byLabel.keys()].sort((a, b) => b.length - a.length);
    const spans: MentionSpan[] = [];

    for (let at = text.indexOf("@"); at >= 0; at = text.indexOf("@", at + 1)) {
      if (at > 0 && !AT_BEFORE.test(text[at - 1])) continue;
      const rest = text.slice(at + 1);
      const label = labels.find(candidate => {
        const target = this.byLabel.get(candidate);
        return target !== undefined && rest.startsWith(candidate) && atWordBoundary(rest.slice(candidate.length), target.kind === "file");
      });
      const target = label === undefined ? undefined : this.byLabel.get(label);
      if (label !== undefined && target) {
        spans.push({ start: at, end: at + 1 + label.length, label, target });
        at += label.length;
      }
    }

    return spans;
  }

  /// Expands picked model and chat `@Label` tags into `beep://` Markdown links
  /// outside fenced/inline code and `skip` spans. File `@path` mentions stay as written.
  expand(text: string, skip: readonly { start: number; end: number }[] = []): string {
    const spans = this.spans(text);
    if (!spans.length) return text;
    const excluded = [...codeRanges(text), ...skip];
    let out = "", at = 0;

    for (const span of spans) {
      if (span.target.kind === "file" || excluded.some(range => span.start < range.end && span.end > range.start)) continue;
      out += text.slice(at, span.start);
      out += formatExpanded(span.label, span.target);
      at = span.end;
    }

    return out + text.slice(at);
  }

  /// Turns `beep://model/...` and `beep://session/...` Markdown links back into
  /// `@Label` tags registered in this picker, for draft restore and chat drops.
  restore(text: string): string {
    if (!text.includes("](beep://")) return text;
    return text.replace(/\[((?:\\.|[^[\]])+)\]\((beep:\/\/(?:model|session)\/[^)\s]+)(?:\s+"(?:\\.|[^"\\])*")?\)/g, (whole, rawLabel: string, href: string) => {
      const clean = rawLabel.replace(/\\([\\[\]])/g, "$1").replace(/^@/, "").trim();
      if (!clean) return whole;
      const model = linkedModel(href);
      if (model) return `@${this.add({ kind: "model", agent: model.agent, model: model.model, name: clean })}`;
      if (linkedSession(href)) return `@${this.add({ kind: "chat", href, name: clean })}`;
      return whole;
    });
  }
}

export const mentionPicks = new MentionPicks(true);

function formatExpanded(label: string, target: MentionTarget): string {
  const escaped = label.replace(/[\\[\]]/g, "\\$&");
  if (target.kind === "model") {
    const title = `harness=${target.agent} model=${target.model}`.replace(/["\\]/g, "\\$&");
    return `[@${escaped}](${modelHref(target.agent, target.model)} "${title}")`;
  }
  if (target.kind === "chat") return `[@${escaped}](${target.href})`;
  return `@${label}`;
}

/// Replaces `beep://` mention links with their `@Label` display text for queue rows.
export function readableMentions(text: string): string {
  if (!text.includes("](beep://")) return text;
  return text.replace(/\[((?:\\.|[^[\]])+)\]\(beep:\/\/(?:model|session)\/[^)\s]+(?:\s+"(?:\\.|[^"\\])*")?\)/g, (_, rawLabel: string) => {
    const clean = rawLabel.replace(/\\([\\[\]])/g, "$1").trim();
    return clean.startsWith("@") ? clean : `@${clean}`;
  });
}

function codeRanges(text: string): { start: number; end: number }[] {
  const ranges: { start: number; end: number }[] = [];
  const pattern = /(```[\s\S]*?(?:```|$)|~~~[\s\S]*?(?:~~~|$)|`[^`\n]+`)/g;
  for (const match of text.matchAll(pattern)) {
    ranges.push({ start: match.index, end: match.index + match[0].length });
  }
  return ranges;
}

/// The menu `text` calls for with the caret at `caret`, or null. `/` at the
/// very start opens commands. `@` at the start or after whitespace/opening
/// punctuation opens the unified mention menu unless `at` already starts a
/// picked mention tag or quotes a path by hand.
export function triggerAt(text: string, caret: number, spans: readonly { start: number; end: number }[] = mentionPicks.spans(text)): Trigger | null {
  const before = text.slice(0, caret);
  const command = /^\/([^\s/]*)$/.exec(before);
  if (command) return { kind: "command", start: 0, query: command[1] };
  const at = before.lastIndexOf("@");
  if (at < 0 || (at > 0 && !AT_BEFORE.test(before[at - 1]))) return null;
  if (spans.some(span => at >= span.start && at < span.end)) return null;
  const query = before.slice(at + 1);
  if (/^\s|\n/.test(query) || query.startsWith('"')) return null;
  return { kind: "mention", start: at, query };
}

/// A row of a menu.
export interface Row {
  /// What a pick writes in place of what was typed, without the space after it.
  insert: string;
  /// What the row is called.
  label: string;
  /// Its description, model provider, file folder or chat place, in muted text.
  detail: string;
  /// What a command takes after its name; "" for a mention.
  hint: string;
  /// Which section of the `@` menu this row belongs to; absent for `/` commands.
  section?: MentionSection;
  /// The active search query, for highlighting matched letters in the row label.
  query?: string;
  /// Harness ID for a model row (`agy`, `claude`, `codex`, `flsh`, `pi`).
  harness?: string;
  /// Right-aligned status badge (`Default`, `2h ago`).
  badge?: string;
  /// Highlights `badge` in ready green (`Default`).
  badgeOk?: boolean;
  /// Target recorded in `MentionPicks` when accepted.
  pick?: MentionTarget;
}

/// How a command is written: `/name`, except for a skill the agent names
/// with a sigil of its own (`$name`).
export function commandText(name: string) {
  return name.startsWith("$") ? name : `/${name}`;
}

const bareName = (name: string) => name.replace(/^[/$]/, "").toLowerCase();

/// The commands that answer `query`, by name then description.
export function filterCommands(commands: readonly AgentCommand[], query: string, cap = MAX_COMMAND_ROWS): Row[] {
  const q = query.toLowerCase();
  const scored: { at: number; score: number; command: AgentCommand }[] = [];
  commands.forEach((command, at) => {
    const name = bareName(command.name);
    const score = !q || name.startsWith(q) ? 0 : name.includes(q) ? 1 : command.description.toLowerCase().includes(q) ? 2 : -1;
    if (score >= 0) scored.push({ at, score, command });
  });
  scored.sort((a, b) => a.score - b.score || a.at - b.at);
  return scored.slice(0, cap).map(({ command }) => {
    const label = commandText(command.name);
    return { insert: label, label, detail: command.description, hint: command.hint };
  });
}

/// Where in `name` a word starts with the first word of `query`, or any substring match, or -1.
export function matchRange(name: string, query: string): { start: number; length: number } | null {
  const trimmed = query.trim().toLowerCase();
  if (!trimmed) return null;
  const lower = name.toLowerCase();
  const whole = lower.indexOf(trimmed);
  if (whole >= 0) return { start: whole, length: trimmed.length };
  for (const word of trimmed.split(/\s+/)) {
    if (!word) continue;
    let at = lower.indexOf(word);
    while (at > 0 && /[\p{L}\p{N}]/u.test(lower[at - 1])) at = lower.indexOf(word, at + 1);
    if (at >= 0) return { start: at, length: word.length };
    const sub = lower.indexOf(word);
    if (sub >= 0) return { start: sub, length: word.length };
  }
  return null;
}

const normalizeModelText = (text: string) => text.toLowerCase().replace(/[-_]/g, ".");

function isSyntheticDefault(model: ModelInfo): boolean {
  return model.id.toLowerCase() === "default" || /^default\b/i.test(model.name);
}

/// Models across `lists` matching `query`, ranked by word-prefix match, default status and harness preference.
export function filterModels(
  lists: readonly { agent: string; list: AgentModels | null | undefined }[],
  query: string,
  cap = MAX_SINGLE_SECTION_ROWS,
): Row[] {
  const q = query.trim();
  const words = normalizeModelText(q).split(/\s+/).filter(Boolean);
  const ordered = [...lists].sort((a, b) => byPreference(a.agent, b.agent));
  const found: { row: Row; score: number; current: boolean; harnessRank: number; order: number }[] = [];

  ordered.forEach(({ agent, list }, harnessRank) => {
    const models = (list?.models ?? []).filter(m => !isSyntheticDefault(m));
    if (!models.length) return;
    const harnessLabel = agentKind(agent).name;
    const twins = (m: ModelInfo) => models.some(o => o !== m && o.name === m.name && o.provider === m.provider);

    models.forEach((m, order) => {
      const label = (m.name || m.id).trim();
      if (!label) return;
      const normLabel = normalizeModelText(label);
      const labelWords = normLabel.split(/[^a-z0-9.]+/).filter(Boolean);
      const hay = normalizeModelText(`${label} ${m.id} ${m.provider ?? ""} ${m.description ?? ""} ${agent} ${harnessLabel}`);
      if (words.length && !words.every(w => hay.includes(w))) return;

      const score = !words.length
        ? 0
        : words.every(w => labelWords.some(lw => lw.startsWith(w)))
          ? 0
          : words.every(w => normLabel.includes(w) || agent.toLowerCase() === w || harnessLabel.toLowerCase().startsWith(w))
            ? 1
            : 2;
      const current = !!list?.current && m.id === list.current;
      const detail = [m.provider ?? "", m.name && m.name !== m.id && twins(m) ? m.id : ""].filter(Boolean).join(" · ") || harnessLabel;
      const target: MentionTarget = { kind: "model", agent, model: m.id, name: label };

      found.push({
        score,
        current,
        harnessRank,
        order,
        row: {
          insert: `@${label}`,
          label,
          detail,
          hint: "",
          section: "model",
          query: q,
          harness: agent,
          badge: current ? "Default" : undefined,
          badgeOk: current,
          pick: target,
        },
      });
    });
  });

  found.sort((a, b) => a.score - b.score || Number(b.current) - Number(a.current) || a.harnessRank - b.harnessRank || a.order - b.order);
  return found.slice(0, cap).map(entry => entry.row);
}

/// The files of a session's folder, lowercased once for the matching.
export interface FileIndex {
  paths: readonly string[];
  lower: readonly string[];
}

export const indexFiles = (paths: readonly string[]): FileIndex => ({ paths, lower: paths.map(p => p.toLowerCase()) });

function subsequence(q: string, s: string) {
  let at = 0;
  for (let i = 0; i < s.length && at < q.length; i++) if (s[i] === q[at]) at++;
  return at === q.length;
}

/// The files that answer `query`, best first, at most `cap`.
export function filterFiles(index: FileIndex, query: string, shown: (path: string) => string = p => p, cap = MAX_SINGLE_SECTION_ROWS): Row[] {
  const q = query.trim().toLowerCase();
  if (/\s/.test(q) && !index.lower.some(path => path.includes(" "))) return [];
  const found: { path: string; score: number; depth: number }[] = [];

  for (let i = 0; i < index.paths.length; i++) {
    const path = index.paths[i], lower = index.lower[i];
    const base = lower.slice(lower.lastIndexOf("/") + 1);
    const score = !q ? 0 : base.startsWith(q) ? 0 : base.includes(q) ? 1 : lower.includes(q) ? 2 : (!/\s/.test(q) && subsequence(q, lower)) ? 3 : -1;
    if (score < 0) continue;
    found.push({ path, score, depth: path.split("/").length });
  }

  found.sort((a, b) => a.score - b.score || a.depth - b.depth || a.path.length - b.path.length || (a.path < b.path ? -1 : 1));
  return found.slice(0, cap).map(({ path }) => {
    const slash = path.lastIndexOf("/");
    const relative = shown(path);
    const insert = mentionText([relative]);
    const label = path.slice(slash + 1);
    return {
      insert,
      label,
      detail: slash < 0 ? "" : path.slice(0, slash + 1),
      hint: "",
      section: "file",
      query: query.trim(),
      pick: { kind: "file", path: relative, name: insert.slice(1) },
    };
  });
}

/// A Markdown link to `session`, as a chat is referenced on the clipboard or in a message.
export function sessionLink(session: ChatRef) {
  return `[${chatLabel(session).replace(/[\\[\]]/g, "\\$&")}](${sessionHref(session)})`;
}

export type ChatRef = Pick<AgentSession, "id" | "machine_name"> & Partial<Pick<AgentSession, "title" | "reply_html">>;

const stripTags = (html: string) => html.replace(/<[^>]*>/g, "").replace(/&(amp|lt|gt|quot|#39);/g, (_, e: string) => ({ amp: "&", lt: "<", gt: ">", quot: '"', "#39": "'" })[e] ?? "").replace(/\s+/g, " ").trim();

const SNIPPET_CHARS = 60;

function chatLabel(chat: ChatRef) {
  if (chat.title) return chat.title.replace(/\s+/g, " ");
  const reply = stripTags(chat.reply_html ?? "");
  return reply.length > SNIPPET_CHARS ? `${reply.slice(0, SNIPPET_CHARS).trimEnd()}...` : reply || "Untitled chat";
}

/// The chats that answer `query`, at most `cap`.
export function filterChats(
  chats: readonly AgentSession[],
  current: Pick<AgentSession, "machine_id" | "id" | "cwd">,
  projects: Parameters<typeof repoOf>[1],
  query: string,
  now = Date.now(),
  cap = MAX_SINGLE_SECTION_ROWS,
): Row[] {
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const here = repoOf(current, projects);
  const found: { chat: AgentSession; project: string; same: boolean; score: number }[] = [];

  for (const chat of chats) {
    if (chat.assistant || chat.reviewer || chat.background) continue;
    if (chat.machine_id === current.machine_id && chat.id === current.id) continue;
    const project = repoOf(chat, projects);
    const label = chatLabel(chat);
    const text = chat.title || stripTags(chat.reply_html ?? "");
    const hay = `${text} ${project} ${chat.machine_name}`.toLowerCase();
    if (words.length && !words.every(w => hay.includes(w))) continue;
    const lowerLabel = label.toLowerCase();
    const score = !words.length ? 0 : words.every(w => lowerLabel.includes(w)) ? 0 : 1;
    found.push({ chat, project, same: project === here, score });
  }

  found.sort((a, b) => a.score - b.score || Number(b.same) - Number(a.same) || b.chat.last_activity - a.chat.last_activity);
  return found.slice(0, cap).map(({ chat, project }) => {
    const label = chatLabel(chat);
    const detail = [project, chat.machine_name].filter(Boolean).join(" · ");
    const href = sessionHref(chat);
    return {
      insert: `@${label}`,
      label,
      detail,
      hint: "",
      section: "chat",
      query: query.trim(),
      badge: formatAgo(chat.last_activity, "short", now),
      pick: { kind: "chat", href, name: label },
    };
  });
}

export interface MentionSources {
  models: readonly { agent: string; list: AgentModels | null | undefined }[];
  files: FileIndex | null;
  shownPath?: (path: string) => string;
  chats: readonly AgentSession[];
  currentChat: Pick<AgentSession, "machine_id" | "id" | "cwd">;
  projects: Parameters<typeof repoOf>[1];
  now?: number;
}

/// Unified `@` menu rows grouped by section (`Models`, `Files`, `Chats`).
export function filterMentions(sources: MentionSources, query: string): Row[] {
  const q = query.trim();
  const pathLike = /[/.]/.test(q) && !/\s/.test(q);
  const models = filterModels(sources.models, q, MAX_SINGLE_SECTION_ROWS);
  const files = sources.files ? filterFiles(sources.files, q, sources.shownPath, MAX_SINGLE_SECTION_ROWS) : [];
  const chats = filterChats(sources.chats, sources.currentChat, sources.projects, q, sources.now, MAX_SINGLE_SECTION_ROWS);
  const byKind: Record<MentionSection, Row[]> = { model: models, file: files, chat: chats };

  const order: MentionSection[] = !q
    ? ["file", "model", "chat"]
    : pathLike
      ? ["file", "model", "chat"]
      : ["model", "file", "chat"];

  const nonEmpty = order.filter(kind => byKind[kind].length > 0);
  if (!nonEmpty.length) return [];
  const cap = !q ? EMPTY_GROUP_ROWS : nonEmpty.length === 1 ? MAX_SINGLE_SECTION_ROWS : MAX_GROUP_ROWS;

  return nonEmpty.flatMap(kind => byKind[kind].slice(0, cap));
}

export type MenuAction = { type: "none" } | { type: "move"; index: number } | { type: "accept" } | { type: "close" };

interface KeyState {
  shift: boolean;
  alt: boolean;
  ctrl: boolean;
  meta: boolean;
  composing: boolean;
}

export function menuKey(count: number, index: number, key: string, mods: KeyState): MenuAction {
  if (!count || mods.composing || mods.shift || mods.alt || mods.ctrl || mods.meta) return { type: "none" };
  const at = Math.min(Math.max(index, 0), count - 1);

  switch (key) {
    case "ArrowDown": return { type: "move", index: (at + 1) % count };
    case "ArrowUp": return { type: "move", index: (at - 1 + count) % count };
    case "Tab":
    case "Enter": return { type: "accept" };
    case "Escape": return { type: "close" };
    default: return { type: "none" };
  }
}

/// `text` after a pick: `row` replaces what the trigger covers up to `caret`,
/// records any `@` target in `picks`, adds a trailing space unless one exists,
/// and places the caret past it.
export function picked(text: string, caret: number, trigger: Trigger, row: Row, picks: MentionPicks = mentionPicks) {
  const head = text.slice(0, trigger.start), tail = text.slice(caret);
  const inserted = row.pick ? `@${picks.add(row.pick)}` : row.insert;
  const gap = tail.startsWith(" ") ? "" : " ";
  return { text: `${head}${inserted}${gap}${tail}`, caret: head.length + inserted.length + 1 };
}

/// Files of the tree's listings as paths, folders and gitignored entries left out.
export function filePaths(listings: ReadonlyMap<string, { entries: { name: string; folder: boolean; ignored: boolean }[] | null }>) {
  const out: string[] = [];

  for (const [dir, listing] of listings) {
    for (const e of listing.entries ?? []) if (!e.folder && !e.ignored) out.push(joinPath(dir, e.name));
  }

  return out;
}
