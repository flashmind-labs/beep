import { expect, test, type Page } from "@playwright/test";
import { openDesktop } from "./harness.ts";

const row = { machine_id: "build-box", machine_name: "Build box", id: "sess-one", agent: "codex", title: "Plan the launch", cwd: "/srv/project", status: "idle", doing: null, started_at: 1, last_activity: 5, external: false, question: null, assistant: false, parent: null, model: null };
const reads = (page: Page) => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_sessions").length);

async function openEmptyBar(page: Page) {
  await openDesktop(page, false, { agent_sessions: [], notes_list: [], session_moves: [] });
  await page.goto("https://app.test/index.html");
  await expect(page.locator("#bar")).toBeAttached();
  await page.evaluate(() => window.__navigation.emit("bar-shown", null));
  await expect(page.locator(".dhead small")).toHaveText("Nothing waiting");
}

test("a session list that waits on a move answer still draws", async ({ page }) => {
  await openEmptyBar(page);
  await page.evaluate(session => {
    window.__navigation.hold("session_moves");
    window.__navigation.respond("agent_sessions", [session]);
    window.__navigation.emit("reconnected", null);
  }, row);
  await expect(page.locator("#wtlist [role=option]").filter({ hasText: row.title })).toBeVisible();
  await page.evaluate(() => window.__navigation.release("session_moves"));
});

test("a session that is not listed yet appears from the pushed list and reads nothing on a timer", async ({ page }) => {
  await page.clock.install();
  await openEmptyBar(page);
  const before = await reads(page);
  await page.clock.fastForward(60_000);
  expect(await reads(page)).toBe(before);

  await page.evaluate(session => {
    window.__navigation.respond("agent_sessions", [session]);
    window.__navigation.notify("home");
  }, row);
  await expect(page.locator("#wtlist [role=option]").filter({ hasText: row.title })).toBeVisible();
  expect(await reads(page)).toBe(before);
});
