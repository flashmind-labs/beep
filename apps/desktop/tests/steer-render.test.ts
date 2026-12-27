import { answers, bar, calls, emit } from "./steer-env.ts";
import test from "node:test";
import assert from "node:assert/strict";
import { setView } from "../src/stores/bar/core.ts";
import { AG, type AgentPage } from "../src/stores/agents/agents-state.ts";
import { drawAgentBody } from "../src/parts/session/logview.tsx";
import { disposeLogShell } from "../src/parts/session/log-shell.tsx";
import { answerAgentQuestion, answerFirst, drawQueue, editQueued } from "../src/parts/session/messages.ts";
import { disposeQueue } from "../src/parts/session/composer-ui.tsx";
import { forgetAgentFollows } from "../src/parts/session/session-follow.ts";
import { MN } from "../src/stores/agents/mentions.ts";
import { showSessionBody } from "./session-frame-env.ts";

function setup() {
  const previous = bar.querySelector<HTMLElement>("#agbody");
  if (previous) disposeLogShell(previous);
  globalThis.getSelection = () => null;
  globalThis.getComputedStyle = () => ({ rowGap: "0" }) as CSSStyleDeclaration;
  Object.defineProperty(document, "visibilityState", { configurable: true, value: "hidden" });
  setView("agent");
  const page: AgentPage = {
    session: { machine_id: "m1", machine_name: "build-box", id: "steer-render", agent: "claude", cwd: "/srv/project", status: "working", external: false, question: null },
    entries: [{ kind: "user", text: "Check the build" }, { kind: "other", text: "Compacting the conversation" }],
    earlier: 0, plan: [], error: null, queued: 0, turns: 0, usage: null,
  };
  Object.assign(AG, {
    open: { machine_id: "m1", agent: "claude", session: "steer-render" }, page,
    outbox: [], att: [], note: "", child: null, held: 0, stopping: null,
  });
  Object.assign(MN, { paths: [], uploads: [] });
  showSessionBody(true);
  const input = bar.querySelector("#agmsg")!;
  assert.ok(input instanceof HTMLTextAreaElement);
  input.value = "Use the existing fixture";
  calls.length = 0;
  return { page, input };
}


test("editing a steer the node holds drops the node's steers, sends the others again and restores its text", async t => {
  const { page, input } = setup();
  input.value = "";
  answers.agent_steer = [];
  t.after(() => { forgetAgentFollows(); delete answers.agent_steer; });
  page.queued = 3;
  page.queued_messages = ["First one", "Use the existing fixture\n[Image: shot.png]", "Third one"];
  const sent = (id: number, text: string, images: string[], keys: string[]) => ({ id, how: "steer", text, images, keys, state: "sent", reason: null });
  emit("outbox-changed", { machine_id: "m1", agent: "claude", session: "steer-render", revision: 1, rows: [], sent: [sent(1, "First one", [], []), sent(2, "Use the existing fixture", ["shot.png"], ["3f8a91c20b4e7d12"]), sent(3, "Third one", [], [])], resumed: null, pick: null });
  drawQueue();
  assert.equal(bar.querySelectorAll("#agqueue .it.steer").length, 3);
  calls.length = 0;
  await editQueued(1, true);
  assert.deepEqual(calls.filter(call => call.cmd === "agent_steer").map(call => JSON.stringify((call.args as { steer: unknown }).steer)), [
    JSON.stringify({ drop_steers: { waiting: ["Use the existing fixture\n[Image: shot.png]", "First one", "Third one"] } }),
    JSON.stringify({ steer: { text: "First one" } }),
    JSON.stringify({ steer: { text: "Third one" } }),
  ]);
  assert.equal(input.value, "Use the existing fixture");
});

/// The steers the node holds, as the open session's last update lists them.

test("stale displayed approvals cannot answer a replacement question or changed options", async t => {
  const { page } = setup();
  t.after(() => { disposeQueue(); forgetAgentFollows(); });
  page.session.question = { id: 1, text: "Run this?", detail: null, options: [{ id: "yes", name: "Allow", allow: true }] };
  drawAgentBody();
  const old = bar.querySelector<HTMLButtonElement>("[data-agopt='0']"); assert.ok(old); old.focus();
  page.session.question = { id: 2, text: "Delete this?", detail: null, options: [{ id: "delete", name: "Delete", allow: true }] };
  drawAgentBody(undefined, true);
  await answerAgentQuestion(0, old.dataset.agquestion ?? "");
  assert.equal(calls.filter(call => call.cmd === "center_answer_agent").length, 0);
  const current = bar.querySelector<HTMLButtonElement>("[data-agopt='0']"); assert.ok(current); current.focus();
  page.session.question.options[0] = { id: "other", name: "Other", allow: true };
  drawAgentBody(undefined, true);
  assert.equal(answerFirst(true), true);
  assert.equal(calls.filter(call => call.cmd === "center_answer_agent").length, 0);
  const updated = bar.querySelector<HTMLButtonElement>("[data-agopt='0']"); assert.ok(updated);
  await answerAgentQuestion(0, updated.dataset.agquestion ?? "");
  const sent = calls.filter(call => call.cmd === "center_answer_agent");
  assert.equal(sent.length, 1);
  assert.equal((sent[0].args as { question: number; reply: string }).question, 2);
  assert.equal((sent[0].args as { question: number; reply: string }).reply, "other");
});
