import { expect, test } from "@playwright/test";
import { openDesktop, projectName } from "./harness.ts";

test("project pull request controls keep keyboard focus and row menus work", async ({ page }) => {
  const now = Date.now();
  const prs = [
    { number: 1, title: "First PR", url: "https://example.test/pull/1", author: "Example", draft: false, mine: false, created_at: now - 1000, labels: ["bug"] },
    { number: 2, title: "Second PR", url: "https://example.test/pull/2", author: "Example", draft: false, mine: false, created_at: now, labels: ["feature"] },
  ];
  const issues = [{ number: 3, title: "Example issue", url: "https://example.test/issues/3", author: "Example", opened_at: now, comments: 0, labels: ["bug"] }];
  await openDesktop(page, false, { center_project_lists: { issues, prs, issues_error: null, prs_error: null } });
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  await page.locator(".pj-strip button").filter({ hasText: "2 PRs" }).click();
  const nav = page.locator(".pj-split:not(.gh-layout) > .pj-list");
  const first = nav.locator('.pj-li[title="First PR"]');
  // The picked request stays in the list under the label filter below. Its title is clicked, not its label.
  await first.locator(".t > b").click();
  await expect(first).toHaveAttribute("aria-current", "true");
  const order = nav.getByRole("button", { name: "Newest first" });
  await order.focus();
  await page.keyboard.press("Enter");
  await expect(nav.getByRole("button", { name: "Oldest first" })).toBeFocused();
  const sorted = nav.getByRole("button", { name: "Oldest first" });
  await sorted.evaluate(el => { el.dataset.identity = "kept"; });
  const labels = nav.locator(".pj-labels").first();
  await labels.getByRole("button", { name: "bug" }).click();
  await expect(first).toBeVisible();
  await expect(sorted).toHaveAttribute("data-identity", "kept");
  await expect(nav.locator('.pj-li[title="Second PR"]')).toHaveCount(0);
  await first.click({ button: "right" });
  const menu = page.getByRole("menu", { name: "#1 First PR" });
  await menu.getByRole("menuitem", { name: "Open on forge" }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "open_url").map(call => call.args.url))).toContain("https://example.test/pull/1");
  await nav.locator('.pj-li[title="Issues"]').click();
  await page.locator('.pj-det .pj-li[title="Example issue"]').click({ button: "right" });
  await expect(page.getByRole("menu", { name: "#3 Example issue" }).getByRole("menuitem", { name: "Work on it" })).toBeVisible();
});
