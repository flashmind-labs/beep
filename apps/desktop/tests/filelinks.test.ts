import { answers, calls } from "./chat-dom-env.ts";
import test, { afterEach, beforeEach } from "node:test";
import assert from "node:assert/strict";
import { fileLinkMenu } from "../src/parts/session/filelinks.ts";
import type { FileRef } from "../src/stores/agentpane/media-state.ts";
import { closeMenu } from "../src/ui/menu.tsx";

const folder = { machineId: "build-box-id", root: "/srv/project" };
const settle = () => new Promise(resolve => setImmediate(resolve));
Object.defineProperty(globalThis, "CSS", { configurable: true, value: { escape: (value: string) => value.replace(/[^a-zA-Z0-9_-]/g, "\\$&") } });
Object.defineProperty(globalThis, "SVGElement", { configurable: true, value: window.SVGElement });
beforeEach(() => {
  calls.length = 0;
  answers.local_file = { apps: [] };
  Object.assign(globalThis, { innerWidth: 1200, innerHeight: 900 });
});
afterEach(() => { closeMenu(); });

function context(href: string, open: (ref: FileRef) => void = () => {}) {
  const link = document.createElement("a");
  link.setAttribute("href", href);
  const code = document.createElement("code");
  link.append(code);
  const event = { target: code, clientX: 20, clientY: 30, preventDefault() {}, stopPropagation() {} } as unknown as MouseEvent;
  fileLinkMenu(event, folder, "session-1", open);
}

const labels = () => [...document.querySelectorAll('.cc-menu [role="menuitem"]')].map(b => b.textContent);

test("paths outside the session folder do not request native actions", async () => {
  for (const href of ["../other/mockup.html", "/srv/project-other/mockup.html"]) {
    context(href);
    await settle();
    assert.deepEqual(labels(), ["Open in Beep", "Copy path", "Open in default app"]);
    closeMenu();
  }

  assert.equal(calls.filter(call => call.cmd === "local_file").length, 0);
});
