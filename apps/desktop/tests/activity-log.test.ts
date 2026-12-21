import test from "node:test";
import assert from "node:assert/strict";
import { beepToolCall } from "../src/stores/agents/tool-details-state.ts";
import { activityLog, capBits, sessionLog, turnStats, type Bit, type Line, type Step } from "../src/stores/agents/activity-log-state.ts";

let n = 0;
const step = (o: Partial<Step>): Step => ({ at: n++, turn: 0, kind: "command", text: "", target: "", status: "completed", output: "", description: null, diffs: [], child: null, background: false, review: false, beep: null, time: null, ...o });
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

test("a started agent gets a line and its brief on a line named for it", () => {
  const log = activityLog([step({ kind: "beep", child: kid() }), step({ kind: "read", target: "/a/b.rs" }), step({ kind: "mcp", text: "read a1b2c3 transcript", output: "state: idle" })]);
  const [start, brief] = log.items as Line[];
  assert.equal(start.text, "Started Drafter");
  assert.equal(brief.who, "Drafter");
  assert.equal(brief.text, "Draft the issue");
  assert.equal(turnStats(log, 0).agents, 1);
  assert.notEqual(brief.id, start.id);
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

test("agents' lines never take the manager's color", () => {
  const named = lines(Array.from({ length: 7 }, (_, i) => step({ kind: "beep", child: { ...kid(), id: `abcd${i}@box`, name: `K${i}` } }))).filter(l => l.who);
  assert.equal(named.length, 7);
  assert.ok(named.every(l => l.color >= 1 && l.color <= 5));
});

test("notes keep their place among the lines", () => {
  assert.deepEqual(activityLog([step({ target: "ls" }), step({ kind: "note", text: "n" }), step({ target: "pwd" })]).items.map(i => i.kind), ["line", "note", "line"]);
});

test("the same steps give the same log object, a changed step a new one", () => {
  const a = step({ target: "ls" }), b = step({ target: "pwd" });
  const log = sessionLog("s", [a, b]);
  assert.equal(sessionLog("s", [a, b]), log);
  assert.notEqual(sessionLog("s", [a, step({ target: "pwd" })]), log);
});

test("a session given to the manager is a line that took it on", () => {
  const log = activityLog([
    step({ kind: "adopt", text: "Drafter", target: "a1b2c3@box", child: { ...kid("adopted"), prompt: "" } }),
    step({ turn: 1, target: "ls" }),
    step({ kind: "report", turn: 2, text: "Drafter", target: "a1b2c3@box", child: kid("idle") }),
  ]);
  const [took] = log.items as Line[];
  assert.equal(took.text, "Took on Drafter");
  assert.equal(took.agent, true);
});

test("a prompt holding an adopted note and a report shows both, in order", () => {
  const at = 40;
  const other = { id: "d4e5f6@box", key: "k2", name: "Tester", state: "finished", prompt: "" };
  const log = activityLog([
    step({ at: 10, kind: "beep", child: { ...kid(), id: "d4e5f6@box", name: "Tester" } }),
    step({ at, turn: 3, kind: "adopt", text: "Drafter", target: "a1b2c3@box", child: { ...kid("adopted"), prompt: "" } }),
    step({ at, turn: 3, kind: "report", text: "Tester", target: "d4e5f6@box", child: other }),
  ]);
  const ids = (log.items as Line[]).map(i => i.id);
  assert.deepEqual(ids.slice(-2), [`adopt:${at}`, `report:${at}`]);
});

test("a manager's Beep calls sum up in a few lines with no ids or message bodies", () => {
  const agent = (id: string, name: string) => ({ id, key: "", name });
  const A = agent("43a97835-a0c6@box", "Validator"), B = agent("01a26baf-a216@box", "Replayer");
  const beep = (tool: string, agent: { id: string; key: string; name: string } | null = null) => step({ kind: "mcp", text: `Beep ${tool} ${agent?.id ?? ""} long raw label`, beep: { tool, agent, machine: "" } });
  const [tool, list, ta, tb, disk, ma, mb] = [
    beep("ToolSearch"), beep("list_agents"), beep("read_session_transcript", A), beep("read_session_transcript", B),
    step({ target: "df -h; free -m", description: "Check disk, memory, running builds and replays" }),
    step({ kind: "mcp", text: "Message agent 43a97835\nJust a healthy validator.\nLast check showed more", beep: { tool: "send_to_agent", agent: A, machine: "" } }),
    step({ kind: "mcp", text: "Message agent 01a26baf", beep: { tool: "send_to_agent", agent: B, machine: "" } }),
  ];
  const out = lines([tool, list, ta, tb, disk, ma, mb]);
  assert.deepEqual(out.map(l => l.text), ["Checked on 2 agents", "Check disk, memory, running builds and replays", "Messaged", "Messaged"]);
  assert.deepEqual(out[0].bits, [{ kind: "child", id: A.id, key: "", name: "Validator" }, { kind: "child", id: B.id, key: "", name: "Replayer" }]);
  assert.deepEqual(out[0].ats, [tool.at, list.at, ta.at, tb.at]);
  assert.deepEqual(out[2].bits, [{ kind: "child", id: A.id, key: "", name: "Validator" }]);
  assert.deepEqual(out[3].bits, [{ kind: "child", id: B.id, key: "", name: "Replayer" }]);
});

test("plumbing at the end of a turn folds into the line before it; other Beep tools read as verbs", () => {
  const work = step({ target: "ls", description: "List it" });
  const img = step({ kind: "mcp", beep: { tool: "generate_image", agent: null, machine: "" } });
  const sync = step({ kind: "mcp", beep: { tool: "sync_project", agent: null, machine: "build-box" } });
  const task = step({ kind: "other", beep: { tool: "TaskUpdate", agent: null, machine: "" } });
  const out = lines([work, img, sync, task]);
  assert.deepEqual(out.map(l => l.text), ["List it", "Generated image", "Synced to build-box"]);
  assert.deepEqual(out[2].ats, [sync.at, task.at]);
});

const call = (tool: string, agent: { id: string; key: string; name: string } | null = null, o: Partial<Step> = {}) => step({ kind: "mcp", beep: { tool, agent, machine: "" }, ...o });

test("plumbing alone in a turn still gets a line that holds its call", () => {
  const search = step({ kind: "other", beep: { tool: "ToolSearch", agent: null, machine: "" } });
  const log = activityLog([search, step({ kind: "say", text: "A long reply. ".repeat(20) })]);
  const [l] = log.items.filter((i): i is Line => i.kind === "line" && !i.say);
  assert.deepEqual(l.ats, [search.at]);
  assert.equal(l.at, search.at);
  assert.equal(turnStats(log, 0).steps, 1);
  assert.deepEqual(log.items.map(i => i.kind === "line" && i.say), [false, true], "the line comes before the reply");
});

test("beepToolCall names an agent only for the tools whose id is one", () => {
  const tool = (name: string, input: object) => ({ name, input: JSON.stringify(input), input_truncated: false, result: null, result_truncated: false });
  assert.equal(beepToolCall(tool("mcp__beep__remote_run_status", { id: "job-1" }))?.id, null);
  assert.equal(beepToolCall(tool("routine", { id: "r1" })), null);
  assert.equal(beepToolCall(tool("mcp__beep__send_to_agent", { id: "a1b2" }))?.id, "a1b2");
  assert.equal(beepToolCall(tool("stop_agent", { id: "a1b2" }))?.id, "a1b2");
  assert.equal(beepToolCall(tool("mcp__beep__agent_status", { id: "a1b2" }))?.id, "a1b2");
  assert.deepEqual(beepToolCall(tool("mcp__beep__read_session_transcript", { session: "c3d4", machine: "box" })), { tool: "read_session_transcript", id: "c3d4", machine: "box" });
  assert.deepEqual(beepToolCall(tool("mcp_beep_remote_run", { machine: "build-box", command: "cargo test" })), { tool: "remote_run", id: null, machine: "build-box" });
  assert.deepEqual(beepToolCall(tool("call_mcp_tool", { ServerName: "beep", ToolName: "remote_run", Arguments: { machine: "build-box", command: "cargo test" } })), { tool: "remote_run", id: null, machine: "build-box" });
  assert.deepEqual(beepToolCall(tool("call_mcp_tool", { ServerName: "beep", ToolName: "send_to_agent", Arguments: { id: "a1b2", text: "hi" } })), { tool: "send_to_agent", id: "a1b2", machine: "" });
  assert.deepEqual(beepToolCall(tool("", { server: "beep", tool: "read_session_transcript", arguments: { session: "c3d4", machine: "box" } })), { tool: "read_session_transcript", id: "c3d4", machine: "box" });
  assert.equal(beepToolCall(tool("call_mcp_tool", { ServerName: "linear", ToolName: "remote_run", Arguments: { machine: "build-box" } })), null);
  assert.equal(beepToolCall(tool("mcp__linear__get_issue", { id: "x" })), null);
});

test("a job or routine id is no agent chip; Beep tools read as short labels", () => {
  const A = { id: "43a9", key: "", name: "agent 43a9" };
  const out = lines([
    call("remote_run_status"),
    call("remote_run", null, { beep: { tool: "remote_run", agent: null, machine: "build-box" } }),
    call("remote_run", null, { description: "Build it", beep: { tool: "remote_run", agent: null, machine: "build-box" } }),
    call("stop_agent", A),
    call("send_files", null, { beep: { tool: "send_files", agent: null, machine: "build-box" } }),
  ]);
  assert.deepEqual(out[0].bits, []);
  assert.deepEqual(out.slice(1).map(l => l.text), ["Ran on build-box", "Build it", "Stopped", "Sent files to build-box"]);
  assert.deepEqual(out[3].bits, [{ kind: "child", id: "43a9", key: "", name: "agent 43a9" }]);
});

test("more than three chips show three and a +N badge, keeping the counts of the shown ones", () => {
  const bits = ["a", "b", "c", "d", "e"].flatMap((n): Bit[] => [{ kind: "file", path: n, name: n }, { kind: "add", n: 1 }]);
  const out = capBits(bits);
  assert.equal(out.filter(b => b.kind === "file").length, 3);
  assert.equal(out.filter(b => b.kind === "add").length, 3);
  assert.deepEqual(out.at(-1), { kind: "badge", tone: "mute", text: "+2" });
  assert.deepEqual(capBits(bits.slice(0, 4)), bits.slice(0, 4));
});
