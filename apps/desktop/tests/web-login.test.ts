import test from "node:test";
import assert from "node:assert/strict";
import { readState } from "../src/web/login-api.ts";

const answer = (status: number, body: string) => new Response(body || null, { status });

test("a server that fails is not read as logged out", async () => {
  assert.equal(await readState(async () => answer(500, "{\"error\":\"Something went wrong.\"}")), null);
  assert.equal(await readState(async () => answer(502, "<html>")), null);
  assert.equal(await readState(async () => { throw new Error("offline"); }), null);
  assert.deepEqual(await readState(async () => answer(200, "{\"setup\":false,\"code\":true,\"loggedIn\":true}")), { setup: false, code: true, loggedIn: true });
});
