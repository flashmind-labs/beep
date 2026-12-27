import test from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";

type EventHandler = (event: { payload: unknown }) => void;

function walk(dir: string, out: string[] = []): string[] {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) walk(full, out);
    else if (entry.isFile() && /\.(ts|tsx)$/.test(entry.name)) out.push(full);
  }
  return out;
}

function makeFakeLegacyStorage(initial: Record<string, string>) {
  const map = new Map<string, string>(Object.entries(initial));
  return new Proxy({
    getItem: (key: string) => map.get(key) ?? null,
    setItem: (key: string, value: string) => { map.set(key, value); },
    removeItem: (key: string) => { map.delete(key); },
    clear: () => { map.clear(); },
    key: (i: number) => [...map.keys()][i] ?? null,
    get length() { return map.size; },
  }, {
    ownKeys: () => [...map.keys()],
    getOwnPropertyDescriptor: (_, prop) => typeof prop === "string" && map.has(prop)
      ? { enumerable: true, configurable: true, value: map.get(prop) }
      : undefined,
  });
}

test("disk UI storage hydrates, writes, removes, syncs across windows and migrates legacy localStorage once", async t => {
  const disk = new Map<string, string>([
    ["beep.skin", "nord"],
    ["beep.sideHidden", "1"],
  ]);
  const listeners = new Map<string, Set<EventHandler>>();
  const prevWindow = Object.getOwnPropertyDescriptor(globalThis, "window");
  const prevLocalStorage = Object.getOwnPropertyDescriptor(globalThis, "localStorage");

  const fakeLegacy = makeFakeLegacyStorage({
    "beep.skin": "legacy-skin",
    "beep.mediaPane.window": JSON.stringify({ hidden: { right: true } }),
    "closed-subagents": JSON.stringify(["s1:0"]),
    "beep.projectView.box\ns1": JSON.stringify({ tabs: [] }),
  });

  const fakeWindow = {
    __TAURI__: {
      core: {
        async invoke(cmd: string, args: Record<string, unknown> = {}) {
          if (cmd === "ui_storage_all") return Object.fromEntries(disk.entries());
          if (cmd === "ui_storage_set" && typeof args.key === "string" && typeof args.value === "string") {
            disk.set(args.key, args.value);
            return null;
          }
          if (cmd === "ui_storage_remove" && typeof args.key === "string") {
            disk.delete(args.key);
            return null;
          }
          if (cmd === "ui_storage_import" && args.entries && typeof args.entries === "object") {
            for (const [k, v] of Object.entries(args.entries as Record<string, unknown>)) {
              if (!disk.has(k) && typeof v === "string") disk.set(k, v);
            }
            return null;
          }
          return null;
        },
      },
      // Only the window's own `listen`: the global one hears what other windows are sent.
      webviewWindow: {
        getCurrentWebviewWindow: () => ({
          async listen(name: string, handler: EventHandler) {
            let set = listeners.get(name);
            if (!set) listeners.set(name, set = new Set());
            set.add(handler);
            return () => { set?.delete(handler); };
          },
        }),
      },
    },
  };

  Object.defineProperty(globalThis, "window", { value: fakeWindow, configurable: true });
  Object.defineProperty(globalThis, "localStorage", { value: fakeLegacy, configurable: true });

  t.after(() => {
    if (prevWindow) Object.defineProperty(globalThis, "window", prevWindow);
    else Reflect.deleteProperty(globalThis, "window");
    if (prevLocalStorage) Object.defineProperty(globalThis, "localStorage", prevLocalStorage);
    else Reflect.deleteProperty(globalThis, "localStorage");
  });

  const { getItem, setItem, removeItem, loadUiStorage, onStorageChange, resetUiStorage } = await import("../src/ui/storage.ts");
  resetUiStorage();

  const changes: [string | null, string | null][] = [];
  const stop = onStorageChange((key, value) => changes.push([key, value]));
  t.after(stop);

  await loadUiStorage();

  // Disk entries won on collision; migrated entries landed on disk and were removed from localStorage.
  assert.equal(getItem("beep.skin"), "nord");
  assert.equal(getItem("beep.sideHidden"), "1");
  assert.equal(getItem("beep.mediaPane.window"), JSON.stringify({ hidden: { right: true } }));
  assert.equal(getItem("closed-subagents"), JSON.stringify(["s1:0"]));
  assert.equal(disk.get("beep.skin"), "nord");
  assert.equal(disk.get("beep.mediaPane.window"), JSON.stringify({ hidden: { right: true } }));
  assert.equal(disk.get("closed-subagents"), JSON.stringify(["s1:0"]));
  assert.equal(fakeLegacy.getItem("beep.skin"), null);
  assert.equal(fakeLegacy.getItem("beep.mediaPane.window"), null);
  assert.equal(fakeLegacy.getItem("closed-subagents"), null);
  // view-memory's legacy prefix stays for view-memory.ts to migrate.
  assert.notEqual(fakeLegacy.getItem("beep.projectView.box\ns1"), null);

  // Runtime setItem and removeItem write to disk and never touch localStorage.
  setItem("beep.sideHidden", "0");
  await Promise.resolve();
  assert.equal(getItem("beep.sideHidden"), "0");
  assert.equal(disk.get("beep.sideHidden"), "0");
  assert.equal(fakeLegacy.getItem("beep.sideHidden"), null);

  removeItem("beep.sideHidden");
  await Promise.resolve();
  assert.equal(getItem("beep.sideHidden"), null);
  assert.equal(disk.has("beep.sideHidden"), false);

  // Live updates from other windows update in-memory state and notify listeners.
  changes.length = 0;
  for (const handler of listeners.get("ui-storage-changed") ?? []) {
    handler({ payload: { key: "beep.skin", value: "tokyo" } });
  }
  assert.equal(getItem("beep.skin"), "tokyo");
  assert.deepEqual(changes, [["beep.skin", "tokyo"]]);

  for (const handler of listeners.get("ui-storage-changed") ?? []) {
    handler({ payload: { key: "beep.skin", value: null } });
  }
  assert.equal(getItem("beep.skin"), null);
  assert.deepEqual(changes, [["beep.skin", "tokyo"], ["beep.skin", null]]);
});

test("apps/desktop/src never writes to localStorage or uses sessionStorage", () => {
  const srcDir = fileURLToPath(new URL("../src/", import.meta.url));
  const migrationFiles = new Set([
    "ui/storage.ts",
    "stores/agentpane/view-memory.ts",
  ]);
  const violations: string[] = [];

  for (const file of walk(srcDir)) {
    const rel = relative(srcDir, file).replaceAll("\\", "/");
    const text = readFileSync(file, "utf8");
    // The browser tab of `beep-web` hands what it must to the page after a reload.
    if (/\bsessionStorage\b/.test(text) && rel !== "web/kept.ts") {
      violations.push(`${rel}: uses sessionStorage`);
    }
    if (/localStorage\s*\.\s*setItem\b/.test(text)) {
      violations.push(`${rel}: writes to localStorage`);
    }
    if (/\blocalStorage\b/.test(text) && !migrationFiles.has(rel)) {
      violations.push(`${rel}: references localStorage outside one-time migration`);
    }
  }

  assert.deepEqual(violations, []);
});
