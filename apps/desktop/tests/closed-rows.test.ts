import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { askedShown, diffBlocks, keptSteps, type LogEntry } from "../src/parts/session/agentturns.ts";
import { toolArtifacts } from "../src/stores/agentpane/artifacts-state.ts";
import { follow } from "../src/stores/agentpane/worktree-state.ts";
import { exitCode, imageLines, parseTool, sentFiles, subagent } from "../src/stores/agents/agentlog.ts";

interface Shared {
  rows: { name: string | null; input: object; slim_input: object; full: string; slim: string }[];
  steps: { kind: "agent" | "tool" | "other"; text: string; name?: string; input?: object; kept: boolean }[];
  asked: { name: string; input: object; next: string[]; folds: boolean }[];
}

// The node cuts and folds by the same rules, and reads this fixture too.
const shared: Shared = JSON.parse(readFileSync(join(import.meta.dirname, "fixtures", "closed-rows.json"), "utf8"));

const call = (text: string, name: string | null | undefined, input: object): LogEntry =>
  ({ kind: "tool", text, tool: { name: name ?? null, input: JSON.stringify(input), input_truncated: false, result: null, result_truncated: false, omitted: false, call: 7 } });

/// What a closed row and the views that scan the log read from a call.
function read(entry: LogEntry, name: string | null) {
  const cwd = "/srv/project";
  const tree = (path: string, own: boolean) => ({ path, branch: null, head: "", own, created: false });
  const trees = [tree(cwd, true), tree(`${cwd}/.worktrees/one`, false)];
  const lines = imageLines(entry.text), { title, status, output } = parseTool(lines.text);
  const sent = sentFiles(output), card = subagent(sent.output);
  return {
    title, status, images: lines.names, sent: sent.sent,
    exit: status === "failed" ? exitCode(sent.output) : null,
    diffs: diffBlocks(sent.output).map(({ path, added, removed }) => ({ path, added, removed })),
    subagent: card && { ...card, result: "" },
    artifacts: toolArtifacts(entry.text, cwd, name).files,
    folders: follow([entry], trees, cwd, cwd).last,
  };
}

test("a closed row reads the same from the slim text", () => {
  for (const { name, input, slim_input, full, slim } of shared.rows) {
    assert.deepEqual(read(call(slim, name, slim_input), name), read(call(full, name, input), name), full);
  }
});

test("steps that stay in a folded turn match the node", () => {
  for (const { kind, text, name, input, kept } of shared.steps) {
    const entry: LogEntry = kind === "tool" ? call(text, name, input ?? {}) : { kind, text };
    const turn = { key: 0, user: 0, steps: [1], answer: [2] };
    const entries: LogEntry[] = [{ kind: "user", text: "go" }, entry, { kind: "agent", text: "done" }];
    assert.equal(keptSteps(entries, turn).includes(1), kept, text);
  }
});

test("a call that asked folds only behind its own question", () => {
  for (const { name, input, next, folds } of shared.asked) {
    const entries: LogEntry[] = [call("Ask [completed]\nyes", name, input), ...next.map(text => ({ kind: "question" as const, text }))];
    assert.equal(askedShown(entries, 0), folds, `${JSON.stringify(input)} ${next}`);
  }
});
