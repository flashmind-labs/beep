import { expect, test } from "@playwright/test";
import { followsTopic, openDesktop, projectName } from "./harness.ts";

const routine = (id: string, schedule: string, prompt: string, next: number) => ({ id, session: "notice-one", prompt, schedule, next, created_at: 1, agent: "codex", cwd: "/srv/project" });
const push = (rows: unknown[]) => ({ Sessions: { Routines: { routines: rows } } });

test("a project lists the routines of its chats, opens one and cancels it", async ({ page }) => {
  await openDesktop(page);
  await page.evaluate(name => window.__navigation.open({ projects: { project: name } }), projectName);
  await page.locator(".pj-strip button").filter({ hasText: "running" }).click();
  const nav = page.locator('.pj-list .pj-li[title="Routines"]');
  await expect(nav).toContainText("None");
  await nav.click();
  await expect(page.locator(".cc-routines .cc-line")).toHaveCount(0);

  const soon = Math.floor(Date.now() / 1000) + 3600;
  const rows = [routine("a1b2c3", "every 5h", "check logs and CI", soon), routine("d4e5f6", "cron 0 9 * * mon", "weekly summary", soon + 86400 * 3)];
  await followsTopic(page, "routine-list.*");
  await page.evaluate(data => window.__navigation.publish("routine-list.*", null, data, "build-box"), push(rows));

  await expect(nav).toContainText("2 routines");
  const lines = page.locator(".cc-routines .cc-line");
  await expect(lines).toHaveCount(2);
  await expect(lines.first()).toContainText("every 5h · build-box · next ");
  await expect(lines.first().locator(".cc-rp")).toHaveText("check logs and CI");
  await expect(lines.first().locator(".cc-rp")).toHaveAttribute("title", "check logs and CI");
  await expect(lines.nth(1)).toContainText("cron 0 9 * * mon · build-box · next ");

  await lines.first().hover();
  await lines.first().getByRole("button", { name: "Cancel" }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().find(call => call.command === "agent_cancel_routine")?.args)).toEqual({ machineId: "build-box", session: "notice-one", id: "a1b2c3" });

  await lines.nth(1).click({ position: { x: 60, y: 10 } });
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(call => call.command === "agent_view" && call.args.session === "notice-one"))).toBe(true);
});

test("Settings lists every chat's routines by project, each project apart from the next", async ({ page }) => {
  await openDesktop(page, false, { settings: { name: "build-box", version: "0.1", autostart: false, agent_notices: false }, list_machines: [], list_credentials: [], list_github_accounts: [], cli_logins: { github: { state: "missing" }, forgejo: [] } });
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Routines", exact: true }).click();

  const soon = Math.floor(Date.now() / 1000) + 3600;
  const rows = [routine("a1b2c3", "every 5h", "check logs and CI", soon), { ...routine("d4e5f6", "cron 0 9 * * mon", "weekly summary", soon + 86400 * 3), session: "elsewhere", cwd: "/srv/elsewhere" }];
  await followsTopic(page, "routine-list.*");
  await page.evaluate(data => window.__navigation.publish("routine-list.*", null, data, "build-box"), push(rows));

  const groups = settings.locator(".cc-routines > div");
  await expect(groups).toHaveCount(2);
  await expect(groups.nth(1)).toContainText("No project");
  const [first, second] = [await groups.first().boundingBox(), await groups.nth(1).boundingBox()];
  expect((second?.y ?? 0) - ((first?.y ?? 0) + (first?.height ?? 0))).toBeGreaterThanOrEqual(20);
});
