import { expect, test } from "@playwright/test";
import { openDesktop, projectName, pushHome } from "./harness.ts";

test("a changed Git remote replaces the project's issues and clears the old selection", async ({ page }) => {
  const oldUrl = "https://github.com/example/widget", url = "https://forge.example.test/team/replacement";
  const project = { name: projectName, display_name: null, url: oldUrl, machine_id: "build-box", machine_name: "build-box", folder: "/srv/project", cloned: true };
  const old = { number: 1, title: "Old repository issue", url: `${oldUrl}/issues/1`, author: "example", opened_at: Date.now(), labels: [] };
  const home = { machines: [], running: [], needs_you: [], projects: [project] };
  const lists = { prs: [], prs_error: null, issues: [old], issues_error: null };
  await openDesktop(page, false, { center_home: home, center_project_lists: lists });
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "issues" } }), projectName);
  await expect(page.getByText(old.title, { exact: true })).toBeVisible();
  const detail = page.locator(".pj-split > .pj-det");
  await detail.getByRole("button", { name: "Select", exact: true }).click();
  await detail.getByRole("checkbox", { name: "Pick this issue" }).check();

  const next = { ...old, title: "New repository issue", url: `${url}/issues/1` };
  await page.evaluate(value => window.__navigation.respond("center_project_lists", value), { ...lists, issues: [next] });
  await pushHome(page, { ...home, projects: [{ ...project, url }] });
  await expect(page.getByText(next.title, { exact: true })).toBeVisible();
  await expect(page.getByText(old.title, { exact: true })).toHaveCount(0);
  await expect(detail.getByRole("button", { name: "Select", exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "Forgejo", exact: true })).toHaveAttribute("title", url);
});
