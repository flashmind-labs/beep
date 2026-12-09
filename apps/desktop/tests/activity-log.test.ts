import test from "node:test";
import assert from "node:assert/strict";
import { activityLog, type Line, type Step } from "../src/stores/agents/activity-log-state.ts";

let n = 0;
const step = (o: Partial<Step>): Step => ({ at: n++, kind: "command", text: "", target: "", status: "completed", output: "", description: null, diffs: [], child: null, background: false, review: false, time: null, ...o });
const lines = (steps: Step[]) => activityLog(steps).items.filter((i): i is Line => i.kind === "line");
const kid = (state = "working") => ({ id: "a1@box", key: "k", name: "Drafter", state, prompt: "Draft the issue\nmore" });

test("reads and searches in a row are one line naming their folder", () => {
  const [l] = lines([step({ kind: "read", target: "/p/agents/live/a.rs" }), step({ kind: "read", target: "/p/agents/live/b.rs" }), step({ kind: "search", target: "x" })]);
  assert.equal(l.text, "Read 2 files in agents/live, searched once");
  assert.equal(l.ats.length, 3);
});

test("edits show a file chip with the counts of its diffs", () => {
  const [l] = lines([step({ kind: "edit", diffs: [{ path: "src/a.rs", added: 4, removed: 1 }] }), step({ kind: "edit", diffs: [{ path: "src/a.rs", added: 2, removed: 0 }] })]);
  assert.deepEqual(l.bits, [{ kind: "file", path: "src/a.rs", name: "a.rs" }, { kind: "add", n: 6 }, { kind: "del", n: 1 }]);
  const log = activityLog([step({ kind: "edit", diffs: [{ path: "a", added: 3, removed: 2 }] })]);
  assert.deepEqual([log.added, log.removed], [3, 2]);
});

test("tests and clippy get a pass or fail badge from their output", () => {
  const [ok, bad, lint] = lines([
    step({ target: "cargo test -p x", output: "test result: ok. 12 passed; 0 failed" }),
    step({ target: "npm test", output: "3 failed, 5 passed" }),
    step({ target: "cargo clippy", status: "failed", output: "exit code: 101" }),
  ]);
  assert.deepEqual(ok.bits, [{ kind: "badge", tone: "ok", text: "12 passed" }]);
  assert.deepEqual(bad.bits, [{ kind: "badge", tone: "err", text: "3 failed" }]);
  assert.deepEqual(lint.bits, [{ kind: "badge", tone: "err", text: "exit 101" }]);
  assert.equal(ok.text, "Ran tests");
});

test("commit, pull request and issue commands get chips", () => {
  const [c, pr, issue] = lines([
    step({ target: "git commit -m x", output: "[main abc1234] x" }),
    step({ target: "gh pr create", output: "https://h.test/o/r/pull/12" }),
    step({ target: "gh issue create", output: "https://h.test/o/r/issues/7" }),
  ]);
  assert.deepEqual(c.bits, [{ kind: "commit", hash: "abc1234" }]);
  assert.deepEqual(pr.bits, [{ kind: "pr", number: 12, url: "https://h.test/o/r/pull/12" }]);
  assert.deepEqual(issue.bits[0], { kind: "issue", number: 7, url: "https://h.test/o/r/issues/7" });
});

test("a failure then the same command passing is a red dot, then fixed", () => {
  const [a, b] = lines([step({ target: "cargo build", status: "failed" }), step({ target: "cargo  build" })]);
  assert.equal(a.failed, true);
  assert.deepEqual(b.bits, [{ kind: "badge", tone: "ok", text: "fixed" }]);
});

test("a command's description is the line's text", () => {
  const [l] = lines([step({ target: "ls -la", description: "list the folder" })]);
  assert.equal(l.text, "List the folder");
});

test("a started agent forks a lane that joins where its session is named", () => {
  const log = activityLog([step({ kind: "beep", child: kid() }), step({ kind: "read", target: "/a/b.rs" }), step({ kind: "mcp", text: "read a1 transcript" })]);
  const [start, brief, , report] = log.items as Line[];
  assert.equal(start.text, "Started Drafter");
  assert.equal(brief.who, "Drafter");
  assert.equal(brief.text, "Draft the issue");
  assert.equal(start.slots.find(s => s.col === 1)?.curve, "fork");
  assert.equal(report.slots.find(s => s.col === 1)?.curve, "join");
  assert.equal(log.agents, 1);
  assert.equal(log.cols, 2);
});

test("a finished agent never named joins at the last line; a working one stays open", () => {
  const done = activityLog([step({ kind: "beep", child: kid("idle") }), step({ target: "ls" })]).items as Line[];
  assert.equal(done.at(-1)!.slots.find(s => s.col === 1)?.curve, "join");
  const open = activityLog([step({ kind: "beep", child: kid() }), step({ target: "ls" })]).items as Line[];
  assert.equal(open.at(-1)!.slots.find(s => s.col === 1)?.bot, true);
});

test("background commands and reviews get lanes named for them", () => {
  const [, bg, , rv] = lines([step({ background: true, target: "npm run dev", status: "in_progress" }), step({ review: true, kind: "beep", output: "Looks fine" })]);
  assert.equal(bg.who, "Background");
  assert.equal(rv.who, "Review");
});

test("short messages between calls head the work; the rest stay as lines", () => {
  const log = activityLog([step({ kind: "say", text: "Investigate." }), step({ target: "ls" }), step({ kind: "say", text: "x ".repeat(60) }), step({ target: "pwd" })]);
  assert.deepEqual(log.items.map(i => i.kind), ["phase", "line", "line", "line"]);
  assert.equal(log.items[0].kind === "phase" && log.items[0].text, "Investigate");
});
