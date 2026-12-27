import test from "node:test";
import assert from "node:assert/strict";
import { post, readState } from "../src/web/login-api.ts";

const answer = (status: number, body: string) => new Response(body || null, { status });

test("a server that fails is not read as logged out", async () => {
  assert.equal(await readState(async () => answer(500, "{\"error\":\"Something went wrong.\"}")), null);
  assert.equal(await readState(async () => answer(502, "<html>")), null);
  assert.equal(await readState(async () => { throw new Error("offline"); }), null);
  assert.deepEqual(await readState(async () => answer(200, "{\"setup\":false,\"code\":true,\"loggedIn\":true}")), { setup: false, code: true, loggedIn: true });
});

test("a setup the server forgot starts again", async () => {
  const restarted = await post("/api/setup", {}, async () => answer(409, "{\"error\":\"The server restarted. The setup must start again.\",\"restart\":true}"));
  const taken = await post("/api/setup", {}, async () => answer(409, "{\"error\":\"A password is set already.\"}"));
  const page = await post("/api/login", {}, async () => answer(502, "<html>"));

  assert.deepEqual(restarted, { kind: "restart", error: "The server restarted. The setup must start again." });
  assert.deepEqual(taken, { kind: "error", error: "A password is set already." });
  assert.deepEqual(page, { kind: "error", error: "Something went wrong." });
  assert.deepEqual(await post("/api/logout", {}, async () => answer(204, "")), { kind: "done" });
});
