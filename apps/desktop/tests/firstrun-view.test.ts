import test from "node:test";
import assert from "node:assert/strict";
import { createElement } from "react";
import { startDom } from "./start-react-env.ts";

test("first run moves focus through the link flow and removes its fields when going back", async () => {
  const { dom, close } = startDom();
  const { render, fireEvent, cleanup } = await import("@testing-library/react");
  const { FirstRunScreen } = await import("../src/screens/center/firstrun-view.tsx");
  let completions = 0;
  const join = async (_ticket: string) => {};
  try {
    const view = render(createElement(FirstRunScreen, { done: () => { completions++; }, join, prepare: async () => null, joins: "computer" }));
    const start = view.getByRole("button", { name: /^Start/ });
    assert.equal(dom.window.document.activeElement, start);
    fireEvent.click(view.getByRole("button", { name: /^Join my other computer/ }));
    const field = view.getByLabelText("Desktop ticket");
    assert.equal(dom.window.document.activeElement, field);
    fireEvent.click(view.getByRole("button", { name: "Back" }));
    assert.equal(field.isConnected, false);
    assert.equal(dom.window.document.activeElement, view.getByRole("button", { name: /^Start/ }));
    fireEvent.click(view.getByRole("button", { name: /^Join my other computer/ }));
    fireEvent.change(view.getByLabelText("Desktop ticket"), { target: { value: "ticket" } });
    fireEvent.click(view.getByRole("button", { name: "Link" }));
    await new Promise<void>(resolve => setImmediate(resolve));
    assert.equal(completions, 1);
  } finally {
    cleanup();
    close();
  }
});

test("first run on a server offers to join the user's devices", async () => {
  const { close } = startDom();
  const { render, fireEvent, cleanup } = await import("@testing-library/react");
  const { FirstRunScreen } = await import("../src/screens/center/firstrun-view.tsx");
  try {
    const view = render(createElement(FirstRunScreen, { done: () => {}, join: async () => {}, prepare: async () => null, joins: "devices" }));
    assert.ok(view.getByRole("button", { name: /^Start here/ }));
    fireEvent.click(view.getByRole("button", { name: /^Join your devices/ }));
    assert.ok(view.getByLabelText("Desktop ticket"));
  } finally {
    cleanup();
    close();
  }
});
