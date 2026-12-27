// What a page the server dropped keeps across its reload, and what it does with it after.
import { conversationKey, draftKeyOf } from "../stores/agents/conversation-state.ts";

/// Where the page after a reload finds what the one before kept.
const KEPT = "beep.web.kept";

/// A call with no answer yet.
export interface Unanswered {
  name: string;
  /// The arguments as they went, a JSON text.
  args: string;
  /// When it was made, in milliseconds since 1970.
  made: number;
}

/// A write of the page's own state, to run again.
export interface Write extends Unanswered {
  /// What the server held for its key when the page last knew, null for nothing, absent
  /// when the page never knew.
  before?: string | null;
}

/// Words a person wrote into a call that may not have arrived.
export interface Text {
  text: string;
  /// The key of the message field it was written in, when the call names one.
  field: string | null;
  /// It carried pictures or files, which are not kept.
  pictures: boolean;
}

export interface Kept {
  writes: Write[];
  texts: Text[];
}

export type StoreName = "ui_storage" | "view_memory";
export type Known = (store: StoreName, key: string) => string | null | undefined;
type Invoke = (name: string, args: Record<string, unknown>) => Promise<unknown>;

/// A value as one text whatever the order of its keys.
export function canonical(value: unknown): string {
  return JSON.stringify(value, (_key, part: unknown) => typeof part === "object" && part !== null && !Array.isArray(part)
    ? Object.fromEntries(Object.entries(part).sort(([a], [b]) => a < b ? -1 : 1))
    : part);
}

function record(value: unknown): Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value) ? Object.fromEntries(Object.entries(value)) : {};
}

/// Calls that write the page's own state, and so mean the same done twice.
const SETS = new Set(["ui_storage_set", "ui_storage_remove", "view_memory_set"]);
const OTHER_WRITES = new Set(["ui_storage_import", "view_memory_import", "view_memory_forget"]);
/// Past this a write is never run.
const OLD_MS = 10 * 60_000;
/// The wait the UI gives a command sent through `invoke`; the UI storage is written without one.
const VIEW_WAIT_MS = 120_000;
/// Past this a write runs only over the value the page last knew.
const UNCHECKED_MS = 60_000;
const DRAFT = draftKeyOf("");
const MESSAGE = "A message may not have been sent. It is in its message field again. Check the conversation before you send it.";
const UNSENT = "This may not have been sent. Check before you send it again.";
const UNSAVED = "This was not saved, since the value may have changed elsewhere.";
const PICTURES = "Add the pictures again.";

const string = (value: unknown) => typeof value === "string" ? value : "";
const list = (value: unknown): unknown[] => Array.isArray(value) ? value : [];

function argumentsOf(call: { args: string }): Record<string, unknown> {
  try {
    return record(JSON.parse(call.args));
  } catch {
    return {};
  }
}

const storeOf = (name: string): StoreName => name.startsWith("view_memory") ? "view_memory" : "ui_storage";

/// A store's value for a write of `args`, as `Known` gives it: null for a removal.
function written(name: string, args: Record<string, unknown>): string | null {
  if (name === "ui_storage_remove") return null;
  return storeOf(name) === "ui_storage" ? string(args.value) : canonical(args.value);
}

/// The words a person wrote into a call, empty when it has none. A terminal's keys are not
/// among them: a password typed blind must reach neither the screen nor the tab's store.
/// Nor is any call that carries a credential.
function words(name: string, args: Record<string, unknown>): string {
  if (name === "agent_steer") {
    const steer = record(args.steer);
    return string(record(steer.prompt).text) || string(record(steer.steer).text);
  }
  if (name === "agent_begin" || name === "agent_start" || name === "agent_resume") return string(args.prompt);
  if (name === "center_answer_agent") return string(args.reply);
  if (name === "center_comment_thread") return string(args.body);
  if (name === "outbox_attach") return string(record(args.read).text);
  if (name === "prompt_stash_put") return string(record(args.message).text);
  if (name === "agent_title_save") return string(args.title);
  if (name === "instructions_save") return string(args.text);
  return "";
}

function hasPictures(args: Record<string, unknown>): boolean {
  const steer = record(args.steer);
  return [args.images, record(steer.prompt).images, record(steer.steer).images, record(args.read).images, record(args.read).files, record(args.message).images, record(args.message).files]
    .some(value => list(value).length > 0) || args.attach !== undefined && args.attach !== null;
}

/// The key of the message field a call was written in, when it names a session.
function field(name: string, args: Record<string, unknown>): string | null {
  if (name !== "agent_steer" && name !== "agent_resume") return null;
  const { machineId, agent, session } = args;
  if (typeof machineId !== "string" || typeof agent !== "string" || typeof session !== "string") return null;
  return draftKeyOf(conversationKey({ machine_id: machineId, agent, id: session }));
}

/// Sorts the calls with no answer: the last write for each key of the page's state runs
/// again, the words a person wrote are given back, and all else is dropped. Nothing else
/// runs again: a call may have run already, and no message carries an id that would tell.
export function plan(calls: Iterable<Unanswered>, known: Known): Kept {
  const writes = new Map<string, Write>();
  const texts: Text[] = [];
  let others = 0;

  for (const { name, args: json, made } of calls) {
    const args = argumentsOf({ args: json });
    if (SETS.has(name)) {
      const key = `${storeOf(name)}:${string(args.key)}`;
      writes.delete(key);
      writes.set(key, { name, args: json, made, before: known(storeOf(name), string(args.key)) });
    } else if (OTHER_WRITES.has(name)) {
      if (name === "view_memory_forget") {
        for (const key of [...writes.keys()]) {
          if (key.startsWith(`view_memory:${string(args.prefix)}`)) writes.delete(key);
        }
      }
      writes.set(`${++others}`, { name, args: json, made });
    } else {
      const text = words(name, args);
      if (text) texts.push({ text, field: field(name, args), pictures: hasPictures(args) });
    }
  }

  return { writes: [...writes.values()], texts };
}

/// The tab's store, when the browser gives one: it may be turned off or full, and neither
/// may stop the page.
function tab(use: (store: Storage) => void): boolean {
  try {
    use(sessionStorage);
    return true;
  } catch {
    return false;
  }
}

/// Keeps `kept` for the page after the reload. With no room for all of it, the words stay.
export function hold(kept: Kept) {
  if (tab(store => store.setItem(KEPT, JSON.stringify(kept)))) return;
  tab(store => store.setItem(KEPT, JSON.stringify({ writes: [], texts: kept.texts })));
}

export function clear() {
  tab(store => store.removeItem(KEPT));
}

/// What `hold` kept, once.
export function take(): Kept | null {
  let found: Kept | null = null;
  tab(store => {
    const json = store.getItem(KEPT);
    if (json !== null) found = read(json);
  });
  clear();
  return found;
}

function read(json: string): Kept | null {
  try {
    const { writes, texts } = record(JSON.parse(json));
    return {
      writes: list(writes).map(record).map(one => ({
        name: string(one.name),
        args: string(one.args),
        made: typeof one.made === "number" ? one.made : 0,
        ...(typeof one.before === "string" || one.before === null ? { before: one.before } : {}),
      })).filter(one => SETS.has(one.name) || OTHER_WRITES.has(one.name)),
      texts: list(texts).map(record).map(one => ({
        text: string(one.text),
        field: typeof one.field === "string" ? one.field : null,
        pictures: one.pictures === true,
      })).filter(one => one.text),
    };
  } catch {
    return null;
  }
}

/// What the server holds in each store, absent for one that did not answer.
async function holdings(invoke: Invoke, names: Set<StoreName>): Promise<Map<StoreName, Map<string, string>>> {
  const found = new Map<StoreName, Map<string, string>>();
  for (const name of names) {
    try {
      const all = Object.entries(record(await invoke(`${name}_all`, {})));
      found.set(name, new Map(all.map(([key, value]) => [key, name === "ui_storage" ? string(value) : canonical(value)])));
    } catch {
      // Nothing of this store is written over.
    }
  }
  return found;
}

/// Runs the writes that are safe to run, and gives back the words: into their message field
/// when they name one, else into the line `say` shows.
export async function recover(kept: Kept, invoke: Invoke, say: (line: string, texts: string[]) => void, now: number = Date.now()): Promise<void> {
  const needed = new Set<StoreName>(kept.writes.filter(write => SETS.has(write.name) && now - write.made > UNCHECKED_MS).map(write => storeOf(write.name)));
  if (kept.texts.some(text => text.field)) needed.add("ui_storage");
  const stores = await holdings(invoke, needed);
  const unsaved: string[] = [];

  for (const write of kept.writes) {
    const args = argumentsOf(write), store = storeOf(write.name), age = now - write.made;
    const key = string(args.key), held = stores.get(store);
    // A draft that is not run is shown, and not lost.
    const draft = write.name === "ui_storage_set" && key.startsWith(DRAFT) ? string(args.value) : "";

    if (age > (store === "view_memory" ? VIEW_WAIT_MS : OLD_MS)) {
      if (draft) unsaved.push(draft);
      continue;
    }
    if (age > UNCHECKED_MS && write.name === "view_memory_forget") continue;
    if (SETS.has(write.name) && age > UNCHECKED_MS) {
      const current = held?.get(key) ?? null;
      if (held && current === written(write.name, args)) continue;
      if (!held || write.before === undefined || current !== write.before) {
        if (draft) unsaved.push(draft);
        continue;
      }
    }

    const value = written(write.name, args);
    if (SETS.has(write.name)) {
      if (value === null) held?.delete(key);
      else held?.set(key, value);
    }
    // Sent in order, which is the order the server runs them in.
    void invoke(write.name, args).catch(() => {});
  }

  const stored = stores.get("ui_storage");
  // The server may still hold one of the messages as the draft it was typed as, whole or a
  // part: that draft goes.
  for (const { text, field: key } of kept.texts) {
    const draft = key ? stored?.get(key) : undefined;
    if (key && draft !== undefined && text.startsWith(draft.trim())) stored?.delete(key);
  }
  const shown: string[] = [];
  let back = false;
  for (const { text, field: key } of kept.texts) {
    if (!key || !stored) {
      shown.push(text);
      continue;
    }

    const after = stored.get(key);
    const value = after ? `${text}\n${after}` : text;
    stored.set(key, value);
    back = true;
    await invoke("ui_storage_set", { key, value }).catch(() => shown.push(text));
  }

  const pictures = kept.texts.some(text => text.pictures) ? ` ${PICTURES}` : "";
  if (back) say(MESSAGE + pictures, []);
  if (shown.length) say(UNSENT + (back ? "" : pictures), shown);
  if (unsaved.length) say(UNSAVED, unsaved);
}

/// Where the tab keeps the address of the page it showed, for its reload.
const PLACE = "beep.web.place";

export function holdPlace(address: string) {
  try { sessionStorage.setItem(PLACE, address); }
  catch { /* a reload opens what its own address names */ }
}

export function placeHeld(): string | null {
  try { return sessionStorage.getItem(PLACE); }
  catch { return null; }
}
