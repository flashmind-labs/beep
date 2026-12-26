// Disk-backed UI key-value store (`ui-storage.json` in Rust), seeded before
// first paint via `window.__BEEP_UI_STORAGE__` and synced across windows via
// Tauri events. Replaces WebView localStorage across the app so browser
// storage quotas can never drop UI preferences, panel states or drafts.

interface TauriStorageBridge {
  core?: { invoke<T = unknown>(cmd: string, args?: Record<string, unknown>): Promise<T> };
  /// The window's own `listen`: the global one also hears what other windows are sent.
  webviewWindow?: {
    getCurrentWebviewWindow(): { listen<T = unknown>(event: string, handler: (event: { payload: T }) => void): Promise<() => void> };
  };
}

declare global {
  interface Window {
    __BEEP_UI_STORAGE__?: Record<string, string>;
  }
}

const LEGACY_VIEW_MEMORY_PREFIX = "beep.projectView.";
const LEGACY_KEYS = new Set(["closed-subagents"]);
const CHANGED_EVENT = "ui-storage-changed";

type ChangeListener = (key: string | null, value: string | null) => void;

const entries = new Map<string, string>();
const localWrites = new Set<string>();
const listeners = new Set<ChangeListener>();
let listening = false;

function tauri(): TauriStorageBridge | null {
  const g = globalThis as { window?: { __TAURI__?: TauriStorageBridge } };
  return g.window?.__TAURI__ ?? null;
}

function seedFromWindow() {
  const g = globalThis as { window?: { __BEEP_UI_STORAGE__?: unknown } };
  const seed = g.window?.__BEEP_UI_STORAGE__;
  if (!seed || typeof seed !== "object" || Array.isArray(seed)) return;
  for (const [key, value] of Object.entries(seed)) {
    if (typeof value === "string") entries.set(key, value);
  }
}

seedFromWindow();

function notify(key: string | null, value: string | null) {
  for (const listener of listeners) {
    try { listener(key, value); } catch { /* listener failure stays local */ }
  }
}

export function getItem(key: string): string | null {
  return entries.get(key) ?? null;
}

export function setItem(key: string, value: string): void {
  const same = entries.get(key) === value;
  entries.set(key, value);
  localWrites.add(key);
  if (same) return;
  void tauri()?.core?.invoke("ui_storage_set", { key, value }).catch(() => {});
}

export function removeItem(key: string): void {
  const had = entries.delete(key);
  localWrites.add(key);
  if (!had) return;
  void tauri()?.core?.invoke("ui_storage_remove", { key }).catch(() => {});
}

export const diskStorage: Pick<Storage, "getItem" | "setItem" | "removeItem"> = {
  getItem,
  setItem,
  removeItem,
};

export function onStorageChange(listener: ChangeListener): () => void {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

function watchChanges() {
  if (listening) return;
  const own = tauri()?.webviewWindow?.getCurrentWebviewWindow();
  if (!own) return;
  listening = true;
  void own.listen<{ key?: unknown; value?: unknown }>(CHANGED_EVENT, ({ payload }) => {
    if (!payload || typeof payload.key !== "string") return;
    if (typeof payload.value === "string") {
      if (entries.get(payload.key) === payload.value) return;
      entries.set(payload.key, payload.value);
      notify(payload.key, payload.value);
    } else if (payload.value === null) {
      if (!entries.delete(payload.key)) return;
      notify(payload.key, null);
    }
  }).catch(() => { listening = false; });
}

function isLegacyKey(name: string): boolean {
  return (name.startsWith("beep.") && !name.startsWith(LEGACY_VIEW_MEMORY_PREFIX)) || LEGACY_KEYS.has(name);
}

/// One-time migration: moves leftover WebView localStorage entries onto disk
/// and deletes them from browser storage. Never writes to browser storage.
function migrateLegacyBrowserStorage(): Record<string, string> {
  const migrated: Record<string, string> = {};
  try {
    const legacy = globalThis.localStorage;
    if (!legacy) return migrated;
    for (const name of Object.keys(legacy)) {
      if (!isLegacyKey(name)) continue;
      const raw = legacy.getItem(name);
      legacy.removeItem(name);
      if (raw === null || entries.has(name) || localWrites.has(name)) continue;
      entries.set(name, raw);
      migrated[name] = raw;
      notify(name, raw);
    }
  } catch { /* browser storage may be unavailable */ }
  return migrated;
}

/// Hydrates UI storage from disk, migrates any leftover legacy browser entries,
/// and subscribes to live updates from other windows.
export async function loadUiStorage(): Promise<void> {
  watchChanges();
  const invoke = tauri()?.core?.invoke;
  if (invoke) {
    const saved = await invoke<Record<string, unknown> | null>("ui_storage_all").catch(() => null);
    if (saved && typeof saved === "object" && !Array.isArray(saved)) {
      const seen = new Set<string>();
      for (const [key, value] of Object.entries(saved)) {
        if (typeof value !== "string") continue;
        seen.add(key);
        if (localWrites.has(key)) continue;
        if (entries.get(key) !== value) {
          entries.set(key, value);
          notify(key, value);
        }
      }
      for (const key of [...entries.keys()]) {
        if (seen.has(key) || localWrites.has(key)) continue;
        entries.delete(key);
        notify(key, null);
      }
    }
  }
  const migrated = migrateLegacyBrowserStorage();
  if (Object.keys(migrated).length && invoke) {
    await invoke("ui_storage_import", { entries: migrated }).catch(() => {});
  }
}

/// Test helper: resets in-memory state (keeping registered listeners) and seeds `initial`.
export function resetUiStorage(initial: Record<string, string> = {}): void {
  entries.clear();
  localWrites.clear();
  listening = false;
  for (const [key, value] of Object.entries(initial)) entries.set(key, value);
  notify(null, null);
}
