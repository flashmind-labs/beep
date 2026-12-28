import { conversationKey } from "./conversation-state.ts";
import type { AgentModes, AgentPage, AgentTask, OpenAgent } from "./agents-state.ts";
import { BACKGROUND_FOLLOWS } from "./agentfeed-state.ts";
import { foldStart, joinRuns, type Run } from "./older-state.ts";

/// A task that has not ended.
export const runs = (t: AgentTask) => t.state === "running" || t.state === "paused";

const NO_TASKS: AgentTask[] = [];

export interface TranscriptCursor {
  start: number;
  next: number;
  fingerprint: string;
  prefix_next?: number;
  prefix_fingerprint?: string;
}

export interface TranscriptUpdate<T extends Run> {
  kind: "snapshot" | "delta";
  page: T;
  cursor: TranscriptCursor;
  resumed: boolean;
}

interface Cached<T extends Run> {
  page: T;
  cursor: TranscriptCursor;
}

export interface TranscriptEviction<T> {
  /// Keys shown beside the pinned session, never evicted.
  held?: (key: string) => boolean;
  /// Keys still followed off screen, evicted only once unfollowed ones are gone.
  followed?: (key: string) => boolean;
  /// Runs when `evict()` drops a page for budget or count.
  evicted?: (key: string, page: T) => void;
}

// Retain current state across navigation and reconnects. No event history is kept.
export class TranscriptCache<T extends Run> {
  private readonly sessions = new Map<string, Cached<T>>();
  private readonly limit: number;
  private readonly characters: number;
  private readonly minWindow: number;
  private readonly entrySizes = new WeakMap<object, number>();
  /// Each held page's size in characters, by key.
  private readonly sizes = new Map<string, number>();
  private readonly listeners = new Set<() => void>();
  /// The newest modes and tasks of each session, by key: kept beside its page, and like it
  /// dropped when the session is evicted or forgotten, not when a gap drops the page.
  private readonly extras = new Map<string, { modes: AgentModes | null; tasks: AgentTask[] }>();

  /// The key of the session on screen, whose page is never evicted: its next update must append to it.
  private pinned: string | null = null;
  private eviction: TranscriptEviction<T> = {};

  pin(key: string | null) { this.pinned = key; }
  onEviction(eviction: TranscriptEviction<T>) { this.eviction = eviction; }

  constructor(limit = 8, characters = 8 * 1024 * 1024, eviction: TranscriptEviction<T> = {}, minWindow = 0) {
    this.limit = limit;
    this.characters = characters;
    this.eviction = eviction;
    this.minWindow = minWindow;
  }

  get(key: string): Cached<T> | undefined {
    const held = this.sessions.get(key);

    if (held) {
      this.sessions.delete(key);
      this.sessions.set(key, held);
    }

    return held;
  }

  /// `listener` runs after any held page changes; for `useSyncExternalStore`.
  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => { this.listeners.delete(listener); };
  };

  private changed() { for (const listener of [...this.listeners]) listener(); }

  /// What is held for `key`, without making it the most recent.
  peek(key: string): Cached<T> | undefined { return this.sessions.get(key); }

  /// Holds a page kept from an earlier run, unless a newer one is held already.
  seed(key: string, kept: Cached<T>) {
    if (this.sessions.has(key)) return;
    this.sessions.set(key, kept);
    this.evict();
    this.changed();
  }

  /// Replaces the page held for `key` with what `change` makes of it, in the same place in the order,
  /// and tells the listeners; nothing when none is held.
  amend(key: string, change: (page: T) => T) {
    const held = this.sessions.get(key);
    if (!held) return;
    this.sessions.set(key, { ...held, page: change(held.page) });
    // Counted again: the change may bring whole bodies.
    this.sizes.delete(key);
    this.evict();
    this.changed();
  }

  /// Drops the page held for `key`, as after a gap; its modes and tasks stay for the next update.
  private drop(key: string) {
    this.sessions.delete(key);
    this.sizes.delete(key);
    this.changed();
  }

  delete(key: string) {
    this.extras.delete(key);
    this.drop(key);
  }

  modes(key: string) { return this.extras.get(key)?.modes ?? null; }
  tasks(key: string) { return this.extras.get(key)?.tasks ?? NO_TASKS; }

  setModes(key: string, modes: AgentModes | null) {
    this.extras.set(key, { modes, tasks: this.tasks(key) });
    this.changed();
  }

  setTasks(key: string, tasks: AgentTask[]) {
    this.extras.set(key, { modes: this.modes(key), tasks });
    this.changed();
  }

  /// Forgets the modes and tasks of `key`, which is no longer followed and would go stale.
  clearExtras(key: string) {
    if (this.extras.delete(key)) this.changed();
  }

  receive(key: string, update: TranscriptUpdate<T> & { modes?: AgentModes | null; tasks?: AgentTask[] }): T | null {
    const held = this.sessions.get(key);
    const { cursor } = update;
    const append = update.kind === "delta" || update.resumed;

    if (!Number.isSafeInteger(cursor.start) || !Number.isSafeInteger(cursor.next)
      || !Number.isSafeInteger(update.page.earlier) || update.page.earlier < 0
      || cursor.start < 0 || cursor.next < cursor.start
      || update.page.earlier + update.page.entries.length !== cursor.next
      || (append && (!held || update.page.earlier < held.page.earlier
        || update.page.earlier > held.cursor.next))) {
      this.drop(key);
      return null;
    }

    let page = append ? joinRuns(held!.page, update.page) : update.page;

    if (cursor.start < page.earlier || cursor.start > cursor.next) {
      this.drop(key);
      return null;
    }

    const from = Math.max(page.earlier, Math.min(cursor.start, cursor.next - this.minWindow));
    const retainStart = page.earlier + foldStart(page.entries, from - page.earlier);
    page = { ...page, earlier: retainStart, entries: page.entries.slice(retainStart - page.earlier) };
    const size = this.pageSize(key, append ? held ?? null : null, update.page.earlier, page);
    this.sessions.delete(key);
    this.sessions.set(key, { page, cursor });
    this.sizes.set(key, size);
    if (update.modes !== undefined && update.tasks) this.extras.set(key, { modes: update.modes, tasks: update.tasks });

    this.evict();
    this.changed();

    return page;
  }

  /// Drops every cached page except the pinned or held ones, such as when a
  /// window hides on another Space; disk-backed `kept_transcripts` reloads them
  /// when the window returns.
  trimToPinned() {
    const keep = (key: string) => key === this.pinned || !!this.eviction.held?.(key);
    let dropped = false;

    for (const [key, held] of [...this.sessions]) {
      if (keep(key)) continue;
      this.sessions.delete(key);
      this.sizes.delete(key);
      this.extras.delete(key);
      this.eviction.evicted?.(key, held.page);
      dropped = true;
    }

    if (dropped) this.changed();
  }

  /// Drops the oldest pages past the limits: unfollowed ones first, never the
  /// session on screen or one held beside it.
  private evict() {
    const keep = (key: string) => key === this.pinned || !!this.eviction.held?.(key);

    while (this.sessions.size > this.limit || this.size() > this.characters) {
      const keys = [...this.sessions.keys()];
      const oldest = keys.find(key => !keep(key) && !this.eviction.followed?.(key))
        ?? keys.find(key => !keep(key));
      // Retained windows on screen are bounded by the node even past the shared budget.
      if (oldest === undefined || this.sessions.size === 1) break;
      const page = this.sessions.get(oldest)?.page;
      this.delete(oldest);
      if (page) this.eviction.evicted?.(oldest, page);
    }
  }

  private size() {
    let characters = 0;

    for (const [key, held] of this.sessions) {
      let size = this.sizes.get(key);
      if (size === undefined) this.sizes.set(key, size = this.entriesSize(held.page.entries));
      characters += size;
    }

    return characters;
  }

  /// The size of `page`, which took the entries of `held` before `from` and
  /// the update's from there: only the entries it took or dropped are counted.
  private pageSize(key: string, held: Cached<T> | null, from: number, page: T) {
    const before = this.sizes.get(key), h = held?.page;
    if (!h || before === undefined || page.earlier < h.earlier || page.earlier > from) return this.entriesSize(page.entries);
    return before - this.entriesSize(h.entries.slice(0, page.earlier - h.earlier)) - this.entriesSize(h.entries.slice(from - h.earlier))
      + this.entriesSize(page.entries.slice(from - page.earlier));
  }

  private entriesSize(entries: readonly T["entries"][number][]) {
    let characters = 0;

    for (const entry of entries) {
      let size = this.entrySizes.get(entry);

      if (size === undefined) {
        // Include tool payloads while reusing measured immutable prefix entries.
        const plain = JSON.stringify({ kind: entry.kind, text: entry.text }).length;
        size = entry.text.length + Math.max(0, JSON.stringify(entry).length - plain);
        this.entrySizes.set(entry, size);
      }

      characters += size;
    }

    return characters;
  }
}

export const transcriptKey = (session: OpenAgent) =>
  conversationKey({ machine_id: session.machine_id, agent: session.agent, id: session.session });

export const TRANSCRIPT_CACHE_CHARS = 4 * 1024 * 1024;
export const TRANSCRIPT_MIN_WINDOW = 1000;

// Room for the open session, those followed off screen and a couple recent.
export const transcripts = new TranscriptCache<AgentPage>(BACKGROUND_FOLLOWS + 2, TRANSCRIPT_CACHE_CHARS, {}, TRANSCRIPT_MIN_WINDOW);
