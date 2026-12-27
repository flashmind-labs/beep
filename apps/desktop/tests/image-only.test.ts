import { answers, bar, calls } from "./steer-env.ts";
import test from "node:test";
import assert from "node:assert/strict";
import { AG, type AgentPage, type AgentRow } from "../src/stores/agents/agents-state.ts";
import { setView } from "../src/stores/bar/core.ts";
import { sendAgentMessage } from "../src/parts/session/messages.ts";
import { stopAllWork } from "../src/parts/session/sessionmenu.ts";
import { MN, activateMentions, resetMentions, currentMentions } from "../src/stores/agents/mentions.ts";
import { disposeQueue } from "../src/parts/session/composer-ui.tsx";
import { disposeLogShell } from "../src/parts/session/log-shell.tsx";
import { showSessionBody } from "./session-frame-env.ts";
import { conversationKey } from "../src/stores/agents/conversation-state.ts";
import { getItem, resetUiStorage } from "../src/ui/storage.ts";
import type { Attached } from "../src/stores/agents/agentqueue.ts";

const png = { name: "shot.png", mime: "image/png", size: 8, data: "iVBORw0KGgo=", url: "data:image/png;base64,iVBORw0KGgo=", original: null };
Object.assign(globalThis, { getSelection: () => null, getComputedStyle: () => ({ rowGap: "0" }) });
function openSession(status: string): AgentPage {
  answers.outbox_attach = true;
  answers.outbox_cancel = true;
  disposeQueue();
  resetMentions();
  const previous = bar.querySelector<HTMLElement>("#agbody");
  if (previous) disposeLogShell(previous);
  const session: AgentRow = { machine_id: "m1", machine_name: "build-box", id: "s1", agent: "claude", cwd: "/srv/project", status, external: false, question: null };
  const page: AgentPage = { session, plan: [], entries: [], earlier: 0, error: null, queued: 0, turns: 0, usage: null };
  setView("agent");
  Object.defineProperty(document, "visibilityState", { configurable: true, value: "hidden" });
  Object.assign(AG, { open: { machine_id: "m1", agent: "claude", session: "s1" }, page, queue: [], note: "", att: [], flushing: false, inflight: null, stopping: null, tasks: [] });
  Object.assign(MN, { paths: [], uploads: [], ask: null });
  answers.agent_view = { ...page, session: { ...session, status: "idle" } };
  answers.agent_tasks = [];
  calls.length = 0;
  delete answers.agent_steer;
  showSessionBody(true);
  return page;
}
const field = () => bar.querySelector<HTMLTextAreaElement>("#agmsg")!;

function pendingRead() {
  let finish = () => {};
  const ready = new Promise<void>(resolve => { finish = resolve; });
  const batch = { local: true, paths: [] as string[], images: [] as Attached[], ready, failed: "", size: 0, done: 0 };
  MN.pending.add(batch);
  return {
    fail(message: string) { batch.failed = message; },
    finish() { MN.pending.delete(batch); finish(); },
    picture(image: typeof png) { batch.images.push(image); AG.att.push(image); },
    attach(path: string) {
      batch.paths.push(path);
      MN.paths.push(path);
      MN.files.set(path, { name: "report.txt", mime: "text/plain", size: 5, preview: null });
    },
  };
}

const later = async () => { for (let i = 0; i < 6; i++) await new Promise(resolve => setImmediate(resolve)); };
const attached = () => calls.filter(c => c.cmd === "outbox_attach").map(c => c.args as { token: string; read: { text: string; images: unknown[] } });

test("Stop all returns text and images to its session when navigation interrupts the drain", async t => {
  resetUiStorage();
  t.after(() => {
    resetUiStorage();
    delete answers.outbox_drain;
  });
  const { session } = openSession("working");
  activateMentions(session);
  const original = currentMentions();
  const drafts = [{ text: "Recover this draft", images: [png], files: [], mentions: [] }];
  let finish = (_drafts: typeof drafts) => {};
  answers.outbox_drain = new Promise<typeof drafts>(resolve => { finish = resolve; });
  const stopped = stopAllWork(session);

  openSession("idle");
  AG.open = { machine_id: "m1", agent: "claude", session: "s2" };
  field().value = "Other conversation";
  finish(drafts);
  await stopped;

  const sent = calls.filter(call => call.cmd === "agent_steer");
  assert.deepEqual(sent.map(call => call.args), [{ machineId: "m1", agent: "claude", session: "s1", steer: "stop_all", seen: null }]);
  assert.equal(getItem(`beep.promptDraft.v1.${conversationKey(session)}`), "Recover this draft");
  assert.deepEqual(original.images.map(image => image.name), [png.name]);
  assert.equal(field().value, "Other conversation");
  assert.deepEqual(AG.att, []);
});

test("a message whose file did not upload is cancelled and put back in the field", async () => {
  openSession("idle");
  answers.agent_steer = [];
  calls.length = 0;
  const read = pendingRead(), input = field();
  input.value = "Describe this";
  await sendAgentMessage();

  read.fail("report.txt did not upload: the machine is offline");
  read.finish();
  await later();

  assert.deepEqual(attached(), []);
  assert.equal(calls.filter(c => c.cmd === "outbox_cancel").length, 1);
  assert.equal(input.value, "Describe this");
  assert.equal(AG.attError, "report.txt did not upload: the machine is offline");
});
