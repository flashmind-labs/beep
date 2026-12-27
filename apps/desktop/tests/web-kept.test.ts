import test, { type TestContext } from "node:test";
import assert from "node:assert/strict";
import { clear, hold, plan, recover, take, KEPT, type Kept, type Known, type Unanswered, type Write } from "../src/web/kept.ts";

const NOW = 1_800_000_000_000;
const FIELD = "beep.promptDraft.v1.[\"m1\",\"codex\",\"s1\"]";
const call = (name: string, args: object, age = 0): Unanswered => ({ name, args: JSON.stringify(args), made: NOW - age });
const session = { machineId: "m1", agent: "codex", session: "s1" };
const message = (text: string) => ({ ...session, steer: { prompt: { text } } });
const nothing: Known = () => null;
const names = (kept: Kept) => kept.writes.map(write => write.name);

/// The server's two stores, and what was asked of them.
function server(stored: Record<string, string> = {}, view: Record<string, unknown> = {}) {
  const ran: { name: string; args: Record<string, unknown> }[] = [];
  const invoke = async (name: string, args: Record<string, unknown>) => {
    ran.push({ name, args });
    if (name === "ui_storage_all") return { ...stored };
    if (name === "view_memory_all") return { ...view };
    if (name === "ui_storage_set") stored[String(args.key)] = String(args.value);
    if (name === "ui_storage_remove") delete stored[String(args.key)];
    return null;
  };
  const writes = () => ran.filter(one => !one.name.endsWith("_all")).map(one => one.name);
  return { ran, invoke, writes, stored };
}

const said = () => {
  const shown: { line: string; texts: string[] }[] = [];
  return { shown, say: (line: string, texts: string[]) => shown.push({ line, texts }), texts: () => shown.flatMap(one => one.texts) };
};

test("only writes of the page's state run again, the last for each key", () => {
  const kept = plan([
    call("ui_storage_set", { key: "a", value: "1" }),
    call("ui_storage_set", { key: "b", value: "1" }),
    call("ui_storage_set", { key: "a", value: "2" }),
    call("view_memory_set", { key: "p/1", value: 1 }),
    call("view_memory_set", { key: "q", value: 1 }),
    call("view_memory_forget", { prefix: "p/" }),
    call("agent_steer", { ...session, steer: "cancel" }),
    call("agent_begin", { prompt: "start" }),
    call("center_comment_thread", { number: 1, body: "a comment" }),
    call("list_machines", {}),
    call("mesh_watch", { onEvent: "__CHANNEL__:4" }),
  ], nothing);

  assert.deepEqual(kept.writes.map(write => [write.name, write.args]), [
    ["ui_storage_set", "{\"key\":\"b\",\"value\":\"1\"}"],
    ["ui_storage_set", "{\"key\":\"a\",\"value\":\"2\"}"],
    ["view_memory_set", "{\"key\":\"q\",\"value\":1}"],
    ["view_memory_forget", "{\"prefix\":\"p/\"}"],
  ]);
  assert.deepEqual(kept.texts.map(text => text.text), ["start", "a comment"]);
});

test("terminal keys and secrets are never kept", () => {
  const secrets = [
    call("terminal_input", { data: "hunter2" }),
    call("save_credential", { credential: { secret: "hunter2" } }),
    call("save_agent_token", { agentSlug: "codex", name: "n", secret: "hunter2" }),
    call("machine_sign_in", { step: { code: "hunter2" } }),
    call("save_machine_mcp_server", { server: { env: { KEY: "hunter2" } } }),
    call("harness_settings_save", { settings: { env: [{ value: "hunter2" }] } }),
    call("pi_settings_save", { settings: { apiKey: "hunter2" } }),
    call("flsh_settings_save", { settings: { apiKey: "hunter2" } }),
    call("dictation_settings_save", { settings: { key: "hunter2" } }),
    call("mesh_join", { ticket: "hunter2" }),
    call("team_join", { ticket: "hunter2" }),
  ];

  const kept = plan(secrets, nothing);

  assert.ok(!JSON.stringify(kept).includes("hunter2"), JSON.stringify(kept));
});

test("pictures and files are not stored, and their message says so", () => {
  const kept = plan([
    call("agent_steer", { ...session, steer: { prompt: { text: "look", images: [{ data: "PIXELS" }] } } }),
    call("agent_steer", { ...message("read"), attach: { reading: "read-1", files: [{ data: "BYTES" }] } }),
    call("agent_upload_stage", { data: "BYTES" }),
  ], nothing);

  assert.ok(!/PIXELS|BYTES/.test(JSON.stringify(kept)));
  assert.deepEqual(kept.texts, [{ text: "look", field: FIELD, pictures: true }, { text: "read", field: FIELD, pictures: true }]);
});

test("a kept write knows what the server held when the page last knew", () => {
  const known: Known = (_store, key) => key === "a" ? "old" : key === "gone" ? null : undefined;

  const kept = plan([call("ui_storage_set", { key: "a", value: "1" }), call("ui_storage_remove", { key: "gone" }), call("ui_storage_set", { key: "new", value: "1" })], known);

  assert.deepEqual(kept.writes.map(write => write.before), ["old", null, undefined]);
});

test("a fresh write runs, and one older than ten minutes does not", async () => {
  const at = server();
  const out = said();
  const writes = [
    call("ui_storage_set", { key: "fresh", value: "1" }, 30_000),
    call("ui_storage_set", { key: "stale", value: "1" }, 11 * 60_000),
    call("ui_storage_set", { key: FIELD, value: "an old draft" }, 11 * 60_000),
    // The UI gave a view memory write 120 s.
    call("view_memory_set", { key: "v", value: 1 }, 121_000),
  ];

  await recover({ writes, texts: [] }, at.invoke, out.say, NOW);

  assert.deepEqual(at.writes(), ["ui_storage_set"]);
  assert.deepEqual(out.texts(), ["an old draft"], "a draft is never dropped unseen");
});

test("a write after a minute does not replace a newer value", async () => {
  const later = 90_000;
  const set = (key: string, value: string, before?: string | null): Write => ({ ...call("ui_storage_set", { key, value }, later), before });
  const at = server({ same: "before", changed: "newer", done: "1", [FIELD]: "newer draft" });
  const out = said();

  await recover({ writes: [
    set("same", "1", "before"),
    set("changed", "1", "before"),
    set("done", "1", "before"),
    set("unknown", "1"),
    set("absent", "1", null),
    set(FIELD, "typed offline", "old draft"),
    { ...call("view_memory_set", { key: "v", value: { b: 1, a: 2 } }, later), before: null },
  ], texts: [] }, at.invoke, out.say, NOW);

  assert.deepEqual(at.ran.filter(one => one.name === "ui_storage_set").map(one => one.args.key), ["same", "absent"]);
  assert.equal(at.stored[FIELD], "newer draft");
  assert.deepEqual(out.texts(), ["typed offline"]);
  assert.ok(at.ran.some(one => one.name === "view_memory_set"));
});

test("words come back to their field after the writes, and the others are shown", async () => {
  const at = server({ [FIELD]: "typed before" });
  const out = said();

  await recover({
    // Sending cleared the field: the removal runs first.
    writes: [{ ...call("ui_storage_remove", { key: FIELD }), before: "typed before" }],
    texts: [{ text: "perhaps sent", field: FIELD, pictures: false }, { text: "a comment", field: null, pictures: true }],
  }, at.invoke, out.say, NOW);

  assert.equal(at.stored[FIELD], "perhaps sent");
  assert.ok(out.shown.some(one => one.line.includes("may not have been sent")));
  assert.deepEqual(out.texts(), ["a comment"]);
  assert.ok(out.shown.some(one => one.line.includes("pictures")));
  assert.deepEqual(at.writes(), ["ui_storage_remove", "ui_storage_set"]);
});

test("a message given back replaces the draft it was typed as, and no other", async () => {
  // Sending cleared the field, too long ago to run again: the server still holds the draft.
  for (const draft of ["perhaps sent", "perhaps", "perhaps ", "perhaps sent\n"]) {
    const at = server({ [FIELD]: draft });

    await recover({
      writes: [{ ...call("ui_storage_remove", { key: FIELD }, 11 * 60_000), before: draft }],
      texts: [{ text: "perhaps sent", field: FIELD, pictures: false }],
    }, at.invoke, said().say, NOW);

    assert.equal(at.stored[FIELD], "perhaps sent", JSON.stringify(draft));
  }

  const at = server({ [FIELD]: "perhaps not" });
  await recover({ writes: [], texts: [{ text: "perhaps", field: FIELD, pictures: false }] }, at.invoke, said().say, NOW);
  assert.equal(at.stored[FIELD], "perhaps\nperhaps not");
});

test("a draft that is a later message given back is not repeated", async () => {
  const at = server({ [FIELD]: "second" });
  const texts = ["first", "second"].map(text => ({ text, field: FIELD, pictures: false }));

  await recover({ writes: [], texts }, at.invoke, said().say, NOW);

  assert.equal(at.stored[FIELD], "second\nfirst");
});

test("a message given back keeps one given back before it that starts it", async () => {
  const at = server();
  const texts = ["go", "go on"].map(text => ({ text, field: FIELD, pictures: false }));

  await recover({ writes: [], texts }, at.invoke, said().say, NOW);

  assert.equal(at.stored[FIELD], "go on\ngo");
});

test("a server that cannot be read gets no write over its value", async () => {
  const out = said();
  const ran: string[] = [];
  const invoke = async (name: string) => { ran.push(name); throw "no"; };

  await recover({ writes: [{ ...call("ui_storage_set", { key: FIELD, value: "typed" }, 90_000), before: null }], texts: [{ text: "words", field: FIELD, pictures: false }] }, invoke, out.say, NOW);

  assert.ok(!ran.includes("ui_storage_set"));
  assert.deepEqual(out.texts().sort(), ["typed", "words"]);
});

/// A tab store that holds `room` characters, or none at all.
function tabStore(t: TestContext, room: number | null) {
  const items = new Map<string, string>();
  const store = room === null ? undefined : {
    getItem: (key: string) => items.get(key) ?? null,
    setItem: (key: string, value: string) => {
      if (value.length > room) throw new Error("QuotaExceededError");
      items.set(key, value);
    },
    removeItem: (key: string) => { items.delete(key); },
  };
  Object.defineProperty(globalThis, "sessionStorage", { configurable: true, value: store });
  t.after(() => { Reflect.deleteProperty(globalThis, "sessionStorage"); });
  return items;
}

test("a full tab store keeps the words and drops the writes", t => {
  tabStore(t, 300);
  const kept: Kept = { writes: [call("ui_storage_set", { key: "a", value: "x".repeat(400) })], texts: [{ text: "words", field: null, pictures: false }] };

  hold(kept);
  const found = take();

  assert.deepEqual(found, { writes: [], texts: kept.texts });
  assert.equal(take(), null, "taken once");
});

test("a missing or useless tab store never throws", t => {
  for (const room of [null, 0]) {
    tabStore(t, room);
    hold({ writes: [], texts: [{ text: "words", field: null, pictures: false }] });
    assert.equal(take(), null);
    clear();
  }
});

test("clearing forgets what waits", t => {
  const items = tabStore(t, 10_000);
  hold({ writes: [], texts: [{ text: "words", field: null, pictures: false }] });
  assert.ok(items.has(KEPT));

  clear();

  assert.equal(items.size, 0);
  assert.deepEqual(names({ writes: [], texts: [] }), []);
});
