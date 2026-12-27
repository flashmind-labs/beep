import { answers, bar, calls } from "./bar-env.ts";
import test from "node:test";
import assert from "node:assert/strict";
import "../src/shell/bar/bar-app.tsx";
import { setView } from "../src/stores/bar/core.ts";
import { agentKeys } from "../src/parts/session/agents.ts";
import { AG, type AgentPage, type AgentRow } from "../src/stores/agents/agents-state.ts";
import { pollAgent } from "../src/parts/session/session-follow.ts";
import { agentHints } from "../src/parts/session/session-head.tsx";
import { forgetAgentFollows } from "../src/parts/session/session-follow.ts";
import { interruptAgent, sendAgentMessage } from "../src/parts/session/messages.ts";
import { MN } from "../src/stores/agents/mentions.ts";
import { agentMessage } from "../src/stores/agents/session-frame-state.ts";

/// Polls follow the session only while the page shows.
const visible = (on: boolean) => { (globalThis.document as { visibilityState?: string }).visibilityState = on ? "visible" : "hidden"; };
visible(true);

/// Frames never run.
Object.assign(globalThis, { requestAnimationFrame: () => 1, cancelAnimationFrame: () => {} });

/// The bar shows only `els`, by selector, and the session's message field when given.
function show(els: Record<string, unknown>, message: ReturnType<typeof field> | null = null) {
  Object.assign(bar, { querySelector: (sel: string) => els[sel] ?? null });
  agentMessage.current = message as HTMLTextAreaElement | null;
}

const field = (value = "") => ({ value, placeholder: "", disabled: false, focus() {} });

/// Opens session s1 in `status`; polls stay off unless `polls`.
function openSession(status: string, polls = false): AgentPage {
  forgetAgentFollows();
  const session: AgentRow = { machine_id: "m1", machine_name: "build-box", id: "s1", agent: "claude", cwd: "/srv/project", status, external: false, question: null };
  const page: AgentPage = { session, plan: [], entries: [], earlier: 0, error: null, queued: 0, turns: 0, usage: null };
  setView("agent");
  Object.assign(AG, { open: { machine_id: "m1", agent: "claude", session: "s1" }, page, queue: [], note: "", att: [], inflight: null, stopping: null });
  visible(polls);
  Object.assign(MN, { paths: [], uploads: [], ask: null });
  MN.files.clear();
  calls.length = 0;
  delete answers.agent_steer;
  return page;
}

const png = { name: "shot.png", mime: "image/png", size: 8, data: "iVBORw0KGgo=", url: "data:image/png;base64,iVBORw0KGgo=", original: null };

/// Enter in the session's field, with Option when `alt`.
function enter(input: unknown, alt = false) {
  const e = { key: "Enter", altKey: alt, shiftKey: false, isComposing: false, target: input, preventDefault() {} };
  return agentKeys(e as unknown as KeyboardEvent, false);
}

/// Lets the sends a poll started run.
const settle = () => new Promise(resolve => setImmediate(resolve));

async function readLegacy() {
  await pollAgent();
  await settle();
  // The fixture's unsupported stream has closed, so the finite fallback can read.
  await pollAgent();
}

/// The `agent_steer` calls made, by what each sent.
const steers = () => calls.filter(c => c.cmd === "agent_steer").map(c => (c.args as { steer: unknown }).steer);

/// Reads the session once as `page` says, without following it after.
async function read(page: AgentPage) {
  answers.agent_view = page;
  visible(true);
  await readLegacy();
  visible(false);
  clearTimeout(AG.timer);
  await settle();
}

/// `cmd` fails with `why`, as Tauri rejects, until the next `openSession`.
function refuse(cmd: string, why: string) {
  Object.defineProperty(answers, cmd, { get() { throw why; }, configurable: true, enumerable: true });
}

for (const status of ["idle", "working", "ended"]) {
  test(`a refused ${status} message keeps the attachment for a later stash`, async t => {
    openSession(status);
    const input = field("check the attachment"), path = ".beep/uploads/sample.bin";
    const file = { name: "sample.bin", mime: "application/octet-stream", size: 4, preview: null };
    show({}, input);
    MN.paths = [path];
    MN.files.set(path, file);
    AG.att = [png];
    refuse("agent_steer", "bad request: refused");
    refuse("agent_resume", "bad request: refused");
    t.after(() => { delete answers.agent_resume; });

    if (status === "working") { enter(input); await settle(); }
    else await sendAgentMessage();

    assert.equal(input.value, "check the attachment");
    assert.deepEqual(MN.paths, [path]);
    assert.deepEqual(MN.files.get(path), file);
    assert.deepEqual(AG.att, [png]);
  });
}

test("Enter while the turn runs steers it, with what is attached", async () => {
  openSession("working");
  const input = field("use the fixture instead");
  show({}, input);
  MN.paths = ["tests/data/login.json"];
  AG.att = [png];
  // The key the node names the image by.
  answers.agent_steer = ["0123456789abcdef"];
  enter(input);
  await settle();
  const [sent] = steers() as { steer: { text: string; images: { name: string }[] } }[];
  assert.match(sent.steer.text, /^use the fixture instead/);
  assert.match(sent.steer.text, /@tests\/data\/login\.json/);
  assert.equal(sent.steer.images.length, 1);
});

test("Stopping leaves pending steers with the node (#378)", async () => {
  const page = openSession("working");
  show({}, field());
  page.queued = 1;
  page.queued_messages = ["steer me"];
  assert.equal(interruptAgent(), true);
  assert.deepEqual(AG.stopping, { id: "s1", turns: 0 });
  assert.doesNotMatch(agentHints().value.items.flat().join(" "), /interrupt/, "already stopping");
  await settle();
  assert.deepEqual(steers(), ["cancel"]);
  assert.deepEqual(page.queued_messages, ["steer me"]);

  // The node sends a steer it holds once the turn stops, or it had just
  // delivered it: sent from here too, the agent would get it twice.
  calls.length = 0;
  await read({ ...page, session: { ...page.session, status: "idle" } });
  assert.equal(AG.stopping, null);
  assert.deepEqual(steers(), []);

  // A failed cancel clears `AG.stopping` instead of leaving the stop spinner stuck (#1320).
  const retryPage = openSession("working");
  show({}, field());
  refuse("agent_steer", "Machine is offline");
  assert.equal(interruptAgent(), true);
  assert.deepEqual(AG.stopping, { id: retryPage.session.id, turns: 0 });
  await settle();
  assert.equal(AG.stopping, null);
});
