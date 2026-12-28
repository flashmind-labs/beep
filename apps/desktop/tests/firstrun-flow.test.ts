import test from "node:test";
import assert from "node:assert/strict";
import { getItem, resetUiStorage } from "../src/ui/storage.ts";
import { startDom } from "./start-react-env.ts";

test("first run remembers Start and closes the screen when another machine is linked", async () => {
  resetUiStorage();
  let machines = ["local"];
  const { dom, close } = startDom(async cmd => cmd === "list_machines" ? machines : cmd === "build_capabilities" ? { local_host: true, metrics_recording: true, autostart: true, image_clipboard: true, desktop_control: true, option_taps: true, native_files: true, syncthing: true, plugins: true, forwards: true, app_window: true, own_window: false, notices: false, voice: true, reports: true, login_sessions: false, assistants: false, auto_projects: false } : null);
  const { act, fireEvent, screen, cleanup, waitFor } = await import("@testing-library/react");
  const { firstRun } = await import("../src/screens/center/firstrun.tsx");
  try {
    await act(async () => { await firstRun(); });
    const start = screen.getByRole("button", { name: /^Start/ });
    assert.equal(dom.window.document.activeElement, start);
    // Start looks for this computer first, then leaves when it has nothing to set up.
    fireEvent.click(start);
    await waitFor(() => assert.equal(getItem("beep.firstRunDone"), "1"));
    assert.equal(dom.window.document.querySelector(".fr-scrim"), null);
    // Linked, with the mesh still opening: the screen never shows.
    resetUiStorage();
    machines = [];
    const store = await import("../src/stores/machines/machine-store.ts");
    store.MACHINES.list = null;
    const linked = act(async () => { await firstRun(); });
    for (let i = 0; i < 5; i++) await new Promise(done => setImmediate(done));
    assert.equal(dom.window.document.querySelector(".fr-scrim"), null);
    // The push that follows the mesh opening ends the wait.
    store.MACHINES.list = [{ id: "local" }, { id: "other" }] as never;
    for (const f of store.machinesChanged) f();
    await linked;
    assert.equal(getItem("beep.firstRunDone"), "1");
    assert.equal(dom.window.document.querySelector(".fr-scrim"), null);
  } finally {
    cleanup();
    close();
  }
});
