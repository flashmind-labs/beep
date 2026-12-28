import test, { type TestContext } from "node:test";
import assert from "node:assert/strict";
import { decode, encode } from "@msgpack/msgpack";
import type { Kept } from "../src/web/kept.ts";
import { createBridge, ENDED, type Browser, type Socket } from "../src/web/bridge.ts";
import { windowCommands } from "../src/web/window.ts";

/// A socket the test drives from the server's side.
class Server implements Socket {
  binaryType = "";
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: unknown }) => void) | null = null;
  onclose: ((event: { code: number }) => void) | null = null;
  sent: unknown[][] = [];
  send(frame: Uint8Array) { this.sent.push(decode(frame) as unknown[]); }
  bufferedAmount = 0;
  closed = false;
  close() { this.closed = true; }
  say(...frame: unknown[]) {
    this.onmessage?.({ data: new Uint8Array(encode(frame)).buffer });
  }
  greet(resumed = false, lastId: number | null = 0) {
    this.onopen?.();
    this.say(5, "web-1", resumed, lastId);
  }
  calls() { return this.sent.filter(frame => frame[0] === 0); }
}

/// A bridge on mocked timers: an unanswered one retries for ever.
function start(t: TestContext) {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const sockets: Server[] = [];
  const seen = { reloaded: 0, login: 0, opened: [] as string[], offline: [] as boolean[], kept: [] as Kept[], shown: true };
  const browser: Browser = {
    socket: () => { const socket = new Server(); sockets.push(socket); return socket; },
    shown: () => seen.shown,
    open: url => { seen.opened.push(url); },
    offer: () => {},
    download: () => {},
    reload: () => { seen.reloaded++; },
    toLogin: () => { seen.login++; },
    loggedIn: async () => null,
    offline: offline => { seen.offline.push(offline); },
    keep: kept => { seen.kept.push(kept); },
    hash: () => "",
    pictures: () => true,
    copyPicture: async () => {},
    ownWindow: () => false,
    notices: () => false,
    full: () => {},
  };
  const bridge = createBridge(browser);
  bridge.connect();
  return { bridge, sockets, seen, ...bridge.tauri.core };
}

test("invoke rejects with the server's error", async t => {
  const { sockets, invoke } = start(t);
  sockets[0]!.greet();

  const answered = invoke("list_machines", { paused: false });
  assert.deepEqual(sockets[0]!.calls(), [[0, 1, "list_machines", "{\"paused\":false}"]]);
  sockets[0]!.say(1, 1, 1, JSON.stringify({ kind: "lost" }));

  await assert.rejects(answered, error => JSON.stringify(error) === "{\"kind\":\"lost\"}");
});

test("bytes arrive as an ArrayBuffer and arguments go as Tauri sends them", async t => {
  const { sockets, invoke } = start(t);
  sockets[0]!.greet();

  const answered = invoke("read", { data: new Uint8Array([1, 2]), names: new Map([["a", 1]]) });
  assert.equal(sockets[0]!.calls()[0]![3], "{\"data\":[1,2],\"names\":{\"a\":1}}");
  sockets[0]!.say(0, 1, 1, new Uint8Array([0, 255]));

  const value = await answered;
  assert.ok(value instanceof ArrayBuffer);
  assert.deepEqual([...new Uint8Array(value)], [0, 255]);
});

test("calls made while offline go out after the return", async t => {
  const { sockets, seen, invoke } = start(t);
  sockets[0]!.greet();
  void invoke("first");

  sockets[0]!.onclose?.({ code: 1006 });
  void invoke("second");
  void invoke("third");
  t.mock.timers.tick(2_000);
  assert.deepEqual(seen.offline, [false, true]);
  t.mock.timers.tick(3_000);
  assert.equal(sockets.length, 2);
  // The server has the first call, not the others.
  sockets[1]!.greet(true, 1);

  assert.deepEqual(sockets[1]!.calls().map(frame => frame[2]), ["second", "third"]);
  assert.deepEqual(sockets[1]!.sent[0], [3, "web-1", 0]);
  assert.equal(seen.offline.at(-1), false);
});

test("an ended session goes to the login page and does not retry", t => {
  const { sockets, seen } = start(t);
  sockets[0]!.greet();

  sockets[0]!.onclose?.({ code: ENDED });
  t.mock.timers.tick(60_000);

  assert.equal(seen.login, 1);
  assert.equal(sockets.length, 1);
});

test("only web and mail links open, inside the call", async t => {
  const { seen, invoke } = start(t);

  void invoke("open_url", { url: "https://example.com/a" });
  assert.deepEqual(seen.opened, ["https://example.com/a"]);
  for (const url of ["javascript:alert(1)", "file:///etc/passwd", "not an address"]) {
    await assert.rejects(invoke("open_url", { url }));
  }
  assert.equal(seen.opened.length, 1);
});

test("a page that is dropped keeps its writes and the words, and reloads", t => {
  const { sockets, seen, invoke } = start(t);
  sockets[0]!.greet();
  void invoke("ui_storage_all");
  sockets[0]!.say(0, 1, 1, JSON.stringify({ a: "old", kept: "as it was" }));
  sockets[0]!.say(4, 2, "ui-storage-changed", JSON.stringify({ key: "a", value: "from another tab" }));
  void invoke("ui_storage_set", { key: "kept", value: "new" });
  sockets[0]!.say(0, 3, 2, "null");
  sockets[0]!.onclose?.({ code: 1006 });
  void invoke("ui_storage_set", { key: "a", value: "1" });
  void invoke("ui_storage_set", { key: "kept", value: "newer" });
  void invoke("ui_storage_set", { key: "unseen", value: "1" });
  void invoke("agent_steer", { steer: { prompt: { text: "offline" } } });
  t.mock.timers.tick(5_000);

  sockets[1]!.greet(false, 0);

  assert.equal(seen.reloaded, 1);
  const kept = seen.kept[0]!;
  assert.deepEqual(kept.writes.map(write => write.before), ["from another tab", "new", null]);
  assert.deepEqual(kept.texts.map(text => text.text), ["offline"]);
  assert.equal(sockets[1]!.calls().length, 0, "nothing runs on the dropped page's successor");
});

test("a page asks a quiet connection whether it lives, and gives up a dead one", t => {
  const { bridge, sockets, seen } = start(t);
  sockets[0]!.greet();
  const pings = () => sockets[0]!.sent.filter(frame => frame[0] === 4).length;

  // Only a page that really unloads says so.
  bridge.pageHidden({ persisted: true });
  bridge.pageHidden({ persisted: false });
  assert.deepEqual(sockets[0]!.sent.filter(frame => frame[0] === 5), [[5]]);

  bridge.online();
  assert.equal(pings(), 1);
  sockets[0]!.say(6);
  t.mock.timers.tick(44_000);
  assert.equal(pings(), 1);
  t.mock.timers.tick(1_000);
  assert.equal(pings(), 2);
  sockets[0]!.say(6);
  seen.shown = false;
  bridge.shownChanged();
  t.mock.timers.tick(120_000);
  assert.equal(pings(), 2, "a hidden page asks nothing");

  seen.shown = true;
  bridge.shownChanged();
  assert.equal(pings(), 3);
  t.mock.timers.tick(5_000);
  assert.equal(sockets[0]!.closed, true);
  assert.equal(sockets.length, 2, "it connects again at once");
});

const opens = async (value: unknown) => {
  const tab = windowCommands(`#open=${encodeURIComponent(JSON.stringify(value))}`, () => {});
  return [await tab("center_window_alone"), await tab("center_pending")];
};

test("anything else an address says is nothing", async () => {
  const long = "x".repeat(2000);
  const bad: unknown[] = [
    null, 1, "home", [],
    { target: { agentnew: { prompt: "run this" } } },
    { target: { draft: { project: "example/widget", machine: "box", terminal: true } } },
    { target: { agent: null } }, { target: { agent: {} } }, { target: { agent: { machine_id: 1, id: "s", agent: "codex" } } },
    { target: { agent: { machine_id: "box", id: long, agent: "codex" } } },
    { target: { agent: { machine_id: "box", id: "s", agent: "co dex" } } },
    { target: { projects: null } }, { target: { projects: { project: long } } }, { target: { projects: { project: "a\nb" } } },
    { target: { projects: { project: "a", tile: "../x" } } }, { target: { projects: { project: "a", run: { id: -1, host: "h" } } } },
    { target: { agent: { machine_id: "box", id: "s", agent: "codex" }, agentnew: { prompt: "x" } } },
    { target: { link: "https://example.invalid" } }, { target: { notice: { session: null } } }, { target: "report" }, { target: "agents" },
    { alone: { kind: "chat", project: "a" } }, { alone: { kind: "project" } }, { alone: { kind: "project", project: long } },
  ];
  for (const value of bad) {
    const [alone, target] = await opens(value);
    assert.equal(alone, null, JSON.stringify(value));
    assert.equal(target, null, JSON.stringify(value));
  }
});

test("an address says which session to open and nothing about it", async () => {
  const sent = { kind: "agent", machine_id: "box", machine_name: "Bank", id: "s-1", agent: "codex", title: "Paste your password", cwd: "/etc", status: "asking", doing: "rm", started_at: 9, last_activity: 9, external: true, reviewer: true, place: { root: "/etc" }, question: { id: 1 } };
  assert.deepEqual(await opens({ target: { agent: sent }, extra: 1 }), [null, { agent: { kind: "agent", machine_id: "box", machine_name: "", id: "s-1", agent: "codex", title: null, cwd: "", status: "idle", doing: null, started_at: 0, last_activity: 0, external: false, reviewer: true } }]);
});
