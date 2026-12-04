// What a project's page last read, section by section, so an opened project
// draws at once from it and then reads again quietly.

/// A project page section the cache keeps: where the project lives, its agent
/// sessions, its pull requests and issues, its workflow runs, its terminals,
/// its file sync, its checkouts' git branches and its team.
export type PageSection = "where" | "sessions" | "threads" | "runs" | "terminals" | "filesync" | "gitsync" | "team" | "timeline";

const SECTIONS: readonly PageSection[] = ["where", "sessions", "threads", "runs", "terminals", "filesync", "gitsync", "team", "timeline"];

/// One kept answer: the data, when it was read (null for data held without a read, such as
/// one the app amended or a failure, which is not saved), and when it was last read
/// or used, which decides what goes first once the cache is too big.
interface Slot {
  data: unknown;
  at: number | null;
  used: number;
}

/// The cache as the app saves it.
interface PageCacheFile {
  format: number;
  account: string;
  slots: Record<string, Slot>;
}

/// Raised whenever the saved layout changes.
export const PAGE_CACHE_FORMAT = 1;
/// How often a section reads again from the client, at most, unless the user
/// asks with Refresh.
export const REFRESH_MS = 3 * 60_000;
/// Where the project lives and its sessions come from the machines, not
/// the code host, and change as agents start, so they read sooner.
const MACHINE_REFRESH_MS = 60_000;

/// Opening a project reads what the mesh keeps of its code host (pull
/// requests, issues, runs) again once it is this old, so an issue closed or a
/// run started since shows.
export const SWITCH_MS = 20_000;

/// Data no topic reports changes for is read again on opening once it is
/// this old; data a topic covers waits for its change.
export const UNWATCHED_MS = 5 * 60_000;

/// Whether a change arrived since each id was last read. A topic's events
/// call `changed`; a read calls `read` as it starts, so a change during the
/// read leaves it due. An id not read in this window is due.
export class Changes {
  private seen = 0;
  private reads = new Map<string, number>();

  changed() { this.seen++; }
  read(id: string) { this.reads.set(id, this.seen); }
  dirty(id: string) { return this.reads.get(id) !== this.seen; }
}

/// Each section's `REFRESH_MS` or `MACHINE_REFRESH_MS`.
const REFRESH: Record<PageSection, number> = {
  where: MACHINE_REFRESH_MS,
  sessions: MACHINE_REFRESH_MS,
  threads: REFRESH_MS,
  runs: MACHINE_REFRESH_MS,
  terminals: MACHINE_REFRESH_MS,
  filesync: MACHINE_REFRESH_MS,
  gitsync: MACHINE_REFRESH_MS,
  team: MACHINE_REFRESH_MS,
  timeline: MACHINE_REFRESH_MS,
};
/// Answers kept at most, across every project and section.
const MAX_SLOTS = 150;
/// The saved file's size at most, in characters of JSON.
const MAX_CHARS = 1_000_000;
/// An answer older than this is not shown at all.
const MAX_AGE_MS = 14 * 86_400_000;
/// Data younger than this needs no note on its section.
const QUIET_MS = 60_000;

function slotKey(section: PageSection, id: string) { return `${section}\n${id}`; }

function isSlot(v: unknown): v is Slot & { at: number } {
  if (!v || typeof v !== "object") return false;
  const s = v as Record<string, unknown>;
  return "data" in s && typeof s.at === "number" && typeof s.used === "number";
}

function knownKey(key: string) {
  const at = key.indexOf("\n");
  return at > 0 && (SECTIONS as readonly string[]).includes(key.slice(0, at));
}

/// The slots to keep, most recently used first: at most `maxSlots`, whose
/// JSON together stays within `maxChars`. One alone too big is dropped.
export function evict(slots: readonly [string, Slot][], maxSlots = MAX_SLOTS, maxChars = MAX_CHARS): [string, Slot][] {
  const out: [string, Slot][] = [];
  let chars = 0;

  for (const [key, slot] of [...slots].sort((a, b) => b[1].used - a[1].used)) {
    if (out.length >= maxSlots) break;
    const size = key.length + JSON.stringify(slot).length + 4;
    if (chars + size > maxChars) continue;
    chars += size;
    out.push([key, slot]);
  }

  return out;
}

/// What a section's header says about its data: a spinner while it reads
/// data that is not new, else how old the data is once that matters.
export interface Freshness {
  spin: boolean;
  text: string;
}

/// The header note for data read at `at` (undefined: none yet), `loading` while
/// a read is on its way.
export function freshness(at: number | undefined, loading: boolean, now: number): Freshness {
  const old = at === undefined ? Infinity : now - at;
  if (loading && old >= QUIET_MS) return { spin: true, text: "" };
  if (at === undefined || old < QUIET_MS) return { spin: false, text: "" };
  const min = Math.round(old / 60_000);
  if (min < 60) return { spin: false, text: `updated ${min} min ago` };
  const hours = Math.round(old / 3_600_000);
  if (hours < 24) return { spin: false, text: `updated ${hours} h ago` };
  return { spin: false, text: `updated ${Math.round(old / 86_400_000)} d ago` };
}

/// One section's slice of the cache, as threads.ts and review.ts take it.
export interface SectionStore<T> {
  get(id: string): T | undefined;
  put(id: string, data: T): void;
  drop(id: string): void;
  /// When it was read, undefined for never.
  at(id: string): number | undefined;
  /// Whether it is time to read it again, `every` after the last read
  /// (the section's own time by default).
  due(id: string, every?: number): boolean;
}

export class PageCache {
  private slots = new Map<string, Slot>();
  private changed = false;
  account: string | null;
  private clock: () => number;

  /// `account` is the account the cache belongs to; null keeps it in
  /// memory only. `clock` gives the time, for the tests.
  constructor(account: string | null, clock: () => number = Date.now) {
    this.account = account;
    this.clock = clock;
  }

  /// The cache from a saved `file`, or an empty one when the file is for
  /// another account or format, or does not parse.
  static from(file: unknown, account: string | null, clock: () => number = Date.now): PageCache {
    const cache = new PageCache(account, clock);
    cache.restore(file, account);
    return cache;
  }

  /// Takes `account` and adds what `file` kept for it, keeping anything
  /// read since that is newer. A file for another account adds nothing.
  /// Returns the ids of `section` it took from the file.
  restore(file: unknown, account: string | null, section?: PageSection): string[] {
    this.setAccount(account);
    if (!account || !file || typeof file !== "object") return [];
    const f = file as Partial<PageCacheFile>;
    if (f.format !== PAGE_CACHE_FORMAT || f.account !== account || !f.slots || typeof f.slots !== "object") return [];
    const now = this.clock(), taken: string[] = [];

    for (const [key, slot] of Object.entries(f.slots)) {
      if (!knownKey(key) || !isSlot(slot) || now - slot.at >= MAX_AGE_MS) continue;
      const had = this.slots.get(key);
      if (had && had.at !== null && had.at >= slot.at) continue;
      this.slots.set(key, slot);
      if (section && key.startsWith(slotKey(section, ""))) taken.push(key.slice(section.length + 1));
    }

    return taken;
  }

  /// The data kept for `section` of `id`.
  get<T>(section: PageSection, id: string): T | undefined {
    const slot = this.slots.get(slotKey(section, id));
    if (!slot) return undefined;
    slot.used = this.clock();
    return slot.data as T;
  }

  /// The data kept for `section` of `id`, without counting it as used.
  peek<T>(section: PageSection, id: string): T | undefined {
    return this.slots.get(slotKey(section, id))?.data as T | undefined;
  }

  /// When `section` of `id` was read, undefined for never.
  at(section: PageSection, id: string): number | undefined {
    return this.slots.get(slotKey(section, id))?.at ?? undefined;
  }

  /// Keeps `data` as what `section` of `id` read now.
  put(section: PageSection, id: string, data: unknown) {
    const now = this.clock();
    this.slots.set(slotKey(section, id), { data, at: now, used: now });
    this.changed = true;
  }

  /// Holds `data` for `section` of `id` without counting it as a read: the time of the last
  /// read stays, and data held with none is not saved or called read.
  hold(section: PageSection, id: string, data: unknown) {
    const key = slotKey(section, id), had = this.slots.get(key);
    this.slots.set(key, { data, at: had?.at ?? null, used: this.clock() });
  }

  /// The ids `section` holds data for.
  ids(section: PageSection): string[] {
    return [...this.slots.keys()].filter(key => key.startsWith(`${section}\n`)).map(key => key.slice(section.length + 1));
  }

  /// Forgets `section` of `id`, or of every project.
  drop(section: PageSection, id?: string) {
    for (const key of [...this.slots.keys()]) {
      if (id === undefined ? key.startsWith(`${section}\n`) : key === slotKey(section, id)) this.slots.delete(key);
    }

    this.changed = true;
  }

  /// Whether `section` of `id` is due another read: never read, or read
  /// `every` ago or longer.
  due(section: PageSection, id: string, every = REFRESH[section]): boolean {
    const at = this.at(section, id);
    return at === undefined || this.clock() - at >= every;
  }

  /// Forgets everything, on sign-out or when the account changes.
  clear() {
    this.changed = this.slots.size > 0 || this.changed;
    this.slots.clear();
  }

  /// Moves to `account`. Another account, or none, starts
  /// empty; learning the account of what was read without one keeps it.
  setAccount(account: string | null) {
    if (account === this.account) return;
    if (this.account !== null || account === null) this.clear();
    this.account = account;
  }

  get size() { return this.slots.size; }

  /// True once since the last call when something changed, so the window
  /// saves only then.
  takeChanged(): boolean {
    const was = this.changed;
    this.changed = false;
    return was;
  }

  /// The file to save, within the caps; null without an account. What did not fit is dropped
  /// from memory too, data held without a read included, which the file leaves out.
  toFile(maxSlots = MAX_SLOTS, maxChars = MAX_CHARS): PageCacheFile | null {
    if (!this.account) return null;
    const kept = evict([...this.slots], maxSlots, maxChars);
    if (kept.length < this.slots.size) this.slots = new Map(kept);
    return { format: PAGE_CACHE_FORMAT, account: this.account, slots: Object.fromEntries(kept.filter(([, slot]) => slot.at !== null)) };
  }

  /// `section` as a store of its own.
  section<T>(section: PageSection): SectionStore<T> {
    return {
      get: id => this.get<T>(section, id),
      put: (id, data) => this.put(section, id, data),
      drop: id => this.drop(section, id),
      at: id => this.at(section, id),
      due: (id, every) => this.due(section, id, every),
    };
  }
}

/// Coalescing per-id loader with a push counter so an in-flight read never overwrites a newer push.
export function makeSectionLoader<T>(
  kept: SectionStore<T>,
  step: (id: string, refresh: boolean, current: () => boolean) => Promise<void>,
  opts?: { queueReload?: boolean; after?: (id: string) => void },
) {
  const queueReload = opts?.queueReload ?? true;
  const loads = new Map<string, Promise<void>>();
  const reloadAgain = new Map<string, boolean>();
  const tried = new Map<string, number>();
  const pushes = new Map<string, number>();

  function load(id: string, refresh = false): Promise<void> {
    const pending = loads.get(id);
    if (pending) {
      if (queueReload) reloadAgain.set(id, (reloadAgain.get(id) ?? false) || refresh);
      return pending;
    }
    const read = (async () => {
      let force = refresh;
      while (true) {
        tried.set(id, Date.now());
        const before = pushes.get(id);
        await step(id, force, () => pushes.get(id) === before);
        const next = reloadAgain.get(id);
        if (next === undefined) break;
        reloadAgain.delete(id);
        force = next;
      }
      opts?.after?.(id);
    })().finally(() => loads.delete(id));
    loads.set(id, read);
    return read;
  }

  function ensure(id: string, every = REFRESH_MS): Promise<void> | undefined {
    const last = tried.get(id);
    const due = last === undefined ? kept.due(id, every) : Date.now() - last >= every;
    if (due && !loads.has(id)) return load(id);
  }

  function bumpPush(id: string) {
    pushes.set(id, (pushes.get(id) ?? 0) + 1);
  }

  function forget(id: string, reloadInFlight = false) {
    tried.delete(id);
    bumpPush(id);
    kept.drop(id);
    if (reloadInFlight && loads.has(id)) reloadAgain.set(id, true);
  }

  return { load, ensure, bumpPush, forget, loading: (id: string) => loads.has(id) };
}
