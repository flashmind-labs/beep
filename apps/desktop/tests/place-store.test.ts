import { test } from "node:test";
import assert from "node:assert/strict";
const document = { addEventListener() {}, hidden: false, visibilityState: "visible", documentElement: { dataset: {}, toggleAttribute() {} }, hasFocus: () => true };
Object.assign(globalThis, { document, window: { __TAURI__: { core: { Channel: class {}, invoke: () => new Promise(() => {}) }, event: { listen: () => Promise.resolve(() => {}) } }, addEventListener() {} } });
const { placeOf, takePlaces, takeSessionPlaces } = await import("../src/stores/agents/place.ts");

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
