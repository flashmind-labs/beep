// What the user opened of a row that came without its body: the reads of it, those that failed,
// and the running calls shown open. The entries themselves join the page and the cache.
import { AG, AGENT_READ_WAIT_MS, type AgentEntry, type AgentPage, type Fold, type OpenAgent, where } from "./agents-state.ts";
import { changePage } from "./open-page.ts";
import { shortenFolds } from "./older-state.ts";
import { viewError } from "./reconnect-state.ts";
import { transcriptKey, transcripts } from "./transcript-cache-state.ts";
import { invoke } from "../../ui/tauri.ts";
import { signal } from "../../ui/signal.ts";

export type Loading = { kind: "loading" } | { kind: "failed"; text: string };

/// A row that can be opened, as `agent_open` is told the window shows it.
export type OpenedRow = { kind: "fold"; fold: Fold } | { kind: "call"; call: number };

/// The answer to `agent_open`: one entry a position from `at`.
interface OpenedPage { at: number; entries: AgentEntry[] }

export const OFFLINE = "This machine is offline.";

/// How many reads run at once.
const AT_ONCE = 4;

interface Load {
  session: OpenAgent;
  at: number;
  row: OpenedRow;
  state: Loading;
  started: boolean;
  /// How often its session was read anew when it was asked.
  read: number;
  /// The row moved, and it goes again once its session is read anew.
  waits: boolean;
  /// Asked for a session shown beside the open one, which leaving that one keeps.
  aside: boolean;
  done: Promise<void>;
  finish: () => void;
}

/// By session and position, in the order they were asked for.
const loads = new Map<string, Load>();
let active = 0;
/// How often the loads of each session changed, by key.
const revisions = new Map<string, number>();
/// The running calls shown open, of one session.
let running: { key: string; ats: Set<number> } = { key: "", ats: new Set() };
/// The id of each follow that runs, by session key, null until it answers; gone once it ends.
const follows = new Map<string, string | null>();
/// Whether the running set is about to be sent.
let telling = false;
/// The rows that moved and had their session read anew, by session and row.
const moved = new Set<string>();
/// The sessions being read anew, with how many entries back the read must reach.
const rereading = new Map<string, number>();
/// How often each session was read anew, by key.
const reads = new Map<string, number>();
/// The most rows a follow can be asked to reach back.
const REACH = 200;

/// A row of session `key` moved: what is held of it goes, and it is read anew.
export const openedStale = signal<string>();
/// How many rows back a follow of session `key` asks for, so it has the row that moved.
export const rereadReach = (key: string) => rereading.get(key) ?? 0;

const slot = (key: string, at: number) => `${key}\n${at}`;
const openKey = () => AG.open ? transcriptKey(AG.open) : "";
/// What session `key` shows now, the open one or one held beside it.
const pageOf = (key: string) => openKey() === key ? AG.page : transcripts.peek(key)?.page ?? null;

/// A session whose rows are read, and the page that shows them.
export interface Source { session: OpenAgent; page: AgentPage }

/// A load of the session `key` changed.
export const openedChanged = signal<string>();
/// Entries came for the session `key`, for who holds a page not yet drawn.
export const openedJoined = signal<{ key: string; join: (page: AgentPage) => AgentPage }>();

export const opening = {
  /// Null: loaded, or not asked for, a row that took its place included.
  get: (at: number, key = openKey()): Loading | null => {
    const load = loads.get(slot(key, at)), page = pageOf(key);
    return load && page && sameRow(load.row, openedRow(page.entries[at - page.earlier])) ? load.state : null;
  },
  /// Grows with every change of the open session, for rows kept from an earlier draw.
  revision: (key = openKey()) => revisions.get(key) ?? 0,
  /// How often session `key` was read anew, as rows of it moved.
  anew: (key = openKey()) => reads.get(key) ?? 0,
};

function openedRow(entry: AgentEntry | undefined): OpenedRow | null {
  if (entry?.fold) return { kind: "fold", fold: entry.fold };
  return entry?.kind === "tool" && entry.tool?.omitted ? { kind: "call", call: entry.tool.call } : null;
}

function sameRow(a: OpenedRow, b: OpenedRow | null) {
  if (a.kind === "call") return b?.kind === "call" && a.call === b.call;
  if (b?.kind !== "fold" || a.fold.kind !== b.fold.kind || a.fold.first !== b.fold.first) return false;
  // A fold with no call has no hash of its own, so all it says is compared.
  return a.fold.first !== 0 || JSON.stringify(a.fold) === JSON.stringify(b.fold);
}

/// `page` with what opening `row` at `at` gave, when it still shows that row.
function joinOpened(page: AgentPage, at: number, entries: AgentEntry[], row: OpenedRow): AgentPage {
  const i = at - page.earlier, now = openedRow(page.entries[i]);
  if (!now || !sameRow(row, now)) return page;
  // A fold may have been cut short since it was asked for.
  const len = now.kind === "fold" ? now.fold.len : 1;
  if (entries.length < len) return page;

  return { ...page, entries: [...page.entries.slice(0, i), ...shortenFolds(entries, len), ...page.entries.slice(i + len)] };
}

const rowId = (key: string, row: OpenedRow) =>
  `${key}\n${JSON.stringify(row.kind === "call" ? row.call : [row.fold.kind, row.fold.first || row.fold])}`;

/// The rows of `page` from `at` on, as the node counts those a follow opens with: a message is a
/// row for each 100 characters of each of its lines.
function rowsFrom(page: AgentPage, at: number) {
  return page.entries.slice(at - page.earlier).reduce((rows, en) => {
    if (en.kind === "folded") return rows + (en.fold ? 1 : 0);
    if (en.kind !== "user" && en.kind !== "agent" && en.kind !== "question") return rows + 1;
    return rows + en.text.split("\n").reduce((n, line) => n + Math.max(1, Math.ceil(line.length / 100)), 0);
  }, 0);
}

/// What names an entry wherever it is: a call's hash, a fold's first call, or a message's words.
function named(en: AgentEntry) {
  if (en.fold) return en.fold.first ? `fold ${en.fold.kind} ${en.fold.first}` : null;
  if (en.kind === "tool") return en.tool?.call ? `call ${en.tool.call}` : null;
  return en.text ? `${en.kind} ${en.text}` : null;
}

/// Where a place of `old` is on `next`: as far as the nearest entry both name moved.
export function movedPlaces(old: AgentPage, next: AgentPage) {
  const now = new Map<string, number[]>();
  next.entries.forEach((en, i) => {
    const name = named(en);
    if (name) now.set(name, [...now.get(name) ?? [], next.earlier + i]);
  });
  const moves = old.entries.flatMap((en, i) => {
    const name = named(en), at = old.earlier + i;
    const places = name ? now.get(name) : undefined;
    return places ? [{ at, by: places.reduce((a, b) => Math.abs(b - at) < Math.abs(a - at) ? b : a) - at }] : [];
  });

  return (at: number) => at + (moves.length ? moves.reduce((a, b) => Math.abs(b.at - at) < Math.abs(a.at - at) ? b : a).by : 0);
}

/// Whether the row of `load`, which moved, waits for its session to be read anew. A row has that
/// once, and none when it is further back than a read reaches. One read with another's, or asked
/// before the page came, goes with that read.
function readsAnew(key: string, load: Load) {
  const id = rowId(key, load.row);

  if (!rereading.has(key) && load.read === (reads.get(key) ?? 0)) {
    const page = pageOf(key), reach = page ? rowsFrom(page, load.at) : 0;
    if (moved.has(id) || reach > REACH) return false;
    rereading.set(key, reach);
    openedStale.notify(key);
  }

  moved.add(id);
  load.waits = true;
  return true;
}

/// Puts the loads of session `key` in `list` where their rows are now, the nearest when there are
/// two. One whose row is gone ends, and is asked again if a row shows.
function moveLoads(key: string, list: [string, Load][]) {
  const page = pageOf(key);
  // All leave first: one row may move to where another was.
  for (const [id] of list) loads.delete(id);

  for (const [, load] of list) {
    let at: number | null = null;

    page?.entries.forEach((entry, i) => {
      const here = page.earlier + i;
      if (sameRow(load.row, openedRow(entry)) && (at === null || Math.abs(here - load.at) < Math.abs(at - load.at))) at = here;
    });

    if (at === null || loads.has(slot(key, at))) {
      load.finish();
      continue;
    }

    Object.assign(load, { at, started: false, waits: false });
    loads.set(slot(key, at), load);
  }
}

/// The page of session `key` came. One read anew answers the rows that waited for it: true then.
export function pageRead(key: string) {
  if (!rereading.delete(key)) return false;
  reads.set(key, (reads.get(key) ?? 0) + 1);
  moveLoads(key, [...loads].filter(([, load]) => transcriptKey(load.session) === key && load.state.kind === "loading" && (load.waits || !load.started)));
  pump();

  return true;
}

/// The page could not be read anew: the rows that waited for it say so.
export function pageNotRead(key: string) {
  if (!rereading.delete(key)) return;

  for (const load of loads.values()) {
    if (!load.waits || transcriptKey(load.session) !== key) continue;
    moved.delete(rowId(key, load.row));
    Object.assign(load, { waits: false, state: { kind: "failed", text: OFFLINE } });
    load.finish();
  }

  changed(key);
}

function changed(key: string) {
  revisions.set(key, (revisions.get(key) ?? 0) + 1);
  openedChanged.notify(key);
}

/// Reads what the row at `at` stands for, of the open session or of `source`.
/// One that failed is asked again.
export function openAt(at: number, source?: Source): Promise<void> {
  const session = source?.session ?? AG.open, page = source?.page ?? AG.page;
  const row = page ? openedRow(page.entries[at - page.earlier]) : null;
  if (!session || !row) return Promise.resolve();

  const key = transcriptKey(session), id = slot(key, at), held = loads.get(id);
  if (held?.state.kind === "loading") return held.done;

  let finish = () => {};
  const done = new Promise<void>(resolve => { finish = resolve; });
  loads.set(id, { session, at, row, state: { kind: "loading" }, started: false, read: 0, waits: false, aside: key !== openKey(), done, finish });
  // Only a retry has something on screen to replace: a first read is asked while the log draws.
  if (held && sameRow(held.row, row)) changed(key);
  pump();

  return done;
}

/// Drops the reads of `ats` that have not begun.
export function cancelOpen(ats: readonly number[]) {
  const key = openKey();

  for (const at of ats) {
    const id = slot(key, at), load = loads.get(id);
    if (!load || load.started) continue;
    loads.delete(id);
    load.finish();
  }
}

function pump() {
  for (const [id, load] of loads) {
    if (active >= AT_ONCE) return;
    if (!load.started && load.state.kind === "loading") void run(id, load);
  }
}

async function run(id: string, load: Load) {
  load.started = true;
  active++;
  const { session, at, row } = load, key = transcriptKey(session);
  load.read = reads.get(key) ?? 0;

  try {
    const got = await invoke<OpenedPage>("agent_open", { ...where(session), at, row }, AGENT_READ_WAIT_MS);
    const join = (page: AgentPage) => joinOpened(page, at, got.entries, row);
    transcripts.amend(key, join);
    if (openKey() === key) changePage(join);
    openedJoined.notify({ key, join });

    // An answer that leaves the row as it was is not asked for again by itself.
    const page = pageOf(key);
    if (page && sameRow(row, openedRow(page.entries[at - page.earlier]))) load.state = { kind: "failed", text: "Could not load the output." };
    else loads.delete(id);
  } catch (e) {
    const { kind } = viewError(e);
    // A session left meanwhile asks afresh when its row is opened again.
    const left = !load.aside && openKey() !== key;
    if (left) loads.delete(id);

    // A session beside the open one has no page of this window's to read anew.
    if (kind !== "moved" || left || load.aside || !readsAnew(key, load)) {
      load.state = { kind: "failed", text: kind === "lost" ? OFFLINE : kind === "moved" ? "Output not found." : "Could not load the output." };
    } else if (!rereading.has(key)) {
      moveLoads(key, [[id, load]]);
    }
  } finally {
    active--;
    // One that goes again is not done.
    if (!load.waits && load.started) load.finish();
    changed(key);
    pump();
  }
}

function sendRunning() {
  const id = follows.get(running.key);
  if (id) void invoke("agent_open_running", { id, at: [...running.ats] }).catch(e => console.warn("running calls:", e));
}

/// The running calls of the open session whose bodies its follow carries, in place of those before.
/// Changes made together are sent once.
export function openRunning(ats: number[]) {
  running = { key: openKey(), ats: new Set(ats) };
  if (telling) return;
  telling = true;
  queueMicrotask(() => { telling = false; sendRunning(); });
}

/// The call at `at` runs and shows open, or no longer does.
export function watchRunning(at: number, on: boolean) {
  const ats = running.key === openKey() ? running.ats : new Set<number>();
  if (ats.has(at) === on) return;
  openRunning(on ? [...ats, at] : [...ats].filter(held => held !== at));
}

/// Whether a follow runs for the open session, or is opening: a polled one has none.
export const followsOpen = () => follows.has(openKey());

/// A follow of session `key` opens.
export function followOpening(key: string) {
  follows.set(key, null);
}

/// The follow of session `key` answered as `id`: a new one is told the set.
export function followedAs(key: string, id: string) {
  if (follows.get(key) === id) return;
  follows.set(key, id);
  if (running.key === key && running.ats.size) sendRunning();
}

export function followEnded(key: string) {
  follows.delete(key);
}

/// The open session is left, and its rows come back closed.
export function leaveOpened() {
  // Sent at once: the next session's rows may take the set before a later send.
  if (running.ats.size) {
    running = { key: running.key, ats: new Set() };
    sendRunning();
  }

  moved.clear();
  rereading.clear();

  for (const [id, load] of loads) {
    if (load.aside || load.started && !load.waits && load.state.kind === "loading") continue;
    loads.delete(id);
    load.finish();
  }
}
