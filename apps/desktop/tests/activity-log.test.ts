import test from "node:test";
import assert from "node:assert/strict";
import { activityLog, crossing, gapsOf, sessionLog, turnStats, type Line, type Step } from "../src/stores/agents/activity-log-state.ts";

let n = 0;
const step = (o: Partial<Step>): Step => ({ at: n++, turn: 0, kind: "command", text: "", target: "", status: "completed", output: "", description: null, diffs: [], child: null, background: false, review: false, time: null, ...o });
const lines = (steps: Step[]) => activityLog(steps).items.filter((i): i is Line => i.kind === "line");
const kid = (state = "working") => ({ id: "a1b2c3@box", key: "k", name: "Drafter", state, prompt: "Draft the issue\nmore" });

test("reads and searches in a row are one line naming their folder", () => {
  const [l] = lines([step({ kind: "read", target: "/p/agents/live/a.rs" }), step({ kind: "read", target: "/p/agents/live/b.rs" }), step({ kind: "search", target: "x" })]);
  assert.equal(l.text, "Read 2 files in agents/live, searched once");
  assert.equal(l.ats.length, 3);
});

test("edits show a file chip with the counts of its diffs", () => {
  const [l] = lines([step({ kind: "edit", diffs: [{ path: "src/a.rs", added: 4, removed: 1 }] }), step({ kind: "edit", diffs: [{ path: "src/a.rs", added: 2, removed: 0 }] })]);
  assert.deepEqual(l.bits, [{ kind: "file", path: "src/a.rs", name: "a.rs" }, { kind: "add", n: 6 }, { kind: "del", n: 1 }]);
  const stats = turnStats(activityLog([step({ kind: "edit", diffs: [{ path: "a", added: 3, removed: 2 }] })]), 0);
  assert.deepEqual([stats.added, stats.removed], [3, 2]);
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
  const log = activityLog([step({ kind: "beep", child: kid() }), step({ kind: "read", target: "/a/b.rs" }), step({ kind: "mcp", text: "read a1b2c3 transcript", output: "state: idle" })]);
  const [start, brief, , report] = log.items as Line[];
  assert.equal(start.text, "Started Drafter");
  assert.equal(brief.who, "Drafter");
  assert.equal(brief.text, "Draft the issue");
  assert.equal(start.slots.find(s => s.col === 1)?.curve, "fork");
  assert.equal(report.slots.find(s => s.col === 1)?.curve, "join");
  assert.equal(turnStats(log, 0).agents, 1);
  assert.notEqual(brief.id, start.id);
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

test("a failed commit, pull request or push never reads as done", () => {
  const [pr, commit, push] = lines([
    step({ target: "gh pr create", status: "failed", output: "exit code: 1" }),
    step({ target: "git commit -m x", status: "failed", output: "nothing to commit\nexit code: 1" }),
    step({ target: "git push", status: "failed" }),
  ]);
  assert.equal(pr.text, "Ran gh pr create");
  assert.deepEqual(commit.bits, [{ kind: "badge", tone: "err", text: "exit 1" }]);
  assert.equal(push.text, "Ran git push");
});

test("commands match by each segment's first word, with flags before the subcommand", () => {
  const [search, test, commit, npm, chain] = lines([
    step({ target: "rg -n \"cargo test\" src" }),
    step({ target: "cargo +nightly test -p x" }),
    step({ target: "git -C /srv/project commit -m x", output: "[main abcdef1] x" }),
    step({ target: "npm --prefix apps/desktop run check" }),
    step({ target: "cd x && git push" }),
  ]);
  assert.equal(search.text, "Ran rg -n \"cargo test\" src");
  assert.equal(test.text, "Ran tests");
  assert.equal(commit.text, "Committed");
  assert.equal(npm.text, "Ran checks");
  assert.equal(chain.text, "Pushed");
});

test("fixed pairs a call with the same kind and target, and skips empty targets", () => {
  const [a, b, c, d] = lines([step({ kind: "mcp", target: "" , status: "failed" }), step({ kind: "mcp", target: "", status: "completed" }), step({ kind: "web", target: "u", status: "failed" }), step({ kind: "mcp", target: "u" })]);
  assert.equal(b.bits.length, 0);
  assert.equal(d.bits.length, 0);
  assert.ok(a.failed && c.failed);
});

test("a lane joins where the report lands, in a later turn, and runs through the turns between", () => {
  const log = activityLog([
    step({ kind: "beep", child: kid() }),
    step({ turn: 5, target: "ls" }),
    step({ turn: 9, kind: "report", text: "Drafter", target: "a1b2c3@box", child: kid("idle") }),
  ]);
  const report = log.items.at(-1)!;
  assert.equal(report.slots.find(s => s.col === 1)?.curve, "join");
  const mid = gapsOf(log, 5);
  assert.equal(crossing(log, mid.before).length, 2);
  assert.equal(crossing(log, mid.after).length, 2);
  assert.equal(crossing(log, gapsOf(log, 9).after).length, 0);
  // A turn with no items sits in the gap before the next one.
  assert.equal(crossing(log, gapsOf(log, 7).before).length, 2);
});

test("an unfinished agent stays open to the newest line", () => {
  const log = activityLog([step({ kind: "beep", child: kid() }), step({ turn: 4, target: "ls" })]);
  assert.equal(log.items.at(-1)!.slots.find(s => s.col === 1)?.bot, true);
});

test("more than five lanes get their own columns and never the manager's color", () => {
  const log = activityLog(Array.from({ length: 7 }, (_, i) => step({ kind: "beep", child: { ...kid(), id: `abcd${i}@box`, name: `K${i}` } })));
  assert.equal(log.cols, 8);
  assert.equal(new Set(log.spans.map(s => s.col)).size, 7);
  assert.ok(log.spans.every(s => s.color >= 1 && s.color <= 5));
});

test("notes keep their place among the lines", () => {
  assert.deepEqual(activityLog([step({ target: "ls" }), step({ kind: "note", text: "n" }), step({ target: "pwd" })]).items.map(i => i.kind), ["line", "note", "line"]);
});

test("a call that only names the agent does not join its lane; its report does", () => {
  const log = activityLog([
    step({ kind: "beep", child: kid() }),
    step({ kind: "mcp", turn: 1, text: "agent_status a1b2c3", output: "a1b2c3 state: working" }),
    step({ kind: "mcp", turn: 1, text: "send_to_agent a1b2c3", output: "sent" }),
    step({ kind: "report", turn: 2, text: "Drafter", target: "a1b2c3@box", child: kid("idle") }),
  ]);
  const joins = log.items.map(i => i.slots.find(s => s.col === 1)?.curve);
  assert.equal(joins.at(-1), "join");
  assert.equal(joins.filter(c => c === "join").length, 1);
});

test("a status call that shows the agent finished joins its lane", () => {
  const log = activityLog([step({ kind: "beep", child: kid() }), step({ kind: "mcp", turn: 1, text: "agent_status a1b2c3", output: "a1b2c3 state: idle" })]);
  assert.equal(log.items.at(-1)!.slots.find(s => s.col === 1)?.curve, "join");
});

test("the same steps give the same log object, a changed step a new one", () => {
  const a = step({ target: "ls" }), b = step({ target: "pwd" });
  const log = sessionLog("s", [a, b]);
  assert.equal(sessionLog("s", [a, b]), log);
  assert.notEqual(sessionLog("s", [a, step({ target: "pwd" })]), log);
});

test("a session given to the manager forks a lane that joins on its later report", () => {
  const log = activityLog([
    step({ kind: "adopt", text: "Drafter", target: "a1b2c3@box", child: { ...kid("adopted"), prompt: "" } }),
    step({ turn: 1, target: "ls" }),
    step({ kind: "report", turn: 2, text: "Drafter", target: "a1b2c3@box", child: kid("idle") }),
  ]);
  const [took] = log.items as Line[];
  assert.equal(took.text, "Took on Drafter");
  assert.equal(took.agent, true);
  assert.equal(took.slots.find(s => s.col === 1)?.curve, "fork");
  assert.equal(log.items.at(-1)!.slots.find(s => s.col === 1)?.curve, "join");
  assert.equal(log.items.map(i => i.slots.find(s => s.col === 1)?.curve).filter(c => c === "join").length, 1);
});

test("a session given to the manager and never reported stays open, and the note joins nothing", () => {
  const log = activityLog([step({ kind: "adopt", target: "a1b2c3@box", child: { ...kid("adopted"), prompt: "" } }), step({ turn: 1, target: "ls" })]);
  assert.equal(log.items.at(-1)!.slots.find(s => s.col === 1)?.bot, true);
  assert.equal(log.items[0].slots.find(s => s.col === 1)?.curve, "fork");
});

test("a prompt holding an adopted note and a report forks the lane, then reports", () => {
  const at = 40;
  const other = { id: "d4e5f6@box", key: "k2", name: "Tester", state: "finished", prompt: "" };
  const log = activityLog([
    step({ at: 10, kind: "beep", child: { ...kid(), id: "d4e5f6@box", name: "Tester" } }),
    step({ at, turn: 3, kind: "adopt", text: "Drafter", target: "a1b2c3@box", child: { ...kid("adopted"), prompt: "" } }),
    step({ at, turn: 3, kind: "report", text: "Tester", target: "d4e5f6@box", child: other }),
  ]);
  const ids = (log.items as Line[]).map(i => i.id);
  assert.deepEqual(ids.slice(-2), [`adopt:${at}`, `report:${at}`]);
  // The started lane joins on the report line, the adopted one forks at its own.
  assert.equal(log.items.at(-1)!.slots.find(s => s.col === 1)?.curve, "join");
  assert.equal(log.items.at(-2)!.slots.some(s => s.curve === "fork"), true);
});
