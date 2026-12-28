import { expect, test } from "@playwright/test";
import { openDesktop, frames } from "./harness.ts";

const session = {
  machine_id: "build-box", machine_name: "build-box", id: "big-session", agent: "codex",
  title: "Big conversation", cwd: "/srv/project", status: "idle", external: false,
  doing: null, question: null, started_at: 1, last_activity: 1,
};
const TOTAL = 6000;
const NEWEST = 65;
const entry = (i: number) => ({ kind: i % 2 ? "agent" : "user", text: `Message ${i}\n${"Conversation text. ".repeat(30)}` });
const view = {
  session, model: null, plan: [], entries: Array.from({ length: NEWEST }, (_, i) => entry(TOTAL - NEWEST + i)),
  earlier: TOTAL - NEWEST, error: null, queued: 0, queued_messages: [], turns: 3000,
};

/// Answers `agent_older` with the entries before `before`, a page at a time. While
/// `window.holdOlder` is set, an answer waits for `window.releaseOlder()`.
async function serveOlder(page: import("@playwright/test").Page, size = 200, tall = true) {
  await page.evaluate(({ size, tall }) => {
    const w = window as unknown as { holdOlder: boolean; releaseOlder: () => void; waiting: (() => void)[]; olderReads: number[] };
    w.holdOlder = false;
    w.waiting = [];
    w.olderReads = [];
    w.releaseOlder = () => { w.holdOlder = false; for (const go of w.waiting.splice(0)) go(); };
    const invoke = window.__TAURI__.core.invoke;
    window.__TAURI__.core.invoke = <T>(command: string, args?: Record<string, unknown>) => {
      if (command !== "agent_older") return invoke<T>(command, args);
      const before = Number(args?.before), start = Math.max(0, before - size);
      const entries = Array.from({ length: before - start }, (_, k) => {
        const i = start + k;
        return { kind: i % 2 ? "agent" : "user", text: tall ? `Message ${i}\n${"Conversation text. ".repeat(30)}` : `Message ${i}` };
      });
      w.olderReads.push(before);
      const answer = () => Promise.resolve({ earlier: start, entries } as T);
      return w.holdOlder ? new Promise<T>(done => w.waiting.push(() => done(answer() as unknown as T))).then(v => v) : answer();
    };
  }, { size, tall });
}

test("a big log opens at its latest message with a bounded read, and reads on near the top", async ({ page }) => {
  await openDesktop(page, false, { agent_view: view });
  await serveOlder(page);
  await page.evaluate(agent => window.__navigation.open({ agent: { ...agent, kind: "agent" } }), session);
  const body = page.locator("#agbody");
  const reads = () => page.evaluate(() => (window as unknown as { olderReads: number[] }).olderReads.length);
  const gap = () => body.evaluate(el => el.scrollHeight - el.clientHeight - el.scrollTop);

  await expect(body).toContainText(`Message ${TOTAL - 1}`);
  await frames(page, 20);
  const opened = await reads();
  expect(opened).toBeLessThanOrEqual(3);
  expect(await gap()).toBeLessThan(2);

  await body.evaluate(el => { el.scrollTop = 0; });
  await expect.poll(reads).toBeGreaterThan(opened);
});
