import { mock, test } from "node:test";
import assert from "node:assert/strict";
const document = { addEventListener() {}, hidden: false, visibilityState: "visible", documentElement: { dataset: {}, toggleAttribute() {} }, hasFocus: () => true };
Object.assign(globalThis, { document, window: { __TAURI__: { core: { Channel: class {}, invoke: () => new Promise(() => {}) }, webviewWindow: { getCurrentWebviewWindow: () => ({ listen: () => Promise.resolve(() => {}) }) } }, addEventListener() {} } });
// The app's read deadlines and retries would keep the test process running.
mock.timers.enable({ apis: ["setTimeout"] });
const { placeOf, takePlaces, takeSessionPlaces } = await import("../src/stores/agents/place.ts");
const { followAgent, paneRoot, startWorktrees, stopWorktrees } = await import("../src/stores/agentpane/worktree.ts");

const main = { folder: "/srv/project", main: "/srv/project", linked: false, branch: "main", origin: "" };
const linked = { ...main, folder: "/srv/project/.worktrees/fix", linked: true, branch: "fix" };
const row = { machine_id: "m", agent: "agy", id: "s", external: false };

// A session in Beep and its copy listed as outside Beep share an id, and the
// desktop can follow the place of both.
test("the place of the outside copy does not move the session in Beep", () => {
  takeSessionPlaces([{ ...row, place: linked }]);
  const asks = [{ agent: "agy", session: "s", external: true }];
  takePlaces({ views: [{ command: "agent_places", args: { machineId: "m", asks }, value: { kind: "found", places: [main] } }] });
  assert.deepEqual(placeOf(row), linked);
});

test("a pane open on the outside copy takes the place of the session once Beep runs it", () => {
  startWorktrees({ id: "r", machine_id: "m", agent: "codex", cwd: "/srv/project", external: true }, () => {}, () => false);
  takeSessionPlaces([{ machine_id: "m", agent: "codex", id: "r", external: false, place: linked }]);
  followAgent([], 0, null, false);
  assert.equal(paneRoot(), linked.folder);
  stopWorktrees();
});
