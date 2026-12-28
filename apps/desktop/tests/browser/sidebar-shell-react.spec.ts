import { expect, test } from "@playwright/test";
import { openDesktop } from "./harness.ts";

test("sidebar project headings fold and middle-click opens a project window", async ({ page }) => {
  const project = { name: "team/widget", url: "https://example.test/team/widget", machine_id: "box", machine_name: "Build box", folder: "/srv/widget", cloned: true };
  await openDesktop(page, false, { center_home: { machines: [], projects: [project], running: [], needs_you: [] } });
  const group = page.locator("#side .cc-grp.projects"), heading = group.getByRole("button", { name: "team/", exact: true });
  const row = group.getByRole("button", { name: "team/widget", exact: true });
  await expect(row).toBeVisible();
  await heading.click();
  await expect(row).toHaveCount(0);
  await heading.click();
  await expect(row).toBeVisible();
  await row.click({ button: "middle" });
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(call => call.command === "center_open_window" && JSON.stringify(call.args.alone) === JSON.stringify({ kind: "project", project: "team/widget" })))).toBe(true);
});
