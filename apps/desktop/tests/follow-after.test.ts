import { answers, calls } from "./dom-env.ts";
import test from "node:test";
import assert from "node:assert/strict";
import { feed, pollAgent } from "../src/parts/session/session-follow.ts";
import { keepLog, keptLogs, trimKeptLogs } from "../src/parts/session/open-state.ts";
import { TRANSCRIPT_CACHE_CHARS, transcripts, transcriptKey } from "../src/stores/agents/transcript-cache-state.ts";
import { sessionKey } from "../src/stores/agents/conversation-state.ts";
import { AG, type AgentPage, type AgentRow } from "../src/stores/agents/agents-state.ts";
import { setView } from "../src/stores/bar/core.ts";
import type { ChatBody } from "../src/ui/turn.ts";

const page = { session: { machine_id: "m1", machine_name: "build-box", id: "s1", agent: "codex", cwd: "/srv/project", status: "idle", external: false, question: null }, entries: [], earlier: 0, plan: [], error: null, queued: 0, turns: 0, usage: null } as AgentPage;
const follows = () => calls.filter(c => c.cmd === "agent_follow").map(c => c.args as { after: unknown });

test("a follow goes on from a cursor only when it has a fingerprint", () => {
  const o = { machine_id: "m1", agent: "codex", session: "s1" };
  calls.length = 0;
  transcripts.seed(transcriptKey(o), { page, cursor: { start: 0, next: 0, fingerprint: "" } });
  feed.follow(o);
  assert.equal(follows().at(-1)?.after, null);
  feed.clear();

  transcripts.delete(transcriptKey(o));
  const cursor = { start: 0, next: 3, fingerprint: "abc" };
  transcripts.seed(transcriptKey(o), { page, cursor });
  feed.follow(o);
  assert.deepEqual(follows().at(-1)?.after, cursor);
  feed.clear();
  transcripts.delete(transcriptKey(o));
});

test("pollAgent reopens a live background follow whose cached transcript was evicted", async () => {
  const o = { machine_id: "m1", agent: "agy", session: "evicted-live" };
  const doc = globalThis.document as { visibilityState?: string };
  const prevVisibility = doc.visibilityState;
  doc.visibilityState = "visible";
  calls.length = 0;
  answers.agent_follow = new Promise(() => {});
  try {
    feed.follow(o);
    const first = calls.findLast(c => c.cmd === "agent_follow")?.args as { id: string; onEvent: { onmessage?: (u: unknown) => void } };
    first.onEvent.onmessage?.({
      kind: "snapshot",
      page: { ...page, session: { ...page.session, id: o.session, agent: "agy" }, entries: [{ kind: "agent", text: "ok" }] },
      cursor: { start: 0, next: 1, fingerprint: "f1" },
      resumed: false,
      modes: null,
      tasks: [],
    });
    assert.equal(feed.live(o), true);

    // Simulate manual deletion while the background reader stays open.
    transcripts.delete(transcriptKey(o));
    assert.equal(feed.live(o), true);

    setView("agent");
    AG.open = o;
    AG.sig = "";
    await pollAgent(true);

    const unfollowed = calls.filter(c => c.cmd === "agent_unfollow").map(c => (c.args as { id: string }).id);
    assert.ok(unfollowed.includes(first.id), "the orphaned reader is unfollowed");
    const allFollows = calls.filter(c => c.cmd === "agent_follow");
    assert.equal(allFollows.length, 2, "a fresh follow stream opens");
    assert.equal((allFollows[1].args as { after: unknown }).after, null);
  } finally {
    doc.visibilityState = prevVisibility;
    delete answers.agent_follow;
    AG.open = null;
    setView("agents");
    feed.clear();
    transcripts.delete(transcriptKey(o));
  }
});

test("budget eviction spares followed sessions before unfollowed ones and drops reader and keptLog when forced (#1320)", () => {
  const row = page.session as AgentRow;
  const s1 = { ...row, id: "evict-target", status: "idle" as const };
  const o1 = { machine_id: s1.machine_id, agent: s1.agent, session: s1.id };
  const k1 = transcriptKey(o1);
  calls.length = 0;
  feed.clear();
  keptLogs.clear();
  answers.agent_follow = new Promise(() => {});

  try {
    feed.warm(o1, "running");
    const first = calls.findLast(c => c.cmd === "agent_follow")?.args as { id: string; onEvent: { onmessage?: (u: unknown) => void } };
    first.onEvent.onmessage?.({
      kind: "snapshot",
      page: { ...page, session: s1, entries: [{ kind: "agent", text: "finished" }] },
      cursor: { start: 0, next: 1, fingerprint: "fp-target" },
      resumed: false,
      modes: null,
      tasks: [],
    });
    keepLog(sessionKey(s1), document.createElement("div") as ChatBody, { ...page, session: { ...s1, status: "working" } });
    assert.equal(feed.live(o1), true);
    assert.equal(keptLogs.has(sessionKey(s1)), true);

    const big = "x".repeat(Math.floor(TRANSCRIPT_CACHE_CHARS * 0.45));
    const unfollowed = { machine_id: "m1", agent: "codex", session: "unfollowed-big" };
    transcripts.seed(transcriptKey(unfollowed), {
      page: { ...page, session: { ...row, id: unfollowed.session }, entries: [{ kind: "agent", text: big }] },
      cursor: { start: 0, next: 1, fingerprint: "fp-unfollowed" },
    });

    // Adding 2 heavy followed sessions pushes total past TRANSCRIPT_CACHE_CHARS while staying within BACKGROUND_FOLLOWS:
    // evicts `unfollowed-big` first, sparing `evict-target`.
    for (let i = 0; i < 2; i++) {
      const id = `heavy-${i}`;
      const ho = { machine_id: "m1", agent: "codex", session: id };
      feed.warm(ho, "running");
      const hf = calls.findLast(c => c.cmd === "agent_follow")?.args as { onEvent: { onmessage?: (u: unknown) => void } };
      hf.onEvent.onmessage?.({
        kind: "snapshot",
        page: { ...page, session: { ...row, id }, entries: [{ kind: "agent", text: big }] },
        cursor: { start: 0, next: 1, fingerprint: `fp-${id}` },
        resumed: false,
        modes: null,
        tasks: [],
      });
    }
    assert.equal(transcripts.peek(transcriptKey(unfollowed)), undefined);
    assert.ok(transcripts.peek(k1));
    assert.equal(feed.live(o1), true);

    // Adding a 3rd heavy followed session exceeds TRANSCRIPT_CACHE_CHARS across followed sessions:
    // evicts `evict-target`, unfollowing it and clearing `keptLogs`.
    const h2 = { machine_id: "m1", agent: "codex", session: "heavy-2" };
    feed.warm(h2, "running");
    const hf2 = calls.findLast(c => c.cmd === "agent_follow")?.args as { onEvent: { onmessage?: (u: unknown) => void } };
    hf2.onEvent.onmessage?.({
      kind: "snapshot",
      page: { ...page, session: { ...row, id: h2.session }, entries: [{ kind: "agent", text: big }] },
      cursor: { start: 0, next: 1, fingerprint: "fp-heavy-2" },
      resumed: false,
      modes: null,
      tasks: [],
    });

    const unfollowedIds = calls.filter(c => c.cmd === "agent_unfollow").map(c => (c.args as { id: string }).id);
    assert.equal(transcripts.peek(k1), undefined);
    assert.equal(feed.live(o1), false);
    assert.ok(unfollowedIds.includes(first.id));
    assert.equal(keptLogs.has(sessionKey(s1)), false);
  } finally {
    delete answers.agent_follow;
    feed.clear();
    keptLogs.clear();
    for (const id of ["evict-target", "unfollowed-big", "heavy-0", "heavy-1", "heavy-2"]) {
      transcripts.delete(transcriptKey({ machine_id: "m1", agent: "codex", session: id }));
    }
  }
});

test("trimKeptLogs and trimToPinned drop off-screen DOM and transcripts while keeping the open session", () => {
  const row = page.session as AgentRow;
  const keep = { ...row, id: "open-keep" };
  const drop = { ...row, id: "offscreen-drop" };
  const keepOpen = { machine_id: keep.machine_id, agent: keep.agent, session: keep.id };
  const dropOpen = { machine_id: drop.machine_id, agent: drop.agent, session: drop.id };
  const keepKey = transcriptKey(keepOpen);
  const dropKey = transcriptKey(dropOpen);
  keptLogs.clear();

  try {
    transcripts.pin(keepKey);
    transcripts.seed(keepKey, { page: { ...page, session: keep }, cursor: { start: 0, next: 0, fingerprint: "a" } });
    transcripts.seed(dropKey, { page: { ...page, session: drop }, cursor: { start: 0, next: 0, fingerprint: "b" } });
    keepLog(sessionKey(keep), document.createElement("div") as ChatBody, { ...page, session: keep });
    keepLog(sessionKey(drop), document.createElement("div") as ChatBody, { ...page, session: drop });

    trimKeptLogs(sessionKey(keep));
    transcripts.trimToPinned();

    assert.equal(keptLogs.has(sessionKey(keep)), true);
    assert.equal(keptLogs.has(sessionKey(drop)), false);
    assert.ok(transcripts.peek(keepKey));
    assert.equal(transcripts.peek(dropKey), undefined);
  } finally {
    transcripts.pin(null);
    transcripts.delete(keepKey);
    transcripts.delete(dropKey);
    keptLogs.clear();
  }
});
