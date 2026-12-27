import test from "node:test";
import assert from "node:assert/strict";
import { type DiffFile } from "../src/stores/review/diff-state.ts";
import { toComments } from "../src/stores/review/feedback-state.ts";

const file = (path: string, o: Partial<DiffFile> = {}): DiffFile => ({
  path, old_path: null, status: "modified", additions: 1, deletions: 1, left_out: null,
  hunks: [{ old_start: 40, old_lines: 3, new_start: 40, new_lines: 3, section: "", lines: [{ k: " ", t: "a" }, { k: "-", t: "b" }, { k: "+", t: "B" }, { k: " ", t: "c" }] }],
  ...o,
});
// The rows of that hunk: new 40 and 41 are "a" and "B", new 42 is "c"; old 41 is "b".

test("a line the diff does not have becomes a note on the file, never lost", () => {
  const got = toComments([
    { path: "src/login.rs", side: "new", line: 212, body: "Far away." },
    { path: "src/login.rs", side: "old", line: 99, body: "Gone line." },
    { path: "src/login.rs", side: "old", line: 40, body: "Old 40 is unchanged context, which has no old side." },
  ], [file("src/login.rs")], "codex");
  assert.deepEqual(got.map(c => [c.line, c.text]), [
    [null, "Line 212: Far away."],
    [null, "Old line 99: Gone line."],
    [null, "Old line 40: Old 40 is unchanged context, which has no old side."],
  ]);
});
