import { startDom } from "./start-react-env.ts";
import test from "node:test";
import assert from "node:assert/strict";

// Exercise Router-backed views as client code in jsdom.
process.env.NODE_ENV = "test";

test("a draft kept from before another device saved is sent as an edit of the version it began from", async () => {
  const version = (n: number) => ({ version: n, text: `v${n}`, note: "", saved_at: 0 });
  let newest = version(3);
  const bases: unknown[] = [];
  const { dom, close } = startDom(async (cmd, args) => {
    if (cmd === "instructions_get") return newest;
    if (cmd === "instructions_save") { bases.push(args.base); if (args.base !== newest.version) throw "Version 4 was saved since. Load it, then edit again."; return { ...version(5), text: args.text }; }
    return null;
  });
  const { act, fireEvent, screen, waitFor, cleanup } = await import("@testing-library/react");
  const { invoke } = await import("../src/ui/tauri.ts");
  const { instructionsPage } = await import("../src/screens/settings/instructions.tsx");
  const view = instructionsPage({ invoke, ago: () => "recent", openSettings() {} });
  const host = dom.window.document.getElementById("host");
  assert.ok(host);
  try {
    await act(async () => { await view.mount(host, null); });
    await waitFor(() => assert.equal((screen.getByLabelText("Your instructions") as HTMLTextAreaElement).value, "v3"));
    fireEvent.change(screen.getByLabelText("Your instructions"), { target: { value: "my draft" } });
    act(() => view.unmount?.());
    newest = version(4);
    await act(async () => { await view.mount(host, null); });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Save" })); });
    assert.deepEqual(bases, [3]);
    assert.ok(screen.getByText(/Version 4 was saved on another device/));
    assert.equal((screen.getByLabelText("Your instructions") as HTMLTextAreaElement).value, "my draft");

    // Said once, so the next Save is meant.
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Save" })); });
    assert.deepEqual(bases, [3, 4]);
  } finally {
    act(() => view.unmount?.()); cleanup(); close();
  }
});
