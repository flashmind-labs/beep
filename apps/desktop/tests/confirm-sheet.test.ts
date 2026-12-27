import { JSDOM } from "jsdom";
import test from "node:test";
import assert from "node:assert/strict";

const dom = new JSDOM("<!doctype html><body></body>");
Object.assign(globalThis, {
  window: dom.window, document: dom.window.document,
  Node: dom.window.Node, HTMLElement: dom.window.HTMLElement,
});
const { flushSync } = await import("react-dom");
const { confirmSheet, renameSheet } = await import("../src/ui/menu.tsx");
const settle = () => new Promise(resolve => setImmediate(resolve));

for (const dismiss of ["Escape", "Cancel"]) {
  test(`${dismiss} dismisses pending removal and completion keeps it closed`, async () => {
    let finish: (value: null) => void = () => {};
    const pending = new Promise<null>(resolve => { finish = resolve; });
    confirmSheet({ title: "Remove project?", text: "Stops syncing.", action: "Remove",
      dismissWhileBusy: true, run: () => pending });
    const action = document.querySelector<HTMLButtonElement>("button.warn");
    assert.ok(action);
    flushSync(() => action.click());
    assert.equal(action.disabled, true);

    if (dismiss === "Escape") {
      document.dispatchEvent(new dom.window.KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    } else {
      flushSync(() => document.querySelector<HTMLButtonElement>("button.quiet")?.click());
    }

    assert.equal(document.querySelector(".am-sheet"), null);
    finish(null);
    await settle();
    assert.equal(document.querySelector(".am-sheet"), null);
  });
}

test("closing a nested confirmation retains the rename draft and focus", () => {
  renameSheet({ title: "Rename item", value: "Original", run: async () => null });
  const sheet = document.querySelector(".am-sheet");
  const field = sheet?.querySelector<HTMLInputElement>("input");
  assert.ok(sheet && field);
  field.focus();
  field.setSelectionRange(2, 5);
  sheet.scrollTop = 42;

  confirmSheet({ title: "Confirm change", text: "Continue?", action: "Continue", run: async () => null });
  assert.equal(document.querySelectorAll(".am-sheet").length, 2);
  document.dispatchEvent(new dom.window.KeyboardEvent("keydown", { key: "Escape", bubbles: true }));

  assert.equal(document.querySelector(".am-sheet"), sheet);
  assert.equal(document.activeElement, field);
  assert.equal(field.selectionStart, 2);
  assert.equal(field.selectionEnd, 5);
  assert.equal(sheet.scrollTop, 42);
  document.dispatchEvent(new dom.window.KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  assert.equal(document.querySelector(".am-sheet"), null);
});
