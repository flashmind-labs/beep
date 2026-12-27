import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import { openDesktop } from "./harness.ts";

const agent = { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } as const;
const routine = (id: string, schedule: string, prompt: string, next: number) => ({ id, session: "notice-one", prompt, schedule, next, created_at: 1 });
const push = (rows: unknown[]) => ({ Sessions: { Routines: { routines: rows } } });

/// Sends `rows` until the chat shows them: it hears them once it follows the session.
const listed = (page: Page, rows: unknown[]) => expect(async () => {
  await page.evaluate(data => window.__navigation.publish("routines.notice-one", null, data, "build-box"), push(rows));
  await expect(page.locator(".ag-routines")).toHaveCount(rows.length, { timeout: 300 });
}).toPass();

test("a session lists its routines above the field and cancels one", async ({ page }) => {
  await openDesktop(page, true);
  await page.evaluate(value => window.__navigation.open({ agent: value }), agent);
  const soon = Math.floor(Date.now() / 1000) + 3600;
  const rows = [routine("a1b2c3", "every 5h", "check logs and CI", soon), routine("d4e5f6", "cron 0 9 * * mon", "weekly summary", soon + 86400 * 3)];
  const lines = page.locator(".ag-routines");
  await listed(page, rows);
  await expect(lines.first()).toContainText("every 5h · check logs and CI · next ");
  await expect(lines.nth(1)).toContainText("cron 0 9 * * mon · weekly summary · next ");
  await expect(lines.first()).toHaveText(/^every 5h · check logs and CI · next \d\d:\d\dCancel$/);

  await lines.first().getByRole("button", { name: "Cancel" }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().find(call => call.command === "agent_cancel_routine")?.args)).toEqual({ machineId: "build-box", session: "notice-one", id: "a1b2c3" });

  await page.evaluate(() => window.__navigation.rejectOnce("agent_cancel_routine", "no such routine"));
  await lines.nth(1).getByRole("button", { name: "Cancel" }).click();
  await expect(page.getByRole("alert")).toHaveText("no such routine");

  await page.evaluate(data => window.__navigation.publish("routines.notice-one", null, data, "build-box"), push([rows[1]]));
  await expect(lines).toHaveCount(2);
  await page.evaluate(data => window.__navigation.publish("routines.notice-one", null, data, "build-box"), push([]));
  await expect(page.locator(".ag-routines")).toHaveCount(1);
});
