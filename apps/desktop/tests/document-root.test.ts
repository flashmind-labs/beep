import "./git-history-env.ts";
import { createContext, createElement, useContext } from "react";
import { flushSync } from "react-dom";
import test from "node:test";
import assert from "node:assert/strict";
import { createDocumentScope, createDocumentView } from "../src/ui/document-root.tsx";
import { openSheet } from "../src/ui/parts.tsx";

test("document scopes synchronously update only their own portals and dispose independently", () => {
  const context = createContext("missing"), first = document.createElement("div"), second = document.createElement("div");
  document.body.append(first, second);
  function First({ text }: { text: string }) { return createElement("span", null, useContext(context), text); }
  function Second() { return createElement("input", { defaultValue: "draft" }); }
  const a = createDocumentScope<"item">(children => createElement(context.Provider, { value: "context" }, children));
  const b = createDocumentScope<"item">();
  try {
    a.set([{ slot: "item", host: first, content: createElement(First, { text: " one" }) }]);
    b.mount();
    flushSync(() => b.setDeferred([{ slot: "item", host: second, content: createElement(Second) }]));
    const input = second.querySelector("input");
    assert.ok(input);
    input.value = "edited";
    a.set([{ slot: "item", host: first, content: createElement(First, { text: " two" }) }]);
    assert.equal(first.textContent, "context two");
    assert.equal(second.querySelector("input"), input);
    assert.equal(input.value, "edited");
    a.dispose();
    assert.equal(first.childElementCount, 0);
    assert.equal(second.querySelector("input"), input);
    a.set([{ slot: "item", host: first, content: createElement(First, { text: " late" }) }]);
    a.mount();
    flushSync(() => a.setDeferred([{ slot: "item", host: first, content: "late" }]));
    assert.equal(first.childElementCount, 0);
  } finally { a.dispose(); b.dispose(); first.remove(); second.remove(); }
});

test("document view renders synchronously inside its caller's flush and cannot revive after unmount", () => {
  const host = document.createElement("div");
  document.body.append(host);
  const view = createDocumentView(host);
  flushSync(() => view.render(createElement("input", { defaultValue: "draft" })));
  assert.equal(host.querySelector("input")?.value, "draft");
  view.unmount();
  flushSync(() => view.render(createElement("span", null, "late")));
  assert.equal(host.childElementCount, 0);
  host.remove();
});

test("portaled scope entries and sheets keep render errors inside their host", t => {
  t.mock.method(console, "error", () => {});
  const first = document.createElement("div"), second = document.createElement("div");
  document.body.append(first, second);
  const scope = createDocumentScope<"bad" | "good">();
  function Boom(): never { throw new Error("boom"); }
  const sheet = openSheet("Broken sheet", "am-sheet");
  try {
    scope.set([
      { slot: "bad", host: first, content: createElement(Boom) },
      { slot: "good", host: second, content: createElement("span", null, "intact") },
    ]);
    assert.match(first.textContent ?? "", /This part failed to draw/);
    assert.equal(second.textContent, "intact");

    flushSync(() => sheet.render(createElement(Boom)));
    assert.equal(sheet.sheet.isConnected, true);
    assert.match(sheet.sheet.textContent ?? "", /This part failed to draw/);
    document.dispatchEvent(new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    assert.equal(sheet.root.isConnected, false);
  } finally {
    sheet.close();
    scope.dispose();
    first.remove();
    second.remove();
  }
});

