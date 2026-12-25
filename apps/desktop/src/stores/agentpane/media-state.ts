import { commandKey } from "../../ui/platform.ts";

export function bytesOf(b64: string) {
  return Uint8Array.from(atob(b64), c => c.charCodeAt(0));
}

export function bytesToBase64(bytes: Uint8Array) {
  let binary = "";
  const step = 0x8000;
  for (let i = 0; i < bytes.length; i += step) {
    binary += String.fromCharCode(...bytes.subarray(i, i + step));
  }
  return btoa(binary);
}
// The media pane of a coding agent session: what kind of file a path
// names, where a path the agent wrote points, and where the pane sits
// (each tab docked right or at the bottom, how big each dock is, folded
// or not), kept per window.

/// What the pane shows a file as.
export type MediaKind = "image" | "video" | "audio" | "model" | "pdf" | "sheet";

const KINDS: Record<string, MediaKind> = {
  svg: "image", png: "image", jpg: "image", jpeg: "image", gif: "image", webp: "image", avif: "image",
  mp4: "video", m4v: "video", webm: "video", mov: "video",
  mp3: "audio", m4a: "audio", aac: "audio", wav: "audio", flac: "audio", ogg: "audio", oga: "audio", opus: "audio",
  glb: "model", gltf: "model", obj: "model", stl: "model",
  pdf: "pdf",
  xlsx: "sheet", csv: "sheet", tsv: "sheet",
};

/// Whether `path` is a CSV or TSV tabular file.
export function isCsvPath(path: string): boolean {
  const ext = extension(path);
  return ext === "csv" || ext === "tsv";
}

/// A 3D model's animation clip, as its picker names it: by its own
/// name, or its place.
export const clipName = (name: string, i: number) => name.trim() || `Clip ${i + 1}`;

/// `m:ss.t` for a time in seconds, as a clip's scrub bar shows it.
export function clipTime(seconds: number) {
  const t = Math.max(0, Math.floor(seconds * 10 + 1e-6));
  return `${Math.floor(t / 600)}:${String(Math.floor(t / 10) % 60).padStart(2, "0")}.${t % 10}`;
}

/// The extensions the pane opens, for the pattern that finds paths.
export const MEDIA_EXTENSIONS = Object.keys(KINDS);

/// A file's extension, lower case, or "".
export function extension(path: string) {
  const name = path.slice(path.lastIndexOf("/") + 1);
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
}

/// What the pane shows `path` as, or null for a file it does not open.
export function mediaKind(path: string): MediaKind | null {
  return KINDS[extension(path)] ?? null;
}

/// A file a reply points at, and the line it names.
export interface FileRef {
  path: string;
  line: number | null;
}

/// The file a link in a reply points at, or null for a web address or a
/// place in the page, with its `#L12` or `:12` line.
export function linkedPath(href: string): FileRef | null {
  // `main.rs:12` is a file and its line, not a web address.
  if (!href || href.startsWith("#") || /^[a-z][a-z0-9+.-]*:(?!\d+(?::\d+)?$)/i.test(href)) return null;
  const at = /(?:#L(\d+)(?:-L?\d+)?|:(\d+)(?::\d+)?)$/.exec(href);
  const line = at ? Number(at[1] ?? at[2]) : null;
  const path = href.replace(/[?#].*$/, "").replace(/:\d+(:\d+)?$/, "");

  try {
    return { path: decodeURI(path), line };
  } catch {
    return { path, line };
  }
}

import { base } from "../../ui/format.ts";

/// The last part of a path.
export function baseName(path: string) {
  return base(path) || path;
}

/// `path` as the node reads it: absolute, or `~/` for its home. A relative
/// path is the session folder's `cwd`; `.` and `..` are taken out.
export function resolvePath(cwd: string, path: string) {
  if (path === "~" || path.startsWith("~/")) return normalize(path);
  return normalize(path.startsWith("/") ? path : `${cwd.replace(/\/+$/, "")}/${path}`);
}

function normalize(path: string) {
  const home = path.startsWith("~");
  const parts: string[] = [];

  for (const part of path.split("/").slice(home ? 1 : 0)) {
    if (!part || part === ".") continue;
    if (part === "..") parts.pop();
    else parts.push(part);
  }

  return (home ? "~/" : "/") + parts.join("/");
}

// ----- Where the pane sits -----

/// The ids of the pane's fixed tabs.
export const SUBS = "subagents";
export const FILES = "files";
export const CHANGES = "changes";
export const ARTS = "artifacts";
export const RUNNING = "running";
export const DEVICE = "device";

export type Dock = "right" | "rightBottom" | "bottom";

export const DOCKS: readonly Dock[] = ["right", "rightBottom", "bottom"];

export const isRightDock = (d: Dock): d is "right" | "rightBottom" => d === "right" || d === "rightBottom";

/// The pane's place in one window.
export interface PaneLayout {
  dock: Dock;
  /// Whether `dock` was chosen explicitly for this session rather than following the default.
  customDock?: boolean;
  right: number | null;
  rightBottom: number | null;
  bottom: number | null;
  /// The docks folded to a strip.
  hidden: Record<Dock, boolean>;
  /// The dock each tab was dragged to, by the tab's id, oldest first.
  tabs: Record<string, Dock>;
  /// Explicit tab strip ordering, kept for tabs that persist across sessions.
  order: string[];
}

export const DEFAULT_LAYOUT: PaneLayout = {
  dock: "right",
  right: null,
  rightBottom: null,
  bottom: null,
  hidden: { right: true, rightBottom: false, bottom: false },
  tabs: {},
  order: [],
};

/// The most tabs whose dock is kept: the newest moves.
export const KEPT_TABS = 40;

/// The narrowest a right pane and the conversation beside it get.
const RIGHT_MIN = 280;
const CONV_MIN_WIDTH = 360;
/// The lowest a bottom pane and the conversation above it get.
const BOTTOM_MIN = 150;
const CONV_MIN_HEIGHT = 200;
/// The lowest each half of a vertically split right column gets.
const RIGHT_SPLIT_MIN = 140;
/// The conversation's least width beside a right pane before that pane folds to its strip.
const CONV_BESIDE_MIN = 600;
/// Narrower than this, the right pane folds to its strip and opens over the conversation.
export const SIDE_BY_SIDE_MIN = RIGHT_MIN + CONV_BESIDE_MIN + 60;

export const isDock = (x: unknown): x is Dock => x === "right" || x === "rightBottom" || x === "bottom";

/// Whether a tab's dock is worth keeping: not a picture's, whose id is
/// its data URL and which is not there next time.
export const keepable = (id: string) => !id.startsWith("data:") && id.length <= 1024;

/// A stored layout, read back; anything that does not read is the default.
/// One from before tabs had docks folds all docks or none.
export function readLayout(raw: string | null, defaultDock: "right" | "bottom" = "right"): PaneLayout {
  let v: unknown;
  try { v = raw ? JSON.parse(raw) : null; } catch { v = null; }
  if (!v || typeof v !== "object" || Array.isArray(v)) return { ...copyLayout(DEFAULT_LAYOUT), dock: defaultDock };
  const o = v as Record<string, unknown>;
  const size = (x: unknown) => typeof x === "number" && Number.isFinite(x) && x > 0 ? Math.round(x) : null;
  const folded = o.hidden && typeof o.hidden === "object" ? o.hidden as Record<string, unknown> : null;
  const tabs: Record<string, Dock> = {};

  if (o.tabs && typeof o.tabs === "object" && !Array.isArray(o.tabs)) {
    for (const [id, d] of Object.entries(o.tabs).slice(-KEPT_TABS)) if (isDock(d) && keepable(id)) tabs[id] = d;
  }

  const order: string[] = [];
  if (Array.isArray(o.order)) {
    for (const item of o.order) {
      if (typeof item === "string" && keepable(item) && !order.includes(item)) order.push(item);
    }
  }

  const customDock = typeof o.customDock === "boolean" ? o.customDock : undefined;
  const dock: Dock = customDock === true
    ? (o.dock === "bottom" ? "bottom" : "right")
    : customDock === false
      ? defaultDock
      : (o.dock === "bottom" ? "bottom" : defaultDock);

  return {
    dock,
    ...(customDock !== undefined ? { customDock } : {}),
    right: size(o.right),
    rightBottom: size(o.rightBottom),
    bottom: size(o.bottom),
    hidden: folded
      ? { right: folded.right === true, rightBottom: folded.rightBottom === true, bottom: folded.bottom === true }
      : typeof o.hidden === "boolean" ? { right: o.hidden, rightBottom: o.hidden, bottom: o.hidden } : { ...DEFAULT_LAYOUT.hidden },
    tabs,
    order: order.slice(-KEPT_TABS),
  };
}

function copyLayout(l: PaneLayout): PaneLayout {
  return { ...l, hidden: { ...l.hidden }, tabs: { ...l.tabs }, order: [...l.order] };
}

/// `l` moved to follow default dock `to`, clearing tab placements that contradict it.
export function withDefaultDock(l: PaneLayout, to: "right" | "bottom"): PaneLayout {
  const out = copyLayout(l);
  out.dock = to;
  out.customDock = false;
  out.tabs = to === "bottom"
    ? {}
    : Object.fromEntries(Object.entries(out.tabs).filter(([, dock]) => dock === "rightBottom"));
  return out;
}

/// `l` with dock `d` folded or shown.
export function withFolded(l: PaneLayout, d: Dock, folded: boolean): PaneLayout {
  return { ...l, hidden: { ...l.hidden, [d]: folded } };
}

/// `l` with each dock's folded state taken from `windowLayout`.
export function withWindowFold(l: PaneLayout, windowLayout: PaneLayout): PaneLayout {
  return { ...l, hidden: { ...windowLayout.hidden } };
}

/// The dock tab `id` sits in, before the window's width has a say.
export function tabDock(l: PaneLayout, id: string): Dock {
  return l.tabs[id] ?? l.dock;
}

/// `l` with tab `id` moved to dock `to`, which unfolds. Only the newest
/// moves are kept, and none of a tab that is not there next time.
export function moveTab(l: PaneLayout, id: string, to: Dock): PaneLayout {
  const out = copyLayout(l);
  delete out.tabs[id];
  if (keepable(id)) out.tabs[id] = to;
  out.hidden[to] = false;
  if (to === "rightBottom") out.hidden.right = false;
  if (out.order.includes(id)) out.order = [...out.order.filter(x => x !== id), ...(keepable(id) ? [id] : [])].slice(-KEPT_TABS);
  out.tabs = Object.fromEntries(Object.entries(out.tabs).slice(-KEPT_TABS));
  return out;
}

/// Inserts `id` into `dockTabs` at `index` (before removing `id` when already in `dockTabs`).
export function reorderTabIds(dockTabs: readonly string[], id: string, index: number): string[] {
  const next = [...dockTabs];
  const old = next.indexOf(id);
  let target = index;
  if (old >= 0) {
    next.splice(old, 1);
    if (old < target) target--;
  }
  target = Math.max(0, Math.min(next.length, target));
  next.splice(target, 0, id);
  return next;
}

/// `l` with `ordered` recorded as the strip order of a dock's tabs.
export function withTabOrder(l: PaneLayout, ordered: readonly string[]): PaneLayout {
  const out = copyLayout(l);
  const kept = ordered.filter(keepable);
  const set = new Set(kept);
  out.order = [...out.order.filter(id => !set.has(id)), ...kept].slice(-KEPT_TABS);
  return out;
}

function applyTabOrder(ids: string[], order: readonly string[]): string[] {
  if (ids.length < 2 || !order.length) return ids;
  const rank = new Map(order.map((id, i) => [id, i]));
  const base = order.length;
  return ids
    .map((id, idx) => ({ id, key: rank.get(id) ?? base + idx }))
    .sort((a, b) => a.key - b.key)
    .map(entry => entry.id);
}

/// The tabs `ids` split between the docks in a shell `width` wide: where each
/// sits, or all at the bottom when a right dock does not fit. When `right` has
/// no tabs, `rightBottom` promotes into `right` so the right column never
/// renders a lone bottom half.
export function splitTabs(
  l: PaneLayout,
  ids: readonly string[],
  width: number,
  moved: ReadonlyMap<string, Dock> = new Map(),
  liveOrder: readonly string[] = [],
): Record<Dock, string[]> {
  const out: Record<Dock, string[]> = { right: [], rightBottom: [], bottom: [] };
  for (const id of ids) out[effectiveDock(moved.get(id) ?? tabDock(l, id), width)].push(id);
  const ord = liveOrder.length ? liveOrder : l.order;
  if (ord.length) for (const d of DOCKS) out[d] = applyTabOrder(out[d], ord);
  if (out.right.length === 0 && out.rightBottom.length > 0) {
    out.right = out.rightBottom;
    out.rightBottom = [];
  }
  return out;
}

/// A box on screen.
export interface Box {
  left: number;
  top: number;
  width: number;
  height: number;
}

/// The band along an edge that takes a dragged tab: a fifth of the
/// session, and at least this.
export const DROP_BAND = 64;

/// The dock the pane takes in a shell `width` wide: right docks stay on the right when a right pane
/// fits at all, beside the conversation or over it. A phone lays out at width 0, all at the bottom.
function effectiveDock(dock: Dock, width: number): Dock {
  return isRightDock(dock) && width >= RIGHT_MIN ? dock : "bottom";
}

/// The size the pane takes along `total` (the shell's width for `right`, the right
/// column's height for `rightBottom`, or `agmain`'s height for `bottom`): the one kept,
/// or the default, held between the pane's least and what leaves its neighbour room.
export function paneSize(dock: Dock, kept: number | null, total: number) {
  const min = dock === "right" ? RIGHT_MIN : dock === "rightBottom" ? RIGHT_SPLIT_MIN : BOTTOM_MIN;
  const reserve = dock === "right" ? CONV_MIN_WIDTH : dock === "rightBottom" ? RIGHT_SPLIT_MIN : CONV_MIN_HEIGHT;
  // Keep the right column steady when switching between Files and its other tabs.
  const initial = dock === "right" ? 340 : total * (dock === "rightBottom" ? 0.48 : 0.4);
  const room = total - reserve;
  const wanted = kept ?? initial;
  return Math.round(Math.max(min, Math.min(wanted, Math.max(min, room))));
}

// ----- Zoom and pan of a picture -----

/// How a picture shows: at `scale` of its own size, moved by `x`, `y`
/// from the top left of its box. `fit` keeps it fitted as the box resizes.
export interface ImageView {
  scale: number;
  x: number;
  y: number;
  fit: boolean;
}

const ZOOM_MIN = 0.05;
export const ZOOM_MAX = 16;

/// The view that fits a `w` by `h` picture in a `bw` by `bh` box, centred,
/// never larger than its own size.
export function fitView(w: number, h: number, bw: number, bh: number): ImageView {
  const scale = w > 0 && h > 0 ? Math.min(1, bw / w, bh / h) : 1;
  return { scale, x: (bw - w * scale) / 2, y: (bh - h * scale) / 2, fit: true };
}

/// The picture at its own size, centred when it is smaller than the box,
/// else from its top left.
export function actualView(w: number, h: number, bw: number, bh: number): ImageView {
  return { scale: 1, x: w < bw ? (bw - w) / 2 : 0, y: h < bh ? (bh - h) / 2 : 0, fit: false };
}

/// `v` zoomed by `factor` about the point `px`, `py` of the box, so the
/// spot under the pointer stays there.
export function zoomAt(v: ImageView, factor: number, px: number, py: number): ImageView {
  const scale = Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, v.scale * factor));
  const k = scale / v.scale;
  return { scale, x: px - (px - v.x) * k, y: py - (py - v.y) * k, fit: false };
}

/// The fingers on a picture, by pointer id, at their last positions.
export type Touches = Map<number, { x: number; y: number }>;

/// A move of one of two fingers: how far they spread (`factor`) about their
/// midpoint and how far that midpoint moved. Null with fewer or more fingers.
export function pinchStep(touches: Touches, id: number, x: number, y: number) {
  const before = [...touches.values()];
  if (!touches.has(id)) return null;
  touches.set(id, { x, y });
  if (before.length !== 2) return null;

  const after = [...touches.values()];
  const gap = (p: { x: number; y: number }[]) => Math.hypot(p[0].x - p[1].x, p[0].y - p[1].y);
  const mid = (p: { x: number; y: number }[]) => ({ x: (p[0].x + p[1].x) / 2, y: (p[0].y + p[1].y) / 2 });
  const from = mid(before), to = mid(after), start = gap(before);
  return { factor: start > 0 ? gap(after) / start : 1, x: to.x, y: to.y, dx: to.x - from.x, dy: to.y - from.y };
}

/// ⇧esc, which zooms a side pane over its conversation and back.
export const isZoomKey = (e: KeyboardEvent) => e.key === "Escape" && e.shiftKey && !e.metaKey && !e.ctrlKey && !e.altKey;

/// Esc typed in a pane terminal: it returns to the conversation's input, unless
/// a program owns the screen (vim, less, htop run on the alternate buffer), which
/// gets the key. ⇧esc is the zoom's, and keys with ⌘, ⌃ or ⌥ are the shell's.
export function leavesTerminal(e: Pick<KeyboardEvent, "key" | "shiftKey" | "metaKey" | "ctrlKey" | "altKey" | "isComposing">, buffer: string) {
  return e.key === "Escape" && !e.shiftKey && !e.metaKey && !e.ctrlKey && !e.altKey && !e.isComposing && buffer !== "alternate";
}

/// ⌘W: closes the focused pane's tab, else the window.
export function isCloseKey(e: Pick<KeyboardEvent, "key" | "metaKey" | "shiftKey"> & { ctrlKey?: boolean }) {
  return commandKey(e) && !e.shiftKey && e.key.toLowerCase() === "w";
}

/// Runs `toggle` on ⇧esc while `allowed`, ahead of every other Esc handler
/// (the capture phase), and keeps the key from them. Held keys do not repeat it.
export function onZoomKey(allowed: () => boolean, toggle: () => void) {
  window.addEventListener("keydown", e => {
    if (!isZoomKey(e) || !allowed()) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    if (!e.repeat) toggle();
  }, true);
}

type FrameKey = Required<Pick<KeyboardEventInit, "key" | "shiftKey" | "metaKey" | "ctrlKey" | "repeat">>;

/// Accept only the zoom and tab shortcuts forwarded by a focused HTML preview.
export function frameKey(data: unknown): FrameKey | null {
  if (typeof data !== "object" || data === null || !("beep" in data && "key" in data && "shiftKey" in data && "metaKey" in data && "ctrlKey" in data && "repeat" in data)) return null;
  const { beep, key, shiftKey, metaKey, ctrlKey, repeat } = data;
  if (beep !== "key" || typeof key !== "string" || typeof shiftKey !== "boolean" || typeof metaKey !== "boolean" || typeof ctrlKey !== "boolean" || typeof repeat !== "boolean") return null;
  const init = { key, shiftKey, metaKey, ctrlKey, repeat };
  const zoom = key === "Escape" && shiftKey && !metaKey && !ctrlKey;
  const command = commandKey(init) && !shiftKey && /^[1-9w]$/i.test(key);
  return zoom || command ? init : null;
}
