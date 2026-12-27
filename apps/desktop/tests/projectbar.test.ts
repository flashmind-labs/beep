import test from "node:test";
import assert from "node:assert/strict";
import { reviewPrompt } from "../src/stores/project/projectbar.ts";

const PR = { number: 41, title: "Login screen copy", url: "https://github.com/acme/widget/pull/41", mine: true };

test("reviewPrompt on Forgejo uses teacli and keeps someone else's code read-only", () => {
  const text = reviewPrompt({ ...PR, url: "https://git.example.org/acme/widget/pulls/41", mine: false }, "forgejo");
  assert.match(text, /teacli pr review submit acme\/widget 41 --state comment/);
  assert.match(text, /teacli pr diff acme\/widget 41/);
  assert.match(text, /refs\/pull\/41\/head/);
  assert.match(text, /Someone else wrote this PR: do not build or run its code\./);
});
