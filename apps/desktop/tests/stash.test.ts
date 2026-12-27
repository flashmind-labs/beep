import { answers, calls } from "./steer-env.ts";
import test from "node:test";
import assert from "node:assert/strict";
import { bindPromptStash } from "../src/parts/session/stash.tsx";
import { type StashMessage } from "../src/stores/chat/stash-state.ts";

const draft = (): StashMessage => ({ text: "Unsent draft", images: [], paths: ["src/login.ts"], files: [{ name: "sample.bin", mime: "application/octet-stream", size: 3, data: "AAH/" }] });
const settle = () => new Promise(resolve => setImmediate(resolve));

function composer(project: string, prepare: () => Promise<() => void> = async () => () => {}) {
  const root = document.createElement("form");
  const field = document.createElement("textarea");
  field.value = "Unsent draft";
  root.inert = false;
  root.append(field); document.body.append(root);
  let cleared = false;
  bindPromptStash(field as unknown as HTMLTextAreaElement, {
    project: () => project, hasAttachments: () => true, capture: async () => draft(),
    clear: () => { cleared = true; field.value = ""; }, prepare,
  });
  calls.length = 0;
  return {
    field, root, cleared: () => cleared,
    async press(letter: string) { field.dispatchEvent(new window.KeyboardEvent("keydown", { key: letter, ctrlKey: true, bubbles: true })); await settle(); await settle(); },
  };
}

test("a failed disk write preserves the draft and its attachments", async () => {
  const c = composer("failed-save");
  Object.defineProperty(answers, "prompt_stash_put", { configurable: true, get() { throw new Error("Storage unavailable"); } });
  answers.prompt_stash_list = [];
  await c.press("s");
  assert.equal(c.cleared(), false);
  assert.equal(c.field.value, "Unsent draft");
  assert.equal(c.field.readOnly, false);
  assert.equal(c.root.inert, false);
  delete answers.prompt_stash_put;
});
