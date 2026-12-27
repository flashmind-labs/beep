import test from "node:test";
import assert from "node:assert/strict";
import { plan, recover, type Known, type Unanswered, type Write } from "../src/web/kept.ts";

const NOW = 1_800_000_000_000;
const FIELD = "beep.promptDraft.v1.[\"m1\",\"codex\",\"s1\"]";
const call = (name: string, args: object, age = 0): Unanswered => ({ name, args: JSON.stringify(args), made: NOW - age });
const nothing: Known = () => null;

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
