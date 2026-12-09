import test from "node:test";
import assert from "node:assert/strict";
import { canGiveToManager, sessionOffers } from "../src/stores/agents/sessionmenu-state.ts";

test("a running session can be stopped and closed", () => {
  assert.deepEqual(sessionOffers({ status: "working", external: false, agent: "claude" }), { stop: true, close: true, resume: false, delete: false });
});

test("an idle session can be closed but has no turn to stop", () => {
  assert.deepEqual(sessionOffers({ status: "idle", external: false, agent: "claude" }), { stop: false, close: true, resume: false, delete: false });
});

test("an ended session can be resumed", () => {
  assert.deepEqual(sessionOffers({ status: "ended", external: false, agent: "claude" }), { stop: false, close: false, resume: true, delete: true });
});

test("a session started outside Beep can be continued where its agent allows", () => {
  for (const status of ["working", "idle"]) {
    assert.deepEqual(sessionOffers({ status, external: true, agent: "claude" }), { stop: false, close: false, resume: true, delete: false });
  }

  assert.deepEqual(sessionOffers({ status: "ended", external: true, agent: "claude" }), { stop: false, close: false, resume: true, delete: true });
  assert.equal(sessionOffers({ status: "ended", external: true, agent: "other" }).resume, false);
});

test("only an ended session of a file-based harness can be deleted", () => {
  for (const agent of ["claude", "codex", "pi"]) {
    assert.equal(sessionOffers({ status: "ended", external: false, agent }).delete, true);
  }

  for (const agent of ["flsh", "opencode", "agy"]) {
    assert.equal(sessionOffers({ status: "ended", external: false, agent }).delete, false);
  }
});

test("a running session shows Close but not Delete", () => {
  for (const status of ["working", "idle", "asking", "starting", "waiting"]) {
    assert.equal(sessionOffers({ status, external: false, agent: "codex" }).delete, false);
  }
});

test("a machine this device cannot ask to delete is not offered Delete", () => {
  assert.equal(sessionOffers({ status: "ended", external: false, agent: "claude" }, false).delete, false);
});

const card = { id: "s1", machine_id: "box", status: "working", external: false };
const manager = { id: "m1", machine_id: "box", status: "working" };

test("a running session with no parent can be given to a running manager", () => {
  assert.equal(canGiveToManager(card, manager), true);
  assert.equal(canGiveToManager(card, null), false);
  assert.equal(canGiveToManager(card, { ...manager, id: "start:one" }), false);
});

test("a session that is the manager, ended, outside Beep, a reviewer, a manager or a child cannot be given", () => {
  assert.equal(canGiveToManager({ ...card, id: "m1" }, manager), false);
  assert.equal(canGiveToManager({ ...card, status: "ended" }, manager), false);
  assert.equal(canGiveToManager({ ...card, external: true }, manager), false);
  assert.equal(canGiveToManager({ ...card, reviewer: true }, manager), false);
  assert.equal(canGiveToManager({ ...card, assistant: true }, manager), false);
  assert.equal(canGiveToManager({ ...card, parent: { machine_id: "box", id: "m1", key: "m1" } }, manager), false);
  assert.equal(canGiveToManager({ ...card, id: "subagent:x" }, manager), false);
  assert.equal(canGiveToManager({ ...card, id: "start:x" }, manager), false);
});

test("a session the manager runs under cannot be given to it", () => {
  assert.equal(canGiveToManager(card, { ...manager, parent: { machine_id: "box", id: "s1", key: "k" } }), false);
  assert.equal(canGiveToManager(card, { ...manager, parent: { machine_id: "box", id: "x", key: "s1" } }), false);
  assert.equal(canGiveToManager(card, { ...manager, parent: { machine_id: "other", id: "s1", key: "s1" } }), true);
});
