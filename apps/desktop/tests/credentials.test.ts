import test from "node:test";
import assert from "node:assert/strict";
import { draft, editFor, type Credential } from "../src/stores/settings/credentials.ts";

const list: Credential[] = [
  { id: "g", kind: "github", last4: "4f2a", account: "you", env_var: "GH_TOKEN", created_at: 0 },
  { id: "f1", kind: "forgejo", url: "https://git.example.com", last4: "9c1d", account: "you", env_var: "", created_at: 0 },
  { id: "f2", kind: "forgejo", url: "https://code.example.org", last4: "02be", account: null, env_var: "", created_at: 0 },
  { id: "key.1.meshy", kind: "api_key", provider: "meshy", last4: "9f0c", account: null, env_var: "MESHY_API_KEY", created_at: 0 },
];
test("drafts carry what the server takes", () => {
  assert.deepEqual(draft({ kind: "github" }, undefined, " ghp_x ").credential,
    { kind: "github", secret: "ghp_x" });
  assert.ok(draft({ kind: "forgejo" }, "git.example.com", "t").error);
  assert.deepEqual(draft(editFor("forgejo:f1", list), undefined, "t").credential,
    { kind: "forgejo", url: "https://git.example.com", secret: "t" });
  assert.equal(editFor("api:openrouter", list), null);
  assert.ok(draft({ kind: "github" }, undefined, "  ").error);
});
