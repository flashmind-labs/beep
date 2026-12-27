import { expect, test } from "@playwright/test";
import { openDesktop, pushHome } from "./harness.ts";

test("sidebar navigation keeps focus and scroll during Home updates", async ({ page }) => {
  await openDesktop(page);
  const home = page.locator("#side").getByRole("button", { name: "Home", exact: true });
  await expect(home).toBeVisible();
  const scroll = await page.locator("#side-content").evaluate(element => { element.style.maxHeight = "80px"; element.scrollTop = 30; return element.scrollTop; });
  expect(scroll).toBeGreaterThan(0);
  await home.evaluate(element => (element as HTMLElement).focus({ preventScroll: true }));
  await home.evaluate(element => { (window as any).__sidebarHome = element; });
  await pushHome(page);
  await expect(home).toBeFocused();
  expect(await page.locator("#side-content").evaluate(element => element.scrollTop)).toBe(scroll);
  expect(await home.evaluate(element => element === (window as any).__sidebarHome)).toBe(true);
  const toggle = page.getByRole("button", { name: "Collapse sidebar" });
  await toggle.click();
  await expect(page.getByRole("button", { name: "Expand sidebar" })).toBeVisible();
  await expect(home.locator("svg")).toBeVisible();
  await page.getByRole("button", { name: "Expand sidebar" }).click();
  await expect(home.getByText("Home")).toBeVisible();
});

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
