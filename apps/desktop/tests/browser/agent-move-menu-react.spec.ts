import { expect, test } from "@playwright/test";
import { exampleSession, openDesktop, openExample } from "./harness.ts";

const machines = [{ id: "build-box", name: "Build box", online: true, folder: "/srv/project", checking: false, checked_at: 1 }, { id: "other", name: "Other box", online: true, folder: "/srv/project", checking: false, checked_at: 1 }];
const hosts = [{ machine_id: "other", machine_name: "Other box", agents: ["codex"], workspace: "/srv/project", home: "/srv", capabilities: [] }];
/// The machine under the message field, which opens the move menu.
const moveButton = (page: import("@playwright/test").Page) => page.locator(".agplace").getByRole("button");
async function openAgent(page: import("@playwright/test").Page) {
  await openDesktop(page, true, { project_machines: machines, agent_hosts: hosts, session_move_probe: true });
  await openExample(page, { machine_name: "Build box", title: "Example" });
  await expect(moveButton(page)).toBeVisible();
}

test("move menu keeps its button through target discovery and sends the chosen machine", async ({ page }) => {
  await openAgent(page);
  await page.evaluate(() => window.__navigation.hold("project_machines"));
  const button = moveButton(page);
  await button.focus();
  await button.evaluate(el => Reflect.set(window, "moveButton", el));
  await button.click();
  await expect(page.locator(".agplace").getByText("Checking machines…")).toBeVisible();
  await page.evaluate(() => window.__navigation.release("project_machines"));
  const target = page.getByRole("menuitem", { name: /Other box/ });
  await expect(target).toBeEnabled();
  expect(await button.evaluate(el => el === Reflect.get(window, "moveButton") && document.activeElement === el)).toBe(true);
  await target.click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "session_move").map(call => call.args.to))).toEqual(["other"]);
});

test("a move pushed with the home lists shows at once and reads no sessions", async ({ page }) => {
  await openAgent(page);
  const reads = () => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_sessions").length);
  const before = await reads();
  const session = exampleSession({ machine_name: "Build box", title: "Example" });
  const record = { session: "notice-one", agent: "codex", from: "build-box", to: "other", project: "", at: Date.now() };
  const progress = { answer: "known", phase: "conversation", copied: 0, total: 0, source_away: false, reason: null, worktree: null, worktree_at: 0, worktrees: 0, edits_left: false, files_copied: 0, files_total: 0 };
  await page.evaluate(views => window.__navigation.notify("moves", views), [{ command: "session_move_progress", args: { session: "notice-one" }, value: progress }]);
  await page.evaluate(views => window.__navigation.notify("home", views), [
    { command: "agent_sessions", args: {}, value: [session] },
    { command: "session_moves", args: {}, value: [record] },
  ]);
  await expect(page.locator("#agmovebox")).toContainText("Moving to");
  expect(await reads()).toBe(before);
});
