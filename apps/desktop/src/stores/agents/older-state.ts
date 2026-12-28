// A session's log read in pages: the newest entries come with every poll,
// older ones are read in the background. The page held is one run
// of entries from place `earlier`, so every place in it stays the one the
// session numbers it by.

import type { LogEntry } from "../../parts/session/agentturns.ts";

/// A run of the log: its entries, how many came before them, and whether it
/// reached entry 0 of the conversation even if `earlier` is shifted non-zero.
export interface Run {
  entries: LogEntry[];
  earlier: number;
  at_start?: boolean;
}

/// The most entries a node answers one read with.
export const OLDER_PAGE = 200;

/// The shortest an entry is drawn, in pixels: one line of the log.
const ENTRY_MIN_PX = 20;
/// Entries read past a full view, so the first scroll up has rows at once
/// while older ones load.
const VIEW_EXTRA = 20;

/// How many of the newest entries fill a view `height` pixels tall, with
/// a margin: what a session reads when it opens.
export const viewRead = (height: number) =>
  Math.min(OLDER_PAGE, Math.ceil(Math.max(0, height) / ENTRY_MIN_PX) + VIEW_EXTRA);

/// How many of the newest entries a poll asks for: a view's worth when
/// none are held, so a session opens with the view full at once, else `poll`.
export const newestRead = (held: Run | null, poll: number, height: number) => held?.entries.length ? poll : viewRead(height);

/// Why no older entries will come: `start` when the conversation's first entry
/// is already loaded, `old` when the machine's node does not read older
/// entries, `gone` when it no longer has them.
export type OlderStop = "" | "start" | "old" | "gone";

/// Where the fold that covers both the entry before `at` and the one at it starts, if one does.
function foldOver(entries: readonly LogEntry[], at: number) {
  for (let head = Math.min(at, entries.length) - 1; head >= 0; head--) {
    const { fold, kind } = entries[head];
    if (fold) return head + fold.len > at ? head : null;
    if (kind !== "folded") return null;
  }

  return null;
}

/// Where to cut instead of `at`, so that no fold is cut in two.
export const foldStart = (entries: readonly LogEntry[], at: number) => foldOver(entries, at) ?? at;

/// The entries before `at`, a fold that reaches past it ended there.
export function shortenFolds<E extends LogEntry>(entries: readonly E[], at: number): E[] {
  const kept = entries.slice(0, at), head = foldOver(entries, at);

  // A new object: what was read of the old one is cached by identity.
  if (head !== null) {
    const entry = kept[head];
    if (entry.fold) kept[head] = { ...entry, fold: { ...entry.fold, len: at - head } };
  }

  // A fold inside an outer one may reach past the end as well.
  return head === null ? kept : [...kept.slice(0, head + 1), ...shortenFolds(kept.slice(head + 1), at - head - 1)];
}

/// The held run with the newest read joined on. The newest read replaces
/// the held entries from its own place on; what is older stays. A newest
/// read that starts before the held run, or leaves a gap after it (more
/// came than one read holds), stands alone.
export function joinRuns<T extends Run>(held: Run | null, fresh: T): T {
  if (!held || fresh.earlier < held.earlier || fresh.earlier > held.earlier + held.entries.length) return fresh;
  const entries = [...shortenFolds(held.entries, fresh.earlier - held.earlier), ...fresh.entries];
  return { ...fresh, entries, earlier: held.earlier };
}

/// Whether `got` is the answer to a read before `before`: it ends there. A
/// node from before older reads answers with the newest entries, which do
/// not.
export function answersBefore(got: Run, before: number) {
  return got.earlier + got.entries.length === before;
}

/// The run with `got`, read before the run's first entry, put in front,
/// and why no more should be asked, if so.
export function takeOlder(held: Run, got: Run): { run: Run; stop: OlderStop } {
  if (!answersBefore(got, held.earlier)) return { run: held, stop: got.entries.length ? "old" : "gone" };
  if (!got.entries.length) return { run: held, stop: got.at_start ? "start" : "gone" };
  const entries = [...got.entries, ...held.entries];
  return { run: { entries, earlier: got.earlier }, stop: got.at_start ? "start" : "" };
}

/// The place to read older entries before, or null when there is nothing
/// older or the node cannot supply it.
export function olderBefore(run: Run, stop: OlderStop) {
  return run.earlier > 0 && !stop ? run.earlier : null;
}

/// What the top of the log says when older entries are not all shown, or
/// "" when they are.
export function olderNote(run: Run, stop: OlderStop, loading: boolean) {
  if (run.earlier === 0 || stop === "start") return "";
  if (stop === "old") return "Older entries cannot be read from this machine. Update Beep on it to see them.";
  if (stop === "gone") return "The agent no longer keeps the entries before this one.";
  return loading ? "Loading earlier entries…" : "";
}

/// How near the top, in pixels, the view must come before earlier entries
/// are read: a log that fills the view reads on only as the reader nears
/// its start.
export const NEAR_TOP = 900;

/// Whether earlier entries are read now: every one was asked for, or the pane
/// shows a log scrolled near its top (a log shorter than the view always is).
/// Nothing is read while the pane is hidden or has no log.
export function readsOlder(all: boolean, shown: boolean, scrollTop: number | null) {
  return shown && (all || (scrollTop != null && scrollTop < NEAR_TOP));
}
