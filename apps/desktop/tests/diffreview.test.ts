import test from "node:test";
import assert from "node:assert/strict";
import { type DiffFile, type ReviewComment, placeComments } from "../src/stores/review/diff-state.ts";

const file = (path: string, o: Partial<DiffFile> = {}): DiffFile => ({
  path, old_path: null, status: "modified", additions: 1, deletions: 1, left_out: null,
  hunks: [{ old_start: 40, old_lines: 3, new_start: 40, new_lines: 3, section: "", lines: [{ k: " ", t: "a" }, { k: "-", t: "b" }, { k: "+", t: "B" }, { k: " ", t: "c" }] }],
  ...o,
});
const line = (path: string, n: number, text: string, side: "old" | "new" = "new"): ReviewComment => ({ path, side, line: n, text });
const whole = (path: string, text: string): ReviewComment => ({ path, side: "new", line: null, text });

test("a comment whose line is gone moves to the top of its file, and one whose file is gone is kept apart", () => {
  const files = [file("a.ts")];
  const here = line("a.ts", 41, "removed side", "old");
  const moved = line("a.ts", 99, "gone line");
  const away = line("b.ts", 1, "gone file");
  const placed = placeComments(files, [here, moved, away, whole("a.ts", "all")]);
  const a = placed.files.get("a.ts")!;
  assert.deepEqual(a.lines.get("old:41"), [here]);
  assert.deepEqual(a.top, [moved]);
  assert.equal(a.file.length, 1);
  assert.deepEqual(placed.lost, [away]);
});
