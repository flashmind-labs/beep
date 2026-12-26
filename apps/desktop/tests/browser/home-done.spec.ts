import { expect, test } from "@playwright/test";
import { openDesktop, projectName } from "./harness.ts";

test("Home lists the sessions that ended today under Done today", async ({ page }) => {
  const now = Date.now();
  const session = (id: string, status: string, last_activity: number) => ({ machine_id: "m1", machine_name: "build-box", id, agent: "claude", title: `Session ${id}`,
    cwd: "/srv/project", status, doing: null, started_at: last_activity - 1000, last_activity, external: false, reviewer: false, parent: null });
  const home = { machines: [], projects: [], running: [], needs_you: [] };
  await openDesktop(page, false, { center_home: home, session_moves: [], session_copies: [],
    projects_sessions: [session("today", "ended", now), session("old", "ended", now - 3 * 86_400_000)] });
  await expect(page.locator("#sec-running .bd-lane.log > h4")).toHaveText("Done today1");
  await expect(page.locator("#sec-running").getByText("Session today")).toBeVisible();
  await expect(page.locator("#sec-running").getByText("Session old")).toHaveCount(0);
});

test("Home's queue opens a review on its host or hands it to an agent", async ({ page }) => {
  const pull = { host: "example.test", repo: "other/site", number: 12, kind: "pull_request", title: "Move the blog", url: "https://example.test/other/site/pull/12",
    updated_at: 1, authored: false, assigned: false, review_requested: true, draft: false, review: "none", checks_failing: false };
  await openDesktop(page, false, { git_items: { items: [pull, { ...pull, repo: projectName, number: 13, title: "Fix the feed", url: `https://example.test/${projectName}/pull/13` }], hosts: [] },
    agent_hosts: [{ machine_id: "build-box", machine_name: "build-box", agents: ["codex"], workspace: null, home: "/srv", capabilities: [] }],
    agent_models: { pick: "listed", current: "alpha", models: [{ id: "alpha", name: "Alpha", description: null }] } });

  const queue = page.locator("#sec-needs");
  await expect(queue.locator(".cc-row", { hasText: "#12 Move the blog" })).toContainText("other/site · your review");
  await expect(queue.locator(".cc-row", { hasText: "#12 Move the blog" }).getByRole("button", { name: "Open" })).toBeVisible();
  await queue.locator(".cc-row", { hasText: "#13 Fix the feed" }).getByRole("button", { name: "Review", exact: true }).click();
  const picker = page.getByRole("dialog", { name: "Harness, model and thinking" });
  await expect(picker).toBeVisible();
  // Placed whole inside the window, by its button.
  await expect.poll(() => picker.evaluate(element => {
    const box = element.getBoundingClientRect();
    const hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
    return box.left >= 0 && box.top >= 0 && box.right <= innerWidth && box.bottom <= innerHeight && element.style.top !== "" && !!hit && element.contains(hit);
  })).toBe(true);
});

test("a pull request on the board that an agent reviewed opens the review or is reviewed again", async ({ page }) => {
  const pull = { host: "example.test", repo: projectName, number: 13, kind: "pull_request", title: "Fix the feed", url: `https://example.test/${projectName}/pull/13`,
    updated_at: 1, authored: false, assigned: false, review_requested: true, draft: false, review: "none", checks_failing: false };
  const review = { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "review-13", agent: "codex", title: "Review #13", cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 1, external: false, question: null };
  await openDesktop(page, false, { git_items: { items: [pull], hosts: [] }, agent_sessions: [review],
    agent_hosts: [{ machine_id: "build-box", machine_name: "build-box", agents: ["codex"], workspace: null, home: "/srv", capabilities: [] }] });
  const row = page.locator("#sec-needs .cc-row", { hasText: "#13 Fix the feed" });
  await expect(row.getByRole("button", { name: "Open review" })).toBeVisible();
  await row.getByRole("button", { name: "Review again" }).click();
  await expect(page.locator("textarea:focus")).toHaveValue(/pull\/13|#13/);

  await page.evaluate(() => window.__navigation.open("home"));
  await row.getByRole("button", { name: "Open review" }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(call => call.command === "agent_view" && call.args.session === "review-13"))).toBe(true);
});

test("a Done today list pushed while a read is out stays over the read's older answer", async ({ page }) => {
  const now = Date.now();
  const session = (id: string) => ({ machine_id: "m1", machine_name: "build-box", id, agent: "claude", title: `Session ${id}`,
    cwd: "/srv/project", status: "ended", doing: null, started_at: now - 1000, last_activity: now, external: false, reviewer: false, parent: null });
  const home = { machines: [], projects: [], running: [], needs_you: [] };
  await openDesktop(page, false, { center_home: home, session_moves: [], session_copies: [], projects_sessions: [session("first")] });
  await expect(page.locator("#sec-running").getByText("Session first")).toBeVisible();

  const reads = () => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "projects_sessions").length);
  const before = await reads();
  await page.evaluate(() => window.__navigation.hold("projects_sessions"));
  await page.evaluate(() => window.__navigation.emit("reconnected", null));
  // Home reads again at most every few seconds.
  await expect.poll(reads, { timeout: 15_000 }).toBeGreaterThan(before);
  await page.evaluate(rows => window.__navigation.emit("session-list", { list: "home", sessions: rows }), [session("newer")]);
  await expect(page.locator("#sec-running").getByText("Session newer")).toBeVisible();
  await page.evaluate(() => window.__navigation.release("projects_sessions"));
  await page.evaluate(() => new Promise<void>(resolve => requestAnimationFrame(() => resolve())));
  await expect(page.locator("#sec-running").getByText("Session newer")).toBeVisible();
  await expect(page.locator("#sec-running").getByText("Session first")).toHaveCount(0);
});
