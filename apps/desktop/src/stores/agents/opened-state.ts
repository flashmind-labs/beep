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
};

function openedRow(entry: AgentEntry | undefined): OpenedRow | null {
  if (entry?.fold) return { kind: "fold", fold: entry.fold };
  return entry?.kind === "tool" && entry.tool?.omitted ? { kind: "call", call: entry.tool.call } : null;
}

function sameRow(a: OpenedRow, b: OpenedRow | null) {
  if (a.kind === "call") return b?.kind === "call" && a.call === b.call;
  return b?.kind === "fold" && a.fold.kind === b.fold.kind && a.fold.first === b.fold.first;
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
  loads.set(id, { session, at, row, state: { kind: "loading" }, started: false, aside: key !== openKey(), done, finish });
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
    if (!load.aside && openKey() !== key) loads.delete(id);
    load.state = { kind: "failed", text: kind === "lost" ? OFFLINE : kind === "moved" ? "Output not found." : "Could not load the output." };
  } finally {
    active--;
    load.finish();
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

  for (const [id, load] of loads) {
    if (load.aside || load.started && load.state.kind === "loading") continue;
    loads.delete(id);
    load.finish();
  }
}
