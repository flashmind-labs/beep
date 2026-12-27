import { expect, test } from "@playwright/test";
import { openDesktop, sessionSettled } from "./harness.ts";

const agent = { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false };

test("session spend updates before the running turn finishes", async ({ page }) => {
  await openDesktop(page, true);
  await page.evaluate(session => window.__navigation.open({ agent: session }), agent);
  await sessionSettled(page);
  const shown = page.locator("#aguse");
  const spend = (cost: number) => page.evaluate(cost_usd => {
    window.__navigation.sessionUsage("notice-one", { context: null, tokens: 0, cost_usd });
  }, cost);

  await spend(0.25);
  await expect(shown).toHaveText("$0.25");
  await spend(1.50);
  await expect(shown).toHaveText("$1.50");
  await expect(page.locator("#agstate")).toContainText(/working/i);
});
