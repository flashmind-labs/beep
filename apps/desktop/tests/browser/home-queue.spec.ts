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

test("Home answers a question in place, and a failed answer gives the buttons back", async ({ page }) => {
  await openDesktop(page, false, { center_home: home, projects_sessions: [] });
  const queue = page.locator("#sec-needs");
  await expect(queue).toContainText("Restart the web server?");
  await expect(queue).toContainText("systemctl restart web");

  const allow = queue.getByRole("button", { name: "Allow", exact: true });
  await page.evaluate(() => window.__navigation.rejectOnce("center_answer_agent"));
  await allow.click();
  await expect.poll(() => calls(page, "center_answer_agent")).toHaveLength(1);
  await expect(allow).toBeEnabled();

  await page.evaluate(() => window.__navigation.hold("center_answer_agent"));
  await allow.click();
  await expect(allow).toBeDisabled();
  await expect(queue.getByRole("button", { name: "Deny", exact: true })).toBeDisabled();
  expect((await calls(page, "center_answer_agent")).slice(1)).toEqual([expect.objectContaining({ machineId: "build-box", agent: "codex", session: "asks", question: 7, reply: "yes" })]);
  // The answer stays on Home; the chat does not open.
  await expect(queue).toBeVisible();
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
