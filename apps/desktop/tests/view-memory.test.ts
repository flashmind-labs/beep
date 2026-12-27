import test from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";

test("project views persist through disk commands, migrate legacy storage, and respect forget/unforget", async () => {
  const dom = new JSDOM("", { url: "https://example.test" });
  const disk = new Map<string, unknown>();
  const listeners = new Map<string, (event: { payload: unknown }) => void>();
  const tauri = {
    core: {
      invoke: async (cmd: string, args: Record<string, unknown> = {}) => {
        if (cmd === "build_capabilities") {
          return { local_host: true, metrics_recording: false, autostart: false, image_clipboard: false, desktop_control: false, option_taps: false, native_files: false, syncthing: false, plugins: false, forwards: false, app_window: false, voice: false, reports: false, login_sessions: true, auto_projects: false };
        }
        if (cmd === "desktop_trace_enabled") return false;
        if (cmd === "view_memory_all") return Object.fromEntries(disk.entries());
        if (cmd === "view_memory_set" && typeof args.key === "string") {
          disk.set(args.key, structuredClone(args.value));
          return null;
        }
        if (cmd === "view_memory_import" && args.entries && typeof args.entries === "object") {
          for (const [k, v] of Object.entries(args.entries as Record<string, unknown>)) {
            if (!disk.has(k)) disk.set(k, structuredClone(v));
          }
          return null;
        }
        if (cmd === "view_memory_forget" && typeof args.prefix === "string") {
          const prefix = args.prefix;
          for (const k of [...disk.keys()]) {
            if (k === prefix || k.startsWith(prefix + ":")) disk.delete(k);
          }
          return null;
        }
        return null;
      },
      Channel: class {},
    },
    webviewWindow: {
      getCurrentWebviewWindow: () => ({
        label: "center",
        listen: async (name: string, fn: (event: { payload: unknown }) => void) => {
          listeners.set(name, fn);
          return () => { listeners.delete(name); };
        },
      }),
    },
  };
  Object.defineProperty(globalThis, "window", { value: dom.window, configurable: true });
  Object.defineProperty(globalThis, "document", { value: dom.window.document, configurable: true });
  Object.defineProperty(globalThis, "localStorage", { value: dom.window.localStorage, configurable: true });
  Object.defineProperty(dom.window, "__TAURI__", { value: tauri, configurable: true });

  // Seed a legacy localStorage entry including an oversized data:image tab that must be stripped
  // and a small thumbnail that is kept.
  const legacyKey = "machine\nlegacy";
  const smallPic = "data:image/png;base64,AAAA";
  const hugePic = "data:image/png;base64," + "A".repeat(70 * 1024);
  dom.window.localStorage.setItem("beep.projectView." + legacyKey, JSON.stringify({
    tabs: [
      { root: "/srv/project", rel: "sample.ts" },
      { path: null, url: smallPic, name: "thumb.png" },
      { path: null, url: hugePic, name: "huge.png" },
    ],
  }));

  const { forgetView, loadViewMemory, readView, unforgetView, viewKey, writeView } = await import("../src/stores/agentpane/view-memory.ts");
  await loadViewMemory();

  const expectedLegacy = {
    tabs: [
      { root: "/srv/project", rel: "sample.ts" },
      { path: null, url: smallPic, name: "thumb.png" },
    ],
  };
  assert.equal(dom.window.localStorage.getItem("beep.projectView." + legacyKey), null, "legacy localStorage key should be cleared");
  assert.deepEqual(readView(legacyKey), expectedLegacy);
  assert.deepEqual(disk.get(legacyKey), expectedLegacy);

  const key = viewKey("machine", "session");
  const other = viewKey("machine", "session-other");
  const state = { on: { right: "changes", bottom: "text:sample.ts" }, tabs: [{ root: "/srv/project", rel: "sample.ts" }] };
  writeView(key, state);
  writeView(key + ":diff", { scroll: 1200 });
  writeView(other, state);
  assert.deepEqual(readView(key), state);
  assert.deepEqual(readView(key + ":diff"), { scroll: 1200 });

  forgetView("machine", "session");
  assert.equal(readView(key), null);
  assert.equal(readView(key + ":diff"), null);
  assert.deepEqual(readView(other), state);

  writeView(key, state);
  assert.equal(readView(key), null, "a closing pane cannot recreate its saved state");

  unforgetView("machine", "session");
  writeView(key, state);
  assert.deepEqual(readView(key), state, "a reopened session can save view state again");

  listeners.get("view-memory-changed")?.({ payload: { key: "machine\npeer", value: { zoom: "right" } } });
  assert.deepEqual(readView("machine\npeer"), { zoom: "right" });

  listeners.get("view-memory-forgotten")?.({ payload: "machine\npeer" });
  assert.equal(readView("machine\npeer"), null);

  dom.window.close();
});
