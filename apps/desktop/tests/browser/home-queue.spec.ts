import { expect, test, type Page } from "@playwright/test";
import { openDesktop } from "./harness.ts";

const projects = [{ name: "example/widget", url: "", machine_id: "build-box", machine_name: "build-box", folder: "/srv/project", cloned: true }];
const row = (id: string, title: string, status: string) => ({ kind: "agent", machine_id: "build-box", machine_name: "build-box", id, agent: "codex", title, cwd: "/srv/project",
  status, doing: status === "working" ? "running the tests" : null, started_at: 1, last_activity: 1, external: false, question: null });
const question = { id: 7, text: "Restart the web server?", detail: "systemctl restart web", options: [{ id: "yes", name: "Allow", allow: true }, { id: "no", name: "Deny", allow: false }] };
const home = {
  machines: [], projects,
  running: [row("asks", "Rotate certs", "asking"), row("done-turn", "Lazy-load charts", "idle"), row("busy", "Add rate limits", "working")],
  needs_you: [{ kind: "agent", machine_id: "build-box", machine_name: "build-box", agent: "codex", session: "asks", title: "Rotate certs", question }],
};

const calls = (page: Page, command: string) => page.evaluate(name => window.__navigation.calls().filter(call => call.command === name).map(call => call.args), command);

test("Home answers a question in place", async ({ page }) => {
  await openDesktop(page, false, { center_home: home, projects_sessions: [] });
  const queue = page.locator("#sec-needs");
  await expect(queue).toContainText("Restart the web server?");
  await expect(queue).toContainText("systemctl restart web");

  await page.evaluate(() => window.__navigation.hold("center_answer_agent"));
  await queue.getByRole("button", { name: "Allow", exact: true }).click();
  await expect(queue.getByRole("button", { name: "Allow", exact: true })).toBeDisabled();
  await expect(queue.getByRole("button", { name: "Deny", exact: true })).toBeDisabled();
  expect(await calls(page, "center_answer_agent")).toEqual([expect.objectContaining({ machineId: "build-box", agent: "codex", session: "asks", question: 7, reply: "yes" })]);
  // The answer stays on Home; the chat does not open.
  await expect(queue).toBeVisible();
});

test("a failed answer gives the buttons back", async ({ page }) => {
  await openDesktop(page, false, { center_home: home, projects_sessions: [] });
  await page.evaluate(() => window.__navigation.rejectOnce("center_answer_agent"));
  const allow = page.locator("#sec-needs").getByRole("button", { name: "Allow", exact: true });
  await allow.click();
  await expect(allow).toBeEnabled();
});

test("a review card closes its session", async ({ page }) => {
  await openDesktop(page, false, { center_home: home, projects_sessions: [] });
  const card = page.locator("#sec-running .bd-card", { hasText: "Lazy-load charts" });
  await expect(card.getByRole("button", { name: "Close" })).toBeHidden();
  await card.hover();
  await card.getByRole("button", { name: "Close" }).click();
  await expect.poll(() => calls(page, "agent_steer")).toContainEqual(expect.objectContaining({ session: "done-turn", steer: "close" }));
});

test("a question with no option to allow opens the chat to answer", async ({ page }) => {
  const text = { ...question, text: "Which port should it use?", detail: null, options: [{ id: "skip", name: "Skip", allow: false }] };
  await openDesktop(page, false, { center_home: { ...home, needs_you: [{ ...home.needs_you[0], question: text }] }, projects_sessions: [] });
  const queue = page.locator("#sec-needs");
  await expect(queue.getByRole("button", { name: "Skip" })).toHaveCount(0);
  await expect(queue.getByRole("button", { name: "Answer" })).toBeVisible();
});

test("a full lane scrolls on its own and Home fits the window", async ({ page }) => {
  const idle = Array.from({ length: 25 }, (_, index) => row(`idle-${index}`, `Finished turn ${index}`, "idle"));
  await openDesktop(page, false, { center_home: { ...home, running: [...home.running, ...idle] }, projects_sessions: [] });
  const lane = page.locator("#sec-running .bd-lane.cell").nth(1);
  await expect(lane.locator(".bd-card")).toHaveCount(26);
  await expect.poll(() => lane.evaluate(element => element.scrollHeight > element.clientHeight)).toBe(true);
  await expect.poll(() => page.locator("#view").evaluate(element => element.scrollHeight - element.clientHeight)).toBeLessThanOrEqual(1);
  await page.emulateMedia({ reducedMotion: "reduce" });
  const stride = await lane.evaluate(el => {
    const tops = Array.from(el.querySelectorAll(".bd-card"), card => card.getBoundingClientRect().top);
    return Math.min(...tops.filter(top => top > tops[0])) - tops[0];
  });
  for (const deltaY of [90, 80, 60, 40, 20]) await lane.dispatchEvent("wheel", { deltaY });
  expect(await lane.evaluate(el => el.scrollTop)).toBeCloseTo(stride, 0);
});

test("Review folds Last week and Older, and a step into a folded stretch opens it", async ({ page }) => {
  const now = Date.now(), day = 86_400_000;
  const idle = (id: string, title: string, at: number) => ({ ...row(id, title, "idle"), started_at: at, last_activity: at });
  const running = [idle("fresh", "Lazy-load charts", now - 60_000), idle("week", "Trim the logs", now - 3 * day), idle("old", "Pin the toolchain", 1)];
  await openDesktop(page, false, { center_home: { ...home, running, needs_you: [] }, projects_sessions: [] });
  await page.getByRole("radio", { name: "Review" }).click();

  const log = page.locator(".bd-review .bd-log");
  await expect(log.locator("h5")).toHaveText(["Last hour1", "Last week1", "Older1"]);
  await expect(log.locator(".cc-line")).toHaveText([/Lazy-load charts/]);

  await log.getByRole("button", { name: /Last week/ }).click();
  await expect(log.locator(".cc-line")).toHaveCount(2);
  await log.getByRole("button", { name: /Last week/ }).click();
  await expect(log.locator(".cc-line")).toHaveCount(1);

  await page.getByRole("button", { name: /^Next/ }).click();
  await expect(log.getByRole("button", { name: /Last week/ })).toHaveAttribute("aria-expanded", "true");
  await expect(log.locator(".cc-line[aria-current]")).toContainText("Trim the logs");
});

test("Needs you scrolls after three rows and keeps the board still across filters", async ({ page }) => {
  const items = [1, 2, 3, 4].map(number => ({
    host: "example.test", repo: "example/widget", number, title: `Change ${number}`,
    kind: number === 1 ? "pull_request" : "issue", url: `https://example.test/example/widget/${number}`,
    updated_at: number, authored: false, assigned: number !== 4, review_requested: number === 1,
    draft: false, review: "none", checks_failing: false,
  }));
  await openDesktop(page, false, { center_home: home, git_items: { items, hosts: [] }, projects_sessions: [] });
  const queue = page.locator("#sec-needs");
  const list = queue.locator(".needs-list");
  await expect(list.locator(".cc-row")).toHaveCount(4);
  const position = () => page.locator("#sec-running").evaluate(el => el.getBoundingClientRect().top);
  const top = await position();
  expect(await list.evaluate(el => {
    el.scrollTop = el.scrollHeight;
    return el.scrollTop === el.clientHeight / 3 && el.scrollTop > 0;
  })).toBe(true);

  for (const [label, text] of [["Issues 2", "Change 2"], ["Agents 1", "Restart"], ["PRs 1", "Change 1"], ["All 4", "Restart"]]) {
    await queue.getByText(label, { exact: true }).click();
    await expect(list).toContainText(text);
    expect(await position()).toBe(top);
    expect(await list.evaluate(el => el.scrollTop)).toBe(0);
  }
});
