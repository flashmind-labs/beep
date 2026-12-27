import { expect, test } from "@playwright/test";
import { openDesktop, seedUiStorage } from "./harness.ts";

const session = {
  kind: "agent" as const, machine_id: "build-box", machine_name: "build-box", id: "cursor-one", agent: "codex", title: "Restyle the page", cwd: "/srv/project",
  status: "working" as const, doing: "Planning next moves", started_at: 100, last_activity: 220, external: false, question: null, subagents: 1,
};
const view = {
  session, plan: [], earlier: 0, error: null, queued: 0, queued_messages: [], turns: 1, usage: null,
  entries: [
    { kind: "user", text: "can you change the color to match the brand?", sent_at: 100 },
    { kind: "agent", text: "I'll inspect the current styles and then update the colors.", html: "<p>I'll inspect the current styles and then update the colors.</p>", sent_at: 110 },
    { kind: "tool", sent_at: 120, text: "Read src/styles.css [completed]" },
    { kind: "tool", sent_at: 121, text: "Read src/page.tsx [completed]" },
    { kind: "agent", text: "The palette is warm. I'll apply it.", html: "<p>The palette is warm. I'll apply it.</p>", sent_at: 125 },
    { kind: "tool", sent_at: 130, text: "npm test [completed]" },
    { kind: "tool", sent_at: 135, text: "Refresh link card [in_progress]\n[steps] 2\n[agent] general-purpose\n[session] subagent:codex:child" },
  ],
};

async function open(page: import("@playwright/test").Page) {
  await seedUiStorage(page, { "beep.skin": "cursor" });
  await openDesktop(page, false, { center_home: { machines: [], projects: [], running: [session], needs_you: [] }, agent_sessions: [session], agent_view: view, agent_views: { [session.id]: view } });
  await page.evaluate(agent => window.__navigation.open({ agent }), session);
  await expect(page.locator("#agbody .dlive.live .lb")).toBeVisible();
}

const sweep = (page: import("@playwright/test").Page) => page.locator("#agbody .dlive.live .lb").evaluate(el => {
  const style = getComputedStyle(el, "::after");
  return { name: style.animationName, state: style.animationPlayState };
});

test("the Cursor skin sweeps the live line, steps its dots and rests when the window blurs", async ({ page }) => {
  await open(page);

  expect(await sweep(page)).toEqual({ name: "live-sweep", state: "running" });
  const dots = await page.locator("#agbody .dsubgrp .drun").evaluate(el => {
    const style = getComputedStyle(el, "::before");
    return [style.animationName, style.animationIterationCount];
  });
  expect(dots).toEqual(["dot-steps", "infinite"]);
  const said = page.locator("#agbody .dcoderen.user"), reply = page.locator("#agbody .dcoderen.agent").first();
  const [bubble, words] = [await said.boundingBox(), await reply.boundingBox()];
  expect((bubble?.x ?? 0) - (words?.x ?? 0)).toBeGreaterThan(100);

  await page.evaluate(() => window.dispatchEvent(new Event("blur")));
  expect((await sweep(page)).state).toBe("paused");
});

test("the Cursor skin keeps still with reduced motion", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await open(page);

  expect((await sweep(page)).name).toBe("none");
});
