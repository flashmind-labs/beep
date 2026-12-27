import test, { type TestContext } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { decode, encode } from "@msgpack/msgpack";
import { JSDOM } from "jsdom";
import type { Kept } from "../src/web/kept.ts";
import { createBridge, ENDED, FULL, offer, randomUUID, type Browser, type Socket } from "../src/web/bridge.ts";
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
  const seen = { reloaded: 0, login: 0, opened: [] as string[], offline: [] as boolean[], kept: [] as Kept[], status: [] as string[], shown: true, full: false, downloads: [] as string[][], offered: [] as string[] };
  const browser: Browser = {
    socket: () => { const socket = new Server(); sockets.push(socket); return socket; },
    shown: () => seen.shown,
    open: url => { seen.opened.push(url); },
    offer: url => { seen.offered.push(url); },
    download: (url, name) => { seen.downloads.push([url, name]); },
    reload: () => { seen.reloaded++; },
    toLogin: () => { seen.login++; },
    loggedIn: async () => null,
    offline: offline => { seen.offline.push(offline); },
    keep: kept => { if (seen.full) throw new Error("full"); seen.kept.push(kept); },
    hash: () => "",
    pictures: () => true,
    copyPicture: async () => {},
    full: () => { seen.status.push("full"); },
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

test("a channel ends after its last message", t => {
  const { bridge, sockets, invoke, Channel } = start(t);
  const socket = sockets[0]!;
  socket.greet();
  const heard: unknown[] = [];
  const channel = new Channel();
  channel.onmessage = message => heard.push(message);
  void invoke("follow", { onEvent: channel });
  assert.equal(socket.calls()[0]![3], `{"onEvent":"__CHANNEL__:${channel.id}"}`);
  // A callback of the page's own, as `indexedChannel` registers.
  const raw: unknown[] = [];
  const id = bridge.internals.transformCallback(call => raw.push(call));

  socket.say(2, 1, channel.id, 1, "\"second\"");
  socket.say(3, 2, channel.id, 3);
  socket.say(2, 3, channel.id, 0, "\"first\"");
  // Sent again after a lost connection.
  socket.say(2, 3, channel.id, 0, "\"first\"");
  assert.deepEqual(heard, ["first", "second"]);
  socket.say(2, 4, channel.id, 2, "\"third\"");
  socket.say(2, 5, channel.id, 3, "\"after the end\"");
  socket.say(3, 6, id, 0);

  assert.deepEqual(heard, ["first", "second", "third"]);
  assert.deepEqual(raw, [{ end: true, index: 0 }]);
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

test("the server is told what arrived, and a page it dropped reloads", t => {
  const { sockets, seen } = start(t);
  sockets[0]!.greet();
  sockets[0]!.say(4, 1, "notes", "null");
  sockets[0]!.say(4, 2, "notes", "null");
  t.mock.timers.tick(200);
  assert.deepEqual(sockets[0]!.sent.at(-1), [2, 2]);

  sockets[0]!.onclose?.({ code: 1006 });
  t.mock.timers.tick(5_000);
  sockets[1]!.greet(false);

  assert.equal(seen.reloaded, 1);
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

test("a file the server offers downloads, and only from the server", t => {
  const { sockets, seen } = start(t);
  sockets[0]!.greet();

  sockets[0]!.say(4, 1, "web-download", JSON.stringify({ url: "/download/ab01", name: "build.log" }));
  sockets[0]!.say(4, 2, "web-download", JSON.stringify({ url: "https://example.com/x", name: "x" }));
  sockets[0]!.say(4, 3, "web-download", JSON.stringify({ url: "//example.com/download/x", name: "x" }));
  assert.deepEqual(seen.downloads, [["/download/ab01", "build.log"]]);

  sockets[0]!.say(4, 4, "web-open", JSON.stringify({ url: "https://github.com/login/device" }));
  sockets[0]!.say(4, 5, "web-open", JSON.stringify({ url: "javascript:alert(1)" }));
  assert.deepEqual(seen.offered, ["https://github.com/login/device"]);
});

test("a picture saves as a download, with no call to the server", async t => {
  const { sockets, seen, invoke } = start(t);
  sockets[0]!.greet();

  assert.equal(await invoke("save_picture", { name: "a/b/chart.png", url: "data:image/png;base64,AA==" }), "Downloads/chart.png");
  assert.deepEqual(seen.downloads, [["data:image/png;base64,AA==", "chart.png"]]);
  await assert.rejects(invoke("save_picture", { name: "x", url: "https://example.com/x.png" }));
  assert.deepEqual(sockets[0]!.calls(), []);
});

test("blocked links wait in lines of their own, and each can be dismissed", t => {
  const dom = new JSDOM("<!doctype html><body>");
  const globals = globalThis as unknown as Record<string, unknown>;
  globals.document = dom.window.document;
  globals.window = { open: () => null };
  t.after(() => { delete globals.document; delete globals.window; });
  const { body } = dom.window.document;
  const links = () => [...body.querySelectorAll("a")].map(link => link.href);

  offer("https://example.com/one");
  offer("https://example.com/two");

  assert.equal(body.children.length, 1, "one stack, so no line covers another");
  assert.deepEqual(links(), ["https://example.com/one", "https://example.com/two"]);
  body.querySelector<HTMLButtonElement>("button[aria-label=Dismiss]")!.click();
  assert.deepEqual(links(), ["https://example.com/two"]);
  body.querySelector<HTMLButtonElement>("button[aria-label=Dismiss]")!.click();
  assert.equal(body.children.length, 0);
});

test("only the last three blocked links stay, and the rest are counted", t => {
  const dom = new JSDOM("<!doctype html><body>");
  const globals = globalThis as unknown as Record<string, unknown>;
  globals.document = dom.window.document;
  globals.window = { open: () => null };
  t.after(() => { delete globals.document; delete globals.window; });
  const { body } = dom.window.document;
  const links = () => [...body.querySelectorAll("a")].map(link => link.href);
  const dismiss = () => body.querySelector<HTMLButtonElement>("button[aria-label=Dismiss]")!.click();

  for (const name of ["1", "2", "3"]) offer(`https://example.com/${name}`);
  assert.doesNotMatch(body.textContent ?? "", /more/);

  offer("https://example.com/4");
  assert.deepEqual(links(), ["https://example.com/2", "https://example.com/3", "https://example.com/4"]);
  assert.match(body.textContent ?? "", /1 more link was blocked\./);

  offer("https://example.com/5");
  assert.equal(links().length, 3);
  assert.match(body.textContent ?? "", /2 more links were blocked\./);

  for (let left = 3; left > 0; left--) dismiss();
  assert.equal(body.children.length, 0, "the count goes with the lines");
  offer("https://example.com/6");
  assert.doesNotMatch(body.textContent ?? "", /more/, "and starts again");
});

/// Drops the connection and comes back to a server that dropped the page.
function startOver(t: TestContext, sockets: Server[]) {
  sockets.at(-1)!.onclose?.({ code: 1006 });
  t.mock.timers.tick(5_000);
  sockets.at(-1)!.greet(false, 0);
}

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

test("a page that cannot keep anything still reloads", t => {
  const { sockets, seen } = start(t);
  sockets[0]!.greet();
  seen.full = true;

  startOver(t, sockets);

  assert.equal(seen.reloaded, 1);
});

test("a page asks a quiet connection whether it lives, and gives up a dead one", t => {
  const { bridge, sockets, seen } = start(t);
  sockets[0]!.greet();
  const pings = () => sockets[0]!.sent.filter(frame => frame[0] === 4).length;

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

test("a connection with bytes waiting is given up once none of them leave", t => {
  const { bridge, sockets } = start(t);
  sockets[0]!.greet();
  sockets[0]!.bufferedAmount = 5_000;

  bridge.online();
  sockets[0]!.bufferedAmount = 4_000;
  t.mock.timers.tick(5_000);
  assert.equal(sockets[0]!.closed, false, "they are leaving");
  t.mock.timers.tick(5_000);
  assert.equal(sockets[0]!.closed, true, "they stopped");
});

test("a large frame on a slow link is given longer each time", t => {
  const { bridge, sockets } = start(t);
  sockets[0]!.greet();
  bridge.online();
  t.mock.timers.tick(5_000);
  sockets[1]!.greet(true, 0);

  bridge.online();
  t.mock.timers.tick(9_000);
  assert.equal(sockets[1]!.closed, false);
  t.mock.timers.tick(1_000);
  assert.equal(sockets[1]!.closed, true);
});

test("a page with no room says so and tries again", t => {
  const { sockets, seen } = start(t);

  sockets[0]!.onclose?.({ code: FULL });
  t.mock.timers.tick(5_000);

  assert.deepEqual(seen.status, ["full"]);
  assert.equal(sockets.length, 2);
});

test("a reply that does not parse rejects its call", async t => {
  const { sockets, invoke } = start(t);
  sockets[0]!.greet();

  const answered = invoke("list_machines");
  sockets[0]!.say(0, 1, 1, "{not json");

  await assert.rejects(answered);
});

test("a frame that comes in pieces is one frame", async t => {
  const { bridge, sockets, invoke } = start(t);
  sockets[0]!.greet();
  const answered = invoke("agent_file");
  const whole = encode([0, 1, 1, JSON.stringify("x".repeat(100))]);

  sockets[0]!.say(7, 1, false, whole.slice(0, 40));
  // Sent again after a lost connection.
  sockets[0]!.say(7, 1, false, whole.slice(0, 40));
  bridge.online();
  sockets[0]!.say(7, 2, true, whole.slice(40));

  assert.equal(await answered, "x".repeat(100));
});

test("a page over plain HTTP still makes version 4 ids", () => {
  const ids = new Set(Array.from({ length: 100 }, randomUUID));

  assert.equal(ids.size, 100);
  for (const id of ids) assert.match(id, /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
});

test("web.html is center.html with the bridge in place of the app", () => {
  const read = (name: string) => readFileSync(new URL(`../dist/${name}`, import.meta.url), "utf8");

  // A browser tab has an icon of its own, and the bridge adds the keyboard's viewport key.
  assert.equal(read("web.html").replace(/<link rel="icon"[^>]*>\n/, ""),
    read("center.html").replace("src=\"center.js\"", "src=\"bridge.js\"").replace(", interactive-widget=resizes-content", ""));
});

test("a window of its own is a tab of its own, which opens on what its address names", async () => {
  const opened: string[] = [];
  const main = windowCommands("", url => { opened.push(url); });
  const alone = { kind: "project", project: "example/widget" }, target = { projects: { project: "example/widget", tile: null, run: null } };
  await main("center_open_window", { alone, target });
  assert.equal(opened.length, 1);

  const tab = windowCommands(opened[0].slice(1), () => {});
  assert.deepEqual(await tab("center_window_alone"), alone);
  assert.deepEqual(await tab("center_pending"), target);
  assert.equal(await tab("center_pending"), null);
  assert.equal(await main("center_window_alone"), null);
  assert.equal(await main("center_open_other", { project: "example/widget" }), false);
  assert.equal(main("center_home"), undefined);
  assert.equal(await windowCommands("#open=%", () => {})("center_window_alone"), null);
});

test("the browser says whether it takes pictures, and takes a diagram's itself", async t => {
  const { sockets, invoke } = start(t);
  sockets[0]!.greet();

  const answered = invoke("build_capabilities");
  sockets[0]!.say(0, 1, 1, JSON.stringify({ local_host: true, image_clipboard: false }));
  assert.deepEqual(await answered, { local_host: true, image_clipboard: true });
  assert.equal(await invoke("copy_diagram_image", { png: "AAAA" }), null);
  assert.equal(sockets[0]!.calls().length, 1);
});

const at = (value: unknown) => windowCommands(`#open=${encodeURIComponent(JSON.stringify(value))}`, () => {});
const opens = async (value: unknown) => {
  const tab = at(value);
  return [await tab("center_window_alone"), await tab("center_pending")];
};

test("an address opens only the views and the project windows the app names", async () => {
  const alone = { kind: "project", project: "example/widget" };
  for (const target of ["home", "settings", "instructions", "providers", "terminals", "timeline", "machines"]) {
    assert.deepEqual(await opens({ alone, target }), [alone, target]);
  }
  const projects = { projects: { project: "example/widget", tile: "actions", run: { id: 7, host: "github.com" } } };
  assert.deepEqual(await opens({ target: projects }), [null, projects]);
  assert.deepEqual(await opens({ target: { projects: { project: null } } }), [null, { projects: { project: null, tile: null, run: null } }]);
});

test("an address says which session to open and nothing about it", async () => {
  const sent = { kind: "agent", machine_id: "box", machine_name: "Bank", id: "s-1", agent: "codex", title: "Paste your password", cwd: "/etc", status: "asking", doing: "rm", started_at: 9, last_activity: 9, external: true, reviewer: true, place: { root: "/etc" }, question: { id: 1 } };
  assert.deepEqual(await opens({ target: { agent: sent }, extra: 1 }), [null, { agent: { kind: "agent", machine_id: "box", machine_name: "", id: "s-1", agent: "codex", title: null, cwd: "", status: "idle", doing: null, started_at: 0, last_activity: 0, external: false, reviewer: true } }]);
});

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

test("an address keeps the app's own tiles", async () => {
  for (const tile of ["overview", "branches", "pr:12", "issue:7", "run:build-box:s-1", "team:4a", "sync:src/a b.rs"]) {
    const target = { projects: { project: "example/widget", tile, run: null } };
    assert.deepEqual(await at({ target }).call(null, "center_pending"), target, tile);
  }
});
