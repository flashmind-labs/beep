import { expect, test } from "@playwright/test";
import { openDesktop, projectName } from "./harness.ts";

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

test("a chat with a routine shows the mark only once its node lists it", async ({ page }) => {
  await openDesktop(page);
  await page.evaluate(name => window.__navigation.open({ projects: { project: name } }), projectName);
  await page.locator(".pj-strip button").filter({ hasText: "running" }).click();
  const row = page.locator("#sec-project-agents .cc-line").filter({ hasText: "First notification" });
  await expect(row).toBeVisible();
  await expect(page.locator(".cc-rmark")).toHaveCount(0);

  await page.evaluate(data => window.__navigation.publish("routine-list.*", null, data, "build-box"), push([routine("a1b2c3", "every 5h", "check", 1)]));
  await expect(row.locator(".cc-rmark")).toHaveAttribute("title", "Runs on a schedule");

  await page.evaluate(data => window.__navigation.publish("routine-list.*", null, data, "build-box"), push([]));
  await expect(page.locator(".cc-rmark")).toHaveCount(0);
});

const listed = (...machines: { id: string; name: string }[]) => ({ command: "list_machines", value: machines.map(machine => ({ ...machine, online: true })) });

test("routines of a machine the fleet drops leave the chat marks", async ({ page }) => {
  await openDesktop(page);
  await page.evaluate(name => window.__navigation.open({ projects: { project: name } }), projectName);
  await page.locator(".pj-strip button").filter({ hasText: "running" }).click();
  const row = page.locator("#sec-project-agents .cc-line").filter({ hasText: "First notification" });
  await page.evaluate(data => window.__navigation.notify("machines", [data]), listed({ id: "build-box", name: "Build box" }));
  await page.evaluate(data => window.__navigation.publish("routine-list.*", null, data, "build-box"), push([routine("a1b2c3", "every 5h", "check", 1)]));
  await expect(row.locator(".cc-rmark")).toHaveCount(1);

  await page.evaluate(data => window.__navigation.notify("machines", [data]), listed({ id: "other-box", name: "Other box" }));
  await expect(page.locator(".cc-rmark")).toHaveCount(0);
});

test("a routine row takes a machine's new name when the list changes", async ({ page }) => {
  await openDesktop(page);
  await page.evaluate(name => window.__navigation.open({ projects: { project: name } }), projectName);
  await page.locator(".pj-strip button").filter({ hasText: "running" }).click();
  await page.locator('.pj-list .pj-li[title="Routines"]').click();
  await page.evaluate(data => window.__navigation.notify("machines", [data]), listed({ id: "build-box", name: "Build box" }));
  await page.evaluate(data => window.__navigation.publish("routine-list.*", null, data, "build-box"), push([routine("a1b2c3", "every 5h", "check", 1)]));
  await expect(page.locator(".cc-routines .cc-line")).toContainText("Build box");

  await page.evaluate(data => window.__navigation.notify("machines", [data]), listed({ id: "build-box", name: "Renamed box" }));
  await expect(page.locator(".cc-routines .cc-line")).toContainText("Renamed box");
});

test("a project routine row shows a subagent routine's harness and model", async ({ page }) => {
  await openDesktop(page);
  await page.evaluate(name => window.__navigation.open({ projects: { project: name } }), projectName);
  await page.locator(".pj-strip button").filter({ hasText: "running" }).click();
  await page.locator('.pj-list .pj-li[title="Routines"]').click();
  const soon = Math.floor(Date.now() / 1000) + 3600;
  const row = { ...routine("a1b2c3", "every 5h", "check CI", soon), subagent: true, harness: "claude", model: "model-small" };
  await page.evaluate(data => window.__navigation.publish("routine-list.*", null, data, "build-box"), push([row]));
  await expect(page.locator(".cc-routines .cc-line")).toContainText("every 5h · subagent (claude / model-small) · build-box · next ");
});
