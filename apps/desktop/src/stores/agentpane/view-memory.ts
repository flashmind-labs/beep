import { invoke, listen } from "../../ui/tauri.ts";

const LEGACY_PREFIX = "beep.projectView.";
/// Caps inline data-URL tabs so large pasted/chat images never bloat disk memory.
export const MAX_INLINE_DATA_URL = 64 * 1024;
const entries = new Map<string, string>();
const forgotten = new Set<string>();
const localWrites = new Set<string>();
let listening = false;

export function viewKey(machine: string, session: string) {
  return `${machine}\n${session}`;
}

function isForgotten(key: string) {
  for (const session of forgotten) {
    if (key === session || key.startsWith(session + ":")) return true;
  }
  return false;
}

function dropPrefix(prefix: string) {
  for (const name of [...entries.keys()]) {
    if (name === prefix || name.startsWith(prefix + ":")) entries.delete(name);
  }
  for (const name of [...localWrites]) {
    if (name === prefix || name.startsWith(prefix + ":")) localWrites.delete(name);
  }
}

function stripOversizedDataTabs(value: unknown): unknown {
  if (!value || typeof value !== "object" || Array.isArray(value)) return value;
  if (!("tabs" in value) || !Array.isArray(value.tabs)) return value;
  const tabs = value.tabs.filter(tab => {
    if (!tab || typeof tab !== "object") return false;
    const url = "url" in tab ? tab.url : null;
    const path = "path" in tab ? tab.path : null;
    return !(typeof url === "string" && url.startsWith("data:") && url.length > MAX_INLINE_DATA_URL && !path);
  });
  return { ...value, tabs };
}

function migrateLegacyStorage(): Record<string, unknown> {
  const migrated: Record<string, unknown> = {};
  try {
    for (const name of Object.keys(localStorage)) {
      if (!name.startsWith(LEGACY_PREFIX)) continue;
      const raw = localStorage.getItem(name);
      localStorage.removeItem(name);
      if (raw === null) continue;
      const key = name.slice(LEGACY_PREFIX.length);
      if (!key || isForgotten(key) || entries.has(key) || localWrites.has(key)) continue;
      try {
        const parsed = stripOversizedDataTabs(JSON.parse(raw));
        const serialized = JSON.stringify(parsed);
        if (serialized === undefined) continue;
        entries.set(key, serialized);
        migrated[key] = parsed;
      } catch { /* ignore unreadable legacy entry */ }
    }
  } catch { /* storage may be unavailable */ }
  return migrated;
}

function watchChanges() {
  if (listening) return;
  listening = true;
  void listen<{ key?: unknown; value?: unknown }>("view-memory-changed", ({ payload }) => {
    if (!payload || typeof payload.key !== "string" || isForgotten(payload.key)) return;
    const serialized = JSON.stringify(payload.value);
    if (serialized === undefined) return;
    entries.set(payload.key, serialized);
  });
  void listen<unknown>("view-memory-forgotten", ({ payload }) => {
    if (typeof payload !== "string") return;
    forgotten.add(payload);
    dropPrefix(payload);
  });
}

/// Hydrates view memory from disk, migrates any legacy localStorage entries,
/// and follows updates from other windows.
export async function loadViewMemory(): Promise<void> {
  watchChanges();
  const saved = await invoke<Record<string, unknown> | null>("view_memory_all").catch(() => null);
  if (saved && typeof saved === "object" && !Array.isArray(saved)) {
    for (const [key, value] of Object.entries(saved)) {
      if (localWrites.has(key) || isForgotten(key)) continue;
      const serialized = JSON.stringify(value);
      if (serialized !== undefined) entries.set(key, serialized);
    }
  }
  const migrated = migrateLegacyStorage();
  if (Object.keys(migrated).length) {
    await invoke("view_memory_import", { entries: migrated }).catch(() => {});
  }
}

export function readView(key: string): unknown {
  const raw = entries.get(key);
  if (raw === undefined) return null;
  try {
    return JSON.parse(raw);
  } catch {
    entries.delete(key);
    return null;
  }
}

export function writeView(key: string, value: unknown) {
  if (isForgotten(key)) return;
  const serialized = JSON.stringify(value);
  if (serialized === undefined || entries.get(key) === serialized) return;
  entries.set(key, serialized);
  localWrites.add(key);
  void invoke("view_memory_set", { key, value }).catch(() => {});
}

export function forgetView(machine: string, session: string) {
  const key = viewKey(machine, session);
  forgotten.add(key);
  dropPrefix(key);
  void invoke("view_memory_forget", { prefix: key }).catch(() => {});
}

/// Allows a closed session that was reopened to save pane state again.
export function unforgetView(machine: string, session: string) {
  forgotten.delete(viewKey(machine, session));
}
