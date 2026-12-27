import { test } from "node:test";
import assert from "node:assert/strict";
import { fileNameError, canPasteFiles } from "../src/stores/agentpane/file-actions-state.ts";
test("paste stays on its machine and root and rejects descendants", () => {
  const clip = { key: "machine\n/work", paths: ["src"], cut: true };
  assert.ok(canPasteFiles(clip, clip.key, "other"));
  assert.ok(!canPasteFiles(clip, "different", "other"));
  assert.ok(!canPasteFiles(clip, clip.key, "src"));
  assert.ok(!canPasteFiles(clip, clip.key, "src/nested"));
});
test("names cannot escape their parent or edit Git metadata", () => {
  for (const bad of ["", ".", "..", ".git", ".GIT", "a/b", "a\\b", "C:a", "a\0b"]) assert.ok(fileNameError(bad), bad);
  for (const good of ["notes.md", "two words", "quote's.txt"]) assert.equal(fileNameError(good), "");
});
